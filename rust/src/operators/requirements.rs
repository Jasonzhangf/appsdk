mod tables;

use crate::skeleton::{
    assert_project_root_safe, check_no_symlink_components, fail, platform, project,
    project_root_or_cwd, resolve_input_path,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::ops::ControlFlow::{self, Break, Continue};
use std::path::Path;
use tables::{parse_request, Request, State};

/// Session-authorized user requirement lock.
///
/// Single owner for reading, validating and committing `.appsdk/requirements.json`.
/// The session authorization text is the normative basis; this module only checks
/// the current contract shape, versions, atomic commit and consumption binding.
pub(crate) fn requirements_cli(args: &mut std::iter::Peekable<std::vec::IntoIter<String>>) {
    if args
        .peek()
        .is_some_and(|value| matches!(value.as_str(), "help" | "--help" | "-h"))
    {
        print_requirements_usage();
        return;
    }
    const USAGE: &str = "USAGE: appsdk requirements <show|history|apply|verify> [project]";
    const APPLY: &str = "USAGE: appsdk requirements apply [project] --input <json>";
    type Action = fn(&Path, &mut crate::config::Args);
    const ACTIONS: &[(&str, Action)] = &[
        ("show", |root, args| {
            no_extra(args);
            requirements_show(root)
        }),
        ("history", |root, args| {
            no_extra(args);
            requirements_history(root)
        }),
        ("verify", |root, args| {
            no_extra(args);
            requirements_verify(root)
        }),
        ("apply", |root, args| {
            if args.next().as_deref() != Some("--input") || args.len() != 1 {
                fail(APPLY)
            }
            requirements_apply(root, &args.next().unwrap())
        }),
    ];
    fn no_extra(args: &mut crate::config::Args) {
        if args.next().is_some() {
            fail(USAGE)
        }
    }
    let key = args.next().unwrap_or_else(|| {
        print_requirements_usage();
        fail(USAGE)
    });
    let (_, run) = table_engine::find_rule(ACTIONS, |row| row.0 == key)
        .unwrap_or_else(|e| fail(e))
        .unwrap_or_else(|| {
            print_requirements_usage();
            fail(format!("UNKNOWN_REQUIREMENTS_COMMAND:{key}"))
        });
    let root = project_root_or_cwd(args);
    crate::skeleton::command_invocation::begin(format!("requirements.{key}"));
    crate::skeleton::command_invocation::project(&root);
    run(&root, args);
}

/// Returns the validated ledger when `.appsdk/requirements.json` exists.
///
/// `None` means the project has not established a requirement lock. An existing
/// but structurally invalid ledger fails as `REQUIREMENTS_INVALID`.
pub(crate) fn read_requirements_if_present(root: &Path) -> Option<Value> {
    ledger_state(root).map(|(ledger, _)| ledger)
}

fn print_requirements_usage() {
    println!("Usage: appsdk requirements <show|history|apply|verify> [project]");
    println!("       appsdk requirements apply [project] --input <json>");
}

fn requirements_show(root: &Path) {
    let output = match ledger_state(root) {
        Some((ledger, state)) => serde_json::json!({
            "status": "locked",
            "version": ledger.get("version").and_then(Value::as_u64).unwrap_or(0),
            "requirements": state.current(),
        }),
        None => serde_json::json!({
            "status": "not_established",
            "version": 0,
            "requirements": [],
        }),
    };
    print_requirements_value(&output);
}

fn requirements_history(root: &Path) {
    let output = match ledger_state(root) {
        Some((ledger, _)) => ledger,
        None => serde_json::json!({
            "status": "not_established",
            "version": 0,
            "changes": [],
        }),
    };
    print_requirements_value(&output);
}

fn requirements_verify(root: &Path) {
    let output = match ledger_state(root) {
        Some((ledger, _)) => serde_json::json!({
            "status": "locked",
            "version": ledger.get("version").and_then(Value::as_u64).unwrap_or(0),
        }),
        None => serde_json::json!({
            "status": "not_established",
            "version": 0,
        }),
    };
    print_requirements_value(&output);
}

fn print_requirements_value(value: &Value) {
    println!(
        "{}",
        serde_json::to_string_pretty(value).unwrap_or_else(|_| fail("REQUIREMENTS_OUTPUT_FAILED"))
    );
}

fn requirements_apply(root: &Path, input_path: &str) {
    assert_project_root_safe(root);
    let input_file = resolve_input_path(root, input_path);
    let value: Value = serde_json::from_str(
        &fs::read_to_string(input_file).unwrap_or_else(|_| fail("PRODUCER_INPUT_READ_FAILED")),
    )
    .unwrap_or_else(|_| fail("INVALID_PRODUCER_INPUT"));
    if !value.is_object() {
        fail("INVALID_PRODUCER_INPUT");
    }
    let context = ApplyContext {
        root,
        value: &value,
    };
    let pipeline = ApplyContext::pipeline().unwrap_or_else(|error| fail(error));
    let outcome = pipeline.run(&context, ApplyState::Input);
    print_requirements_value(&outcome.unwrap_or_else(|error| fail(error)));
}

struct ApplyContext<'a> {
    root: &'a Path,
    value: &'a Value,
}

