use chrono::{DateTime, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[path = "main/command_invocation.rs"]
mod command_invocation;
mod global_registry;
mod long_horizon_policy;
mod long_horizon_role;
mod memory;
mod platform;
mod primitives;

use long_horizon_policy::{generate_long_horizon_goal_prompt, ExecutionRole, POLICY};
use long_horizon_role::execution_role;

mod communication;
mod dagpipe;
mod workspace;

const SDK_VERSION: &str = env!("APPSDK_VERSION");
const PROJECT_AGENTS_TEMPLATE: &str = include_str!("../../templates/minimal/AGENTS.md");
const TEMPLATE_SKELETON_README: &str =
    include_str!("../../templates/minimal/src/skeleton/README.md");
const TEMPLATE_OPERATORS_README: &str =
    include_str!("../../templates/minimal/src/operators/README.md");
const TEMPLATE_CONFIG_README: &str =
    include_str!("../../templates/minimal/src/config/README.md");
const SDK_BUNDLE_RESOURCES: &[(&str, &str, &str)] = &[
    ("contracts/project.schema.json", "contracts", include_str!("../../contracts/project.schema.json")),
    ("contracts/communication/communication-request.schema.json", "contracts", include_str!("../../contracts/communication/communication-request.schema.json")),
    ("contracts/communication/communication-event.schema.json", "contracts", include_str!("../../contracts/communication/communication-event.schema.json")),
    ("contracts/communication/communication-capabilities.schema.json", "contracts", include_str!("../../contracts/communication/communication-capabilities.schema.json")),
    ("contracts/dagpipe/fix-lifecycle.graph.json", "contracts", include_str!("../../contracts/dagpipe/fix-lifecycle.graph.json")),
    ("contracts/dagpipe/notification.graph.json", "contracts", include_str!("../../contracts/dagpipe/notification.graph.json")),
    ("contracts/memory/memory-entry.schema.json", "contracts", include_str!("../../contracts/memory/memory-entry.schema.json")),
    ("skills/appsdk-project-governance/SKILL.md", "skills", include_str!("../../sdk-skill-sources/appsdk-project-governance/SKILL.md")),
    ("skills/appsdk-project-governance/agents/openai.yaml", "skills", include_str!("../../sdk-skill-sources/appsdk-project-governance/agents/openai.yaml")),
    ("skills/appsdk-migration/SKILL.md", "skills", include_str!("../../sdk-skill-sources/appsdk-migration/SKILL.md")),
    ("skills/project-memory/SKILL.md", "skills", include_str!("../../sdk-skill-sources/project-memory/SKILL.md")),
];

#[path = "main/registry.rs"]
mod registry;
use registry::*;
#[path = "main/project.rs"]
mod project;
#[path = "main/verification.rs"]
mod verification;
use verification::*;
#[path = "main/requirements.rs"]
mod requirements;
#[path = "main/init.rs"]
mod init;
use init::*;
#[path = "main/bug_tracker.rs"]
mod bug_tracker;
use bug_tracker::*;
#[path = "main/bug_cli.rs"]
mod bug_cli;
use bug_cli::*;
#[path = "main/longhorizon.rs"]
mod longhorizon;
use longhorizon::*;
#[path = "main/goal.rs"]
mod goal;
use goal::*;
#[path = "main/cli.rs"]
mod cli;
use cli::*;

pub(crate) fn fail(message: impl AsRef<str>) -> ! {
    eprintln!("{}", message.as_ref());
    std::process::exit(1);
}

pub(crate) fn assert_project_root_safe(root: &Path) {
    if !root.exists() {
        fail(format!("PROJECT_ROOT_MISSING:{}", root.display()));
    }
}

pub(crate) fn assert_no_symlink_components(root: &Path, target: &Path, label: &str) {
    if let Ok(rel) = target.strip_prefix(root) {
        let mut cur = root.to_path_buf();
        for comp in rel.components() {
            cur.push(comp);
            if let Ok(meta) = fs::symlink_metadata(&cur) {
                if meta.file_type().is_symlink() {
                    fail(format!("SYMLINK_FORBIDDEN:{label}:{}", cur.display()));
                }
            }
        }
    }
}

pub(crate) fn atomic_write_json(path: &Path, value: &Value, _err_code: &str) {
    project::write_json(path, value);
}

pub(crate) fn read_project(root: &Path) -> Value {
    project::read_project_config(root)
}

pub(crate) const GOVERNANCE_MAP_NAMES: [&str; 0] = [];

pub(crate) fn canonical_governance_map(_name: &str) -> &'static str {
    "{}"
}

