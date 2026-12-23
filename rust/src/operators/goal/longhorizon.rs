use super::*;
use crate::operators::bug::{locate_git_bug_binary, run_git_bug_read};
use crate::skeleton::registry::sha256;

pub(super) fn parse_duration_to_ms(s: &str) -> Result<u64, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("EMPTY_DURATION".into());
    }
    if let Ok(ms) = s.parse::<u64>() {
        return Ok(ms);
    }
    let (num_part, unit) = s.split_at(s.len() - 1);
    let num: u64 = num_part
        .parse()
        .map_err(|_| format!("INVALID_DURATION_NUMBER:{}", num_part))?;
    let multiplier = match unit {
        "s" | "S" => Ok(1_000_u64),
        "m" | "M" => Ok(60_000_u64),
        "h" | "H" => Ok(3_600_000_u64),
        "d" | "D" => Ok(86_400_000_u64),
        _ => Err(format!("UNKNOWN_DURATION_UNIT:{}", unit)),
    }?;
    num.checked_mul(multiplier)
        .ok_or_else(|| format!("GOAL_DURATION_OVERFLOW:{}", s))
}

pub(super) struct GoalScope {
    pub owner: String,
    pub worker_id: String,
    pub project: PathBuf,
    pub app_scope_id: String,
    pub invocation_root: PathBuf,
    pub session_id: Option<String>,
    pub role: ExecutionRole,
    pub effective_peer_charter: Option<String>,
}

impl GoalScope {
    pub fn control_dir(&self) -> PathBuf {
        // Reversible encoding keeps names (including slashes and Unicode) in
        // one path component without adding another identity registry.
        let encoded: String = self
            .owner
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let control = self.project.join(".appsdk-control/goals");
        if self.app_scope_id == "appserver-cli" {
            control.join(encoded)
        } else {
            control
                .join("apps")
                .join(goal_record_component(&self.app_scope_id))
                .join(encoded)
        }
    }
}

fn read_goal_file(file: &Path) -> Result<Option<Value>, String> {
    let content = match fs::read_to_string(&file) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "GOAL_RECORD_READ_FAILED:{}:{}",
                file.display(),
                error
            ));
        }
    };
    serde_json::from_str(&content)
        .map(Some)
        .map_err(|error| format!("GOAL_RECORD_JSON_INVALID:{}", error))
}

pub(super) fn collab_status_all(root: &Path) -> Result<Value, String> {
    let mut command = Command::new("collab");
    command.args(["status", "--all"]).current_dir(root);
    let out = run_goal_collab_command(command, GOAL_COLLAB_READ_TIMEOUT)
        .map_err(|error| format!("COLLAB_STATUS_UNAVAILABLE:{}", error))?;
    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!(
            "COLLAB_STATUS_FAILED:exit={}{}",
            out.status.code().unwrap_or(1),
            if detail.is_empty() {
                String::new()
            } else {
                format!(":{}", detail)
            }
        ));
    }
    serde_json::from_slice(&out.stdout)
        .map_err(|error| format!("COLLAB_STATUS_JSON_INVALID:{}", error))
}

pub(super) fn goal_record_subscription_id(record: &Value) -> Option<String> {
    record
        .get("subscription_id")
        .and_then(Value::as_str)
        .or_else(|| {
            record
                .get("collab_subscription")
                .and_then(|value| value.get("subscription_id"))
                .and_then(Value::as_str)
        })
        .filter(|id| !id.trim().is_empty())
        .map(str::to_owned)
}

fn goal_record_component(goal_id: &str) -> String {
    goal_id
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn goal_record_path(scope: &GoalScope, goal_id: &str) -> PathBuf {
    scope
        .control_dir()
        .join("records")
        .join(format!("{}.json", goal_record_component(goal_id)))
}

fn goal_path_identity(scope: &GoalScope, goal_path: &str) -> String {
    let path = Path::new(goal_path);
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        scope.project.join(path)
    };
    path.canonicalize()
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

fn goal_record_from_file(file: &Path, owner: &str) -> Result<Option<Value>, String> {
    let Some(mut record) = read_goal_file(file)? else {
        return Ok(None);
    };
    if record["owner"].as_str() != Some(owner) {
        return Err(format!("GOAL_RECORD_OWNER_MISMATCH:{}", file.display()));
    }
    if record["goal_id"]
        .as_str()
        .is_none_or(|goal_id| goal_id.trim().is_empty())
    {
        return Err(format!(
            "GOAL_RECORD_INVALID: goal_id is missing in {}",
            file.display()
        ));
    }
    if record
        .get("record_source")
        .and_then(Value::as_str)
        .is_none()
    {
        record["record_source"] = Value::String("owner-scoped".into());
    }
    Ok(Some(record))
}

pub(super) fn goal_records_read(scope: &GoalScope) -> Result<Vec<Value>, String> {
    let records_dir = scope.control_dir().join("records");
    let mut records = std::collections::BTreeMap::new();
    match fs::read_dir(&records_dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(|error| format!("GOAL_RECORD_READ_FAILED:{error}"))?;
                let path = entry.path();
                if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
                    continue;
                }
                if let Some(record) = goal_record_from_file(&path, &scope.owner)? {
                    records.insert(record["goal_id"].as_str().unwrap().to_owned(), record);
                }
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "GOAL_RECORD_READ_FAILED:{}:{}",
                records_dir.display(),
                error
            ));
        }
    }

    // The previous owner-scoped singleton and project singleton are read-only
    // compatibility inputs. Current per-goal files win by stable goal ID.
    let mut legacy_paths = Vec::new();
    if scope.app_scope_id == "appserver-cli" {
        legacy_paths.push(scope.control_dir().join("long-task-goal.json"));
        legacy_paths.push(
            scope
                .invocation_root
                .join(".appsdk-control/long-task-goal.json"),
        );
        legacy_paths.push(scope.project.join(".appsdk-control/long-task-goal.json"));
    }
    legacy_paths.sort();
    legacy_paths.dedup();
    for path in legacy_paths {
        let mut record = match read_goal_file(&path) {
            Ok(Some(record)) => record,
            Ok(None) => continue,
            // Legacy singletons have no reliable owner when their JSON is
            // corrupt. Keep the current per-goal record strict, but do not let
            // an unowned legacy file block another owner's independent goal.
            Err(error) if error.starts_with("GOAL_RECORD_JSON_INVALID:") => continue,
            Err(error) => return Err(error),
        };
        let owner = record["owner"]
            .as_str()
            .filter(|owner| !owner.trim().is_empty());
        if owner != Some(scope.owner.as_str()) && owner != Some(scope.worker_id.as_str()) {
            continue;
        }
        let Some(goal_id) = record["goal_id"]
            .as_str()
            .filter(|goal_id| !goal_id.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| {
                record["goal_path"]
                    .as_str()
                    .filter(|goal_path| !goal_path.trim().is_empty())
                    .map(|goal_path| sha256(&goal_path_identity(scope, goal_path)))
            })
        else {
            continue;
        };
        record["goal_id"] = Value::String(goal_id.clone());
        if records.contains_key(&goal_id) {
            continue;
        }
        record["owner"] = Value::String(scope.owner.clone());
        record["record_source"] = Value::String("legacy-read-only".into());
        records.insert(goal_id, record);
    }
    Ok(records.into_values().collect())
}

