use crate::skeleton::fail;
use std::path::Path;
use std::process::Command;

pub(crate) fn handle_task_command<I>(root: &Path, mut args: I)
where
    I: Iterator<Item = String>,
{
    let sub = match args.next() {
        Some(s) => s,
        None => {
            let status = Command::new("collab")
                .arg("task")
                .current_dir(root)
                .status()
                .unwrap_or_else(|e| fail(format!("COLLAB_UNAVAILABLE:{}", e)));
            std::process::exit(status.code().unwrap_or(1));
        }
    };

    if sub == "block" {
        let task_id = args
            .next()
            .unwrap_or_else(|| fail("USAGE: appsdk task block <id> [--reason <text>] [--json]"));
        let mut reason: Option<String> = None;
        let mut format_json = false;

        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--reason" | "-m" | "--next" => {
                    reason = Some(args.next().unwrap_or_else(|| fail("MISSING_REASON_ARG")));
                }
                "--json" => format_json = true,
                _ => {}
            }
        }

        // 1. Invoke collab task block to update durable state
        let mut block_cmd = Command::new("collab");
        block_cmd.args(["task", "block", &task_id]);
        if let Some(r) = &reason {
            block_cmd.args(["--next", r]);
        }
        block_cmd.current_dir(root);
        let block_out = match block_cmd.output() {
            Ok(out) => out,
            Err(e) => fail(format!("COLLAB_UNAVAILABLE:{}", e)),
        };
        if !block_out.status.success() {
            let code = block_out.status.code().unwrap_or(1);
            let stderr = String::from_utf8_lossy(&block_out.stderr)
                .trim()
                .to_string();
            let stdout = String::from_utf8_lossy(&block_out.stdout)
                .trim()
                .to_string();
            eprintln!(
                "COLLAB_TASK_BLOCK_FAILED:exit={}{}{}",
                code,
                if stderr.is_empty() {
                    String::new()
                } else {
                    format!(":{}", stderr)
                },
                if stdout.is_empty() {
                    String::new()
                } else {
                    format!(":{}", stdout)
                }
            );
            std::process::exit(code);
        }
        let block_result = String::from_utf8_lossy(&block_out.stdout)
            .trim()
            .to_string();

        // 2. Construct the mandatory governance reminder. Blocking a task does
        // not implicitly close all notifications; only the underlying Collab
        // command may change precise subscription policy.
        let notice_title = format!("【AppSDK 任务阻塞门禁提醒】任务 '{}' 已调用 collab task block，通知策略以 Collab 响应为准。", task_id);
        let notice_body = r#"================================================================================
【重要门禁与合规约束】
1. AppSDK 的问题按实际影响走 canonical intake 判重：若阻断由 AppSDK 框架缺陷导致（CLI 异常、verify 误报、准入阻断），
   不得在业务仓库 hack 规避；用 `appsdk bug intake --input <json>` 提交 original_input、classification、scope、owner、parent、acceptance 与 evidence_links，
   优先级标签按实际影响选择，不固定 P0。
2. 合法等待必须写清原因、责任人、解除条件和恢复触发：
   外部依赖、资源占用、凭证/批准缺失、跨 owner 决策等可以进入 waiting/blocked，
   但严禁只写“blocked”而不带恢复方案，也严禁因任务难就空等。
3. peer 保留受托范围的唯一交付责任。向 master 提交真实失败入口、原错/证据、已尝试解法及结果、授权内替代路径为何不可行、所需决定和恢复条件；求助不等于停工批准。
4. master 独立检查或复现证据，核对权限、替代路径和影响范围后才认可阻塞；证据不足退回调查。不得为停止提醒强制关闭未完成任务。
5. 巡检只是兜底唤醒，不是执行依赖。有可执行动作立即推进；等待决定时继续未受影响工作，不等下一次唤醒或别人代为解阻。
================================================================================"#;

        if format_json {
            let resp = serde_json::json!({
                "ok": true,
                "task_id": task_id,
                "status": "blocked",
                "reminders_stopped": false,
                "reason": reason,
                "collab_result": block_result,
                "rule": "blocked/waiting needs original failure evidence, attempted remedies, unavailable authorized alternatives and a decision/resume condition; master independently verifies before accepting; peer retains delivery ownership unless explicitly reassigned; continue unaffected work without waiting for a patrol wake",
                "notice": format!("{}\n{}", notice_title, notice_body)
            });
            println!("{}", serde_json::to_string_pretty(&resp).unwrap());
        } else {
            println!(
                "{}\n{}\n{}{}",
                notice_title,
                notice_body,
                if block_result.is_empty() {
                    String::new()
                } else {
                    "\nCollab result:\n".to_string()
                },
                block_result
            );
        }
    } else {
        let mut rest_args = vec!["task".to_string(), sub];
        rest_args.extend(args);
        let status = Command::new("collab")
            .args(&rest_args)
            .current_dir(root)
            .status()
            .unwrap_or_else(|e| fail(format!("COLLAB_UNAVAILABLE:{}", e)));
        std::process::exit(status.code().unwrap_or(1));
    }
}

#[cfg(test)]
mod tests {
    use super::super::{goal_record_subscription_id, goal_scope_from_context};
    use super::*;
    use serde_json::json;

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