pub(crate) fn reset_transaction_acquire_lock(_root: &Path) -> Result<(), String> {
    Ok(())
}

pub(crate) fn project_file(root: &Path) -> PathBuf {
    project::project_config_path(root)
}

pub(crate) fn assert_project_contract(root: &Path, _value: &Value) {
    let cfg = project::read_project_config(root);
    if let Err(error) = project::validate_project_config(root, &cfg) {
        fail(error);
    }
}

pub(crate) fn module_record_name(kind: &str, module_id: &str) -> String {
    format!("{module_id}.{kind}.json")
}

pub(crate) fn record_str<'a>(value: &'a Value, ptr: &str, _ctx: &str) -> &'a str {
    value
        .pointer(ptr)
        .and_then(Value::as_str)
        .unwrap_or_else(|| fail(format!("RECORD_FIELD_MISSING:{ptr}")))
}

pub(crate) fn try_record_str<'a>(value: &'a Value, ptr: &str, _ctx: &str) -> Result<&'a str, String> {
    value
        .pointer(ptr)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("RECORD_FIELD_MISSING:{ptr}"))
}

pub(crate) fn record_array<'a>(value: &'a Value, ptr: &str, _ctx: &str) -> &'a Vec<Value> {
    value
        .pointer(ptr)
        .and_then(Value::as_array)
        .unwrap_or_else(|| fail(format!("RECORD_ARRAY_MISSING:{ptr}")))
}

pub(crate) fn try_record_array<'a>(
    value: &'a Value,
    ptr: &str,
    _ctx: &str,
) -> Result<&'a Vec<Value>, String> {
    value
        .pointer(ptr)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("RECORD_ARRAY_MISSING:{ptr}"))
}

pub(crate) fn producer_input_path(root: &Path, raw: &str) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        root.join(p)
    }
}
struct RetireRecordSnapshot {
    kind: &'static str,
    file_name: &'static str,
    source: PathBuf,
    bytes: Vec<u8>,
    value: Value,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LifecycleProducer {
    Records,
    Chain,
}

enum RegistryBinding<'a> {
    Exact,
    Aggregate(&'a [Value]),
}

struct CompileControlSnapshot {
    files: Vec<(PathBuf, &'static str, String)>,
}

struct DevelopmentScenarios {
    multi_worker_collaboration: bool,
    multi_worktree_merge_queue: bool,
}

const COLLAB_LIVE_CLOSURE_PATHS: [&str; 7] = [
    "peer_to_peer",
    "peer_to_master",
    "master_to_peer",
    "master_to_master",
    "daemon_to_peer",
    "daemon_to_master",
    "restart_replay",
];

enum EvidenceValidationMode {
    Current(DateTime<Utc>),
    Historical,
    HistoricalAt(DateTime<Utc>),
}

const APPSDK_GITIGNORE_BEGIN: &str = "# BEGIN APPSDK MANAGED";
const APPSDK_GITIGNORE_END: &str = "# END APPSDK MANAGED";
const APPSDK_GITIGNORE_BLOCK: &str =
    "# BEGIN APPSDK MANAGED\n.appsdk-control/\n.appsdk/sdk.bin\n/active/lib/\n/generated/\n# END APPSDK MANAGED\n";

const COLLAB_INIT_TIMEOUT_MS: u64 = 120_000;
const COLLAB_INIT_TIMEOUT: Duration = Duration::from_millis(COLLAB_INIT_TIMEOUT_MS);

#[derive(Clone)]
struct ResetTransactionTarget {
    relative: String,
    original: PathBuf,
    backup: PathBuf,
    staged: Option<PathBuf>,
    kind: &'static str,
    original_exists: bool,
    quarantined: bool,
    published: bool,
}

// A governance reset and a fresh init are the same transactional operation.
// Both entries share the single staging/quarantine/publish/rollback owner
// below while retaining their existing output and cleanliness-scope behavior.
// Recording the mode keeps the write-ahead marker honest without claiming a
// separate engine. `fresh_init` records the same `reset_id`/`transaction_id`
// receipt shape as the historical fresh path so older recovery markers stay
// readable.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ResetMode {
    FreshInit,
    DiscardLegacy,
}

impl ResetMode {
    fn record_mode(self) -> &'static str {
        match self {
            ResetMode::FreshInit => "fresh_init",
            ResetMode::DiscardLegacy => "discard_legacy_control_plane",
        }
    }

