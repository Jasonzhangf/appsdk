//! Cold policy table and wire request/response types for `inference-budget-chip`.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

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
fn default_keep_recent() -> usize {
    20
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