pub(super) fn goal_record_read_selected(
    scope: &GoalScope,
    goal_id: &str,
) -> Result<Option<Value>, String> {
    let path = goal_record_path(scope, goal_id);
    if let Some(record) = goal_record_from_file(&path, &scope.owner)? {
        return Ok(Some(record));
    }
    Ok(goal_records_read(scope)?
        .into_iter()
        .find(|record| record["goal_id"].as_str() == Some(goal_id)))
}

pub(super) fn goal_record_select(
    scope: &GoalScope,
    goal_id: Option<&str>,
) -> Result<Option<Value>, String> {
    if let Some(goal_id) = goal_id {
        return goal_record_read_selected(scope, goal_id)?
            .map(Some)
            .ok_or_else(|| format!("GOAL_RECORD_NOT_FOUND:{goal_id}"));
    }
    let records = goal_records_read(scope)?;
    match records.as_slice() {
        [] => Ok(None),
        [record] => Ok(Some(record.clone())),
        _ => {
            let ids = records
                .iter()
                .filter_map(|record| record["goal_id"].as_str())
                .collect::<Vec<_>>()
                .join(",");
            Err(format!(
                "GOAL_RECORD_SELECTOR_REQUIRED: multiple goals are retained; use --goal-id ({ids})"
            ))
        }
    }
}

pub(super) fn goal_record_read(scope: &GoalScope) -> Result<Option<Value>, String> {
    goal_record_select(scope, None)
}

#[allow(dead_code)]
struct GoalStorePermissionRule {
    actor: &'static str,
    channel: &'static str,
    target: &'static str,
    effect: &'static str,
}

// @table:permissions module=longhorizon
#[allow(dead_code)]
const GOAL_STORE_PERMISSIONS: &[GoalStorePermissionRule] = &[GoalStorePermissionRule {
    actor: "user",
    channel: "cli",
    target: "goal.store",
    effect: "allow",
}];

pub(super) fn goal_record_write(scope: &GoalScope, record: &Value) -> Result<(), String> {
    pipeline().run(scope, Write::Candidate(record, state::project_edge()?))
}
pub(super) fn graph() -> pipeline_runtime::ontology::Inspection {
    pipeline().inspect()
}
#[appsdk_chip_compiler::compile_chips]
fn pipeline<'a>() -> StaticChain<GoalScope, Write<'a>, (), 2> {
    StaticChain::bind_chips(
        "goal.store",
        "candidate",
        "receipt",
        [
            Chip::new(
                "bind_owner",
                "candidate",
                "authorized",
                Effect::Write,
                bind_owner,
            ),
            Chip::new("persist", "authorized", "receipt", Effect::Write, persist),
        ],
    )
}
enum Write<'a> {
    Candidate(&'a Value, pipeline_runtime::ontology::BoundRelation<'a>),
    Authorized(&'a Value, Option<fs::File>),
}

