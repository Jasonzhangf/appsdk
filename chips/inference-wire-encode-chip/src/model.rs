//! Cold policy table, wire request types, and tool wire-name mapping.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;

fn default_max_tokens() -> u64 {
    4096
}
fn default_anthropic_version() -> String {
    "2023-06-01".to_string()
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WireProtocol {
    Anthropic,
    Responses,
    CodexResponses,
    #[serde(rename = "openai-chat")]
    OpenAiChat,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct ThinkingBudgetRule {
    pub effort: String,
    pub budget_tokens: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct ReasoningEffortRule {
    pub effort: String,
    pub standard_wire: Option<String>,
    pub xhigh_wire: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct ModelPatternRule {
    pub contains_any: Vec<String>,
    pub enabled: bool,
    #[serde(default)]
    pub supports_xhigh: bool,
}

/// Cold read-only policy table supplied by caller and resident in WASM linear memory.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct WireEncodePolicyTable {
    pub protocol: WireProtocol,
    #[serde(default)]
    pub default_base_url: String,
    #[serde(default)]
    pub default_instructions: String,
    #[serde(default = "default_max_tokens")]
    pub default_max_tokens: u64,
    #[serde(default = "default_anthropic_version")]
    pub anthropic_version: String,
    #[serde(default)]
    pub static_headers: Vec<(String, String)>,
    #[serde(default)]
    pub session_header_names: Vec<String>,
    #[serde(default)]
    pub sticky_turn_state_header: Option<String>,
    #[serde(default)]
    pub system_split_markers: Vec<String>,
    #[serde(default)]
    pub volatile_prefix_markers: Vec<String>,
    #[serde(default)]
    pub ephemeral_tail_markers: Vec<String>,
    #[serde(default)]
    pub anthropic_thinking_budgets: Vec<ThinkingBudgetRule>,
    #[serde(default)]
    pub anthropic_thinking_model_patterns: Vec<ModelPatternRule>,
    #[serde(default)]
    pub responses_reasoning_rules: Vec<ReasoningEffortRule>,
    #[serde(default)]
    pub responses_reasoning_model_patterns: Vec<ModelPatternRule>,
    #[serde(default = "default_true")]
    pub encode_wire_tool_names: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WireRole {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct WireImage {
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub data_url: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct WireToolCall {
    pub call_id: String,
    pub name: String,
    #[serde(default)]
    pub arguments: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct WireMessage {
    pub role: WireRole,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub images: Vec<WireImage>,
    #[serde(default)]
    pub tool_calls: Vec<WireToolCall>,
    #[serde(default)]
    pub tool_call_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct WireToolDef {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub parameters: Value,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct StaticPrefixInput {
    #[serde(default)]
    pub global_text: String,
    #[serde(default)]
    pub scope_text: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct WireEncodeRequest {
    #[serde(default)]
    pub base_url: String,
    pub model: String,
    #[serde(default = "default_true")]
    pub stream: bool,
    #[serde(default)]
    pub max_tokens: u64,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub static_prefix: Option<StaticPrefixInput>,
    #[serde(default)]
    pub messages: Vec<WireMessage>,
    #[serde(default)]
    pub tools: Vec<WireToolDef>,
    #[serde(default)]
    pub transient_nudge: Option<String>,
    #[serde(default)]
    pub cache_key: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub previous_response_id: Option<String>,
    #[serde(default)]
    pub turn_state: Option<String>,
    #[serde(default)]
    pub instructions: Option<String>,
    #[serde(default)]
    pub extra_headers: BTreeMap<String, String>,
    #[serde(default)]
    pub extra_params: Option<Value>,
}

pub fn encode_wire_tool_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else if ch == '.' {
            out.push_str("__");
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "tool".to_string()
    } else {
        out
    }
}

pub(crate) fn wire_tool_name<'a>(name: &'a str, encode: bool) -> Cow<'a, str> {
    if encode {
        Cow::Owned(encode_wire_tool_name(name))
    } else {
        Cow::Borrowed(name)
    }
}

pub fn build_wire_tool_name_map(
    tools: &[WireToolDef],
    messages: &[WireMessage],
    encode_names: bool,
) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut reg = |orig: &str| {
        if orig.is_empty() {
            return;
        }
        map.entry(orig.to_string())
            .or_insert_with(|| orig.to_string());
        if encode_names {
            let encoded = encode_wire_tool_name(orig);
            map.entry(encoded).or_insert_with(|| orig.to_string());
            if orig.contains('.') {
                map.entry(orig.replace('.', "_"))
                    .or_insert_with(|| orig.to_string());
            }
        }
    };
    for t in tools {
        reg(&t.name);
    }
    for m in messages {
        for c in &m.tool_calls {
            reg(&c.name);
        }
    }
    map
}