    fn applied_message(self) -> &'static str {
        match self {
            ResetMode::FreshInit => "governance fresh init applied",
            ResetMode::DiscardLegacy => "governance reset applied",
        }
    }
}

#[cfg(test)]
mod bug_triage_tests {
    use super::*;

    #[test]
    fn canonical_intake_triage_modes_validate_with_bound_dedup_query() {
        let issue_id = "issue-1";
        let query = "git-bug bug \"same title\" -f json";
        for (mode, reopened_from, matched_issue) in [
            ("new_confirmed", None, None),
            ("reused", None, Some(issue_id)),
            ("reopened_same_record", Some(issue_id), Some(issue_id)),
        ] {
            let records = serde_json::json!([{
                "human_id": issue_id,
                "title": "same title",
                "labels": ["classification:bug"]
            }]);
            let empty_records = serde_json::json!([]);
            let (triage, binding) = bug_intake_triage(
                issue_id,
                query,
                if matched_issue.is_some() {
                    &records
                } else {
                    &empty_records
                },
                mode,
                reopened_from,
                matched_issue,
                matched_issue.map(|_| "same title"),
                matched_issue.map(|_| "bug"),
            );
            assert_eq!(binding, bug_triage_binding(issue_id, &triage));
            assert_eq!(
                assert_bug_triage_query_result(
                    &triage,
                    issue_id,
                    query,
                    matched_issue,
                    matched_issue.map(|_| "same title"),
                    matched_issue.map(|_| "bug"),
                    None,
                ),
                if matched_issue.is_some() {
                    Err("BUG_TRIAGE_QUERY_RESULT_UNVERIFIED".into())
                } else {
                    Ok(())
                }
            );
        }
    }

    #[test]
    fn query_result_hash_rejects_drift() {
        let (mut triage, _binding) = bug_intake_triage(
            "issue-1",
            "git-bug bug \"same title\" -f json",
            &serde_json::json!([{
                "human_id":"issue-1",
                "title":"same title",
                "labels":["classification:bug"]
            }]),
            "reused",
            None,
            Some("issue-1"),
            Some("same title"),
            Some("bug"),
        );
        triage["query_result"]["records"][0]["title"] = Value::String("drifted title".into());
        assert_eq!(
            assert_bug_triage_query_result(
                &triage,
                "issue-1",
                triage["query"].as_str().unwrap(),
                Some("issue-1"),
                Some("same title"),
                Some("bug"),
                None,
            ),
            Err("BUG_TRIAGE_QUERY_RESULT_HASH_MISMATCH".into())
        );
    }

    #[test]
    fn matched_issue_must_be_present_in_query_result() {
        let (triage, _binding) = bug_intake_triage(
            "issue-1",
            "git-bug bug \"same title\" -f json",
            &serde_json::json!([{
                "human_id":"different-issue",
                "title":"same title",
                "labels":["classification:bug"]
            }]),
            "reused",
            None,
            Some("issue-1"),
            Some("same title"),
            Some("bug"),
        );
        assert_eq!(
            assert_bug_triage_query_result(
                &triage,
                "issue-1",
                triage["query"].as_str().unwrap(),
                Some("issue-1"),
                Some("same title"),
                Some("bug"),
                None,
            ),
            Err("BUG_TRIAGE_MATCHED_ISSUE_NOT_IN_RESULT".into())
        );
    }