// The project constraint spans every application and owner. Read only the
// canonical records layout and legacy singletons, never arbitrary subtrees.
fn project_population(scope: &GoalScope, base: &Path, record: &Value) -> Result<usize, String> {
    use std::collections::BTreeSet;
    let mut ids = BTreeSet::new();
    #[derive(Clone, Copy, PartialEq)]
    enum Directory {
        Root,
        Apps,
        App,
        Owner,
        Records,
    }
    use Directory::*;
    let mut dirs = vec![(base.to_owned(), Root)];
    let mut legacy = vec![
        scope.project.join(".appsdk-control/long-task-goal.json"),
        scope
            .invocation_root
            .join(".appsdk-control/long-task-goal.json"),
    ];
    let io = |e: std::io::Error| format!("GOAL_RECORD_READ_FAILED:{e}");
    while let Some((dir, level)) = dirs.pop() {
        for entry in fs::read_dir(dir).map_err(io)? {
            let entry = entry.map_err(io)?;
            let path = entry.path();
            let kind = entry.file_type().map_err(io)?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if kind.is_symlink() {
                return Err("GOAL_RECORD_LINK".into());
            }
            if kind.is_dir() {
                let hex = !name.is_empty() && name.bytes().all(|b| b.is_ascii_hexdigit());
                match (level, name.as_ref()) {
                    (Root, "apps") => dirs.push((path, Apps)),
                    (Apps, _) if hex => dirs.push((path, App)),
                    (Root | App, _) if hex => dirs.push((path, Owner)),
                    (Owner, "records") => dirs.push((path, Records)),
                    _ => {}
                }
            } else if level == Records && name.ends_with(".json") {
                let row = read_goal_file(&path)?.ok_or("GOAL_RECORD_MISSING")?;
                let id = row["goal_id"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or("GOAL_RECORD_INVALID")?;
                ids.insert(id.to_owned());
            } else if level == Owner && name == "long-task-goal.json" {
                legacy.push(path);
            }
        }
    }
    for path in legacy {
        if fs::symlink_metadata(&path)
            .is_ok_and(|m| crate::skeleton::platform::is_link_or_reparse(&m))
        {
            return Err("GOAL_RECORD_LINK".into());
        }
        if let Some(row) = read_goal_file(&path)? {
            if let Some(id) = row["goal_id"].as_str().filter(|s| !s.trim().is_empty()) {
                ids.insert(id.to_owned());
            } else if let Some(path) = row["goal_path"].as_str().filter(|s| !s.trim().is_empty()) {
                ids.insert(sha256(&goal_path_identity(scope, path)));
            }
        }
    }
    ids.insert(
        record["goal_id"]
            .as_str()
            .ok_or("GOAL_RECORD_INVALID")?
            .to_owned(),
    );
    Ok(ids.len())
}
fn bind_owner<'a>(
    scope: &GoalScope,
    input: Write<'a>,
) -> Result<ControlFlow<(), Write<'a>>, String> {
    let Write::Candidate(record, edge) = input else {
        return Err("GOAL_EXPECTED_CANDIDATE".into());
    };
    table_engine::authorize(
        &["owner"],
        |field| record[*field].as_str() == Some(scope.owner.as_str()),
        |_| true,
        "GOAL_RECORD_OWNER_MISMATCH",
        |_| Ok(()),
    )?;
    let lock = if edge.needs_count() {
        let io = |e: std::io::Error| format!("GOAL_PROJECT_LOCK_FAILED:{e}");
        let root = std::path::absolute(&scope.project).map_err(io)?;
        let base = root.join(".appsdk-control/goals");
        let path = base.join(".population.lock");
        crate::skeleton::platform::validate_contained_path(&root, &path)
            .map_err(|_| "GOAL_PROJECT_LOCK_BOUNDARY")?;
        fs::create_dir_all(&base).map_err(io)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .map_err(io)?;
        lock.lock().map_err(io)?;
        edge.check_count(project_population(scope, &base, record)?)?;
        Some(lock)
    } else {
        None
    };
    Ok(ControlFlow::Continue(Write::Authorized(record, lock)))
}
fn persist<'a>(scope: &GoalScope, input: Write<'a>) -> Result<ControlFlow<(), Write<'a>>, String> {
    let Write::Authorized(record, _population_lock) = input else {
        return Err("GOAL_EXPECTED_AUTHORIZATION".into());
    };
    let mut record = record.clone();
    record["record_source"] = Value::String("owner-scoped".into());
    record["project_scope"] = serde_json::json!(scope.project);
    record["app_scope_id"] = serde_json::json!(scope.app_scope_id);
    record["session_id"] = serde_json::json!(scope.session_id);
    let goal_id = record["goal_id"]
        .as_str()
        .filter(|goal_id| !goal_id.trim().is_empty())
        .ok_or_else(|| "GOAL_RECORD_INVALID: goal_id is missing".to_string())?;
    let file = goal_record_path(scope, goal_id);
    let records_dir = file
        .parent()
        .ok_or_else(|| "GOAL_RECORD_PATH_INVALID".to_string())?;
    fs::create_dir_all(records_dir)
        .map_err(|error| format!("GOAL_CONTROL_DIR_CREATE_FAILED:{}", error))?;
    let content = serde_json::to_string_pretty(&record)
        .map_err(|error| format!("GOAL_RECORD_SERIALIZE_FAILED:{}", error))?
        + "\n";
    let staging = records_dir.join(format!(
        "{}.json.staging.{}.{}",
        goal_record_component(goal_id),
        std::process::id(),
        goal_now_ms()
    ));
    fs::write(&staging, content).map_err(|error| format!("GOAL_RECORD_WRITE_FAILED:{}", error))?;
    if let Err(error) = fs::rename(&staging, &file) {
        let _ = fs::remove_file(&staging);
        return Err(format!("GOAL_RECORD_WRITE_FAILED:{}", error));
    }
    Ok(ControlFlow::Break(()))
}

pub(super) fn goal_mark_recovery_required(record: &mut Value, error: String) {
    subscription_transition(record, Subscribe::Recover);
    record["error"] = Value::String(error);
    record["recovery"] = Value::String(
        "Restore Collab if needed, then reconcile the existing goal with appsdk goal subscribe --goal <path.md>. Reuse a valid remaining periodic batch; renew an ended batch explicitly only while work remains authorized.".into(),
    );
    record["revision"] = Value::Number((record["revision"].as_u64().unwrap_or(0) + 1).into());
}

pub(super) fn goal_subscribe_failure_allows_no_subscription_recovery(error: &str) -> bool {
    error.starts_with("COLLAB_SUBSCRIBE_FAILED:")
        || error.starts_with("COLLAB_UNAVAILABLE:")
        || error.starts_with("GOAL_RECONCILE_ACTIVE_FAILED:")
        || matches!(
            error,
            "GOAL_COLLAB_COMMAND_TIMEOUT" | "GOAL_COLLAB_OUTPUT_DRAIN_TIMEOUT"
        )
}

fn parse_goal_reconcile_response(
    stdout: &[u8],
    expected_goal_id: &str,
    expected_desired: &str,
) -> Result<Value, String> {
    let response: Value = serde_json::from_slice(stdout)
        .map_err(|error| format!("GOAL_RECONCILE_RESPONSE_INVALID:{}", error))?;
    if response.get("goal_id").and_then(Value::as_str) != Some(expected_goal_id) {
        return Err("GOAL_RECONCILE_RESPONSE_ID_MISMATCH".to_string());
    }
    if response.get("desired").and_then(Value::as_str) != Some(expected_desired) {
        return Err("GOAL_RECONCILE_RESPONSE_DESIRED_INVALID".to_string());
    }
    Ok(response)
}

pub(super) fn goal_reconcile_active(
    root: &Path,
    goal_id: &str,
    goal_owner: &str,
    trigger_ms: i64,
    ttl_seconds: u64,
    interval_ms: Option<i64>,
    repeat_count: Option<u32>,
    content: &str,
    rearm: bool,
) -> Result<(Value, String), String> {
    let mut command = Command::new("collab");
    command.args([
        "goal",
        "reconcile",
        "--goal-id",
        goal_id,
        "--owner",
        goal_owner,
        "--desired",
        "active",
        "--at-ms",
        &trigger_ms.to_string(),
        "--ttl-seconds",
        &ttl_seconds.to_string(),
    ]);
    if let (Some(interval_ms), Some(repeat_count)) = (interval_ms, repeat_count) {
        command.args([
            "--every-ms",
            &interval_ms.to_string(),
            "--repeat",
            &repeat_count.to_string(),
        ]);
    }
    if rearm {
        command.args(["--operation", "rearm"]);
    }
    command.args(["--content", content]);
    command.current_dir(root);
    let out = run_goal_collab_command(command, GOAL_COLLAB_WRITE_TIMEOUT).map_err(|error| {
        if error == "GOAL_COLLAB_COMMAND_TIMEOUT" {
            error
        } else {
            format!("GOAL_RECONCILE_COLLAB_FAILED:{}", error)
        }
    })?;
    if !out.status.success() {
        return Err(format!(
            "GOAL_RECONCILE_COLLAB_FAILED:exit={}{}",
            out.status.code().unwrap_or(1),
            if out.stderr.is_empty() {
                String::new()
            } else {
                format!(":{}", String::from_utf8_lossy(&out.stderr).trim())
            }
        ));
    }
    let response = parse_goal_reconcile_response(&out.stdout, goal_id, "active")?;
    if response.get("status").and_then(Value::as_str) != Some("armed") {
        return Err("GOAL_RECONCILE_ACTIVE_NOT_ARMED".to_string());
    }
    let subscription_id = response
        .get("subscription")
        .and_then(|subscription| {
            subscription
                .get("subscription_id")
                .and_then(Value::as_str)
                .or_else(|| subscription.get("id").and_then(Value::as_str))
        })
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| "GOAL_RECONCILE_RESPONSE_MISSING_ID".to_string())?
        .to_string();
    Ok((response, subscription_id))
}

