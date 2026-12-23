//! Unified `inference-hygiene-chip` (`appsdk-chip-wasm/v1`).
//! Absorbs zero-clone ownership-move 1:1 tool pairing (`sanitize_tool_call_pairing`),
//! configurable head/tail tool output pruning, and consecutive-failure spin breaking.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::alloc::{alloc, dealloc, Layout};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{self, Write};
use table_engine::find_rule;

pub const ABI_VERSION: u32 = 1;
pub const ERR_INVALID_POINTER: i64 = -1;
pub const ERR_INVALID_TABLE: i64 = -2;
pub const ERR_INVALID_INPUT: i64 = -3;
pub const ERR_OUTPUT_TOO_SMALL: i64 = -4;
pub const ERR_RULE_REFUSED: i64 = -5;

fn default_missing_tool_note() -> String {
    "[tool={name} ok=false] skipped or interrupted before tool output was recorded".to_string()
}
fn default_head_percent() -> usize {
    40
}
fn default_max_tool_chars() -> usize {
    24_000
}
fn default_omit_notice() -> String {
    "\n\n... [omitted {omitted} chars{spill}] ...\n\n".to_string()
}
fn default_spill_notice() -> String {
    "; saved at: {path}".to_string()
}
fn default_spin_reason() -> String {
    "tool `{tool}` failed {count} consecutive times; runaway spin breaker tripped".to_string()
}

