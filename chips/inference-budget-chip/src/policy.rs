//! O(delta) token estimation and table-driven admission/rotation policy evaluation.

use crate::model::{
    BudgetAction, BudgetEvalInput, BudgetMessage, BudgetPolicyTable, BudgetStage, BudgetStepPlan,
    BudgetToolSchema, PlanAction, RotationReason, TokenCursor,
};
use crate::{ERR_INVALID_TABLE, ERR_RULE_REFUSED};
use std::io::{self, Write};
use table_engine::find_rule;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RotationDecision {
    NormalStep,
    SummaryCheckpoint(RotationReason),
}

#[derive(Default)]
struct TokenCountingWriter {
    ascii_bytes: usize,
    non_ascii_bytes: usize,
}

impl TokenCountingWriter {
    fn tokens(&self) -> usize {
        self.ascii_bytes.div_ceil(4) + self.non_ascii_bytes.div_ceil(2)
    }
}

impl Write for TokenCountingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let ascii = buf.iter().filter(|b| b.is_ascii()).count();
        self.ascii_bytes = self.ascii_bytes.saturating_add(ascii);
        self.non_ascii_bytes = self
            .non_ascii_bytes
            .saturating_add(buf.len().saturating_sub(ascii));
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn estimate_text_tokens(text: &str) -> usize {
    let ascii = text.bytes().filter(|b| b.is_ascii()).count();
    let non_ascii = text.len().saturating_sub(ascii);
    ascii.div_ceil(4).saturating_add(non_ascii.div_ceil(2))
}

fn estimate_message_tokens(msg: &BudgetMessage, policy: &BudgetPolicyTable) -> usize {
    let calls = if msg.tool_calls.is_empty() {
        0
    } else {
        let mut w = TokenCountingWriter::default();
        let _ = serde_json::to_writer(&mut w, &msg.tool_calls);
        w.tokens().saturating_add(
            msg.tool_calls
                .len()
                .saturating_mul(policy.per_message_overhead),
        )
    };
    policy
        .per_message_overhead
        .saturating_add(estimate_text_tokens(&msg.content))
        .saturating_add(calls)
        .saturating_add(msg.tool_call_id.as_deref().map_or(0, estimate_text_tokens))
        .saturating_add(msg.image_count.saturating_mul(policy.image_tokens))
}

fn estimate_tools_tokens(tools: &[BudgetToolSchema]) -> usize {
    if tools.is_empty() {
        return 1;
    }
    let mut w = TokenCountingWriter::default();
    let _ = serde_json::to_writer(&mut w, tools);
    w.tokens()
}

struct BudgetAdmissionRule {
    stage: BudgetStage,
    guard: fn(tokens: usize, trigger: usize, limit: usize) -> bool,
    action: BudgetAction,
}

// @table:decisions object=ContextBudget module=inference_budget_chip kind=admission
const BUDGET_ADMISSION_TABLE: &[BudgetAdmissionRule] = &[
    BudgetAdmissionRule {
        stage: BudgetStage::Live,
        guard: |n, trigger, _| n < trigger,
        action: BudgetAction::Send,
    },
    BudgetAdmissionRule {
        stage: BudgetStage::Live,
        guard: |n, trigger, _| n >= trigger,
        action: BudgetAction::Fold,
    },
    BudgetAdmissionRule {
        stage: BudgetStage::Folded,
        guard: |n, trigger, _| n < trigger,
        action: BudgetAction::Send,
    },
    BudgetAdmissionRule {
        stage: BudgetStage::Folded,
        guard: |n, trigger, _| n >= trigger,
        action: BudgetAction::RotateCheckpoint,
    },
    BudgetAdmissionRule {
        stage: BudgetStage::Auxiliary,
        guard: |n, _, limit| n <= limit,
        action: BudgetAction::Send,
    },
    BudgetAdmissionRule {
        stage: BudgetStage::Auxiliary,
        guard: |n, _, limit| n > limit,
        action: BudgetAction::Reject,
    },
    BudgetAdmissionRule {
        stage: BudgetStage::Final,
        guard: |n, trigger, _| n < trigger,
        action: BudgetAction::Send,
    },
    BudgetAdmissionRule {
        stage: BudgetStage::Final,
        guard: |n, trigger, _| n >= trigger,
        action: BudgetAction::Reject,
    },
];