pub(super) fn goal_reconcile_edit(
    root: &Path,
    goal_id: &str,
    goal_owner: &str,
    expected_subscription_id: &str,
    ttl_seconds: Option<u64>,
    interval_ms: Option<i64>,
    repeat_count: Option<u32>,
    content: Option<&str>,
) -> Result<Value, String> {
    let mut command = Command::new("collab");
    command.args([
        "goal",
        "reconcile",
        "--goal-id",
        goal_id,
        "--owner",
        goal_owner,
        "--desired",
        "active",
        "--operation",
        "edit",
        "--expected-subscription-id",
        expected_subscription_id,
    ]);
    if let Some(ttl_seconds) = ttl_seconds {
        command.args(["--ttl-seconds", &ttl_seconds.to_string()]);
    }
    if let Some(interval_ms) = interval_ms {
        command.args(["--every-ms", &interval_ms.to_string()]);
    }
    if let Some(repeat_count) = repeat_count {
        command.args(["--repeat", &repeat_count.to_string()]);
    }
    if let Some(content) = content {
        command.args(["--content", content]);
    }
    command.current_dir(root);
    let out = run_goal_collab_command(command, GOAL_COLLAB_WRITE_TIMEOUT).map_err(|error| {
        if error == "GOAL_COLLAB_COMMAND_TIMEOUT" {
            error
        } else {
            format!("GOAL_RECONCILE_EDIT_COLLAB_FAILED:{}", error)
        }
    })?;
    if !out.status.success() {
        return Err(format!(
            "GOAL_RECONCILE_EDIT_COLLAB_FAILED:exit={}{}",
            out.status.code().unwrap_or(1),
            if out.stderr.is_empty() {
                String::new()
            } else {
                format!(":{}", String::from_utf8_lossy(&out.stderr).trim())
            }
        ));
    }
    let receipt = parse_goal_reconcile_response(&out.stdout, goal_id, "active")?;
    let subscription = &receipt["subscription"];
    if receipt["goal_owner"] != goal_owner
        || subscription["subject"] != format!("goal:{goal_id}")
        || subscription["event"] != "deadline"
        || subscription["id"] != expected_subscription_id
        || batch(receipt["status"].as_str().unwrap_or("")) == Batch::Unknown
        || receipt["status"] != subscription["status"]
    {
        return Err("GOAL_RECONCILE_RESPONSE_SCOPE_MISMATCH".into());
    }
    Ok(receipt)
}

pub(super) fn goal_reconcile_ended(
    root: &Path,
    goal_id: &str,
    goal_owner: &str,
    reason: Option<&str>,
) -> Result<Value, String> {
    let mut command = Command::new("collab");
    command.args([
        "goal",
        "reconcile",
        "--goal-id",
        goal_id,
        "--owner",
        goal_owner,
        "--desired",
        "ended",
    ]);
    if let Some(reason) = reason {
        command.args(["--reason", reason]);
    }
    command.current_dir(root);
    let out = run_goal_collab_command(command, GOAL_COLLAB_WRITE_TIMEOUT).map_err(|error| {
        if error == "GOAL_COLLAB_COMMAND_TIMEOUT" {
            error
        } else {
            format!("GOAL_CANCEL_COLLAB_FAILED:{}", error)
        }
    })?;
    if !out.status.success() {
        return Err(format!(
            "GOAL_CANCEL_COLLAB_FAILED:exit={}{}",
            out.status.code().unwrap_or(1),
            if out.stderr.is_empty() {
                String::new()
            } else {
                format!(":{}", String::from_utf8_lossy(&out.stderr).trim())
            }
        ));
    }
    let receipt = parse_goal_reconcile_response(&out.stdout, goal_id, "ended")?;
    if receipt["status"] != "ended"
        || receipt["goal_owner"]
            .as_str()
            .is_some_and(|owner| owner != goal_owner)
    {
        return Err("GOAL_RECONCILE_RESPONSE_END_SCOPE_MISMATCH".into());
    }
    let ended = &receipt["ended_subscription"];
    if !ended.is_null()
        && (ended["event"] != "deadline"
            || ended["subject"] != format!("goal:{goal_id}")
            || !ended["id"].as_str().is_some_and(|id| !id.trim().is_empty())
            || !ended["status"]
                .as_str()
                .is_some_and(goal_subscription_is_terminal))
    {
        return Err("GOAL_RECONCILE_RESPONSE_END_SCOPE_MISMATCH".into());
    }
    Ok(receipt)
}

