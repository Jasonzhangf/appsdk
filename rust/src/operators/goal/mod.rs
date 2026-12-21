mod collab_exec;
mod lock;
mod longhorizon;
mod policy;
mod role;
mod state;
use collab_exec::*;
use lock::{goal_now_ms, GoalLock};
use state::*;
mod dispatch;
pub(crate) use dispatch::{handle_goal_command, handle_longhorizon_command};

#[cfg(test)]
#[path = "collab_command_tests.rs"]
mod collab_command_tests;

use crate::config::{GOAL_COLLAB_READ_TIMEOUT, GOAL_COLLAB_WRITE_TIMEOUT, GOAL_MIN_INTERVAL_MS};
use crate::skeleton::fail;
use crate::skeleton::registry::{self, sha256};
use longhorizon::*;
use pipeline_runtime::ontology::{Chip, Effect, StaticChain};
pub(super) fn graphs() -> [pipeline_runtime::ontology::Inspection; 2] {
    state::bind().unwrap_or_else(|e| fail(e));
    [dispatch::graph(), longhorizon::graph()]
}
pub(crate) use dispatch::goal_key;
use policy::{generate_long_horizon_goal_prompt, ExecutionRole, POLICY};
use role::execution_role;
use serde_json::Value;
use std::fs;
use std::io::ErrorKind;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::Command;

fn show_options(root: &Path, args: std::vec::IntoIter<String>) {
    let mut format_json = false;
    for arg in args {
        match arg.as_str() {
            "--json" => format_json = true,
            other => fail(format!("UNKNOWN_LONGHORIZON_SHOW_OPTION:{}", other)),
        }
    }
    longhorizon_show(root, format_json);
}

