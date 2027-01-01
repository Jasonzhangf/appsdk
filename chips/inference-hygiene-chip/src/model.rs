//! Cold policy table and request/response types for `inference-hygiene-chip`.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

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