pub(super) fn goal_subscription_status(
    root: &Path,
    scope: &GoalScope,
    record: &Value,
    subscription_id: &str,
) -> Result<(String, Value), String> {
    let mut command = Command::new("collab");
    command.args(["notify", "status"]).current_dir(root);
    let out = run_goal_collab_command(command, GOAL_COLLAB_READ_TIMEOUT)
        .map_err(|error| format!("GOAL_STATUS_COLLAB_UNAVAILABLE:{}", error))?;
    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!(
            "GOAL_STATUS_COLLAB_FAILED:exit={}{}",
            out.status.code().unwrap_or(1),
            if detail.is_empty() {
                String::new()
            } else {
                format!(":{}", detail)
            }
        ));
    }
    let response: Value = serde_json::from_slice(&out.stdout)
        .map_err(|error| format!("GOAL_STATUS_RESPONSE_INVALID:{}", error))?;
    let subscriptions = response
        .get("subscriptions")
        .and_then(Value::as_array)
        .ok_or_else(|| "GOAL_STATUS_RESPONSE_MISSING_SUBSCRIPTIONS".to_string())?;
    let subscription = subscriptions.iter().find(|subscription| {
        subscription
            .get("id")
            .and_then(Value::as_str)
            .or_else(|| subscription.get("subscription_id").and_then(Value::as_str))
            == Some(subscription_id)
    });
    let Some(subscription) = subscription else {
        return Err(format!(
            "GOAL_STATUS_SUBSCRIPTION_NOT_FOUND:{}",
            subscription_id
        ));
    };
    goal_check_subscription_owner(scope, subscription)?;
    let subject = format!("goal:{}", record["goal_id"].as_str().unwrap_or_default());
    if subscription["event"] != "deadline"
        || !goal_subject_matches(Some(record), &subject, subscription)
    {
        return Err("GOAL_STATUS_SUBSCRIPTION_SCOPE_MISMATCH".into());
    }
    let remote_status = subscription
        .get("status")
        .and_then(Value::as_str)
        .filter(|status| !status.trim().is_empty())
        .ok_or_else(|| "GOAL_STATUS_SUBSCRIPTION_STATUS_MISSING".to_string())?;
    Ok((remote_status.to_string(), subscription.clone()))
}

pub(super) fn goal_schedule_from_snapshot(
    scope: &GoalScope,
    subscriptions: &[Value],
    record: Option<&Value>,
    canonical_subject: &str,
) -> Result<Option<Value>, String> {
    let now = goal_now_ms();
    let mut matching: Vec<_> = subscriptions
        .iter()
        .filter(|subscription| {
            subscription["event"] == "deadline"
                && goal_check_subscription_owner(scope, subscription).is_ok()
                && goal_subject_matches(record, canonical_subject, subscription)
        })
        .cloned()
        .collect();
    let mut current = None;
    for subscription in &mut matching {
        if project_batch(subscription, now)? && current.replace(subscription.clone()).is_some() {
            return Err("GOAL_RECONCILE_SUBJECT_AMBIGUOUS: more than one current batch matches the exact goal".into());
        }
    }
    if current.is_some() {
        return Ok(current);
    }
    Ok(matching.into_iter().max_by(|left, right| {
        left["created_ms"]
            .as_i64()
            .cmp(&right["created_ms"].as_i64())
            .then_with(|| right["id"].as_str().cmp(&left["id"].as_str()))
    }))
}

pub(super) fn goal_record_from_snapshot(
    scope: &GoalScope,
    goal_id: &str,
    subscriptions: &[Value],
) -> Result<Option<Value>, String> {
    let subject = format!("goal:{goal_id}");
    Ok(
        goal_schedule_from_snapshot(scope, subscriptions, None, &subject)?.map(|subscription| {
            serde_json::json!({
                "goal_id": goal_id,
                "owner": scope.owner,
                "subject": subject,
                "subscription_id": subscription["id"],
                "collab_subscription": subscription,
                "record_source": "remote-only",
                "desired": "unretained",
            })
        }),
    )
}

pub(super) fn goal_subject_matches(
    record: Option<&Value>,
    canonical_subject: &str,
    subscription: &Value,
) -> bool {
    let Some(subject) = subscription["subject"].as_str() else {
        return false;
    };
    if subject == canonical_subject {
        return true;
    }
    record.is_some_and(|record| record["subject"] == subject)
}

pub(super) fn goal_subscription_by_subject_candidates(
    root: &Path,
    scope: &GoalScope,
    record: Option<&Value>,
    canonical_subject: &str,
) -> Result<Option<(String, String, Value, String)>, String> {
    let subscriptions = goal_notify_subscriptions(root)?;
    let selected = goal_schedule_from_snapshot(scope, &subscriptions, record, canonical_subject)?;
    Ok(selected.and_then(|subscription| {
        let id = subscription["id"]
            .as_str()
            .or_else(|| subscription["subscription_id"].as_str())?
            .to_owned();
        let status = subscription["status"].as_str()?.to_owned();
        let subject = subscription["subject"].as_str()?.to_owned();
        (!goal_subscription_is_terminal(&status)).then_some((id, status, subscription, subject))
    }))
}

pub(super) fn goal_check_subscription_owner(
    scope: &GoalScope,
    subscription: &Value,
) -> Result<(), String> {
    if subscription["worker_id"]
        .as_str()
        .is_some_and(|owner| owner != scope.worker_id)
        || subscription["owner"]
            .as_str()
            .is_some_and(|owner| owner != scope.owner)
    {
        return Err("GOAL_SUBSCRIPTION_OWNER_MISMATCH".into());
    }
    Ok(())
}

pub(super) const PROJECT_PATROL_EVENT: &str = "master-idle";
pub(super) const PROJECT_PATROL_SUBJECT: &str = "project-patrol";
pub(super) const PROJECT_PATROL_EVERY_MS: i64 = 1_500_000;
pub(super) const PROJECT_PATROL_COMPAT_EVERY_MS: i64 = 900_000;
pub(super) const PROJECT_PATROL_EVERY_MS_STR: &str = "1500000";

fn is_project_patrol_interval(interval_ms: Option<i64>) -> bool {
    matches!(
        interval_ms,
        Some(PROJECT_PATROL_EVERY_MS | PROJECT_PATROL_COMPAT_EVERY_MS)
    )
}

pub(super) fn project_patrol_cadence_gap(interval_ms: Option<i64>) -> Option<&'static str> {
    (interval_ms == Some(PROJECT_PATROL_COMPAT_EVERY_MS)).then_some("PATROL_CADENCE_RUNTIME_GAP")
}

pub(super) fn goal_notify_subscriptions(root: &Path) -> Result<Vec<Value>, String> {
    let mut command = Command::new("collab");
    command.args(["notify", "status"]).current_dir(root);
    let out = run_goal_collab_command(command, GOAL_COLLAB_READ_TIMEOUT)
        .map_err(|error| format!("GOAL_PATROL_STATUS_UNAVAILABLE:{}", error))?;
    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!(
            "GOAL_PATROL_STATUS_FAILED:exit={}{}",
            out.status.code().unwrap_or(1),
            if detail.is_empty() {
                String::new()
            } else {
                format!(":{}", detail)
            }
        ));
    }
    let response: Value = serde_json::from_slice(&out.stdout)
        .map_err(|error| format!("GOAL_RECONCILE_RESPONSE_INVALID:{}", error))?;
    response
        .get("subscriptions")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| "GOAL_PATROL_STATUS_MISSING_SUBSCRIPTIONS".to_string())
}

