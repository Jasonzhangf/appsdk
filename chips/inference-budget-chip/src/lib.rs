//! Unified `inference-budget-chip` (`appsdk-chip-wasm/v1`).
//! Absorbs O(delta) `TokenCursor`, zero-allocation `TokenCountingWriter`, and table-driven
//! admission/rotation rules via `appsdk-table-engine`. Zero host imports, zero heap output alloc.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::alloc::{alloc, dealloc, Layout};
use std::collections::BTreeMap;
use std::io::{self, Write};
use table_engine::find_rule;

pub const ABI_VERSION: u32 = 1;
pub const ERR_INVALID_POINTER: i64 = -1;
pub const ERR_INVALID_TABLE: i64 = -2;
pub const ERR_INVALID_INPUT: i64 = -3;
pub const ERR_OUTPUT_TOO_SMALL: i64 = -4;
pub const ERR_RULE_REFUSED: i64 = -5;

fn default_output_reserve() -> usize {
    4096
}
fn default_per_message_overhead() -> usize {
    16
}
fn default_image_tokens() -> usize {
    2048
}
fn default_reject_code() -> String {
    "context.budget".to_string()
}

/// Cold read-only policy table supplied by the caller and resident in WASM linear memory.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct BudgetPolicyTable {
    pub window_tokens: usize,
    pub threshold_percent: usize,
    #[serde(default = "default_output_reserve")]
    pub output_reserve_tokens: usize,
    #[serde(default)]
    pub thinking_reserve_tokens: usize,
    #[serde(default)]
    pub rotation_interval_steps: usize,
    #[serde(default = "default_keep_recent")]
    pub keep_recent_steps: usize,
    #[serde(default = "default_per_message_overhead")]
    pub per_message_overhead: usize,
    #[serde(default = "default_image_tokens")]
    pub image_tokens: usize,
    #[serde(default = "default_reject_code")]
    pub reject_code: String,
    #[serde(default)]
    pub reject_prefix: Option<String>,
    #[serde(default)]
    pub fail_closed_on_reject: bool,
}

