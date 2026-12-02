use super::{execution_role, role, GoalScope};
use crate::config::GOAL_COLLAB_READ_TIMEOUT;
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub(super) fn join_goal_output_reader(reader: Option<thread::JoinHandle<Vec<u8>>>) {
    if let Some(reader) = reader {
        let _ = reader.join();
    }
}

pub(super) fn detach_goal_output_readers(
    stdout_reader: Option<thread::JoinHandle<Vec<u8>>>,
    stderr_reader: Option<thread::JoinHandle<Vec<u8>>>,
) {
    // A killed command may have descendants holding inherited pipe writers;
    // join them off the timeout path after those writers close.
    let _ = thread::spawn(move || {
        join_goal_output_reader(stdout_reader);
        join_goal_output_reader(stderr_reader);
    });
}

pub(super) fn join_goal_output_reader_until(
    reader: thread::JoinHandle<Vec<u8>>,
    deadline: Instant,
) -> Result<Vec<u8>, thread::JoinHandle<Vec<u8>>> {
    let reader = reader;
    while !reader.is_finished() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(reader);
        }
        thread::sleep(remaining.min(Duration::from_millis(10)));
    }
    Ok(reader.join().ok().unwrap_or_default())
}

pub(super) fn drain_goal_output_readers(
    stdout_reader: Option<thread::JoinHandle<Vec<u8>>>,
    stderr_reader: Option<thread::JoinHandle<Vec<u8>>>,
    deadline: Instant,
) -> Result<(Vec<u8>, Vec<u8>), ()> {
    let stdout = match stdout_reader {
        Some(reader) => match join_goal_output_reader_until(reader, deadline) {
            Ok(stdout) => stdout,
            Err(reader) => {
                detach_goal_output_readers(Some(reader), stderr_reader);
                return Err(());
            }
        },
        None => Vec::new(),
    };
    let stderr = match stderr_reader {
        Some(reader) => match join_goal_output_reader_until(reader, deadline) {
            Ok(stderr) => stderr,
            Err(reader) => {
                detach_goal_output_readers(None, Some(reader));
                return Err(());
            }
        },
        None => Vec::new(),
    };
    Ok((stdout, stderr))
}

// Collab may queue a command behind an active daemon batch. Keep every goal
// lifecycle call within one declared 120-second batch budget.
pub(super) fn run_goal_collab_command(
    mut command: Command,
    timeout: Duration,
) -> Result<Output, String> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("GOAL_COLLAB_COMMAND_UNAVAILABLE:{}", error))?;
    let stdout_reader = child.stdout.take().map(|mut pipe| {
        thread::spawn(move || {
            let mut stdout = Vec::new();
            let _ = pipe.read_to_end(&mut stdout);
            stdout
        })
    });
    let stderr_reader = child.stderr.take().map(|mut pipe| {
        thread::spawn(move || {
            let mut stderr = Vec::new();
            let _ = pipe.read_to_end(&mut stderr);
            stderr
        })
    });
    let started = Instant::now();
    let deadline = started + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return match drain_goal_output_readers(stdout_reader, stderr_reader, deadline) {
                    Ok((stdout, stderr)) => Ok(Output {
                        status,
                        stdout,
                        stderr,
                    }),
                    Err(()) => Err("GOAL_COLLAB_OUTPUT_DRAIN_TIMEOUT".into()),
                };
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                detach_goal_output_readers(stdout_reader, stderr_reader);
                return Err("GOAL_COLLAB_COMMAND_TIMEOUT".into());
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                detach_goal_output_readers(stdout_reader, stderr_reader);
                return Err(format!("GOAL_COLLAB_COMMAND_WAIT_FAILED:{}", error));
            }
        }
    }
}

pub(super) fn resolve_goal_scope(root: &Path) -> Result<GoalScope, String> {
    goal_scope_from_context(&goal_context(root)?, root)
}

pub(super) fn goal_context(root: &Path) -> Result<Value, String> {
    read_goal_context(root, false)
}

pub(super) fn resolve_goal_read_scope(root: &Path) -> Result<GoalScope, String> {
    goal_scope_from_context(&read_goal_context(root, true)?, root)
}

fn read_goal_context(root: &Path, query_only: bool) -> Result<Value, String> {
    let mut context_command = Command::new("collab");
    context_command.args(["context"]).current_dir(root);
    if query_only {
        context_command.arg("--query");
    }
    let context_output = run_goal_collab_command(context_command, GOAL_COLLAB_READ_TIMEOUT)
        .map_err(|error| format!("GOAL_OWNER_CONTEXT_UNAVAILABLE:{}", error))?;
    if !context_output.status.success() {
        return Err(format!(
            "GOAL_OWNER_CONTEXT_FAILED:exit={}",
            context_output.status.code().unwrap_or(1)
        ));
    }
    let context: Value = serde_json::from_slice(&context_output.stdout)
        .map_err(|error| format!("GOAL_OWNER_CONTEXT_JSON_INVALID:{}", error))?;
    Ok(role::normalized_collab_context(
        &context,
    ))
}

pub(super) fn goal_scope_from_context(context: &Value, root: &Path) -> Result<GoalScope, String> {
    let worker_id = context["identity"]["worker_id"]
        .as_str()
        .filter(|owner| !owner.trim().is_empty())
        .ok_or_else(|| "GOAL_OWNER_IDENTITY_MISSING".to_string())?;
    let owner = context["name"]
        .as_str()
        .filter(|name| !name.trim().is_empty())
        .ok_or("GOAL_OWNER_NAME_MISSING")?;

    if context["identity"]["role"].as_str() == Some("managed-subagent")
        || context["identity"]["kind"].as_str() == Some("managed-subagent")
        || context["role_brief"]["derivation"]["kind"].as_str() == Some("managed-subagent")
    {
        return Err(
            "GOAL_OWNER_MANAGED_SUBAGENT: independent goals require an ordinary peer".into(),
        );
    }
    let project = context["binding"]["project_scope"]
        .as_str()
        .or_else(|| context["project_scope"].as_str())
        .filter(|p| !p.is_empty())
        .ok_or("GOAL_OWNER_PROJECT_SCOPE_MISSING")?;
    let project = PathBuf::from(project);
    if !project.is_absolute() {
        return Err("GOAL_OWNER_PROJECT_SCOPE_INVALID".into());
    }
    Ok(GoalScope {
        owner: owner.to_owned(),
        worker_id: worker_id.to_owned(),
        project,
        app_scope_id: context["binding"]["app_scope_id"]
            .as_str()
            .or_else(|| context["app_scope_id"].as_str())
            .filter(|scope| !scope.is_empty())
            .unwrap_or("appserver-cli")
            .to_owned(),
        invocation_root: root.to_path_buf(),
        session_id: context["session_id"]
            .as_str()
            .or_else(|| context["binding"]["session_id"].as_str())
            .map(str::to_owned),
        role: execution_role(context),
        effective_peer_charter: role::effective_peer_charter(context),
    })
}