/// Cold read-only policy table supplied by caller and resident in WASM linear memory.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct HygienePolicyTable {
    #[serde(default = "default_missing_tool_note")]
    pub missing_tool_note_template: String,
    #[serde(default = "default_head_percent")]
    pub head_percent: usize,
    #[serde(default = "default_max_tool_chars")]
    pub max_tool_chars: usize,
    #[serde(default = "default_omit_notice")]
    pub omit_notice_template: String,
    #[serde(default = "default_spill_notice")]
    pub spill_notice_template: String,
    #[serde(default)]
    pub spin_failure_threshold: u8,
    #[serde(default = "default_spin_reason")]
    pub spin_reason_template: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HygieneRole {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HygieneToolCall {
    pub call_id: String,
    pub name: String,
    #[serde(default)]
    pub arguments: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HygieneMessage {
    pub role: HygieneRole,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub tool_calls: Vec<HygieneToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolBatchItem {
    pub index: usize,
    pub call_id: String,
    pub name: String,
    pub ok: bool,
    pub output: String,
    #[serde(default)]
    pub duration_ms: u128,
    #[serde(default)]
    pub spill_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct HygieneRequest {
    pub op: String,
    #[serde(default)]
    pub messages: Vec<HygieneMessage>,
    #[serde(default)]
    pub drop_call_ids: Vec<String>,
    #[serde(default)]
    pub items: Vec<ToolBatchItem>,
    #[serde(default)]
    pub prev_failed_tool: Option<String>,
    #[serde(default)]
    pub prev_consecutive_failures: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizePairingOutput {
    pub messages: Vec<HygieneMessage>,
    pub synthesized_pairs: usize,
    pub dropped_orphans: usize,
    pub dropped_failed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReduceToolBatchOutput {
    pub paired_messages: Vec<HygieneMessage>,
    pub trace_labels: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_failed_tool: Option<String>,
    pub consecutive_failures: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runaway_spin_reason: Option<String>,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum HygieneOutput {
    Sanitized(SanitizePairingOutput),
    Reduced(ReduceToolBatchOutput),
}

pub fn has_unpaired_tool_calls(messages: &[HygieneMessage]) -> bool {
    let mut i = 0usize;
    while i < messages.len() {
        let m = &messages[i];
        if m.role == HygieneRole::Assistant && !m.tool_calls.is_empty() {
            let mut expected = HashSet::<&str>::new();
            for tc in &m.tool_calls {
                let cid = tc.call_id.trim();
                if cid.is_empty() || !expected.insert(cid) {
                    return true;
                }
            }
            let mut j = i + 1;
            let mut answered = HashSet::<&str>::new();
            while j < messages.len() && messages[j].role == HygieneRole::Tool {
                if let Some(cid) = messages[j]
                    .tool_call_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if !expected.contains(cid) || answered.contains(cid) {
                        return true;
                    }
                    answered.insert(cid);
                } else {
                    return true;
                }
                j += 1;
            }
            if expected.iter().any(|cid| !answered.contains(cid)) {
                return true;
            }
            i = j;
            continue;
        }
        if m.role == HygieneRole::Tool {
            return true;
        }
        i += 1;
    }
    false
}

pub fn drop_failed_tool_calls(
    messages: &mut Vec<HygieneMessage>,
    failed_call_ids: &HashSet<&str>,
) -> usize {
    if failed_call_ids.is_empty() {
        return 0;
    }
    let before = messages.len();
    let drained = std::mem::take(messages);
    let mut kept = Vec::with_capacity(drained.len());
    for mut msg in drained {
        match msg.role {
            HygieneRole::Tool => {
                if msg
                    .tool_call_id
                    .as_deref()
                    .is_some_and(|cid| failed_call_ids.contains(cid))
                {
                    continue;
                }
                kept.push(msg);
            }
            HygieneRole::Assistant => {
                if !msg.tool_calls.is_empty() {
                    let had = msg.tool_calls.len();
                    msg.tool_calls
                        .retain(|tc| !failed_call_ids.contains(tc.call_id.as_str()));
                    if had > 0 && msg.tool_calls.is_empty() && msg.content.trim().is_empty() {
                        continue;
                    }
                }
                kept.push(msg);
            }
            _ => kept.push(msg),
        }
    }
    *messages = kept;
    before.saturating_sub(messages.len())
}

/// Ownership-move 1:1 pairing repair (zero cloning of retained messages).
pub fn sanitize_tool_call_pairing(
    messages: &mut Vec<HygieneMessage>,
    missing_note_template: &str,
) -> (usize, usize) {
    if !has_unpaired_tool_calls(messages) {
        return (0, 0);
    }
    let drained = std::mem::take(messages);
    let mut out = Vec::with_capacity(drained.len() + 4);
    let mut synthesized = 0usize;
    let mut dropped = 0usize;
    let mut iter = drained.into_iter().peekable();

    while let Some(mut msg) = iter.next() {
        if msg.role == HygieneRole::Assistant && !msg.tool_calls.is_empty() {
            let mut unique_ids = HashSet::<String>::new();
            msg.tool_calls.retain_mut(|tc| {
                let trimmed = tc.call_id.trim();
                if trimmed.is_empty() {
                    return false;
                }
                if trimmed.len() != tc.call_id.len() {
                    tc.call_id = trimmed.to_string();
                }
                unique_ids.insert(tc.call_id.clone())
            });

            let mut provided = HashMap::<String, HygieneMessage>::new();
            while iter
                .peek()
                .is_some_and(|n| n.role == HygieneRole::Tool)
            {
                let mut tool_msg = iter.next().expect("peeked Tool");
                if let Some(cid) = tool_msg
                    .tool_call_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let key = cid.to_string();
                    if unique_ids.contains(&key) && !provided.contains_key(&key) {
                        tool_msg.tool_call_id = Some(key.clone());
                        provided.insert(key, tool_msg);
                        continue;
                    }
                }
                dropped += 1;
            }

            if msg.tool_calls.is_empty() && msg.content.trim().is_empty() {
                continue;
            }

            let mut ordered_tools = Vec::with_capacity(msg.tool_calls.len());
            for tc in &msg.tool_calls {
                if let Some(tool_msg) = provided.remove(tc.call_id.as_str()) {
                    ordered_tools.push(tool_msg);
                } else {
                    synthesized += 1;
                    ordered_tools.push(HygieneMessage {
                        role: HygieneRole::Tool,
                        content: missing_note_template.replace("{name}", &tc.name),
                        tool_calls: Vec::new(),
                        tool_call_id: Some(tc.call_id.clone()),
                    });
                }
            }
            out.push(msg);
            out.append(&mut ordered_tools);
        } else if msg.role == HygieneRole::Tool {
            dropped += 1;
        } else {
            out.push(msg);
        }
    }

    *messages = out;
    (synthesized, dropped)
}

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
    let head_len = (((policy.max_tool_chars as u128) * (policy.head_percent as u128)) / 100)
        as usize;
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

struct OpRouteRow {
    op: &'static str,
    run: fn(&HygienePolicyTable, HygieneRequest) -> Result<HygieneOutput, i64>,
}

// @table:decisions object=HygieneOp module=inference_hygiene_chip kind=dispatch
const OP_ROUTES: &[OpRouteRow] = &[
    OpRouteRow {
        op: "sanitize_pairing",
        run: run_sanitize_pairing,
    },
    OpRouteRow {
        op: "reduce_tool_batch",
        run: run_reduce_tool_batch,
    },
];

pub fn evaluate_hygiene(
    policy: &HygienePolicyTable,
    req: HygieneRequest,
) -> Result<HygieneOutput, i64> {
    if !(1..=99).contains(&policy.head_percent) || policy.max_tool_chars < 64 {
        return Err(ERR_INVALID_TABLE);
    }
    let route = find_rule(OP_ROUTES, |r| r.op == req.op.as_str())
        .map_err(|_| ERR_INVALID_TABLE)?
        .ok_or(ERR_RULE_REFUSED)?;
    (route.run)(policy, req)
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
    let Ok(policy) = serde_json::from_slice::<HygienePolicyTable>(table) else {
        return ERR_INVALID_TABLE;
    };
    let Ok(req) = serde_json::from_slice::<HygieneRequest>(input) else {
        return ERR_INVALID_INPUT;
    };
    let output = match evaluate_hygiene(&policy, req) {
        Ok(o) => o,
        Err(code) => return code,
    };
    let mut counter = ByteCounter(0);
    if serde_json::to_writer(&mut counter, &output).is_err() {
        return ERR_RULE_REFUSED;
    }
    if counter.0 > out.len() {
        return ERR_OUTPUT_TOO_SMALL;
    }
    let mut writer = SliceWriter { buf: out, pos: 0 };
    if serde_json::to_writer(&mut writer, &output).is_err() {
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

    #[test]
    fn pairing_repair_synthesizes_missing_and_drops_orphans() {
        let policy = serde_json::json!({
            "missing_tool_note_template": "missing:{name}"
        });
        let req = serde_json::json!({
            "op": "sanitize_pairing",
            "messages": [
                { "role": "tool", "toolCallId": "orphan", "content": "x" },
                { "role": "assistant", "content": "", "toolCalls": [{ "callId": "c1", "name": "fs.read" }] }
            ]
        });
        let mut out = vec![0u8; 8192];
        let n = eval_bytes(
            policy.to_string().as_bytes(),
            req.to_string().as_bytes(),
            &mut out,
        );
        assert!(n > 0);
        let parsed: SanitizePairingOutput = serde_json::from_slice(&out[..n as usize]).unwrap();
        assert_eq!(parsed.synthesized_pairs, 1);
        assert_eq!(parsed.dropped_orphans, 1);
        assert_eq!(parsed.messages[1].content, "missing:fs.read");
    }

    #[test]
    fn reduce_tool_batch_prunes_head_tail_and_trips_spin_breaker() {
        let policy = serde_json::json!({
            "head_percent": 50,
            "max_tool_chars": 64,
            "omit_notice_template": "...({omitted}{spill})...",
            "spill_notice_template": "@{path}",
            "spin_failure_threshold": 2,
            "spin_reason_template": "spin:{tool}:{count}"
        });
        let long_out = "A".repeat(40) + &"B".repeat(40);
        let req = serde_json::json!({
            "op": "reduce_tool_batch",
            "prev_failed_tool": "shell.exec",
            "prev_consecutive_failures": 1,
            "items": [{
                "index": 0,
                "callId": "c1",
                "name": "shell.exec",
                "ok": false,
                "output": long_out,
                "durationMs": 12,
                "spillPath": "/tmp/s.log"
            }]
        });
        let mut out = vec![0u8; 8192];
        let n = eval_bytes(
            policy.to_string().as_bytes(),
            req.to_string().as_bytes(),
            &mut out,
        );
        assert!(n > 0);
        let parsed: ReduceToolBatchOutput = serde_json::from_slice(&out[..n as usize]).unwrap();
        assert_eq!(parsed.consecutive_failures, 2);
        assert_eq!(parsed.runaway_spin_reason.as_deref(), Some("spin:shell.exec:2"));
        assert!(parsed.paired_messages[0].content.contains("...(16@/tmp/s.log)..."));
    }

    #[test]
    fn trims_call_ids_drops_empty_invalid_assistant_and_avoids_prune_overflow() {
        let mut msgs = vec![
            HygieneMessage {
                role: HygieneRole::Assistant,
                content: " ".into(),
                tool_calls: vec![HygieneToolCall {
                    call_id: "   ".into(),
                    name: "bad".into(),
                    arguments: BTreeMap::new(),
                }],
                tool_call_id: None,
            },
            HygieneMessage {
                role: HygieneRole::Assistant,
                content: "".into(),
                tool_calls: vec![HygieneToolCall {
                    call_id: " c1 ".into(),
                    name: "fs.read".into(),
                    arguments: BTreeMap::new(),
                }],
                tool_call_id: None,
            },
            HygieneMessage {
                role: HygieneRole::Tool,
                content: "ok".into(),
                tool_calls: Vec::new(),
                tool_call_id: Some("c1 ".into()),
            },
        ];
        assert!(has_unpaired_tool_calls(&msgs));
        let (synth, dropped) = sanitize_tool_call_pairing(&mut msgs, "missing:{name}");
        assert_eq!((synth, dropped), (0, 0));
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].tool_calls[0].call_id, "c1");
        assert_eq!(msgs[1].tool_call_id.as_deref(), Some("c1"));
        assert!(!has_unpaired_tool_calls(&msgs));

        let huge_policy = HygienePolicyTable {
            missing_tool_note_template: "missing:{name}".into(),
            head_percent: 50,
            max_tool_chars: usize::MAX,
            omit_notice_template: "...".into(),
            spill_notice_template: "".into(),
            spin_failure_threshold: 0,
            spin_reason_template: "".into(),
        };
        let out = prune_tool_result_head_tail(&huge_policy, "t", true, 1, "short", None);
        assert!(out.ends_with("\nshort"));
        assert_eq!(chip_eval(100, 16, 200, 16, 108, 8), ERR_INVALID_POINTER);
    }
}