enum ApplyState<'a> {
    Input,
    Loaded(Value, LedgerState),
    Admitted(Request<'a>, Value, LedgerState),
    Pending(Candidate<'a>),
    Locked(Candidate<'a>, File),
    Approved(CommitPermit),
}

struct Candidate<'a> {
    request: Request<'a>,
    ledger: Value,
    change: Value,
}

struct CommitPermit {
    ledger: Value,
    change: Value,
    _lock: File,
}

type ApplyResult<'a> = Result<ControlFlow<Value, ApplyState<'a>>, String>;
const INVALID_STEP_ORDER: &str = "REQUIREMENTS_INVALID_STEP_ORDER";

fn load_request<'a>(context: &ApplyContext<'a>, state: ApplyState<'a>) -> ApplyResult<'a> {
    let ApplyState::Input = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    let ledger = read_ledger(context.root)?;
    let state = ledger
        .as_ref()
        .map(validate_ledger)
        .transpose()?
        .unwrap_or_default();
    let ledger = bind_project(context.root, context.value, ledger)?;
    Ok(Continue(ApplyState::Loaded(ledger, state)))
}

fn admit_request<'a>(context: &ApplyContext<'a>, state: ApplyState<'a>) -> ApplyResult<'a> {
    let ApplyState::Loaded(ledger, state) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    let request = parse_request(context.value, tables::request_fields()?)?;
    Ok(Continue(ApplyState::Admitted(request, ledger, state)))
}

fn decide_request<'a>(_: &ApplyContext<'a>, state: ApplyState<'a>) -> ApplyResult<'a> {
    let ApplyState::Admitted(request, ledger, state) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    match request.decide(&state)? {
        Change::Receipt(receipt) => Ok(Break(receipt)),
        Change::Commit(change) => Ok(Continue(ApplyState::Pending(Candidate {
            request,
            ledger,
            change,
        }))),
    }
}

fn lock_candidate<'a>(context: &ApplyContext<'a>, state: ApplyState<'a>) -> ApplyResult<'a> {
    let ApplyState::Pending(candidate) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    Ok(Continue(ApplyState::Locked(
        candidate,
        lock_ledger(context.root)?,
    )))
}

fn recheck_candidate<'a>(context: &ApplyContext<'a>, state: ApplyState<'a>) -> ApplyResult<'a> {
    let ApplyState::Locked(candidate, lock) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    let (ledger, change) = check_current_snapshot(context.root, candidate)?;
    match change {
        Change::Receipt(receipt) => Ok(Break(receipt)),
        Change::Commit(change) => Ok(Continue(ApplyState::Approved(CommitPermit {
            ledger,
            change,
            _lock: lock,
        }))),
    }
}

fn check_current_snapshot(
    root: &Path,
    candidate: Candidate<'_>,
) -> Result<(Value, Change), String> {
    let current = read_ledger(root)?;
    if current.as_ref() == Some(&candidate.ledger) {
        let ledger = bind_project(root, candidate.request.value, current)?;
        return Ok((ledger, Change::Commit(candidate.change)));
    }
    let state = current
        .as_ref()
        .map(validate_ledger)
        .transpose()?
        .unwrap_or_default();
    let ledger = bind_project(root, candidate.request.value, current)?;
    let change = candidate.request.decide(&state)?;
    Ok((ledger, change))
}

fn commit_change<'a>(context: &ApplyContext<'a>, state: ApplyState<'a>) -> ApplyResult<'a> {
    let ApplyState::Approved(permit) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    Ok(Break(ledger_write(context.root, permit)?))
}

fn bind_project(root: &Path, request: &Value, ledger: Option<Value>) -> Result<Value, String> {
    let project_id_field = tables::project_id_field()?;
    // An established ledger may belong to a source repository without a
    // consumer project declaration.
    let project_config;
    let project_source = match &ledger {
        Some(value) => {
            verify_project_binding(root, value)?;
            value
        }
        None => {
            project_config = project::try_read_project_config(root)?;
            &project_config
        }
    };
    let project_id = project_source[project_id_field]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or("INVALID_PROJECT_ID")?;
    if request[project_id_field].as_str() != Some(project_id) {
        return Err("REQUIREMENTS_PROJECT_MISMATCH".into());
    }
    match ledger {
        Some(value) => Ok(value),
        None => Ok(fresh_ledger(project_id)),
    }
}

fn cancel_request(_: &LedgerState, request: &Request<'_>) -> Result<Change, &'static str> {
    Ok(Change::Receipt(serde_json::json!({
        "ok": true,
        "operation": "cancel",
        "cancelled": true,
        "request_id": request.id,
        "requirement_id": request.requirement_id,
    })))
}

enum Change {
    Receipt(Value),
    Commit(Value),
}

fn decide_change(state: &LedgerState, request: &Request<'_>) -> Result<Change, &'static str> {
    if let Some(previous) = state.request(request.id) {
        return if previous.get("request") == Some(request.value) {
            Ok(Change::Receipt(receipt_for(previous, true)))
        } else {
            Err("REQUIREMENTS_REQUEST_CONFLICT")
        };
    }
    let result = request_result(request, state.latest(request.requirement_id))?;
    Ok(Change::Commit(serde_json::json!({
        "version": state.entries.len() as u64 + 1,
        "request": request.value,
        "result": result,
    })))
}

fn request_result(request: &Request<'_>, previous: Option<&Value>) -> Result<Value, &'static str> {
    let (next, version) = request.next_revision(previous)?;
    match next {
        State::Revoked => Ok(serde_json::json!({
            "requirement_id": request.requirement_id,
            "version": version,
            "status": "revoked",
            "previous_text": previous.and_then(|entry| entry.get("text")),
        })),
        State::Active => Ok(serde_json::json!({
            "requirement_id": request.requirement_id,
            "version": version,
            "status": "active",
            "text": request.value["text"],
            "authorization": request.value["authorization"],
        })),
        State::Missing => Err("REQUIREMENTS_INVALID"),
    }
}

fn fresh_ledger(project_id: &str) -> Value {
    serde_json::json!({
        "schema_version": 1,
        "project_id": project_id,
        "version": 0,
        "changes": [],
    })
}

fn lock_ledger(root: &Path) -> Result<File, String> {
    let dir = root.join(".appsdk-control");
    let path = dir.join("requirements.lock");
    check_no_symlink_components(root, &path, "requirements_lock")?;
    fs::create_dir_all(&dir).map_err(|error| format!("REQUIREMENTS_LOCK_FAILED:{error}"))?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|error| format!("REQUIREMENTS_LOCK_FAILED:{error}"))?;
    platform::try_lock_exclusive(&file).map_err(|error| match error {
        platform::LockAttemptError::WouldBlock => "REQUIREMENTS_BUSY".into(),
        platform::LockAttemptError::Io(error) => format!("REQUIREMENTS_LOCK_FAILED:{error}"),
    })?;
    Ok(file)
}

fn ledger_write(root: &Path, mut permit: CommitPermit) -> Result<Value, String> {
    let receipt = receipt_for(&permit.change, false);
    let changes = permit
        .ledger
        .get_mut("changes")
        .and_then(Value::as_array_mut)
        .ok_or("REQUIREMENTS_INVALID")?;
    changes.push(permit.change);
    let version = changes.len() as u64;
    permit
        .ledger
        .as_object_mut()
        .ok_or("REQUIREMENTS_INVALID")?
        .insert("version".into(), serde_json::json!(version));
    let target = root.join(tables::requirement_store()?);
    check_no_symlink_components(root, &target, "requirements")?;
    replace_ledger(&target, &permit.ledger)
        .map_err(|error| format!("REQUIREMENTS_WRITE_FAILED:{error}"))?;
    Ok(receipt)
}

fn replace_ledger(target: &Path, ledger: &Value) -> std::io::Result<()> {
    let permissions = match OpenOptions::new().write(true).open(target) {
        Ok(original) => Some(original.metadata()?.permissions()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(std::io::Error::other)?;
    let stage = target.with_extension(format!(
        "staging.{}.{}",
        std::process::id(),
        nonce.as_nanos()
    ));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if permissions.is_some() {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&stage)?;
    let result = (|| -> std::io::Result<()> {
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        serde_json::to_writer_pretty(&mut file, ledger)?;
        file.write_all(b"\n")?;
        file.sync_all()
    })();
    drop(file);
    let result = result.and_then(|()| fs::rename(&stage, target));
    if let Err(error) = result {
        if let Err(cleanup) = fs::remove_file(&stage) {
            return Err(std::io::Error::other(format!(
                "{error}; staging cleanup: {cleanup}"
            )));
        }
        return Err(error);
    }
    Ok(())
}

fn receipt_for(change: &Value, reused: bool) -> Value {
    let request = change.get("request").cloned().unwrap_or(Value::Null);
    let result = change.get("result").cloned().unwrap_or(Value::Null);
    serde_json::json!({
        "ok": true,
        "project_id": request.get("project_id").cloned().unwrap_or(Value::Null),
        "request_id": request.get("request_id").cloned().unwrap_or(Value::Null),
        "requirement_id": request.get("requirement_id").cloned().unwrap_or(Value::Null),
        "operation": request.get("operation").cloned().unwrap_or(Value::Null),
        "base_version": request.get("base_version").cloned().unwrap_or(Value::Null),
        "requirement_version": result.get("version").cloned().unwrap_or(Value::Null),
        "version": change.get("version").cloned().unwrap_or(Value::Null),
        "status": result.get("status").cloned().unwrap_or(Value::Null),
        "reused": reused,
    })
}

pub(super) fn graph() -> Result<pipeline_runtime::Graph, String> {
    Ok(ApplyContext::pipeline()?.graph().clone())
}

pub(super) fn verified_version(root: &Path, config: &Value) -> Result<Option<u64>, String> {
    let Some(ledger) = read_ledger(root)? else {
        return Ok(None);
    };
    check_binding(config, &ledger)?;
    validate_ledger(&ledger)?;
    Ok(ledger["version"].as_u64())
}

fn ledger_state(root: &Path) -> Option<(Value, LedgerState)> {
    (|| -> Result<_, String> {
        let Some(ledger) = read_ledger(root)? else {
            return Ok(None);
        };
        let state = validate_ledger(&ledger)?;
        verify_project_binding(root, &ledger)?;
        Ok(Some((ledger, state)))
    })()
    .unwrap_or_else(|error| fail(error))
}

fn read_ledger(root: &Path) -> Result<Option<Value>, String> {
    let file = root.join(tables::requirement_store()?);
    let metadata = match fs::symlink_metadata(&file) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("REQUIREMENTS_INVALID".into()),
    };
    if !metadata.is_file() || platform::is_link_or_reparse(&metadata) {
        return Err("REQUIREMENTS_INVALID".into());
    }
    check_no_symlink_components(root, &file, "requirements")?;
    let text = fs::read_to_string(&file).map_err(|_| "REQUIREMENTS_INVALID")?;
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|_| "REQUIREMENTS_INVALID".into())
}

fn verify_project_binding(root: &Path, ledger: &Value) -> Result<(), String> {
    if project::project_config_path(root).exists() {
        check_binding(&project::try_read_project_config(root)?, ledger)?;
    }
    Ok(())
}

fn check_binding(config: &Value, ledger: &Value) -> Result<(), String> {
    let field = tables::project_id_field()?;
    if ledger.get(field) != config.get(field) {
        return Err("REQUIREMENTS_PROJECT_MISMATCH".into());
    }
    Ok(())
}

#[derive(Default)]
struct LedgerState {
    entries: Vec<Value>,
    requests: BTreeMap<String, usize>,
}

impl LedgerState {
    /// Latest recorded entry for a requirement, regardless of status.
    fn latest(&self, requirement_id: &str) -> Option<&Value> {
        self.entries
            .iter()
            .rev()
            .find(|change| {
                change
                    .pointer("/result/requirement_id")
                    .and_then(Value::as_str)
                    == Some(requirement_id)
            })
            .and_then(|change| change.get("result"))
    }

    fn request(&self, request_id: &str) -> Option<&Value> {
        self.requests
            .get(request_id)
            .map(|index| &self.entries[*index])
    }

    fn current(&self) -> Vec<Value> {
        let mut latest: BTreeMap<&str, &Value> = BTreeMap::new();
        for change in &self.entries {
            if let Some(result) = change.get("result") {
                if let Some(requirement_id) = result.get("requirement_id").and_then(Value::as_str) {
                    latest.insert(requirement_id, result);
                }
            }
        }
        latest
            .values()
            .filter(|result| result.get("status").and_then(Value::as_str) == Some("active"))
            .map(|result| (*result).clone())
            .collect()
    }
}

/// Validates the ledger chain and derives current entries from history.
fn validate_ledger(ledger: &Value) -> Result<LedgerState, &'static str> {
    const INVALID: &str = "REQUIREMENTS_INVALID";
    let fields = tables::request_fields()?;
    let project_id = ledger
        .get(fields.parent().id_field)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or(INVALID)?;
    let changes = ledger
        .get("changes")
        .and_then(Value::as_array)
        .ok_or(INVALID)?;
    if ledger.get("schema_version").and_then(Value::as_u64) != Some(1)
        || ledger.get("version").and_then(Value::as_u64) != Some(changes.len() as u64)
    {
        return Err(INVALID);
    }
    let mut state = LedgerState::default();
    for (index, change) in changes.iter().enumerate() {
        if change.get("version").and_then(Value::as_u64) != Some(index as u64 + 1) {
            return Err(INVALID);
        }
        let request =
            parse_request(change.get("request").ok_or(INVALID)?, fields).map_err(|_| INVALID)?;
        if request.project_id != project_id || state.requests.contains_key(request.id) {
            return Err(INVALID);
        }
        let expected =
            request_result(&request, state.latest(request.requirement_id)).map_err(|_| INVALID)?;
        if change.get("result") != Some(&expected) {
            return Err(INVALID);
        }
        state
            .requests
            .insert(request.id.to_owned(), state.entries.len());
        state.entries.push(change.clone());
    }
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rechecking_the_locked_snapshot_preserves_other_writes_and_rechecks_scope() {
        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                fs::remove_dir_all(&self.0).unwrap();
            }
        }
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = Fixture(std::env::temp_dir().join(format!("appsdk-ledger-recheck-{nonce}")));
        let config = root.0.join(".appsdk/project.json");
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(&config, r#"{"project_id":"fixture"}"#).unwrap();
        let value = |id: &str, requirement: &str, operation: &str, base: u64| {
            json!({
                "project_id": "fixture", "request_id": id, "requirement_id": requirement,
                "operation": operation, "base_version": base, "text": id,
                "authorization": {"role":"user","source":"fixture","original_text":"test"}
            })
        };
        let apply = |value: &Value| {
            let context = ApplyContext {
                root: &root.0,
                value,
            };
            ApplyContext::pipeline()
                .unwrap()
                .run(&context, ApplyState::Input)
                .unwrap()
        };
        let prepare = |value| {
            let context = ApplyContext {
                root: &root.0,
                value,
            };
            let Continue(loaded) = load_request(&context, ApplyState::Input).unwrap() else {
                panic!()
            };
            let Continue(admitted) = admit_request(&context, loaded).unwrap() else {
                panic!()
            };
            let Continue(ApplyState::Pending(candidate)) =
                decide_request(&context, admitted).unwrap()
            else {
                panic!()
            };
            candidate
        };
        let finish = |candidate: Candidate<'_>| -> Result<Value, String> {
            let context = ApplyContext {
                root: &root.0,
                value: candidate.request.value,
            };
            let locked = ApplyState::Locked(candidate, lock_ledger(&root.0)?);
            match recheck_candidate(&context, locked)? {
                Break(receipt) => Ok(receipt),
                Continue(approved) => match commit_change(&context, approved)? {
                    Break(receipt) => Ok(receipt),
                    Continue(_) => panic!(),
                },
            }
        };

        let alpha = value("a1", "alpha", "create", 0);
        let two_writers = prepare(&alpha);
        apply(&value("b1", "beta", "create", 0));
        assert_eq!(finish(two_writers).unwrap()["version"], 2);
        let ledger = read_ledger(&root.0).unwrap().unwrap();
        let state = validate_ledger(&ledger).unwrap();
        assert_eq!(state.current().len(), 2);
        assert_eq!(state.latest("alpha").unwrap()["text"], "a1");
        assert_eq!(state.latest("beta").unwrap()["text"], "b1");

        let update = value("a2", "alpha", "replace", 1);
        let repeated_request = prepare(&update);
        let competing_update = value("a3", "alpha", "replace", 1);
        let stale = prepare(&competing_update);
        let current = apply(&update);
        let original = read_ledger(&root.0).unwrap().unwrap();
        let replay = finish(repeated_request).unwrap();
        assert_eq!(replay["reused"], true);
        assert_eq!(replay["version"], current["version"]);
        assert_eq!(
            finish(stale).unwrap_err(),
            "REQUIREMENTS_BASE_VERSION_CONFLICT"
        );
        assert_eq!(read_ledger(&root.0).unwrap().unwrap(), original);

        let before_scope_change = value("a4", "alpha", "replace", 2);
        let pending = prepare(&before_scope_change);
        apply(&value("a5", "alpha", "replace", 2));
        let original = read_ledger(&root.0).unwrap().unwrap();
        fs::write(&config, r#"{"project_id":"different-project"}"#).unwrap();
        assert_eq!(
            finish(pending).unwrap_err(),
            "REQUIREMENTS_PROJECT_MISMATCH"
        );
        assert_eq!(read_ledger(&root.0).unwrap().unwrap(), original);
    }
}