    #[test]
    fn historical_legacy_triage_binds_to_legacy_issue_without_store_query() {
        let worktree = serde_json::json!({
            "bug_triage": {
                "query_executed": true,
                "query": "appsdk bug list -q legacy-issue-1",
                "mode": "historical_legacy",
                "reopened_from_issue_id": null
            }
        });

        assert_bug_tracker_triage_evidence(&worktree, "legacy-issue-1", None, false);
    }
}

struct GoalLock {
    _file: fs::File,
    path: PathBuf,
}

impl GoalLock {
    fn acquire(scope: &GoalScope) -> Result<Self, String> {
        let owner = &scope.owner;
        let control_dir = scope.control_dir();
        fs::create_dir_all(&control_dir)
            .map_err(|error| format!("GOAL_CONTROL_DIR_CREATE_FAILED:{}", error))?;
        let path = control_dir.join("long-task-goal.lock");
        for _ in 0..3 {
            let mut lock = match OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(lock) => {
                    if let Err(error) = goal_try_advisory_lock(&lock) {
                        return Err(error);
                    }
                    lock
                }
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                    let mut existing = OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&path)
                        .map_err(|open_error| format!("GOAL_LOCK_ACQUIRE_FAILED:{}", open_error))?;
                    if let Err(error) = goal_try_advisory_lock(&existing) {
                        if error == "GOAL_LOCK_BUSY" {
                            let detail = match goal_lock_metadata_from_file(&mut existing) {
                                Ok(metadata) if metadata.trim().is_empty() => {
                                    "metadata is empty".to_string()
                                }
                                Ok(metadata) => format!("metadata: {}", metadata.trim()),
                                Err(read_error) => format!("metadata unavailable: {read_error}"),
                            };
                            return Err(format!(
                                "GOAL_LOCK_BUSY: an active goal lifecycle operation holds the advisory lock; {detail}"
                            ));
                        }
                        return Err(error);
                    }
                    let original = goal_lock_metadata_from_file(&mut existing)?;
                    let recovery_reason = goal_lock_recovery_reason(&original);
                    let quarantined = control_dir.join(format!(
                        "long-task-goal.lock.recovered.{}.{}",
                        std::process::id(),
                        goal_now_ms()
                    ));
                    match fs::rename(&path, &quarantined) {
                        Ok(()) => {
                            if let Err(receipt_error) = goal_lock_recovery_receipt(
                                &control_dir,
                                &quarantined,
                                &original,
                                recovery_reason,
                            ) {
                                return Err(receipt_error);
                            }
                            continue;
                        }
                        Err(rename_error) if rename_error.kind() == ErrorKind::NotFound => {
                            continue;
                        }
                        Err(rename_error) => {
                            return Err(format!(
                                "GOAL_LOCK_STALE_RECOVERY_FAILED:{}",
                                rename_error
                            ));
                        }
                    }
                }
                Err(error) => return Err(format!("GOAL_LOCK_ACQUIRE_FAILED:{}", error)),
            };
            if let Err(error) = lock.set_len(0).and_then(|_| {
                writeln!(lock, "pid={} owner={}", std::process::id(), owner)?;
                lock.sync_all()
            }) {
                let _ = fs::remove_file(&path);
                return Err(format!("GOAL_LOCK_WRITE_FAILED:{}", error));
            }
            return Ok(Self { _file: lock, path });
        }
        Err("GOAL_LOCK_BUSY: stale lock changed during recovery".into())
    }
}

impl Drop for GoalLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

const GOAL_COLLAB_READ_TIMEOUT: Duration = Duration::from_secs(120);
const GOAL_COLLAB_WRITE_TIMEOUT: Duration = Duration::from_secs(120);

// A goal deadline is armed with an absolute at-ms that Collab validates when it
// handles the request. That call can queue behind an active daemon batch for up
// to the write budget, so an interval shorter than the budget can already be in
// the past by the time the subscription is created. Rejecting it before any
// local record mutation keeps `subscription_id` from being stranded.
const GOAL_MIN_INTERVAL_MS: u64 = GOAL_COLLAB_WRITE_TIMEOUT.as_secs() * 1000;

#[cfg(test)]
#[path = "main/goal_collab_command_tests.rs"]
mod goal_collab_command_tests;

const CLI_USAGE: &str = "Usage: appsdk <command> [project] [options]\n\nProject-scoped commands default to the current working directory. An explicit project path remains optional.\nLegacy managed-child compatibility only; do not use for new production work: appsdk subworker <start|list|status|snapshot|send|close> ...";