fn goal_patrol_subscription_is_usable(
    scope: &GoalScope,
    subscription: &Value,
    now_ms: i64,
) -> Option<String> {
    if goal_check_subscription_owner(scope, subscription).is_err()
        || subscription["event"].as_str() != Some(PROJECT_PATROL_EVENT)
        || !is_project_patrol_interval(subscription["interval_ms"].as_i64())
        || subscription["status"].as_str() != Some("armed")
        || subscription["subject"].as_str() != Some(PROJECT_PATROL_SUBJECT)
    {
        return None;
    }
    if subscription["expires_ms"]
        .as_i64()
        .is_some_and(|expires_ms| expires_ms <= now_ms)
    {
        return None;
    }
    if let (Some(fired), Some(repeat)) = (
        subscription["fired_count"].as_u64(),
        subscription["repeat_count"].as_u64(),
    ) {
        if fired >= repeat {
            return None;
        }
    }
    subscription["id"]
        .as_str()
        .or_else(|| subscription["subscription_id"].as_str())
        .filter(|id| !id.trim().is_empty())
        .map(str::to_owned)
}

fn goal_project_patrol_record(
    root: &Path,
    scope: &GoalScope,
) -> Result<Option<(String, Value)>, String> {
    let now_ms = goal_now_ms();
    let mut matches: Vec<(String, Value)> = goal_notify_subscriptions(root)?
        .into_iter()
        .filter_map(|subscription| {
            if goal_check_subscription_owner(scope, &subscription).is_err()
                || subscription["event"].as_str() != Some(PROJECT_PATROL_EVENT)
                || !is_project_patrol_interval(subscription["interval_ms"].as_i64())
                || subscription["subject"].as_str() != Some(PROJECT_PATROL_SUBJECT)
            {
                return None;
            }
            let current = subscription["status"].as_str() == Some("cancelled")
                || (subscription["status"].as_str() == Some("armed")
                    && subscription["expires_ms"]
                        .as_i64()
                        .is_none_or(|expires_ms| expires_ms > now_ms));
            if !current {
                return None;
            }
            subscription["id"]
                .as_str()
                .filter(|id| !id.trim().is_empty())
                .map(|id| (id.to_owned(), subscription.clone()))
        })
        .collect();
    matches.sort_by_key(|(_, subscription)| {
        (
            subscription["created_ms"].as_i64().unwrap_or(i64::MAX),
            subscription["id"].as_str().unwrap_or_default().to_string(),
        )
    });
    Ok(matches.into_iter().next())
}

fn goal_project_patrol_subscribe(
    root: &Path,
    scope: &GoalScope,
) -> Result<(String, Value), String> {
    let mut command = Command::new("collab");
    command
        .args([
            "notify",
            "subscribe",
            "--event",
            PROJECT_PATROL_EVENT,
            "--subject",
            PROJECT_PATROL_SUBJECT,
            "--every-ms",
            PROJECT_PATROL_EVERY_MS_STR,
            "--repeat-count",
            "100",
            "--ttl-seconds",
            "604800",
        ])
        .current_dir(root);
    let out = run_goal_collab_command(command, GOAL_COLLAB_WRITE_TIMEOUT)
        .map_err(|error| format!("GOAL_PATROL_SUBSCRIBE_FAILED:{}", error))?;
    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!(
            "GOAL_PATROL_SUBSCRIBE_FAILED:exit={}{}",
            out.status.code().unwrap_or(1),
            if detail.is_empty() {
                String::new()
            } else {
                format!(":{}", detail)
            }
        ));
    }
    let response: Value = serde_json::from_slice(&out.stdout)
        .map_err(|error| format!("GOAL_PATROL_SUBSCRIBE_INVALID:{}", error))?;
    let subscription = response
        .get("subscription")
        .ok_or_else(|| "GOAL_PATROL_SUBSCRIBE_MISSING_SUBSCRIPTION".to_string())?;
    let subscription_id = goal_patrol_subscription_is_usable(scope, subscription, goal_now_ms())
        .ok_or_else(|| "GOAL_PATROL_SUBSCRIBE_NOT_ARMED".to_string())?;
    Ok((subscription_id, subscription.clone()))
}

pub(super) fn goal_ensure_project_patrol(root: &Path, scope: &GoalScope) -> Value {
    if scope.role != ExecutionRole::Master {
        return serde_json::json!({
            "applicable": false,
            "armed": false,
            "subscription_id": Value::Null,
            "every_ms": Value::Null,
            "source": "not-applicable",
            "error": Value::Null,
        });
    }
    let now = chrono::Utc::now().to_rfc3339();
    match goal_project_patrol_record(root, scope) {
        Ok(Some((subscription_id, subscription)))
            if subscription["status"].as_str() == Some("cancelled") =>
        {
            serde_json::json!({
                "applicable": true,
                "armed": false,
                "subscription_id": subscription_id,
                "every_ms": PROJECT_PATROL_EVERY_MS,
                "source": "cancelled",
                "status": "cancelled",
                "checked_at": now,
                "subscription": subscription,
                "error": Value::Null,
            })
        }
        Ok(Some((subscription_id, subscription)))
            if goal_patrol_subscription_is_usable(scope, &subscription, goal_now_ms())
                .is_some() =>
        {
            let actual = subscription["interval_ms"].as_i64();
            serde_json::json!({
                "applicable": true,
                "armed": true,
                "subscription_id": subscription_id,
                "every_ms": actual.unwrap_or(PROJECT_PATROL_EVERY_MS),
                "target_every_ms": PROJECT_PATROL_EVERY_MS,
                "cadence_runtime_gap": project_patrol_cadence_gap(actual),
                "source": "reused",
                "status": "armed",
                "checked_at": now,
                "subscription": subscription,
                "error": Value::Null,
            })
        }
        Ok(None) => match goal_project_patrol_subscribe(root, scope) {
            Ok((subscription_id, subscription)) => serde_json::json!({
                "applicable": true,
                "armed": true,
                "subscription_id": subscription_id,
                "every_ms": PROJECT_PATROL_EVERY_MS,
                "source": "armed",
                "checked_at": now,
                "subscription": subscription,
                "error": Value::Null,
            }),
            Err(error) => serde_json::json!({
                "applicable": true,
                "armed": false,
                "subscription_id": Value::Null,
                "every_ms": PROJECT_PATROL_EVERY_MS,
                "source": "failed",
                "checked_at": now,
                "subscription": Value::Null,
                "error": error,
            }),
        },
        Ok(Some((_subscription_id, _subscription))) => {
            match goal_project_patrol_subscribe(root, scope) {
                Ok((subscription_id, subscription)) => serde_json::json!({
                    "applicable": true,
                    "armed": true,
                    "subscription_id": subscription_id,
                    "every_ms": PROJECT_PATROL_EVERY_MS,
                    "source": "armed",
                    "status": "armed",
                    "checked_at": now,
                    "subscription": subscription,
                    "error": Value::Null,
                }),
                Err(error) => serde_json::json!({
                    "applicable": true,
                    "armed": false,
                    "subscription_id": Value::Null,
                    "every_ms": PROJECT_PATROL_EVERY_MS,
                    "source": "failed",
                    "checked_at": now,
                    "subscription": Value::Null,
                    "error": error,
                }),
            }
        }
        Err(error) => serde_json::json!({
            "applicable": true,
            "armed": false,
            "subscription_id": Value::Null,
            "every_ms": PROJECT_PATROL_EVERY_MS,
            "source": "failed",
            "checked_at": now,
            "subscription": Value::Null,
            "error": error,
        }),
    }
}