fn default_keep_recent() -> usize {
    20
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetStage {
    Live,
    Folded,
    Auxiliary,
    Final,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetAction {
    Send,
    Fold,
    RotateCheckpoint,
    Reject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RotationReason {
    ContextThresholdExceeded,
    PeriodicStepInterval,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RotationDecision {
    NormalStep,
    SummaryCheckpoint(RotationReason),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct TokenCursor {
    #[serde(default)]
    pub scanned_len: usize,
    #[serde(default)]
    pub running_tokens: usize,
    #[serde(default)]
    pub frozen_tokens: usize,
    #[serde(default)]
    pub frozen_scanned_len: usize,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct BudgetToolCall {
    pub call_id: String,
    pub name: String,
    #[serde(default)]
    pub arguments: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct BudgetMessage {
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub image_count: usize,
    #[serde(default)]
    pub tool_calls: Vec<BudgetToolCall>,
    #[serde(default)]
    pub tool_call_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct BudgetToolSchema {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub parameters: Value,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct BudgetEvalInput {
    pub stage: BudgetStage,
    #[serde(default)]
    pub cursor: TokenCursor,
    #[serde(default)]
    pub force_rescan: bool,
    #[serde(default)]
    pub frozen_len: usize,
    #[serde(default)]
    pub steps_since_checkpoint: usize,
    #[serde(default)]
    pub new_fold_boundary: usize,
    #[serde(default)]
    pub tools_tokens: Option<usize>,
    #[serde(default)]
    pub tools: Vec<BudgetToolSchema>,
    #[serde(default)]
    pub messages: Vec<BudgetMessage>,
    #[serde(default)]
    pub transient_prompt: Option<BudgetMessage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanAction {
    Send,
    FoldHistory,
    RotateCheckpoint,
    Reject,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct BudgetStepPlan {
    pub action: PlanAction,
    pub estimated_tokens: usize,
    pub trigger: usize,
    pub limit: usize,
    pub next_cursor: TokenCursor,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_boundary: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retain_from_idx: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<RotationReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reject_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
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
        w.tokens()
            .saturating_add(msg.tool_calls.len().saturating_mul(policy.per_message_overhead))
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

struct RotationMinStepsRule {
    reason: RotationReason,
    admits: fn(total_steps: usize, keep_recent_steps: usize) -> bool,
}

// @table:decisions object=CheckpointRotation module=inference_budget_chip kind=min_steps
const ROTATION_MIN_STEPS_TABLE: &[RotationMinStepsRule] = &[
    RotationMinStepsRule {
        reason: RotationReason::PeriodicStepInterval,
        admits: |total, keep| total > keep,
    },
    RotationMinStepsRule {
        reason: RotationReason::ContextThresholdExceeded,
        admits: |total, _| total > 0,
    },
];

fn compute_bounds(policy: &BudgetPolicyTable) -> (usize, usize) {
    let limit = policy
        .window_tokens
        .saturating_sub(policy.output_reserve_tokens.saturating_add(policy.thinking_reserve_tokens));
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
        r.reason == reason && (r.admits)(total, policy.keep_recent_steps)
    })
    .ok()
    .flatten();
    min_rule?;

    let mut boundary = live.len();
    let mut tokens = base_tokens;
    for (start, _) in starts.rev().take(policy.keep_recent_steps.min(total.saturating_sub(1))) {
        let step_cost: usize = live[start..boundary]
            .iter()
            .fold(0usize, |acc, m| acc.saturating_add(estimate_message_tokens(m, policy)));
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
            let sum: usize = input.messages[..frozen_end]
                .iter()
                .fold(0usize, |acc, m| acc.saturating_add(estimate_message_tokens(m, policy)));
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

struct ByteCounter(usize);
impl Write for ByteCounter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 = self.0.saturating_add(buf.len());
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct SliceWriter<'a> {
    buf: &'a mut [u8],
    pos: usize,
}
impl Write for SliceWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let Some(end) = self.pos.checked_add(buf.len()) else {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "overflow"));
        };
        if end > self.buf.len() {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "overflow"));
        }
        self.buf[self.pos..end].copy_from_slice(buf);
        self.pos = end;
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn eval_bytes(table: &[u8], input: &[u8], out: &mut [u8]) -> i64 {
    if table.is_empty() {
        return ERR_INVALID_TABLE;
    }
    if input.is_empty() {
        return ERR_INVALID_INPUT;
    }
    let Ok(policy) = serde_json::from_slice::<BudgetPolicyTable>(table) else {
        return ERR_INVALID_TABLE;
    };
    let Ok(req) = serde_json::from_slice::<BudgetEvalInput>(input) else {
        return ERR_INVALID_INPUT;
    };
    let plan = match evaluate_budget(&policy, &req) {
        Ok(p) => p,
        Err(code) => return code,
    };
    let mut counter = ByteCounter(0);
    if serde_json::to_writer(&mut counter, &plan).is_err() {
        return ERR_RULE_REFUSED;
    }
    if counter.0 > out.len() {
        return ERR_OUTPUT_TOO_SMALL;
    }
    let mut writer = SliceWriter { buf: out, pos: 0 };
    if serde_json::to_writer(&mut writer, &plan).is_err() {
        return ERR_OUTPUT_TOO_SMALL;
    }
    writer.pos as i64
}

#[cfg(target_arch = "wasm32")]
fn within_linear_memory(ptr: u32, len: u32) -> bool {
    if len == 0 {
        return true;
    }
    if ptr == 0 {
        return false;
    }
    let pages = core::arch::wasm32::memory_size(0) as u64;
    let mem_bytes = pages.saturating_mul(65_536);
    (ptr as u64).saturating_add(len as u64) <= mem_bytes
}

fn ranges_overlap(a_ptr: u32, a_len: u32, b_ptr: u32, b_len: u32) -> bool {
    if a_len == 0 || b_len == 0 {
        return false;
    }
    let a_start = a_ptr as u64;
    let a_end = a_start.saturating_add(a_len as u64);
    let b_start = b_ptr as u64;
    let b_end = b_start.saturating_add(b_len as u64);
    a_start < b_end && b_start < a_end
}

#[cfg(not(target_arch = "wasm32"))]
fn within_linear_memory(ptr: u32, len: u32) -> bool {
    len == 0 || ptr != 0
}

#[no_mangle]
pub extern "C" fn chip_abi_version() -> u32 {
    ABI_VERSION
}

#[no_mangle]
pub extern "C" fn chip_alloc(len: u32) -> u32 {
    if len == 0 {
        return 0;
    }
    let Ok(layout) = Layout::from_size_align(len as usize, 1) else {
        return 0;
    };
    let ptr = unsafe { alloc(layout) };
    if ptr.is_null() {
        0
    } else {
        ptr as u32
    }
}

#[no_mangle]
pub extern "C" fn chip_dealloc(ptr: u32, len: u32) {
    if ptr == 0 || len == 0 {
        return;
    }
    if let Ok(layout) = Layout::from_size_align(len as usize, 1) {
        unsafe { dealloc(ptr as *mut u8, layout) };
    }
}

#[no_mangle]
pub extern "C" fn chip_eval(
    table_ptr: u32,
    table_len: u32,
    input_ptr: u32,
    input_len: u32,
    out_cap_ptr: u32,
    out_cap_len: u32,
) -> i64 {
    if table_len == 0 {
        return ERR_INVALID_TABLE;
    }
    if input_len == 0 {
        return ERR_INVALID_INPUT;
    }
    if !within_linear_memory(table_ptr, table_len)
        || !within_linear_memory(input_ptr, input_len)
        || !within_linear_memory(out_cap_ptr, out_cap_len)
        || ranges_overlap(out_cap_ptr, out_cap_len, table_ptr, table_len)
        || ranges_overlap(out_cap_ptr, out_cap_len, input_ptr, input_len)
    {
        return ERR_INVALID_POINTER;
    }
    let table = unsafe { std::slice::from_raw_parts(table_ptr as *const u8, table_len as usize) };
    let input = unsafe { std::slice::from_raw_parts(input_ptr as *const u8, input_len as usize) };
    let mut empty_out: [u8; 0] = [];
    let out = if out_cap_len == 0 {
        &mut empty_out[..]
    } else {
        unsafe { std::slice::from_raw_parts_mut(out_cap_ptr as *mut u8, out_cap_len as usize) }
    };
    eval_bytes(table, input, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_msg(role: &str, content: &str) -> BudgetMessage {
        BudgetMessage {
            role: role.to_string(),
            content: content.to_string(),
            image_count: 0,
            tool_calls: Vec::new(),
            tool_call_id: None,
        }
    }

    #[test]
    fn incremental_cursor_matches_full_rescan() {
        let policy = BudgetPolicyTable {
            window_tokens: 100_000,
            threshold_percent: 90,
            output_reserve_tokens: 4096,
            thinking_reserve_tokens: 0,
            rotation_interval_steps: 25,
            keep_recent_steps: 10,
            per_message_overhead: 16,
            image_tokens: 2048,
            reject_code: "context.budget".into(),
            reject_prefix: None,
            fail_closed_on_reject: false,
        };
        let msgs = vec![
            mk_msg("system", "Static system instructions"),
            mk_msg("user", "First user question"),
            mk_msg("assistant", "Assistant response"),
            mk_msg("tool", "Tool output payload"),
        ];
        let step1 = evaluate_budget(
            &policy,
            &BudgetEvalInput {
                stage: BudgetStage::Live,
                cursor: TokenCursor::default(),
                force_rescan: false,
                frozen_len: 1,
                steps_since_checkpoint: 1,
                new_fold_boundary: 0,
                tools_tokens: None,
                tools: Vec::new(),
                messages: msgs[..2].to_vec(),
                transient_prompt: None,
            },
        )
        .unwrap();

        let step2 = evaluate_budget(
            &policy,
            &BudgetEvalInput {
                stage: BudgetStage::Live,
                cursor: step1.next_cursor,
                force_rescan: false,
                frozen_len: 1,
                steps_since_checkpoint: 2,
                new_fold_boundary: 0,
                tools_tokens: None,
                tools: Vec::new(),
                messages: msgs.clone(),
                transient_prompt: None,
            },
        )
        .unwrap();

        let full = evaluate_budget(
            &policy,
            &BudgetEvalInput {
                stage: BudgetStage::Live,
                cursor: TokenCursor::default(),
                force_rescan: true,
                frozen_len: 1,
                steps_since_checkpoint: 2,
                new_fold_boundary: 0,
                tools_tokens: None,
                tools: Vec::new(),
                messages: msgs,
                transient_prompt: None,
            },
        )
        .unwrap();

        assert_eq!(step2, full);
    }

    #[test]
    fn fail_closed_errors_never_mutate_output_buffer() {
        let mut out = [0xAAu8; 32];
        assert_eq!(eval_bytes(b"{}", b"{}", &mut out), ERR_INVALID_TABLE);
        assert_eq!(
            eval_bytes(br#"{"window_tokens":0,"threshold_percent":90}"#, br#"{"stage":"live"}"#, &mut out),
            ERR_INVALID_TABLE
        );
        assert_eq!(
            eval_bytes(br#"{"window_tokens":10000,"threshold_percent":90}"#, b"bad", &mut out),
            ERR_INVALID_INPUT
        );
        assert_eq!(
            eval_bytes(
                br#"{"window_tokens":5000,"threshold_percent":80,"output_reserve_tokens":4000,"fail_closed_on_reject":true}"#,
                br#"{"stage":"final","messages":[{"role":"user","content":"hello world"}]}"#,
                &mut out
            ),
            ERR_OUTPUT_TOO_SMALL
        );
        assert!(out.iter().all(|b| *b == 0xAA));
    }

    #[test]
    fn saturates_overflow_rescans_corrupt_cursor_and_rejects_overlap() {
        let policy = BudgetPolicyTable {
            window_tokens: 100_000,
            threshold_percent: 90,
            output_reserve_tokens: 4096,
            thinking_reserve_tokens: 0,
            rotation_interval_steps: 0,
            keep_recent_steps: 10,
            per_message_overhead: 16,
            image_tokens: usize::MAX,
            reject_code: "context.budget".into(),
            reject_prefix: None,
            fail_closed_on_reject: false,
        };
        let overflow_msg = BudgetMessage {
            role: "user".to_string(),
            content: "img".to_string(),
            image_count: 2,
            tool_calls: Vec::new(),
            tool_call_id: None,
        };
        let plan = evaluate_budget(
            &policy,
            &BudgetEvalInput {
                stage: BudgetStage::Live,
                cursor: TokenCursor::default(),
                force_rescan: false,
                frozen_len: 0,
                steps_since_checkpoint: 1,
                new_fold_boundary: 0,
                tools_tokens: Some(10),
                tools: Vec::new(),
                messages: vec![overflow_msg],
                transient_prompt: None,
            },
        )
        .unwrap();
        assert_eq!(plan.estimated_tokens, usize::MAX);

        let clean_policy = BudgetPolicyTable {
            image_tokens: 2048,
            ..policy
        };
        let rescanned = evaluate_budget(
            &clean_policy,
            &BudgetEvalInput {
                stage: BudgetStage::Live,
                cursor: TokenCursor {
                    scanned_len: 0,
                    running_tokens: 99_999,
                    frozen_tokens: 0,
                    frozen_scanned_len: 0,
                },
                force_rescan: false,
                frozen_len: 0,
                steps_since_checkpoint: 1,
                new_fold_boundary: 0,
                tools_tokens: Some(10),
                tools: Vec::new(),
                messages: vec![mk_msg("user", "hi")],
                transient_prompt: None,
            },
        )
        .unwrap();
        assert!(rescanned.estimated_tokens < 100);
        assert_eq!(rescanned.next_cursor.scanned_len, 1);

        assert!(ranges_overlap(100, 16, 110, 8));
        assert!(!ranges_overlap(100, 16, 116, 8));
        assert!(!ranges_overlap(100, 0, 100, 8));
        assert_eq!(chip_eval(100, 16, 200, 16, 108, 8), ERR_INVALID_POINTER);
        assert_eq!(chip_eval(100, 16, 200, 16, 204, 8), ERR_INVALID_POINTER);
    }
}