struct RotationRule {
    matches: fn(action: BudgetAction, steps: usize, interval: usize) -> bool,
    decision: RotationDecision,
}

// @table:decisions object=CheckpointRotation module=inference_budget_chip kind=rotation
const ROTATION_RULES: &[RotationRule] = &[
    RotationRule {
        matches: |action, _, _| action == BudgetAction::RotateCheckpoint,
        decision: RotationDecision::SummaryCheckpoint(RotationReason::ContextThresholdExceeded),
    },
    RotationRule {
        matches: |action, steps, interval| {
            action == BudgetAction::Send && interval > 0 && steps >= interval
        },
        decision: RotationDecision::SummaryCheckpoint(RotationReason::PeriodicStepInterval),
    },
    RotationRule {
        matches: |action, steps, interval| {
            action != BudgetAction::RotateCheckpoint
                && !(action == BudgetAction::Send && interval > 0 && steps >= interval)
        },
        decision: RotationDecision::NormalStep,
    },
];

// @table:decisions id=inference_budget_chip.min_steps hit=unique object=CheckpointRotation module=inference_budget_chip kind=min_steps
const ROTATION_MIN_STEPS_TABLE: &[(RotationReason, fn(usize, usize) -> bool)] = &[
    (RotationReason::PeriodicStepInterval, |total, keep| {
        total > keep
    }),
    (RotationReason::ContextThresholdExceeded, |total, _| {
        total > 0
    }),
];

fn compute_bounds(policy: &BudgetPolicyTable) -> (usize, usize) {
    let limit = policy.window_tokens.saturating_sub(
        policy
            .output_reserve_tokens
            .saturating_add(policy.thinking_reserve_tokens),
    );
    let pct = policy.threshold_percent.clamp(1, 100);
    let trigger = (policy.window_tokens.saturating_mul(pct) / 100).min(limit);
    (trigger, limit)
}

fn format_reject_message(policy: &BudgetPolicyTable, detail: String) -> String {
    match policy
        .reject_prefix
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(prefix) => format!("{prefix}: {detail}"),
        None => detail,
    }
}

fn plan_live_retain_from_idx(
    policy: &BudgetPolicyTable,
    input: &BudgetEvalInput,
    reason: RotationReason,
    base_tokens: usize,
    trigger: usize,
    limit: usize,
) -> Option<usize> {
    let frozen_end = input.frozen_len.min(input.messages.len());
    let live = &input.messages[frozen_end..];
    let starts = live
        .iter()
        .enumerate()
        .filter(|(_, m)| m.role.eq_ignore_ascii_case("assistant"));
    let total = starts.clone().count();

    let min_rule = find_rule(ROTATION_MIN_STEPS_TABLE, |r| {
        r.0 == reason && (r.1)(total, policy.keep_recent_steps)
    })
    .ok()
    .flatten();
    min_rule?;

    let mut boundary = live.len();
    let mut tokens = base_tokens;
    for (start, _) in starts
        .rev()
        .take(policy.keep_recent_steps.min(total.saturating_sub(1)))
    {
        let step_cost: usize = live[start..boundary].iter().fold(0usize, |acc, m| {
            acc.saturating_add(estimate_message_tokens(m, policy))
        });
        tokens = tokens.saturating_add(step_cost);
        let adm = find_rule(BUDGET_ADMISSION_TABLE, |r| {
            r.stage == BudgetStage::Live && (r.guard)(tokens, trigger, limit)
        })
        .ok()
        .flatten()?;
        if adm.action != BudgetAction::Send {
            break;
        }
        boundary = start;
    }

    Some(frozen_end + boundary)
}