pub(super) fn goal_project_patrol_projection(root: &Path, scope: &GoalScope) -> Value {
    if scope.role != ExecutionRole::Master {
        return serde_json::json!({
            "applicable": false,
            "armed": false,
            "subscription_id": Value::Null,
            "every_ms": PROJECT_PATROL_EVERY_MS,
            "error": Value::Null,
        });
    }
    match goal_project_patrol_record(root, scope) {
        Ok(Some((subscription_id, subscription)))
            if subscription["status"].as_str() == Some("cancelled") =>
        {
            serde_json::json!({
                "applicable": true,
                "armed": false,
                "subscription_id": subscription_id,
                "every_ms": PROJECT_PATROL_EVERY_MS,
                "subject": subscription["subject"].clone(),
                "status": "cancelled",
                "source": "cancelled",
                "error": Value::Null,
            })
        }
        Ok(Some((subscription_id, subscription)))
            if goal_patrol_subscription_is_usable(scope, &subscription, goal_now_ms())
                .is_some() =>
        {
            let actual = subscription["interval_ms"].as_i64();
            serde_json::json!({
                "applicable": true,
                "armed": true,
                "subscription_id": subscription_id,
                "every_ms": actual.unwrap_or(PROJECT_PATROL_EVERY_MS),
                "target_every_ms": PROJECT_PATROL_EVERY_MS,
                "cadence_runtime_gap": project_patrol_cadence_gap(actual),
                "subject": subscription["subject"].clone(),
                "status": "armed",
                "source": "reused",
                "error": Value::Null,
            })
        }
        Ok(None) => serde_json::json!({
            "applicable": true,
            "armed": false,
            "subscription_id": Value::Null,
            "every_ms": PROJECT_PATROL_EVERY_MS,
            "status": "missing",
            "source": "missing",
            "error": Value::Null,
        }),
        Ok(Some((subscription_id, subscription))) => serde_json::json!({
            "applicable": true,
            "armed": false,
            "subscription_id": subscription_id,
            "every_ms": PROJECT_PATROL_EVERY_MS,
            "subject": subscription["subject"].clone(),
            "status": subscription["status"].clone(),
            "source": "inactive",
            "error": Value::Null,
        }),
        Err(error) => serde_json::json!({
            "applicable": true,
            "armed": false,
            "subscription_id": Value::Null,
            "every_ms": PROJECT_PATROL_EVERY_MS,
            "status": "error",
            "source": "failed",
            "error": error,
        }),
    }
}

// Collab leaves a skipped goal deadline `armed` with its one-shot trigger in
// the past, so the retained remote record alone cannot prove the subscription
// is still ahead. Every `deadline-*` status reason is written on the due path
// (busy-skipped or readiness-unavailable), which makes it due evidence too.
pub(super) fn goal_deadline_trigger_is_due(remote_record: &Value, now_ms: i64) -> bool {
    if remote_record["status"].as_str() != Some("armed") {
        return false;
    }
    if remote_record["status_reason"]
        .as_str()
        .is_some_and(|reason| reason.starts_with("deadline-"))
    {
        return true;
    }
    let fired_count = remote_record["fired_count"].as_u64().unwrap_or(0);
    let next_trigger = remote_record["trigger_times_ms"]
        .as_array()
        .and_then(|times| {
            usize::try_from(fired_count)
                .ok()
                .and_then(|index| times.get(index))
        })
        .and_then(Value::as_i64)
        .or_else(|| remote_record["trigger_ms"].as_i64());
    // A goal deadline always carries its trigger, so a record without one is
    // not evidence that the retained deadline is already due.
    next_trigger.is_some_and(|trigger| trigger <= now_ms)
}

pub(super) fn goal_fail(format_json: bool, error: &str, record: Option<&Value>) -> ! {
    eprintln!("{}", error);
    if format_json {
        let mut payload = record.cloned().unwrap_or_else(|| {
            serde_json::json!({
                "active": false,
                "desired": "unknown",
                "observed": "unknown"
            })
        });
        payload["ok"] = Value::Bool(false);
        payload["error"] = Value::String(error.to_string());
        payload["recovery"] = Value::String(
            "inspect the retained goal record and retry after restoring Collab or local storage"
                .into(),
        );
        println!("{}", serde_json::to_string_pretty(&payload).unwrap());
    }
    crate::skeleton::command_invocation::finish(Some(error));
    std::process::exit(1);
}

pub(super) fn open_bugs_json(root: &Path) -> Result<Vec<Value>, String> {
    let git_bug = match locate_git_bug_binary() {
        Ok(path) => path,
        Err(err) => return Err(err),
    };
    let read = |dir: &Path| {
        Command::new(&git_bug)
            .args(["bug", "--status", "open", "-f", "json"])
            .current_dir(dir)
            .output()
    };
    let out = run_git_bug_read(|| read(root), true)
        .map_err(|err| format!("GIT_BUG_EXECUTION_FAILED:{}", err))?;

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!(
                "GIT_BUG_OPEN_READ_FAILED: exit={}",
                out.status.code().unwrap_or(-1)
            )
        } else {
            format!("GIT_BUG_OPEN_READ_FAILED:{}", err)
        });
    }
    let mut bugs: Vec<Value> = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("GIT_BUG_OPEN_JSON_INVALID:{}", e))?;
    let rank = |bug: &Value| -> u8 {
        let labels = bug["labels"].as_array().cloned().unwrap_or_default();
        for (priority, score) in [
            ("P0", 0u8),
            ("p0", 0),
            ("P1", 1),
            ("p1", 1),
            ("P2", 2),
            ("p2", 2),
        ] {
            if labels.iter().any(|l| l.as_str() == Some(priority)) {
                return score;
            }
        }
        3
    };
    bugs.sort_by_key(rank);
    Ok(bugs)
}

