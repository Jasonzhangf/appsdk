use serde_json::Value;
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

pub(crate) fn reset_transaction_acquire_lock(_root: &Path) -> Result<(), String> {
    Ok(())
}

pub(crate) fn module_record_name(kind: &str, module_id: &str) -> String {
    format!("{module_id}.{kind}.json")
}

pub(crate) fn producer_input_path(root: &Path, raw: &str) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        root.join(p)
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