pub(super) fn longhorizon_show(root: &Path, format_json: bool) {
    let context = goal_context(root);
    let role = context
        .as_ref()
        .map(execution_role)
        .unwrap_or(ExecutionRole::Unknown);
    let caller = context
        .as_ref()
        .ok()
        .and_then(|context| context["identity"]["worker_id"].as_str())
        .map(str::to_owned);
    let (record, record_error, scope) = match context.as_ref() {
        Ok(context) => match goal_scope_from_context(context, root) {
            Ok(scope) => match goal_record_read(&scope) {
                Ok(record) => (record, None, Some(scope)),
                Err(error) => (None, Some(error), Some(scope)),
            },
            Err(error) => (None, Some(error), None),
        },
        Err(error) => (None, Some(error.clone()), None),
    };
    let (status, collab_status_error) = match collab_status_all(root) {
        Ok(status) => (Some(status), None),
        Err(error) => (None, Some(error)),
    };
    // Open-bug records belong to the project-wide master responsibility view.
    // An ordinary peer cannot establish a real dependency from them, so it
    // neither runs the bug backend nor receives its read failure. The master
    // view keeps the real error instead of hiding it.
    let project_view = role == ExecutionRole::Master;
    let (open_bugs, open_bugs_error) = if project_view {
        match open_bugs_json(root) {
            Ok(bugs) => (bugs, None),
            Err(error) => (Vec::new(), Some(error)),
        }
    } else {
        (Vec::new(), None)
    };
    let role_label = role.label();
    let charter = context
        .as_ref()
        .ok()
        .and_then(role::effective_peer_charter)
        .unwrap_or_else(|| role.charter());
    let fleet_rules = role.fleet_rules();
    let patrol = match scope.as_ref() {
        Some(scope) => goal_project_patrol_projection(root, scope),
        None => serde_json::json!({
            "applicable": false,
            "armed": false,
            "subscription_id": Value::Null,
            "every_ms": Value::Null,
            "error": Value::Null,
        }),
    };

    let goal_path = record
        .as_ref()
        .and_then(|r| r["goal_path"].as_str())
        .map(PathBuf::from);
    let objective = goal_path
        .as_ref()
        .map(|p| goal_objective_excerpt(p, 24, 1200))
        .unwrap_or_else(|| {
            "(未注册长程目标，先运行 appsdk goal subscribe --goal <path.md>)".to_string()
        });

    let empty = Vec::new();
    let tasks = status
        .as_ref()
        .and_then(|s| s["tasks"].as_array())
        .unwrap_or(&empty);
    let pending_merges = status
        .as_ref()
        .and_then(|s| s["pending_merges"].as_array())
        .unwrap_or(&empty);
    let workers = status
        .as_ref()
        .and_then(|s| s["workers"].as_array())
        .unwrap_or(&empty);

    let is_blocked = |task: &Value| {
        matches!(
            task["status"].as_str().unwrap_or(""),
            "blocked" | "waiting" | "resource-waiting"
        )
    };
    let in_goal_scope = |task: &Value| {
        role == ExecutionRole::Master
            || (role == ExecutionRole::Worker
                && task["owner"]
                    .as_str()
                    .is_some_and(|owner| Some(owner) == caller.as_deref()))
    };
    // A peer sees only its own delivery obligations and its own worker health.
    // Project-wide merge and worker lists stay with the master view.
    let merge_in_scope = |merge: &Value| {
        project_view
            || merge["owner"]
                .as_str()
                .is_some_and(|owner| Some(owner) == caller.as_deref())
            || merge["requested_by"]
                .as_str()
                .is_some_and(|by| Some(by) == caller.as_deref())
    };
    let worker_in_scope = |worker: &Value| {
        project_view
            || worker["id"]
                .as_str()
                .is_some_and(|id| Some(id) == caller.as_deref())
    };
    let blocked_tasks: Vec<&Value> = tasks
        .iter()
        .filter(|t| in_goal_scope(t) && is_blocked(t))
        .collect();
    let active_tasks: Vec<&Value> = tasks
        .iter()
        .filter(|t| in_goal_scope(t) && !is_blocked(t))
        .collect();
    let pending_merges: Vec<&Value> = pending_merges
        .iter()
        .filter(|merge| merge_in_scope(merge))
        .collect();

    // Spare capacity means a live App Server route holding no task. A worker
    // whose route is
    // lost still owns its task, so it is an intervention item, not capacity.
    let is_idle = |worker: &Value| {
        worker["active_task"].is_null()
            && worker["endpoint_live"].as_bool().unwrap_or(false)
            && worker["identity_valid"].as_bool().unwrap_or(false)
            && !worker["suspected_offline"].as_bool().unwrap_or(false)
    };
    let needs_intervention = |worker: &Value| {
        !worker["identity_valid"].as_bool().unwrap_or(false)
            || !worker["endpoint_live"].as_bool().unwrap_or(false)
            || worker["suspected_offline"].as_bool().unwrap_or(false)
    };
    let idle_workers: Vec<&Value> = workers.iter().filter(|w| is_idle(w)).collect();
    let broken_workers: Vec<&Value> = workers
        .iter()
        .filter(|w| needs_intervention(w) && worker_in_scope(w))
        .collect();
    if format_json {
        let payload = serde_json::json!({
            "role": role.role(),
            "role_label": role_label,
            "charter": charter,
            "fleet_rules": fleet_rules,
            "notification_rules": POLICY.notification_rules(),
            "goal": {
                "registered": record.is_some(),
                "record_error": record_error.as_deref(),
                "owner": record.as_ref().and_then(|r| r["owner"].as_str()),
                "record_source": record.as_ref().and_then(|r| r["record_source"].as_str()),
                "path": goal_path.as_ref().map(|p| p.to_string_lossy().to_string()),
                "interval": record.as_ref().and_then(|r| r["interval"].as_str()),
                "active": record.as_ref().and_then(|r| r["active"].as_bool()),
                "registered_at": record.as_ref().and_then(|r| r["registered_at"].as_str()),
                "objective": objective,
                "patrol_armed": patrol["armed"].as_bool().unwrap_or(false),
                "patrol_subscription_id": patrol["subscription_id"].clone(),
                "patrol_every_ms": patrol["every_ms"].clone(),
                "patrol_status": patrol["status"].clone(),
                "patrol_source": patrol["source"].clone(),
                "patrol_error": patrol["error"].clone(),
            },
            "assigned": active_tasks,
            "pending_merges": pending_merges,
            "blocked": blocked_tasks,
            "idle_workers": idle_workers,
            "workers_needing_intervention": broken_workers,
            "open_bugs": open_bugs,
            "open_bugs_error": open_bugs_error,
            "collab_reachable": status.is_some(),
            "collab_status_error": collab_status_error.as_deref(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).unwrap_or_default()
        );
        return;
    }

    println!("{}", "=".repeat(80));
    println!("LONG-HORIZON {} BRIEFING", role_label);
    println!("{}", "=".repeat(80));

    println!("\n## 0. 你的角色\n\n{}", charter);
    if !fleet_rules.is_empty() {
        println!("\n{}", fleet_rules);
    }
    println!("\n{}", POLICY.notification_rules());

    println!("\n## 1. 长程目标\n");
    if let Some(error) = record_error.as_deref() {
        println!(
            "- 目标状态未知，记录读取失败: {}。请恢复记录后重试。",
            error
        );
    } else {
        match (&record, &goal_path) {
        (Some(rec), Some(path)) => {
            println!("- 目标文档: {}", path.display());
            println!(
                "- 唤醒方式: 一次性 deadline，延迟 {} | 活跃: {} | 注册于: {}",
                rec["interval"].as_str().unwrap_or("unknown"),
                rec["active"].as_bool().unwrap_or(false),
                rec["registered_at"].as_str().unwrap_or("unknown")
            );
            if patrol["applicable"].as_bool().unwrap_or(false) {
                if patrol["armed"].as_bool().unwrap_or(false) {
                    println!(
                        "- 项目巡检: 已 armed ({}, 每 {} ms)",
                        patrol["subscription_id"].as_str().unwrap_or("unknown"),
                        patrol["every_ms"].as_i64().unwrap_or(900_000)
                    );
                } else {
                    println!(
                        "- 项目巡检: 未 armed{}",
                        patrol["error"]
                            .as_str()
                            .map(|error| format!(": {}", error))
                            .unwrap_or_default()
                    );
                }
            }
        }
        _ => println!("- 未注册长程目标。先运行 `appsdk goal subscribe --goal <path.md> --interval <period>`。"),
        }
    }
    println!("\n目标摘要:\n{}", objective);

    println!("\n## 2. 工作分配\n");
    if let Some(error) = collab_status_error {
        println!(
            "- collab 状态未知，无法读取任务与 worker 状态: {}。先恢复 Collab 再重试。",
            error
        );
    }
    println!("已分配任务 ({}):", active_tasks.len());
    if active_tasks.is_empty() {
        println!("- 无");
    }
    for task in &active_tasks {
        println!(
            "- {} [{}] owner={} next={}",
            task["id"].as_str().unwrap_or("?"),
            task["status"].as_str().unwrap_or("?"),
            task["owner"].as_str().unwrap_or("?"),
            task["next_step"].as_str().unwrap_or("(未记录)")
        );
    }

    println!("\n空闲产能 ({}):", idle_workers.len());
    if idle_workers.is_empty() {
        println!("- 无空闲 worker");
    }
    for worker in &idle_workers {
        println!(
            "- {} agent_state={}",
            worker["id"].as_str().unwrap_or("?"),
            worker["agent_state"].as_str().unwrap_or("?")
        );
    }

    println!("\n待合并 ({}):", pending_merges.len());
    if pending_merges.is_empty() {
        println!("- 无");
    }
    for merge in pending_merges {
        println!(
            "- {} [{}] owner={} requested_by={} branch={} worktree={}",
            merge["task_id"].as_str().unwrap_or("?"),
            merge["status"].as_str().unwrap_or("?"),
            merge["owner"].as_str().unwrap_or("?"),
            merge["requested_by"].as_str().unwrap_or("?"),
            merge["branch"].as_str().unwrap_or("?"),
            merge["worktree"].as_str().unwrap_or("?"),
        );
    }

    println!("\n## 3. 阻塞与缺陷\n");
    println!("Blocked / 等待中的任务 ({}):", blocked_tasks.len());
    if blocked_tasks.is_empty() {
        println!("- 无");
    }
    for task in &blocked_tasks {
        println!(
            "- {} [{}] owner={} next={}",
            task["id"].as_str().unwrap_or("?"),
            task["status"].as_str().unwrap_or("?"),
            task["owner"].as_str().unwrap_or("?"),
            task["next_step"].as_str().unwrap_or("(未记录)")
        );
    }

    println!("\n需要介入的 worker ({}):", broken_workers.len());
    if broken_workers.is_empty() {
        println!("- 无");
    }
    for worker in &broken_workers {
        println!(
            "- {} status={} diagnostic={}",
            worker["id"].as_str().unwrap_or("?"),
            worker["status"].as_str().unwrap_or("?"),
            worker["diagnostic"].as_str().unwrap_or("(无)")
        );
    }

    if let Some(err) = open_bugs_error {
        println!("\n开放缺陷读取失败: {}", err);
    } else {
        println!("\n开放缺陷 ({}):", open_bugs.len());
        if open_bugs.is_empty() {
            println!("- 无");
        }
        for bug in open_bugs.iter().take(10) {
            let labels: Vec<&str> = bug["labels"]
                .as_array()
                .map(|arr| arr.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            println!(
                "- {} [{}] {}",
                bug["human_id"].as_str().unwrap_or("?"),
                labels.join(","),
                bug["title"].as_str().unwrap_or("?")
            );
        }
    }

    println!("\n## 4. 本轮下一步\n");
    match role {
        ExecutionRole::Master => {
            println!("从以下四项中选一项并立即执行，不要以 ACK 或\"已读\"结束本轮：");
            println!("1. 先检查 idle、获授权且合适的 peer 与可用容量；有 ready 工作可承接时优先派给该 peer；仅当无合适且获授权的 peer 可承接时，才派独立 `codex exec --profile gcm`；");
            println!("2. 收敛一个 worktree、resource、P0/P1 或 canonical issue blocker；受保护资源显式保留；");
            println!("3. 合并一个 pending merge（accepted 任务）并记录 collab task integrated，再关闭 worktree；");
            println!("4. 用行为证据关闭阶段；仍需调度时在结束前重新武装一次性 wake。");
            println!("\n若确为外部门禁（需人类批准的不可逆操作、发布、成本、新范围）：");
            println!("  collab master wake hold --reason \"<门禁与解除条件>\" --ttl-seconds <n>");
        }
        ExecutionRole::Worker => {
            println!("继续本人 goal 的编排：拆解、派发子任务、核验证据、解阻、集成与资源收口。");
            println!("自行管理本人的 goal，不让 master 代登记；不接管他人的目标或项目仲裁权。");
        }
        ExecutionRole::ManagedSubagent => {
            println!("这是旧 managed-subagent 兼容记录，没有生产执行授权；不接新任务、不递归派发，向 peer/master 报告兼容限制后停止。");
        }
        ExecutionRole::Unknown => {
            println!("Collab 身份未验证；继续独立完成用户已授权的工作，可派独立 `codex exec --profile gcm` worker。");
            println!("仅在用户明确要求时注册；当前不获得 Collab 管理权限，不关闭其他 peer。");
        }
    }
}

fn goal_record_apply_patrol(record: &mut Value, patrol: &Value) {
    record["patrol_applicable"] = patrol["applicable"].clone();
    record["patrol_armed"] = patrol["armed"].clone();
    record["patrol_subscription_id"] = patrol["subscription_id"].clone();
    record["patrol_every_ms"] = patrol["every_ms"].clone();
    record["patrol_status"] = patrol["status"].clone();
    record["patrol_source"] = patrol["source"].clone();
    record["patrol_checked_at"] = patrol["checked_at"].clone();
    record["patrol_subscription"] = patrol["subscription"].clone();
    record["patrol_error"] = patrol["error"].clone();
}

fn goal_print_patrol_status(record: &Value) {
    if !record["patrol_applicable"].as_bool().unwrap_or(false) {
        return;
    }
    if record["patrol_armed"].as_bool().unwrap_or(false) {
        println!(
            "- Project patrol: armed ({}, every {} ms)",
            record["patrol_subscription_id"]
                .as_str()
                .unwrap_or("unknown"),
            record["patrol_every_ms"].as_i64().unwrap_or(900_000)
        );
    } else {
        println!(
            "- Project patrol: NOT armed: {}",
            record["patrol_error"].as_str().unwrap_or("unknown error")
        );
    }
}

fn project_goal_schedule(record: &mut Value, subscription: &Value) {
    if subscription["event"] != "deadline" {
        return;
    }
    if let Some(interval_ms) = subscription["interval_ms"]
        .as_u64()
        .filter(|value| *value > 0)
    {
        let retained_interval = record["interval"]
            .as_str()
            .and_then(|value| parse_duration_to_ms(value).ok());
        if retained_interval != Some(interval_ms) {
            let label = if interval_ms % 1000 == 0 {
                format!("{}s", interval_ms / 1000)
            } else {
                format!("{interval_ms}ms")
            };
            record["interval"] = Value::String(label);
        }
        record["every_ms"] = Value::Number(interval_ms.into());
        record["rearm_interval_ms"] = Value::Number(interval_ms.into());
    }
    if let Some(repeat) = subscription["repeat_count"].as_u64() {
        record["repeat_count"] = Value::Number(repeat.into());
    }
    if let Some(ttl) = subscription["goal_content"]["ttl_seconds"].as_u64() {
        record["ttl_seconds"] = Value::Number(ttl.into());
    }
    if let Some(periodic) = subscription["periodic_declared"].as_bool() {
        record["periodic_declared"] = Value::Bool(periodic);
        record["schedule"] = Value::String(if periodic { "periodic" } else { "one-shot" }.into());
        record["local_schedule"] = Value::String(
            if periodic {
                "daemon-periodic"
            } else {
                "daemon-one-shot"
            }
            .into(),
        );
    }
    for field in ["trigger_ms", "expires_ms", "fired_count"] {
        if let Some(value) = subscription.get(field) {
            record[field] = value.clone();
        }
    }
}

fn goal_edit_reconciliation_matches(
    scope: &GoalScope,
    record: &Value,
    subscription: &Value,
) -> bool {
    let (Some(goal_id), Some(subscription_id)) = (
        record["goal_id"].as_str(),
        goal_record_subscription_id(record),
    ) else {
        return false;
    };
    let observed_id = subscription["id"]
        .as_str()
        .or_else(|| subscription["subscription_id"].as_str());
    if observed_id != Some(subscription_id.as_str())
        || subscription["worker_id"] != scope.worker_id.as_str()
        || goal_check_subscription_owner(scope, subscription).is_err()
        || subscription["event"] != "deadline"
        || !goal_subject_matches(Some(record), &format!("goal:{goal_id}"), subscription)
    {
        return false;
    }
    let edit = &record["edit_reconciliation"];
    let Some(requested) = edit["requested"].as_object() else {
        return false;
    };
    if requested.is_empty() {
        return false;
    }
    requested.iter().all(|(field, value)| match field.as_str() {
        "interval_ms" => subscription["interval_ms"] == *value,
        "repeat_count" => subscription["repeat_count"] == *value,
        "ttl_seconds" => subscription["goal_content"]["ttl_seconds"] == *value,
        "content" => {
            subscription["goal_content"]["source"]["kind"] == "inline"
                && subscription["goal_content"]["source"]["content"] == *value
        }
        _ => false,
    })
}

fn goal_record_observation(
    scope: &GoalScope,
    record: &Value,
    subscriptions: &Result<Vec<Value>, String>,
) -> (Value, Option<String>) {
    let mut observed = record.clone();
    let canonical_subject = record["goal_id"]
        .as_str()
        .map(|goal_id| format!("goal:{goal_id}"))
        .unwrap_or_default();
    let selected = subscriptions
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|snapshot| {
            goal_schedule_from_snapshot(scope, snapshot, Some(record), &canonical_subject)
        });
    let remote_record = match selected {
        Ok(Some(subscription)) => subscription,
        absent => {
            let error = absent.err().unwrap_or_else(|| {
                if goal_record_subscription_id(record).is_none() {
                    "GOAL_STATUS_SUBSCRIPTION_ID_MISSING".into()
                } else {
                    "GOAL_STATUS_SUBSCRIPTION_MISSING: no exact deadline matches the goal".into()
                }
            });
            observed["active"] = Value::Bool(false);
            observed["collab_subscribed"] = Value::Bool(false);
            observed["observed"] = Value::String("unknown".into());
            observed["remote_state"] = Value::String("unknown".into());
            if observed["desired"] == "subscribed" {
                observed["desired"] = Value::String("recovery_required".into());
            }
            observed["error"] = Value::String(error.clone());
            return (observed, Some(error));
        }
    };
    let remote_status = remote_record["status"]
        .as_str()
        .unwrap_or("unknown")
        .to_owned();
    observed["subscription_id"] = remote_record
        .get("id")
        .or_else(|| remote_record.get("subscription_id"))
        .cloned()
        .unwrap_or(Value::Null);
    if observed["subject"] != remote_record["subject"] {
        observed["subject_migration"] = serde_json::json!({
            "from": observed["subject"],
            "to": remote_record["subject"],
            "status": "canonical_subject_migrated",
        });
        observed["subject"] = remote_record["subject"].clone();
    }
    project_goal_schedule(&mut observed, &remote_record);
    observed["collab_subscription"] = remote_record;
    let state = batch(&remote_status);
    state.project(&mut observed, &remote_status);
    if observed["edit_reconciliation"]["status"].as_str() == Some("pending")
        && goal_edit_reconciliation_matches(scope, record, &observed["collab_subscription"])
    {
        if let Some(document) = record["edit_reconciliation"]["document"].as_object() {
            for (field, value) in document {
                observed[field] = value.clone();
            }
        }
        if let Some(record_object) = observed.as_object_mut() {
            record_object.remove("edit_reconciliation");
        }
    }
    if observed.get("edit_reconciliation").is_some() {
        let error =
            "GOAL_EDIT_RECONCILIATION_PENDING: remote schedule does not confirm the requested edit";
        observed["desired"] = Value::String("recovery_required".into());
        observed["error"] = Value::String(error.into());
        (observed, Some(error.into()))
    } else if state == Batch::Armed {
        observed["desired"] = Value::String("subscribed".into());
        observed["error"] = Value::Null;
        (observed, None)
    } else if state == Batch::Retired {
        observed["desired"] = Value::String("unsubscribed".into());
        observed["error"] = Value::Null;
        (observed, None)
    } else {
        let error =
            if observed["periodic_declared"].as_bool() == Some(true) && state == Batch::Exhausted {
                format!("GOAL_PERIODIC_BATCH_ENDED:{remote_status}")
            } else {
                format!("GOAL_ONE_SHOT_SUBSCRIPTION_NOT_ARMED:{remote_status}")
            };
        if state == Batch::Exhausted {
            observed["recovery"] = Value::String(
                "If authorized work remains, rerun appsdk goal subscribe --goal <path.md> to rearm. An ended batch does not establish goal completion.".into(),
            );
        }
        observed["desired"] = Value::String("recovery_required".into());
        observed["error"] = Value::String(error.clone());
        (observed, Some(error))
    }
}

fn goal_select_record_with_snapshot(
    scope: &GoalScope,
    goal_id: Option<&str>,
    snapshot: &Result<Vec<Value>, String>,
) -> Result<Option<Value>, String> {
    if let Some(goal_id) = goal_id {
        let retained = goal_record_read_selected(scope, goal_id)?;
        return match (retained, snapshot) {
            (Some(record), _) => Ok(Some(record)),
            (None, Ok(subscriptions)) => goal_record_from_snapshot(scope, goal_id, subscriptions),
            (None, Err(error)) => Err(error.clone()),
        };
    }
    let retained = goal_record_select(scope, None)?;
    let Ok(subscriptions) = snapshot else {
        return Ok(retained);
    };
    let canonical = retained
        .as_ref()
        .and_then(|record| record["goal_id"].as_str())
        .map(|id| format!("goal:{id}"))
        .unwrap_or_default();
    let mut missing_ids = std::collections::BTreeSet::new();
    for subscription in subscriptions {
        if subscription["event"] != "deadline"
            || goal_check_subscription_owner(scope, subscription).is_err()
        {
            continue;
        }
        if let Some(subject) = subscription["subject"].as_str() {
            if let Some(id) = subject.strip_prefix("goal:").filter(|id| !id.is_empty()) {
                if !goal_subject_matches(retained.as_ref(), &canonical, subscription) {
                    missing_ids.insert(id);
                }
            }
        }
    }
    if missing_ids.len() + usize::from(retained.is_some()) > 1 {
        return Err("GOAL_RECORD_SELECTOR_REQUIRED: multiple goals; pass --goal-id".into());
    }
    match (retained, missing_ids.first()) {
        (None, Some(id)) => goal_record_from_snapshot(scope, id, subscriptions),
        (record, _) => Ok(record),
    }
}

mod subcommands;
use subcommands::*;

#[cfg(test)]
mod task_unit_tests {
    use super::{goal_record_subscription_id, goal_scope_from_context};
    use serde_json::json;
    use std::path::Path;

    #[test]
    fn goal_scope_from_context_rejects_missing_worker_or_invalid_scope() {
        let root = Path::new("/tmp/appsdk-goal-unit");
        let missing_worker = json!({"identity": {}});
        assert_eq!(
            goal_scope_from_context(&missing_worker, root)
                .err()
                .as_deref(),
            Some("GOAL_OWNER_IDENTITY_MISSING")
        );

        let managed_subagent = json!({
            "name": "worker-1",
            "identity": {"worker_id": "w1", "role": "managed-subagent"},
            "binding": {"project_scope": "/tmp/appsdk-goal-unit"}
        });
        assert!(goal_scope_from_context(&managed_subagent, root)
            .err()
            .is_some_and(|e| e.starts_with("GOAL_OWNER_MANAGED_SUBAGENT")));

        let valid = json!({
            "name": "peer-1",
            "identity": {"worker_id": "w-peer-1", "role": "peer"},
            "binding": {"project_scope": "/tmp/appsdk-goal-unit"}
        });
        let scope = goal_scope_from_context(&valid, root).expect("valid context should resolve");
        assert_eq!(scope.owner, "peer-1");
        assert_eq!(scope.worker_id, "w-peer-1");
    }

    #[test]
    fn goal_record_subscription_id_reads_nested_and_top_level_ids() {
        assert_eq!(
            goal_record_subscription_id(&json!({"subscription_id": "sub-1"})),
            Some("sub-1".to_string())
        );
        assert_eq!(
            goal_record_subscription_id(
                &json!({"collab_subscription": {"subscription_id": "sub-2"}})
            ),
            Some("sub-2".to_string())
        );
        assert_eq!(goal_record_subscription_id(&json!({})), None);
    }
}
