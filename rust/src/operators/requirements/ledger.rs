use super::tables::{self, parse_request, Request, State};
use super::{ApplyContext, CommitPermit};
use crate::skeleton::{check_no_symlink_components, fail, platform, project};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;

pub(super) enum Change {
    Receipt(Value),
    Commit(Value),
}

pub(super) fn bind_project(
    root: &Path,
    request: &Value,
    ledger: Option<Value>,
) -> Result<Value, String> {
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

pub(super) fn cancel_request(
    _: &LedgerState,
    request: &Request<'_>,
) -> Result<Change, &'static str> {
    Ok(Change::Receipt(serde_json::json!({
        "ok": true,
        "operation": "cancel",
        "cancelled": true,
        "request_id": request.id,
        "requirement_id": request.requirement_id,
    })))
}

pub(super) fn decide_change(
    state: &LedgerState,
    request: &Request<'_>,
) -> Result<Change, &'static str> {
    if let Some(previous) = state.request(request.id) {
        return if previous.get("request") == Some(request.value) {
            Ok(Change::Receipt(receipt_for(previous, true)))
        } else {
            Err("REQUIREMENTS_REQUEST_CONFLICT")
        };
    }
    let previous = state.latest(request.requirement_id);
    let result = request_result(request, previous)?;
    tables::check_population(state.latest_by_id.len() + usize::from(previous.is_none()))?;
    Ok(Change::Commit(serde_json::json!({
        "version": state.entries.len() as u64 + 1,
        "request": request.value,
        "result": result,
    })))
}

pub(super) fn request_result(
    request: &Request<'_>,
    previous: Option<&Value>,
) -> Result<Value, &'static str> {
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

pub(super) fn lock_ledger(root: &Path) -> Result<File, String> {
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

pub(super) fn ledger_write(root: &Path, mut permit: CommitPermit) -> Result<Value, String> {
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

pub(in crate::operators) fn graph() -> Result<pipeline_runtime::ontology::Inspection, String> {
    tables::request_fields()?;
    Ok(ApplyContext::pipeline()?.inspect())
}

pub(in crate::operators) fn verified_version(
    root: &Path,
    config: &Value,
) -> Result<Option<u64>, String> {
    let Some(ledger) = read_ledger(root)? else {
        return Ok(None);
    };
    check_binding(config, &ledger)?;
    validate_ledger(&ledger)?;
    Ok(ledger["version"].as_u64())
}

pub(super) fn ledger_state(root: &Path) -> Option<(Value, LedgerState)> {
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

pub(super) fn read_ledger(root: &Path) -> Result<Option<Value>, String> {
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
pub(super) struct LedgerState {
    // Revocation retains the object and its history. Revisions share one ID.
    latest_by_id: BTreeMap<String, usize>,
    entries: Vec<Value>,
    requests: BTreeMap<String, usize>,
}

impl LedgerState {
    /// Latest recorded entry for a requirement, regardless of status.
    pub(super) fn latest(&self, requirement_id: &str) -> Option<&Value> {
        self.latest_by_id
            .get(requirement_id)
            .and_then(|i| self.entries[*i].get("result"))
    }

    fn request(&self, request_id: &str) -> Option<&Value> {
        self.requests
            .get(request_id)
            .map(|index| &self.entries[*index])
    }

    pub(super) fn current(&self) -> Vec<Value> {
        self.latest_by_id
            .values()
            .map(|i| &self.entries[*i]["result"])
            .filter(|result| result.get("status").and_then(Value::as_str) == Some("active"))
            .cloned()
            .collect()
    }
}

/// Validates the ledger chain and derives current entries from history.
pub(super) fn validate_ledger(ledger: &Value) -> Result<LedgerState, &'static str> {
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
        state
            .latest_by_id
            .insert(request.requirement_id.to_owned(), state.entries.len());
        state.entries.push(change.clone());
    }
    tables::check_population(state.latest_by_id.len())?;
    Ok(state)
}