/// Pull the first meaningful prose out of the goal document so one read shows
/// what the project is for, without shipping the whole file into a wake.
pub(super) fn goal_objective_excerpt(
    goal_path: &Path,
    max_lines: usize,
    max_chars: usize,
) -> String {
    let content = match fs::read_to_string(goal_path) {
        Ok(text) => text,
        Err(err) => return format!("(无法读取目标文档: {})", err),
    };

    let mut lines = content.lines().peekable();
    if lines.peek() == Some(&"---") {
        lines.next();
        for line in lines.by_ref() {
            if line.trim() == "---" {
                break;
            }
        }
    }

    let mut picked: Vec<&str> = Vec::new();
    let mut in_fence = false;
    for line in lines {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || trimmed.is_empty() {
            continue;
        }
        picked.push(trimmed);
        if picked.len() >= max_lines {
            break;
        }
    }

    if picked.is_empty() {
        return "(目标文档为空)".to_string();
    }

    let mut excerpt = picked.join("\n");
    if excerpt.chars().count() > max_chars {
        excerpt = excerpt.chars().take(max_chars).collect::<String>() + " …";
    }
    excerpt
}

#[cfg(test)]
mod tests {
    use super::lock::{
        goal_lock_metadata_from_file, goal_lock_recovery_reason, goal_try_advisory_lock,
    };
    use super::*;
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn goal_lock_captures_locked_metadata_for_recovery() {
        let root = std::env::temp_dir().join(format!(
            "appsdk-goal-lock-recovery-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("long-task-goal.lock");
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        writeln!(file, "pid=123 owner=crashed-goal-worker").unwrap();
        file.sync_all().unwrap();
        goal_try_advisory_lock(&file).unwrap();

        let captured = goal_lock_metadata_from_file(&mut file).unwrap();
        assert_eq!(captured, "pid=123 owner=crashed-goal-worker\n");
        assert_eq!(
            goal_lock_recovery_reason(&captured),
            "advisory lock released with stale metadata"
        );
        assert_eq!(goal_lock_recovery_reason(""), "empty metadata");
        assert_eq!(
            goal_lock_recovery_reason("pid="),
            "invalid or truncated metadata"
        );

        drop(file);
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn goal_lock_is_nonblocking_and_released_on_close() {
        crate::skeleton::platform::isolated_lock_test(
            module_path!(),
            "goal_lock_is_nonblocking_and_released_on_close",
            check_goal_close,
        );
    }

    fn check_goal_close() {
        let root = std::env::temp_dir().join(format!(
            "appsdk-goal-lock-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("goal.lock");
        let first = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        goal_try_advisory_lock(&first).unwrap();

        let second = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        assert_eq!(
            goal_try_advisory_lock(&second).unwrap_err(),
            "GOAL_LOCK_BUSY"
        );
        drop(first);
        goal_try_advisory_lock(&second).unwrap();

        drop(second);
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn patrol_cadence_gap_marks_only_legacy_interval() {
        assert_eq!(
            project_patrol_cadence_gap(Some(PROJECT_PATROL_COMPAT_EVERY_MS)),
            Some("PATROL_CADENCE_RUNTIME_GAP")
        );
        assert_eq!(
            project_patrol_cadence_gap(Some(PROJECT_PATROL_EVERY_MS)),
            None
        );
        assert_eq!(project_patrol_cadence_gap(None), None);
    }
}

#[cfg(test)]
#[test]
fn bounded_goal_writes_are_serialized_across_apps_and_owners() {
    use pipeline_runtime::ontology::{Ontology, RelationRule};
    use std::sync::Barrier;
    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let root = Temp(std::env::temp_dir().join(format!(
        "goal-population-{}-{}",
        std::process::id(),
        goal_now_ms()
    )));
    fs::create_dir(&root.0).unwrap();
    let rules = [RelationRule {
        from: "Project",
        relation: "tracks",
        to: "Goal",
        cardinality: "0..1",
        direction: "forward",
    }];
    let model = Ontology::load(crate::config::ontology::OBJECTS, &rules).unwrap();
    let edge = model
        .relation("Project", "tracks", "Goal")
        .unwrap()
        .bind("forward")
        .unwrap();
    let scope = |owner: &str, app: &str| GoalScope {
        owner: owner.into(),
        worker_id: owner.into(),
        project: root.0.clone(),
        app_scope_id: app.into(),
        invocation_root: root.0.clone(),
        session_id: None,
        role: ExecutionRole::Worker,
        effective_peer_charter: None,
    };
    let scopes = [scope("first", "appserver-cli"), scope("second", "other")];
    let write = |i: usize| {
        let record = serde_json::json!({"owner":scopes[i].owner,"goal_id":i.to_string()});
        pipeline().run(&scopes[i], Write::Candidate(&record, edge))
    };
    let barrier = &Barrier::new(2);
    let result = std::thread::scope(|s| {
        let handles = [0, 1].map(|i| {
            s.spawn(move || {
                barrier.wait();
                write(i)
            })
        });
        handles.map(|handle| handle.join().unwrap())
    });
    let winner = result
        .iter()
        .position(Result::is_ok)
        .expect("one successful write");
    let loser = 1 - winner;
    assert_eq!(
        result[loser].as_ref().unwrap_err(),
        "ONTOLOGY_CARDINALITY_MISMATCH"
    );
    write(winner).unwrap();
    let stored = goal_record_path(&scopes[winner], &winner.to_string());
    let before = fs::read(&stored).unwrap();
    assert_eq!(write(loser).unwrap_err(), "ONTOLOGY_CARDINALITY_MISMATCH");
    assert_eq!(fs::read(stored).unwrap(), before);
    assert!(!goal_record_path(&scopes[loser], &loser.to_string()).exists());
}