pub fn evaluate_budget(
    policy: &BudgetPolicyTable,
    input: &BudgetEvalInput,
) -> Result<BudgetStepPlan, i64> {
    if policy.window_tokens == 0 || !(1..=100).contains(&policy.threshold_percent) {
        return Err(ERR_INVALID_TABLE);
    }
    let (trigger, limit) = compute_bounds(policy);
    let tools_cost = input
        .tools_tokens
        .unwrap_or_else(|| estimate_tools_tokens(&input.tools));
    let transient_cost = input
        .transient_prompt
        .as_ref()
        .map_or(0, |m| estimate_message_tokens(m, policy));

    let frozen_end = input.frozen_len.min(input.messages.len());
    let need_full = input.force_rescan
        || input.cursor.scanned_len > input.messages.len()
        || (input.cursor.scanned_len == 0 && input.cursor.running_tokens > 0);

    let (start_idx, mut running_tokens) = if need_full {
        (0usize, 0usize)
    } else {
        (input.cursor.scanned_len, input.cursor.running_tokens)
    };
    for msg in &input.messages[start_idx..] {
        running_tokens = running_tokens.saturating_add(estimate_message_tokens(msg, policy));
    }

    let (frozen_tokens, frozen_scanned_len) =
        if need_full || input.cursor.frozen_scanned_len != frozen_end {
            let sum: usize = input.messages[..frozen_end].iter().fold(0usize, |acc, m| {
                acc.saturating_add(estimate_message_tokens(m, policy))
            });
            (sum, frozen_end)
        } else {
            (input.cursor.frozen_tokens, input.cursor.frozen_scanned_len)
        };

    let next_cursor = TokenCursor {
        scanned_len: input.messages.len(),
        running_tokens,
        frozen_tokens,
        frozen_scanned_len,
    };
    let estimated_tokens = tools_cost
        .saturating_add(running_tokens)
        .saturating_add(transient_cost);
    let base_tokens = tools_cost
        .saturating_add(frozen_tokens)
        .saturating_add(transient_cost);

    let admission = find_rule(BUDGET_ADMISSION_TABLE, |r| {
        r.stage == input.stage && (r.guard)(estimated_tokens, trigger, limit)
    })
    .map_err(|_| ERR_INVALID_TABLE)?
    .ok_or(ERR_RULE_REFUSED)?;

    let rotation = find_rule(ROTATION_RULES, |r| {
        (r.matches)(
            admission.action,
            input.steps_since_checkpoint,
            policy.rotation_interval_steps,
        )
    })
    .map_err(|_| ERR_INVALID_TABLE)?
    .ok_or(ERR_RULE_REFUSED)?;

    if admission.action == BudgetAction::Reject {
        if policy.fail_closed_on_reject {
            return Err(ERR_RULE_REFUSED);
        }
        return Ok(BudgetStepPlan {
            action: PlanAction::Reject,
            estimated_tokens,
            trigger,
            limit,
            next_cursor,
            new_boundary: None,
            retain_from_idx: None,
            reason: None,
            reject_code: Some(policy.reject_code.clone()),
            message: Some(format_reject_message(
                policy,
                format!(
                    "estimated input tokens {estimated_tokens} exceed threshold {trigger} (limit {limit})"
                ),
            )),
        });
    }

    if let RotationDecision::SummaryCheckpoint(reason) = rotation.decision {
        match plan_live_retain_from_idx(policy, input, reason, base_tokens, trigger, limit) {
            Some(retain_from_idx) => {
                return Ok(BudgetStepPlan {
                    action: PlanAction::RotateCheckpoint,
                    estimated_tokens,
                    trigger,
                    limit,
                    next_cursor,
                    new_boundary: None,
                    retain_from_idx: Some(retain_from_idx),
                    reason: Some(reason),
                    reject_code: None,
                    message: None,
                });
            }
            None if reason == RotationReason::ContextThresholdExceeded => {
                if policy.fail_closed_on_reject {
                    return Err(ERR_RULE_REFUSED);
                }
                return Ok(BudgetStepPlan {
                    action: PlanAction::Reject,
                    estimated_tokens,
                    trigger,
                    limit,
                    next_cursor,
                    new_boundary: None,
                    retain_from_idx: None,
                    reason: Some(reason),
                    reject_code: Some(policy.reject_code.clone()),
                    message: Some(format_reject_message(
                        policy,
                        format!(
                            "estimated input tokens {estimated_tokens} exceed threshold {trigger} with no rotatable steps"
                        ),
                    )),
                });
            }
            None => {}
        }
    }

    if admission.action == BudgetAction::Fold {
        return Ok(BudgetStepPlan {
            action: PlanAction::FoldHistory,
            estimated_tokens,
            trigger,
            limit,
            next_cursor,
            new_boundary: Some(input.new_fold_boundary),
            retain_from_idx: None,
            reason: None,
            reject_code: None,
            message: None,
        });
    }

    Ok(BudgetStepPlan {
        action: PlanAction::Send,
        estimated_tokens,
        trigger,
        limit,
        next_cursor,
        new_boundary: None,
        retain_from_idx: None,
        reason: None,
        reject_code: None,
        message: None,
    })
}
