//! Head/tail tool output pruning, consecutive-failure spin breaking, and op dispatch.

use crate::model::{
    HygieneMessage, HygieneOutput, HygienePolicyTable, HygieneRequest, HygieneRole,
    ReduceToolBatchOutput, SanitizePairingOutput,
};
use crate::pairing::{drop_failed_tool_calls, sanitize_tool_call_pairing};
use crate::{ERR_INVALID_TABLE, ERR_RULE_REFUSED};
use std::collections::{BTreeSet, HashSet};
use table_engine::find_rule;

pub fn prune_tool_result_head_tail(
    policy: &HygienePolicyTable,
    tool_name: &str,
    ok: bool,
    duration_ms: u128,
    output: &str,
    spill_path: Option<&str>,
) -> String {
    let header = format!("[tool={tool_name} ok={ok} duration={duration_ms}ms]");
    let total_chars = output.chars().count();
    if total_chars <= policy.max_tool_chars {
        return format!("{header}\n{output}");
    }
    let head_len =
        (((policy.max_tool_chars as u128) * (policy.head_percent as u128)) / 100) as usize;
    let head_len = head_len.max(1);
    let tail_len = policy.max_tool_chars.saturating_sub(head_len).max(1);
    let omitted = total_chars.saturating_sub(head_len + tail_len);

    let head_end = output
        .char_indices()
        .nth(head_len)
        .map(|(i, _)| i)
        .unwrap_or(output.len());
    let tail_start = output
        .char_indices()
        .rev()
        .nth(tail_len.saturating_sub(1))
        .map(|(i, _)| i)
        .unwrap_or(output.len());

    let spill = spill_path
        .map(|p| policy.spill_notice_template.replace("{path}", p))
        .unwrap_or_default();
    let notice = policy
        .omit_notice_template
        .replace("{omitted}", &omitted.to_string())
        .replace("{spill}", &spill);

    format!(
        "{header}\n{}{notice}{}",
        &output[..head_end],
        &output[tail_start..]
    )
}

fn run_sanitize_pairing(
    policy: &HygienePolicyTable,
    mut req: HygieneRequest,
) -> Result<HygieneOutput, i64> {
    let dropped_failed = if req.drop_call_ids.is_empty() {
        0
    } else {
        let drop_set: HashSet<&str> = req.drop_call_ids.iter().map(String::as_str).collect();
        drop_failed_tool_calls(&mut req.messages, &drop_set)
    };
    let (synthesized_pairs, dropped_orphans) =
        sanitize_tool_call_pairing(&mut req.messages, &policy.missing_tool_note_template);
    Ok(HygieneOutput::Sanitized(SanitizePairingOutput {
        messages: req.messages,
        synthesized_pairs,
        dropped_orphans,
        dropped_failed,
    }))
}

fn run_reduce_tool_batch(
    policy: &HygienePolicyTable,
    mut req: HygieneRequest,
) -> Result<HygieneOutput, i64> {
    req.items.sort_by_key(|item| item.index);
    let mut last_failed_tool = req.prev_failed_tool;
    let mut streak = req.prev_consecutive_failures;
    let mut seen_call_ids = BTreeSet::new();
    let mut paired_messages = Vec::with_capacity(req.items.len());
    let mut trace_labels = Vec::with_capacity(req.items.len());

    for item in req.items {
        if !seen_call_ids.insert(item.call_id.clone()) {
            continue;
        }
        if item.ok {
            last_failed_tool = None;
            streak = 0;
        } else if last_failed_tool.as_deref() == Some(item.name.as_str()) {
            streak = streak.saturating_add(1);
        } else {
            last_failed_tool = Some(item.name.clone());
            streak = 1;
        }
        let formatted = prune_tool_result_head_tail(
            policy,
            &item.name,
            item.ok,
            item.duration_ms,
            &item.output,
            item.spill_path.as_deref(),
        );
        trace_labels.push(format!(
            "{}({})",
            item.name,
            if item.ok { "ok" } else { "failed" }
        ));
        paired_messages.push(HygieneMessage {
            role: HygieneRole::Tool,
            content: formatted,
            tool_calls: Vec::new(),
            tool_call_id: Some(item.call_id),
        });
    }

    let runaway_spin_reason =
        if policy.spin_failure_threshold > 0 && streak >= policy.spin_failure_threshold {
            last_failed_tool.as_ref().map(|tool| {
                policy
                    .spin_reason_template
                    .replace("{tool}", tool)
                    .replace("{count}", &streak.to_string())
            })
        } else {
            None
        };

    Ok(HygieneOutput::Reduced(ReduceToolBatchOutput {
        paired_messages,
        trace_labels,
        last_failed_tool,
        consecutive_failures: streak,
        runaway_spin_reason,
    }))
}

// @table:protocols id=inference_hygiene_chip.op_routes direction=route
const OP_ROUTES: &[(
    &'static str,
    fn(&HygienePolicyTable, HygieneRequest) -> Result<HygieneOutput, i64>,
)] = &[
    ("sanitize_pairing", run_sanitize_pairing),
    ("reduce_tool_batch", run_reduce_tool_batch),
];

pub fn evaluate_hygiene(
    policy: &HygienePolicyTable,
    req: HygieneRequest,
) -> Result<HygieneOutput, i64> {
    if !(1..=99).contains(&policy.head_percent) || policy.max_tool_chars < 64 {
        return Err(ERR_INVALID_TABLE);
    }
    let route = find_rule(OP_ROUTES, |r| r.0 == req.op.as_str())
        .map_err(|_| ERR_INVALID_TABLE)?
        .ok_or(ERR_RULE_REFUSED)?;
    (route.1)(policy, req)
}