fn main() {
    let argv = env::args().skip(1).collect::<Vec<_>>();
    // Collab owns configuration interpretation, coordination, and subworker runtime truth.
    // Forward argv/environment unchanged; do not create an AppSDK registry.
    if argv.first().is_some_and(|arg| {
        arg == "subagent" || arg == "subworker" || arg == "config" || arg == "collab"
    }) {
        let collab_args = if argv[0] == "collab" {
            argv[1..].to_vec()
        } else if argv[0] == "subworker" {
            let mut args = vec!["subagent".to_owned()];
            args.extend(argv[1..].iter().cloned());
            args
        } else {
            argv.clone()
        };
        let status = Command::new("collab")
            .args(&collab_args)
            .status()
            .unwrap_or_else(|error| fail(format!("COLLAB_UNAVAILABLE:{error}")));
        std::process::exit(status.code().unwrap_or(1));
    }
    if argv.is_empty() || is_help(&argv[0]) {
        print_cli_help(None);
        return;
    }
    if argv.len() == 2 && is_help(&argv[1]) {
        print_cli_help(Some(&argv[0]));
        return;
    }
    let mut args = argv.into_iter().peekable();
    match args.next().as_deref() {
        Some("version") => println!("appsdk {SDK_VERSION} (rust)"),
        Some("verify") => verify_cli(&mut args),
        Some("requirements") => requirements::requirements_cli(&mut args),
        Some("memory") | Some("project-memory") => memory::run(&mut args),
        Some("bug") => bug_cli(&mut args),
        Some("setup-deps") => {
            let check_only = args.peek().is_some_and(|a| a == "--check");
            setup_deps(check_only);
        }
        Some("goal") => {
            let mut root = PathBuf::from(".");
            if let Some(first) = args.peek() {
                if !matches!(
                    first.as_str(),
                    "subscribe"
                        | "register"
                        | "apply"
                        | "list"
                        | "status"
                        | "cancel"
                        | "edit"
                        | "update"
                        | "prompt"
                        | "help"
                        | "--help"
                        | "-h"
                ) && !first.starts_with('-')
                {
                    root = PathBuf::from(args.next().unwrap());
                }
            }
            handle_goal_command(&root, args);
        }
        Some("longhorizon") | Some("long-horizon") => {
            let mut root = PathBuf::from(".");
            if let Some(first) = args.peek() {
                if !first.starts_with('-') && Path::new(first).is_dir() {
                    root = PathBuf::from(args.next().unwrap());
                }
            }
            handle_longhorizon_command(&root, args);
        }
        Some("task") => {
            let mut root = PathBuf::from(".");
            if let Some(first) = args.peek() {
                if !matches!(
                    first.as_str(),
                    "block"
                        | "register"
                        | "relocate"
                        | "update"
                        | "wait"
                        | "deliver"
                        | "close"
                        | "status"
                        | "help"
                        | "--help"
                        | "-h"
                ) && !first.starts_with('-')
                {
                    root = PathBuf::from(args.next().unwrap());
                }
            }
            handle_task_command(&root, args);
        }
        Some("new") | Some("init") => {
            let workspace = project_root_or_cwd(&mut args);
            let mut project_root = None;
            while let Some(option) = args.next() {
                match option.as_str() {
                    "--project-root" => {
                        let value = args
                            .next()
                            .unwrap_or_else(|| fail("USAGE: appsdk init [workspace] [--project-root <relative-path>]"));
                        project_root = Some(value);
                    }
                    "--fresh" | "--discard-legacy" => {}
                    _ => fail("USAGE: appsdk init [workspace] [--project-root <relative-path>]"),
                }
            }
            let target = match project_root {
                Some(rel) => workspace.join(rel),
                None => workspace,
            };
            init_project(&target);
        }
        Some("communication") | Some("comm") => {
            if let Err(error) = communication::run_cli(args.collect()) {
                fail(error.to_string());
            }
        }
        Some("dagpipe") => {
            dagpipe::run_cli(&mut args);
        }
        _ => fail(CLI_USAGE),
    }
}
