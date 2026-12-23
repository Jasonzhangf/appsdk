//! Unified `inference-wire-encode-chip` (`appsdk-chip-wasm/v1`).
//! Absorbs zero-DOM streaming encoders (`FmtWriteAdapter`), 4-breakpoint Anthropic KV cache
//! planning, table-driven URL normalization, and tool wire-name mapping. Zero host imports.

use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;
use std::alloc::{alloc, dealloc, Layout};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Write};
use table_engine::find_rule;

pub const ABI_VERSION: u32 = 1;
pub const ERR_INVALID_POINTER: i64 = -1;
pub const ERR_INVALID_TABLE: i64 = -2;
pub const ERR_INVALID_INPUT: i64 = -3;
pub const ERR_OUTPUT_TOO_SMALL: i64 = -4;
pub const ERR_RULE_REFUSED: i64 = -5;

const MAX_ANTHROPIC_BREAKPOINTS: usize = 4;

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

fn wire_tool_name<'a>(name: &'a str, encode: bool) -> Cow<'a, str> {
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
        map.entry(orig.to_string()).or_insert_with(|| orig.to_string());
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

#[derive(Clone, Copy)]
enum BasePathKind {
    Keep,
    Versioned,
    Api,
}

struct BasePathRow {
    matches: fn(&str) -> bool,
    kind: BasePathKind,
}

// @table:decisions object=WireUrl module=inference_wire_encode_chip kind=anthropic_base_path
const ANTHROPIC_BASE_PATH_TABLE: &[BasePathRow] = &[
    BasePathRow {
        matches: |b| b.ends_with("/messages"),
        kind: BasePathKind::Keep,
    },
    BasePathRow {
        matches: |b| !b.ends_with("/messages") && b.ends_with("/v1"),
        kind: BasePathKind::Versioned,
    },
    BasePathRow {
        matches: |b| !b.ends_with("/messages") && !b.ends_with("/v1"),
        kind: BasePathKind::Api,
    },
];

// @table:decisions object=WireUrl module=inference_wire_encode_chip kind=responses_base_path
const RESPONSES_BASE_PATH_TABLE: &[BasePathRow] = &[
    BasePathRow {
        matches: |b| b.ends_with("/responses"),
        kind: BasePathKind::Keep,
    },
    BasePathRow {
        matches: |b| !b.ends_with("/responses") && b.ends_with("/v1"),
        kind: BasePathKind::Versioned,
    },
    BasePathRow {
        matches: |b| !b.ends_with("/responses") && !b.ends_with("/v1"),
        kind: BasePathKind::Api,
    },
];

// @table:decisions object=WireUrl module=inference_wire_encode_chip kind=codex_base_path
const CODEX_BASE_PATH_TABLE: &[BasePathRow] = &[
    BasePathRow {
        matches: |b| b.ends_with("/codex/responses"),
        kind: BasePathKind::Keep,
    },
    BasePathRow {
        matches: |b| !b.ends_with("/codex/responses") && b.ends_with("/codex"),
        kind: BasePathKind::Versioned,
    },
    BasePathRow {
        matches: |b| !b.ends_with("/codex/responses") && !b.ends_with("/codex"),
        kind: BasePathKind::Api,
    },
];

// @table:decisions object=WireUrl module=inference_wire_encode_chip kind=openai_chat_base_path
const OPENAI_CHAT_BASE_PATH_TABLE: &[BasePathRow] = &[
    BasePathRow {
        matches: |b| b.ends_with("/chat/completions"),
        kind: BasePathKind::Keep,
    },
    BasePathRow {
        matches: |b| !b.ends_with("/chat/completions") && b.ends_with("/v1"),
        kind: BasePathKind::Versioned,
    },
    BasePathRow {
        matches: |b| !b.ends_with("/chat/completions") && !b.ends_with("/v1"),
        kind: BasePathKind::Api,
    },
];

struct ProtocolSpecRow {
    protocol: WireProtocol,
    base_path_table: &'static [BasePathRow],
    versioned_suffix: &'static str,
    api_suffix: &'static str,
}

// @table:decisions object=ProtocolWire module=inference_wire_encode_chip kind=spec_lookup
const PROTOCOL_SPEC_TABLE: &[ProtocolSpecRow] = &[
    ProtocolSpecRow {
        protocol: WireProtocol::Anthropic,
        base_path_table: ANTHROPIC_BASE_PATH_TABLE,
        versioned_suffix: "/messages",
        api_suffix: "/v1/messages",
    },
    ProtocolSpecRow {
        protocol: WireProtocol::Responses,
        base_path_table: RESPONSES_BASE_PATH_TABLE,
        versioned_suffix: "/responses",
        api_suffix: "/v1/responses",
    },
    ProtocolSpecRow {
        protocol: WireProtocol::CodexResponses,
        base_path_table: CODEX_BASE_PATH_TABLE,
        versioned_suffix: "/responses",
        api_suffix: "/codex/responses",
    },
    ProtocolSpecRow {
        protocol: WireProtocol::OpenAiChat,
        base_path_table: OPENAI_CHAT_BASE_PATH_TABLE,
        versioned_suffix: "/chat/completions",
        api_suffix: "/v1/chat/completions",
    },
];

fn resolve_url(policy: &WireEncodePolicyTable, req_base: &str) -> Result<String, i64> {
    let raw = req_base.trim();
    let base = if raw.is_empty() {
        policy.default_base_url.trim()
    } else {
        raw
    };
    if base.is_empty() {
        return Err(ERR_RULE_REFUSED);
    }
    let normalized = base.trim_end_matches('/');
    let spec = find_rule(PROTOCOL_SPEC_TABLE, |r| r.protocol == policy.protocol)
        .map_err(|_| ERR_INVALID_TABLE)?
        .ok_or(ERR_INVALID_TABLE)?;
    let row = find_rule(spec.base_path_table, |r| (r.matches)(normalized))
        .map_err(|_| ERR_INVALID_TABLE)?
        .ok_or(ERR_INVALID_TABLE)?;
    Ok(match row.kind {
        BasePathKind::Keep => normalized.to_string(),
        BasePathKind::Versioned => format!("{normalized}{}", spec.versioned_suffix),
        BasePathKind::Api => format!("{normalized}{}", spec.api_suffix),
    })
}

fn contains_any_marker(text: &str, markers: &[String]) -> bool {
    markers
        .iter()
        .any(|m| !m.is_empty() && text.contains(m.as_str()))
}

fn resolve_anthropic_system_slices<'a>(
    policy: &WireEncodePolicyTable,
    req: &'a WireEncodeRequest,
) -> (Option<&'a str>, Option<&'a str>) {
    if let Some(sp) = req.static_prefix.as_ref() {
        let g = (!sp.global_text.trim().is_empty()).then_some(sp.global_text.as_str());
        let s = (!sp.scope_text.trim().is_empty()).then_some(sp.scope_text.as_str());
        match (g, s) {
            (Some(a), Some(b)) => return (Some(a), Some(b)),
            (Some(a), None) => return (Some(a), None),
            (None, Some(b)) => return (Some(b), None),
            (None, None) => {}
        }
    }
    let Some(sys) = req
        .messages
        .iter()
        .find(|m| m.role == WireRole::System && !m.content.trim().is_empty())
        .map(|m| m.content.as_str())
    else {
        return (None, None);
    };
    let split_idx = policy
        .system_split_markers
        .iter()
        .filter(|m| !m.is_empty())
        .filter_map(|m| sys.find(m.as_str()))
        .min();
    match split_idx {
        Some(idx) => {
            let g = sys[..idx].trim();
            let s = sys[idx..].trim_start_matches('\n');
            match ((!g.is_empty()).then_some(g), (!s.trim().is_empty()).then_some(s)) {
                (Some(a), Some(b)) => (Some(a), Some(b)),
                (Some(a), None) => (Some(a), None),
                (None, Some(b)) => (Some(b), None),
                (None, None) => (None, None),
            }
        }
        None => (Some(sys), None),
    }
}

fn msg_has_cacheable_content(msg: &WireMessage) -> bool {
    match msg.role {
        WireRole::System => false,
        WireRole::Tool => true,
        WireRole::Assistant => !msg.content.is_empty() || !msg.tool_calls.is_empty(),
        WireRole::User => {
            !msg.content.is_empty() || msg.images.iter().any(|img| !img.data_url.is_empty())
        }
    }
}

struct AnthropicCachePlan {
    system_block_count: u8,
    cache_tools_tail: bool,
    bp3_idx: Option<usize>,
    bp4_last_idx: Option<usize>,
    breakpoint_count: u8,
}

fn plan_anthropic_cache(
    policy: &WireEncodePolicyTable,
    req: &WireEncodeRequest,
) -> AnthropicCachePlan {
    let (s0, s1) = resolve_anthropic_system_slices(policy, req);
    let system_block_count = usize::from(s0.is_some()) + usize::from(s1.is_some());
    let cache_tools_tail = !req.tools.is_empty() && system_block_count <= 1;
    let mut remaining = MAX_ANTHROPIC_BREAKPOINTS
        .saturating_sub(system_block_count + usize::from(cache_tools_tail));

    let mut bp3_idx = None;
    if remaining > 0 {
        for (idx, m) in req.messages.iter().enumerate() {
            match m.role {
                WireRole::System => continue,
                WireRole::User => {
                    if contains_any_marker(&m.content, &policy.volatile_prefix_markers) {
                        break;
                    }
                    if msg_has_cacheable_content(m) {
                        bp3_idx = Some(idx);
                    }
                }
                WireRole::Assistant | WireRole::Tool => break,
            }
        }
        if bp3_idx.is_some() {
            remaining = remaining.saturating_sub(1);
        }
    }

    let mut bp4_last_idx = None;
    if remaining > 0 {
        for (idx, m) in req.messages.iter().enumerate().rev() {
            if m.role == WireRole::System
                || contains_any_marker(&m.content, &policy.ephemeral_tail_markers)
            {
                continue;
            }
            if bp3_idx.is_some_and(|a| idx <= a) {
                break;
            }
            if msg_has_cacheable_content(m) {
                bp4_last_idx = Some(idx);
            }
            break;
        }
    }

    let breakpoint_count = (system_block_count
        + usize::from(cache_tools_tail)
        + usize::from(bp3_idx.is_some())
        + usize::from(bp4_last_idx.is_some())) as u8;

    AnthropicCachePlan {
        system_block_count: system_block_count as u8,
        cache_tools_tail,
        bp3_idx,
        bp4_last_idx,
        breakpoint_count,
    }
}

fn match_model_pattern<'a>(
    model: &str,
    patterns: &'a [ModelPatternRule],
) -> Option<&'a ModelPatternRule> {
    let lower = model.trim().to_ascii_lowercase();
    let stride = std::mem::size_of::<ModelPatternRule>();
    let base = patterns.as_ptr() as usize;
    let mut selected = table_engine::decide(
        patterns,
        table_engine::Mode::Ordered,
        |row| {
            row.contains_any
                .iter()
                .any(|pat| !pat.is_empty() && lower.contains(&pat.to_ascii_lowercase()))
        },
        |row| {
            let idx = if stride == 0 {
                0
            } else {
                ((row as *const ModelPatternRule as usize) - base) / stride
            };
            Ok(idx)
        },
    )
    .ok()?;
    selected.truncate(1);
    let idx = selected.pop()?;
    patterns.get(idx)
}

fn map_anthropic_thinking_budget(
    policy: &WireEncodePolicyTable,
    model: &str,
    effort: &str,
) -> Option<u64> {
    if !policy.anthropic_thinking_model_patterns.is_empty() {
        let matched = match_model_pattern(model, &policy.anthropic_thinking_model_patterns)?;
        if !matched.enabled {
            return None;
        }
    }
    let trimmed = effort.trim();
    find_rule(&policy.anthropic_thinking_budgets, |r| {
        r.effort.eq_ignore_ascii_case(trimmed)
    })
    .ok()
    .flatten()
    .and_then(|r| r.budget_tokens)
    .filter(|&b| b > 0)
}

fn map_responses_reasoning_effort<'a>(
    policy: &'a WireEncodePolicyTable,
    model: &str,
    effort: &str,
) -> Option<&'a str> {
    let supports_xhigh = if policy.responses_reasoning_model_patterns.is_empty() {
        policy.protocol == WireProtocol::CodexResponses
    } else {
        let matched = match_model_pattern(model, &policy.responses_reasoning_model_patterns)?;
        if !matched.enabled {
            return None;
        }
        matched.supports_xhigh
    };
    let trimmed = effort.trim();
    let row = find_rule(&policy.responses_reasoning_rules, |r| {
        r.effort.eq_ignore_ascii_case(trimmed)
    })
    .ok()
    .flatten()?;
    if supports_xhigh {
        row.xhigh_wire.as_deref()
    } else {
        row.standard_wire.as_deref()
    }
}

#[derive(Serialize)]
struct EphemeralCacheControl {
    #[serde(rename = "type")]
    kind: &'static str,
}

const EPHEMERAL_CACHE_CONTROL: EphemeralCacheControl = EphemeralCacheControl { kind: "ephemeral" };

struct ExtraObjectFields<'a> {
    extra: Option<&'a Value>,
    reserved: &'static [&'static str],
}

impl Serialize for ExtraObjectFields<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Some(Value::Object(map)) = self.extra else {
            return serializer.serialize_map(Some(0))?.end();
        };
        let mut ser = serializer.serialize_map(None)?;
        for (k, v) in map {
            if !self.reserved.contains(&k.as_str()) {
                ser.serialize_entry(k.as_str(), v)?;
            }
        }
        ser.end()
    }
}

// --- Zero-DOM Anthropic Serializers ---

#[derive(Serialize)]
struct AnthropicThinkingBlock {
    #[serde(rename = "type")]
    kind: &'static str,
    budget_tokens: u64,
}

#[derive(Serialize)]
struct AnthropicSystemBlock<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    text: &'a str,
    cache_control: &'static EphemeralCacheControl,
}

struct AnthropicSystemBlocks<'a> {
    first: Option<&'a str>,
    second: Option<&'a str>,
}

impl Serialize for AnthropicSystemBlocks<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let len = usize::from(self.first.is_some()) + usize::from(self.second.is_some());
        let mut seq = serializer.serialize_seq(Some(len))?;
        for text in [self.first, self.second].into_iter().flatten() {
            seq.serialize_element(&AnthropicSystemBlock {
                kind: "text",
                text,
                cache_control: &EPHEMERAL_CACHE_CONTROL,
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct AnthropicToolDef<'a> {
    name: Cow<'a, str>,
    description: &'a str,
    input_schema: &'a Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<&'static EphemeralCacheControl>,
}

struct AnthropicToolsSeq<'a> {
    tools: &'a [WireToolDef],
    cache_tail: bool,
    encode_names: bool,
}

impl Serialize for AnthropicToolsSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let last_idx = self.tools.len().saturating_sub(1);
        let mut seq = serializer.serialize_seq(Some(self.tools.len()))?;
        for (idx, t) in self.tools.iter().enumerate() {
            seq.serialize_element(&AnthropicToolDef {
                name: wire_tool_name(&t.name, self.encode_names),
                description: &t.description,
                input_schema: &t.parameters,
                cache_control: (self.cache_tail && idx == last_idx)
                    .then_some(&EPHEMERAL_CACHE_CONTROL),
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct AnthropicTextBlock<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<&'static EphemeralCacheControl>,
}

#[derive(Serialize)]
struct AnthropicImageSource<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    media_type: &'a str,
    data: &'a str,
}

#[derive(Serialize)]
struct AnthropicImageBlock<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    source: AnthropicImageSource<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<&'static EphemeralCacheControl>,
}

#[derive(Serialize)]
struct AnthropicToolUseBlock<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    id: &'a str,
    name: Cow<'a, str>,
    input: &'a BTreeMap<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<&'static EphemeralCacheControl>,
}

#[derive(Serialize)]
struct AnthropicToolResultBlock<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    tool_use_id: &'a str,
    content: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<&'static EphemeralCacheControl>,
}

struct AnthropicToolResultsSeq<'a> {
    tools: &'a [WireMessage],
    cache_last: bool,
}

impl Serialize for AnthropicToolResultsSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let last_idx = self.tools.len().saturating_sub(1);
        let mut seq = serializer.serialize_seq(Some(self.tools.len()))?;
        for (idx, m) in self.tools.iter().enumerate() {
            seq.serialize_element(&AnthropicToolResultBlock {
                kind: "tool_result",
                tool_use_id: m.tool_call_id.as_deref().unwrap_or("tool"),
                content: &m.content,
                cache_control: (self.cache_last && idx == last_idx)
                    .then_some(&EPHEMERAL_CACHE_CONTROL),
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct AnthropicMergedToolUserMsg<'a> {
    role: &'static str,
    content: AnthropicToolResultsSeq<'a>,
}

struct AnthropicAssistantContent<'a> {
    text: &'a str,
    tool_calls: &'a [WireToolCall],
    cache_last: bool,
    encode_names: bool,
}

impl Serialize for AnthropicAssistantContent<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let has_text = !self.text.is_empty();
        let last_tc = self.tool_calls.len().saturating_sub(1);
        let mut seq =
            serializer.serialize_seq(Some(usize::from(has_text) + self.tool_calls.len()))?;
        if has_text {
            seq.serialize_element(&AnthropicTextBlock {
                kind: "text",
                text: self.text,
                cache_control: (self.cache_last && self.tool_calls.is_empty())
                    .then_some(&EPHEMERAL_CACHE_CONTROL),
            })?;
        }
        for (idx, tc) in self.tool_calls.iter().enumerate() {
            seq.serialize_element(&AnthropicToolUseBlock {
                kind: "tool_use",
                id: &tc.call_id,
                name: wire_tool_name(&tc.name, self.encode_names),
                input: &tc.arguments,
                cache_control: (self.cache_last && idx == last_tc)
                    .then_some(&EPHEMERAL_CACHE_CONTROL),
            })?;
        }
        seq.end()
    }
}

struct AnthropicVisionContent<'a> {
    images: &'a [WireImage],
    text: &'a str,
    cache_last: bool,
}

impl Serialize for AnthropicVisionContent<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let imgs = self.images.iter().filter(|i| !i.data_url.is_empty()).count();
        let has_text = !self.text.is_empty();
        let mut seq = serializer.serialize_seq(Some(imgs + usize::from(has_text)))?;
        let mut emitted = 0usize;
        for img in self.images {
            if img.data_url.is_empty() {
                continue;
            }
            emitted += 1;
            let data = img
                .data_url
                .split_once(',')
                .map(|(_, b)| b)
                .unwrap_or(img.data_url.as_str());
            let media_type = if img.mime_type.is_empty() {
                "image/png"
            } else {
                img.mime_type.as_str()
            };
            seq.serialize_element(&AnthropicImageBlock {
                kind: "image",
                source: AnthropicImageSource {
                    kind: "base64",
                    media_type,
                    data,
                },
                cache_control: (self.cache_last && !has_text && emitted == imgs)
                    .then_some(&EPHEMERAL_CACHE_CONTROL),
            })?;
        }
        if has_text {
            seq.serialize_element(&AnthropicTextBlock {
                kind: "text",
                text: self.text,
                cache_control: self.cache_last.then_some(&EPHEMERAL_CACHE_CONTROL),
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct AnthropicPlainMsg<'a> {
    role: &'static str,
    content: &'a str,
}

#[derive(Serialize)]
struct AnthropicCachedTextArrayMsg<'a> {
    role: &'static str,
    content: [AnthropicTextBlock<'a>; 1],
}

#[derive(Serialize)]
struct AnthropicAssistantBlocksMsg<'a> {
    role: &'static str,
    content: AnthropicAssistantContent<'a>,
}

#[derive(Serialize)]
struct AnthropicVisionMsg<'a> {
    role: &'static str,
    content: AnthropicVisionContent<'a>,
}

struct AnthropicMessagesSeq<'a> {
    messages: &'a [WireMessage],
    transient_nudge: Option<&'a str>,
    bp3_idx: Option<usize>,
    bp4_last_idx: Option<usize>,
    encode_names: bool,
}

impl Serialize for AnthropicMessagesSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(None)?;
        let mut i = 0usize;
        while i < self.messages.len() {
            let msg = &self.messages[i];
            match msg.role {
                WireRole::System => {
                    i += 1;
                }
                WireRole::Tool => {
                    let start = i;
                    while i < self.messages.len() && self.messages[i].role == WireRole::Tool {
                        i += 1;
                    }
                    let cache_last = self.bp4_last_idx.is_some_and(|bp| bp >= start && bp < i);
                    seq.serialize_element(&AnthropicMergedToolUserMsg {
                        role: "user",
                        content: AnthropicToolResultsSeq {
                            tools: &self.messages[start..i],
                            cache_last,
                        },
                    })?;
                }
                WireRole::Assistant if !msg.tool_calls.is_empty() => {
                    let cache_last = self.bp3_idx == Some(i) || self.bp4_last_idx == Some(i);
                    seq.serialize_element(&AnthropicAssistantBlocksMsg {
                        role: "assistant",
                        content: AnthropicAssistantContent {
                            text: &msg.content,
                            tool_calls: &msg.tool_calls,
                            cache_last,
                            encode_names: self.encode_names,
                        },
                    })?;
                    i += 1;
                }
                WireRole::User if msg.images.iter().any(|img| !img.data_url.is_empty()) => {
                    let cache_last = self.bp3_idx == Some(i) || self.bp4_last_idx == Some(i);
                    seq.serialize_element(&AnthropicVisionMsg {
                        role: "user",
                        content: AnthropicVisionContent {
                            images: &msg.images,
                            text: &msg.content,
                            cache_last,
                        },
                    })?;
                    i += 1;
                }
                role => {
                    let role_str = match role {
                        WireRole::Assistant => "assistant",
                        WireRole::User | WireRole::System | WireRole::Tool => "user",
                    };
                    let cache = self.bp3_idx == Some(i) || self.bp4_last_idx == Some(i);
                    if cache && !msg.content.is_empty() {
                        seq.serialize_element(&AnthropicCachedTextArrayMsg {
                            role: role_str,
                            content: [AnthropicTextBlock {
                                kind: "text",
                                text: &msg.content,
                                cache_control: Some(&EPHEMERAL_CACHE_CONTROL),
                            }],
                        })?;
                    } else {
                        seq.serialize_element(&AnthropicPlainMsg {
                            role: role_str,
                            content: &msg.content,
                        })?;
                    }
                    i += 1;
                }
            }
        }
        if let Some(nudge) = self.transient_nudge.filter(|s| !s.is_empty()) {
            seq.serialize_element(&AnthropicPlainMsg {
                role: "user",
                content: nudge,
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct AnthropicPayload<'a> {
    model: &'a str,
    max_tokens: u64,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<AnthropicSystemBlocks<'a>>,
    messages: AnthropicMessagesSeq<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<AnthropicToolsSeq<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking: Option<AnthropicThinkingBlock>,
    #[serde(flatten)]
    extra: ExtraObjectFields<'a>,
}

const ANTHROPIC_RESERVED_KEYS: &[&str] = &[
    "model",
    "max_tokens",
    "stream",
    "system",
    "messages",
    "tools",
    "thinking",
];

// --- Zero-DOM Responses / Codex Serializers ---

struct FmtWriteAdapter<'a, 'b> {
    fmt: &'a mut fmt::Formatter<'b>,
    pending: [u8; 4],
    pending_len: usize,
}

impl<'a, 'b> FmtWriteAdapter<'a, 'b> {
    fn new(fmt: &'a mut fmt::Formatter<'b>) -> Self {
        Self {
            fmt,
            pending: [0; 4],
            pending_len: 0,
        }
    }
    fn push_str(&mut self, s: &str) -> io::Result<()> {
        self.fmt
            .write_str(s)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e))
    }
}

impl Write for FmtWriteAdapter<'_, '_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut slice = buf;
        if self.pending_len > 0 {
            while self.pending_len < 4 && !slice.is_empty() {
                self.pending[self.pending_len] = slice[0];
                self.pending_len += 1;
                slice = &slice[1..];
                if let Ok(s) = std::str::from_utf8(&self.pending[..self.pending_len]) {
                    self.fmt
                        .write_str(s)
                        .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;
                    self.pending_len = 0;
                    break;
                }
            }
            if self.pending_len == 4 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid UTF-8"));
            }
        }
        match std::str::from_utf8(slice) {
            Ok(s) => self.push_str(s)?,
            Err(err) => {
                let valid = err.valid_up_to();
                if valid > 0 {
                    let s = std::str::from_utf8(&slice[..valid])
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                    self.push_str(s)?;
                }
                let rem = &slice[valid..];
                if err.error_len().is_some() || rem.len() >= 4 {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid UTF-8"));
                }
                self.pending[..rem.len()].copy_from_slice(rem);
                self.pending_len = rem.len();
            }
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct JsonDisplayMap<'a>(&'a BTreeMap<String, Value>);
impl fmt::Display for JsonDisplayMap<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut adapter = FmtWriteAdapter::new(f);
        serde_json::to_writer(&mut adapter, self.0).map_err(|_| fmt::Error)?;
        if adapter.pending_len != 0 {
            return Err(fmt::Error);
        }
        Ok(())
    }
}

struct JsonStringifiedMap<'a>(&'a BTreeMap<String, Value>);
impl Serialize for JsonStringifiedMap<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&JsonDisplayMap(self.0))
    }
}

#[derive(Serialize)]
struct ResponsesRoleTextItem<'a> {
    role: &'static str,
    content: &'a str,
}

#[derive(Serialize)]
struct ResponsesInputTextPart<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    text: &'a str,
}

#[derive(Serialize)]
struct ResponsesInputImagePart<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    image_url: &'a str,
}

struct ResponsesVisionParts<'a> {
    text: &'a str,
    images: &'a [WireImage],
}

impl Serialize for ResponsesVisionParts<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let has_text = !self.text.is_empty();
        let imgs = self.images.iter().filter(|i| !i.data_url.is_empty()).count();
        let mut seq = serializer.serialize_seq(Some(usize::from(has_text) + imgs))?;
        if has_text {
            seq.serialize_element(&ResponsesInputTextPart {
                kind: "input_text",
                text: self.text,
            })?;
        }
        for img in self.images {
            if !img.data_url.is_empty() {
                seq.serialize_element(&ResponsesInputImagePart {
                    kind: "input_image",
                    image_url: &img.data_url,
                })?;
            }
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct ResponsesVisionItem<'a> {
    role: &'static str,
    content: ResponsesVisionParts<'a>,
}

#[derive(Serialize)]
struct ResponsesFunctionCallItem<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    call_id: &'a str,
    name: Cow<'a, str>,
    arguments: JsonStringifiedMap<'a>,
}

#[derive(Serialize)]
struct ResponsesFunctionCallOutputItem<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    call_id: &'a str,
    output: &'a str,
}

struct ResponsesInputSeq<'a> {
    static_prefix: Option<&'a str>,
    messages: &'a [WireMessage],
    transient_nudge: Option<&'a str>,
    encode_names: bool,
}

impl Serialize for ResponsesInputSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(None)?;
        if let Some(sp) = self.static_prefix.filter(|s| !s.trim().is_empty()) {
            let already = self
                .messages
                .first()
                .is_some_and(|f| f.role == WireRole::System && f.content == sp);
            if !already {
                seq.serialize_element(&ResponsesRoleTextItem {
                    role: "developer",
                    content: sp,
                })?;
            }
        }
        for m in self.messages {
            match m.role {
                WireRole::Tool => {
                    seq.serialize_element(&ResponsesFunctionCallOutputItem {
                        kind: "function_call_output",
                        call_id: m.tool_call_id.as_deref().unwrap_or(""),
                        output: &m.content,
                    })?;
                }
                WireRole::Assistant if !m.tool_calls.is_empty() => {
                    if !m.content.is_empty() {
                        seq.serialize_element(&ResponsesRoleTextItem {
                            role: "assistant",
                            content: &m.content,
                        })?;
                    }
                    for tc in &m.tool_calls {
                        seq.serialize_element(&ResponsesFunctionCallItem {
                            kind: "function_call",
                            call_id: &tc.call_id,
                            name: wire_tool_name(&tc.name, self.encode_names),
                            arguments: JsonStringifiedMap(&tc.arguments),
                        })?;
                    }
                }
                WireRole::User if m.images.iter().any(|img| !img.data_url.is_empty()) => {
                    seq.serialize_element(&ResponsesVisionItem {
                        role: "user",
                        content: ResponsesVisionParts {
                            text: &m.content,
                            images: &m.images,
                        },
                    })?;
                }
                role => {
                    let role_str = match role {
                        WireRole::System => "developer",
                        WireRole::User | WireRole::Tool => "user",
                        WireRole::Assistant => "assistant",
                    };
                    seq.serialize_element(&ResponsesRoleTextItem {
                        role: role_str,
                        content: &m.content,
                    })?;
                }
            }
        }
        if let Some(nudge) = self.transient_nudge.filter(|s| !s.is_empty()) {
            seq.serialize_element(&ResponsesRoleTextItem {
                role: "user",
                content: nudge,
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct ResponsesReasoning<'a> {
    effort: &'a str,
}

#[derive(Serialize)]
struct ResponsesToolDef<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    name: Cow<'a, str>,
    description: &'a str,
    parameters: &'a Value,
}

struct ResponsesToolsSeq<'a> {
    tools: &'a [WireToolDef],
    encode_names: bool,
}

impl Serialize for ResponsesToolsSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.tools.len()))?;
        for t in self.tools {
            seq.serialize_element(&ResponsesToolDef {
                kind: "function",
                name: wire_tool_name(&t.name, self.encode_names),
                description: &t.description,
                parameters: &t.parameters,
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct ResponsesPayload<'a> {
    model: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    store: Option<bool>,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    instructions: Option<&'a str>,
    input: ResponsesInputSeq<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_choice: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parallel_tool_calls: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt_cache_key: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_response_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning: Option<ResponsesReasoning<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<ResponsesToolsSeq<'a>>,
    #[serde(flatten)]
    extra: ExtraObjectFields<'a>,
}

const RESPONSES_RESERVED_KEYS: &[&str] = &[
    "model",
    "store",
    "stream",
    "instructions",
    "input",
    "tool_choice",
    "parallel_tool_calls",
    "prompt_cache_key",
    "previous_response_id",
    "reasoning",
    "tools",
];

// --- Zero-DOM OpenAI Chat Completions Serializers ---

#[derive(Serialize)]
struct OpenAiChatStreamOptions {
    include_usage: bool,
}

#[derive(Serialize)]
struct OpenAiChatTextPart<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    text: &'a str,
}

#[derive(Serialize)]
struct OpenAiChatImageUrl<'a> {
    url: &'a str,
}

#[derive(Serialize)]
struct OpenAiChatImagePart<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    image_url: OpenAiChatImageUrl<'a>,
}

struct OpenAiChatVisionParts<'a> {
    text: &'a str,
    images: &'a [WireImage],
}

impl Serialize for OpenAiChatVisionParts<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let has_text = !self.text.is_empty();
        let imgs = self.images.iter().filter(|i| !i.data_url.is_empty()).count();
        let mut seq = serializer.serialize_seq(Some(usize::from(has_text) + imgs))?;
        if has_text {
            seq.serialize_element(&OpenAiChatTextPart {
                kind: "text",
                text: self.text,
            })?;
        }
        for img in self.images {
            if !img.data_url.is_empty() {
                seq.serialize_element(&OpenAiChatImagePart {
                    kind: "image_url",
                    image_url: OpenAiChatImageUrl { url: &img.data_url },
                })?;
            }
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct OpenAiChatVisionMsg<'a> {
    role: &'static str,
    content: OpenAiChatVisionParts<'a>,
}

#[derive(Serialize)]
struct OpenAiChatRoleTextMsg<'a> {
    role: &'static str,
    content: &'a str,
}

#[derive(Serialize)]
struct OpenAiChatToolMsg<'a> {
    role: &'static str,
    tool_call_id: &'a str,
    content: &'a str,
}

#[derive(Serialize)]
struct OpenAiChatFunctionCallBody<'a> {
    name: Cow<'a, str>,
    arguments: JsonStringifiedMap<'a>,
}

#[derive(Serialize)]
struct OpenAiChatToolCallItem<'a> {
    id: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    function: OpenAiChatFunctionCallBody<'a>,
}

struct OpenAiChatToolCallsSeq<'a> {
    calls: &'a [WireToolCall],
    encode_names: bool,
}

impl Serialize for OpenAiChatToolCallsSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.calls.len()))?;
        for tc in self.calls {
            seq.serialize_element(&OpenAiChatToolCallItem {
                id: &tc.call_id,
                kind: "function",
                function: OpenAiChatFunctionCallBody {
                    name: wire_tool_name(&tc.name, self.encode_names),
                    arguments: JsonStringifiedMap(&tc.arguments),
                },
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct OpenAiChatAssistantToolMsg<'a> {
    role: &'static str,
    content: Option<&'a str>,
    tool_calls: OpenAiChatToolCallsSeq<'a>,
}

struct OpenAiChatMessagesSeq<'a> {
    static_prefix: Option<&'a str>,
    messages: &'a [WireMessage],
    transient_nudge: Option<&'a str>,
    encode_names: bool,
}

impl Serialize for OpenAiChatMessagesSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(None)?;
        if let Some(sp) = self.static_prefix.filter(|s| !s.trim().is_empty()) {
            let already = self
                .messages
                .first()
                .is_some_and(|f| f.role == WireRole::System && f.content == sp);
            if !already {
                seq.serialize_element(&OpenAiChatRoleTextMsg {
                    role: "system",
                    content: sp,
                })?;
            }
        }
        for m in self.messages {
            match m.role {
                WireRole::System => {
                    seq.serialize_element(&OpenAiChatRoleTextMsg {
                        role: "system",
                        content: &m.content,
                    })?;
                }
                WireRole::User if m.images.iter().any(|img| !img.data_url.is_empty()) => {
                    seq.serialize_element(&OpenAiChatVisionMsg {
                        role: "user",
                        content: OpenAiChatVisionParts {
                            text: &m.content,
                            images: &m.images,
                        },
                    })?;
                }
                WireRole::Assistant if !m.tool_calls.is_empty() => {
                    seq.serialize_element(&OpenAiChatAssistantToolMsg {
                        role: "assistant",
                        content: (!m.content.is_empty()).then_some(m.content.as_str()),
                        tool_calls: OpenAiChatToolCallsSeq {
                            calls: &m.tool_calls,
                            encode_names: self.encode_names,
                        },
                    })?;
                }
                WireRole::Tool => {
                    seq.serialize_element(&OpenAiChatToolMsg {
                        role: "tool",
                        tool_call_id: m.tool_call_id.as_deref().unwrap_or(""),
                        content: &m.content,
                    })?;
                }
                role => {
                    let role_str = match role {
                        WireRole::System => "system",
                        WireRole::User | WireRole::Tool => "user",
                        WireRole::Assistant => "assistant",
                    };
                    seq.serialize_element(&OpenAiChatRoleTextMsg {
                        role: role_str,
                        content: &m.content,
                    })?;
                }
            }
        }
        if let Some(nudge) = self.transient_nudge.filter(|s| !s.is_empty()) {
            seq.serialize_element(&OpenAiChatRoleTextMsg {
                role: "user",
                content: nudge,
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct OpenAiChatFunctionDef<'a> {
    name: Cow<'a, str>,
    description: &'a str,
    parameters: &'a Value,
}

#[derive(Serialize)]
struct OpenAiChatToolDef<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    function: OpenAiChatFunctionDef<'a>,
}

struct OpenAiChatToolsSeq<'a> {
    tools: &'a [WireToolDef],
    encode_names: bool,
}

impl Serialize for OpenAiChatToolsSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.tools.len()))?;
        for t in self.tools {
            seq.serialize_element(&OpenAiChatToolDef {
                kind: "function",
                function: OpenAiChatFunctionDef {
                    name: wire_tool_name(&t.name, self.encode_names),
                    description: &t.description,
                    parameters: &t.parameters,
                },
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct OpenAiChatPayload<'a> {
    model: &'a str,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_options: Option<OpenAiChatStreamOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'a str>,
    messages: OpenAiChatMessagesSeq<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<OpenAiChatToolsSeq<'a>>,
    #[serde(flatten)]
    extra: ExtraObjectFields<'a>,
}

const OPENAI_CHAT_RESERVED_KEYS: &[&str] = &[
    "model",
    "stream",
    "stream_options",
    "max_tokens",
    "reasoning_effort",
    "messages",
    "tools",
];

#[derive(Serialize)]
struct EncodedWireEnvelope<'a, B: Serialize> {
    protocol: WireProtocol,
    url: String,
    headers: Vec<(String, String)>,
    body: B,
    stream: bool,
    wire_to_internal_tools: BTreeMap<String, String>,
    breakpoint_count: u8,
    system_block_count: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    _marker: Option<&'a str>,
}

fn push_header(headers: &mut Vec<(String, String)>, key: String, val: String) {
    if let Some((_, existing)) = headers
        .iter_mut()
        .find(|(k, _)| k.eq_ignore_ascii_case(&key))
    {
        *existing = val;
    } else {
        headers.push((key, val));
    }
}

fn build_headers(
    policy: &WireEncodePolicyTable,
    req: &WireEncodeRequest,
    effective_stream: bool,
) -> Vec<(String, String)> {
    let mut headers = vec![("content-type".to_string(), "application/json".to_string())];
    if policy.protocol == WireProtocol::Anthropic {
        push_header(
            &mut headers,
            "anthropic-version".to_string(),
            policy.anthropic_version.clone(),
        );
    }
    if effective_stream {
        push_header(
            &mut headers,
            "accept".to_string(),
            "text/event-stream".to_string(),
        );
    }
    for (k, v) in &policy.static_headers {
        push_header(&mut headers, k.clone(), v.clone());
    }
    if let Some(sid) = req
        .session_id
        .as_deref()
        .or(req.cache_key.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        for h in &policy.session_header_names {
            if !h.trim().is_empty() {
                push_header(&mut headers, h.clone(), sid.to_string());
            }
        }
        if let Some(ts_header) = policy
            .sticky_turn_state_header
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(ts_val) = req
                .turn_state
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if !req
                    .extra_headers
                    .keys()
                    .any(|k| k.eq_ignore_ascii_case(ts_header))
                {
                    push_header(&mut headers, ts_header.to_string(), ts_val.to_string());
                }
            }
        }
    }
    for (k, v) in &req.extra_headers {
        push_header(&mut headers, k.clone(), v.clone());
    }
    headers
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

fn serialize_fail_closed<T: Serialize>(value: &T, out: &mut [u8]) -> i64 {
    let mut counter = ByteCounter(0);
    if serde_json::to_writer(&mut counter, value).is_err() {
        return ERR_RULE_REFUSED;
    }
    if counter.0 > out.len() {
        return ERR_OUTPUT_TOO_SMALL;
    }
    let mut writer = SliceWriter { buf: out, pos: 0 };
    if serde_json::to_writer(&mut writer, value).is_err() {
        return ERR_OUTPUT_TOO_SMALL;
    }
    writer.pos as i64
}

pub fn eval_bytes(table: &[u8], input: &[u8], out: &mut [u8]) -> i64 {
    if table.is_empty() {
        return ERR_INVALID_TABLE;
    }
    if input.is_empty() {
        return ERR_INVALID_INPUT;
    }
    let Ok(policy) = serde_json::from_slice::<WireEncodePolicyTable>(table) else {
        return ERR_INVALID_TABLE;
    };
    let Ok(req) = serde_json::from_slice::<WireEncodeRequest>(input) else {
        return ERR_INVALID_INPUT;
    };
    if req.model.trim().is_empty() {
        return ERR_INVALID_INPUT;
    }
    let url = match resolve_url(&policy, &req.base_url) {
        Ok(u) => u,
        Err(code) => return code,
    };
    let wire_to_internal_tools =
        build_wire_tool_name_map(&req.tools, &req.messages, policy.encode_wire_tool_names);

    match policy.protocol {
        WireProtocol::Anthropic => {
            let cache = plan_anthropic_cache(&policy, &req);
            let headers = build_headers(&policy, &req, req.stream);
            let base_max = if req.max_tokens > 0 {
                req.max_tokens
            } else {
                policy.default_max_tokens.max(1)
            };
            let thinking = req
                .reasoning_effort
                .as_deref()
                .and_then(|eff| map_anthropic_thinking_budget(&policy, &req.model, eff))
                .map(|budget_tokens| AnthropicThinkingBlock {
                    kind: "enabled",
                    budget_tokens,
                });
            let max_tokens = match &thinking {
                Some(t) => base_max.max(t.budget_tokens.saturating_add(4096)),
                None => base_max,
            };
            let (sys0, sys1) = resolve_anthropic_system_slices(&policy, &req);
            let system = (sys0.is_some() || sys1.is_some()).then_some(AnthropicSystemBlocks {
                first: sys0,
                second: sys1,
            });
            let tools = (!req.tools.is_empty()).then_some(AnthropicToolsSeq {
                tools: &req.tools,
                cache_tail: cache.cache_tools_tail,
                encode_names: policy.encode_wire_tool_names,
            });
            let env = EncodedWireEnvelope {
                protocol: WireProtocol::Anthropic,
                url,
                headers,
                body: AnthropicPayload {
                    model: &req.model,
                    max_tokens,
                    stream: req.stream,
                    system,
                    messages: AnthropicMessagesSeq {
                        messages: &req.messages,
                        transient_nudge: req.transient_nudge.as_deref(),
                        bp3_idx: cache.bp3_idx,
                        bp4_last_idx: cache.bp4_last_idx,
                        encode_names: policy.encode_wire_tool_names,
                    },
                    tools,
                    thinking,
                    extra: ExtraObjectFields {
                        extra: req.extra_params.as_ref(),
                        reserved: ANTHROPIC_RESERVED_KEYS,
                    },
                },
                stream: req.stream,
                wire_to_internal_tools,
                breakpoint_count: cache.breakpoint_count,
                system_block_count: cache.system_block_count,
                _marker: None,
            };
            serialize_fail_closed(&env, out)
        }
        WireProtocol::Responses | WireProtocol::CodexResponses => {
            let is_codex = policy.protocol == WireProtocol::CodexResponses;
            let effective_stream = req.stream || is_codex;
            let headers = build_headers(&policy, &req, effective_stream);
            let instructions = if is_codex {
                let custom = req
                    .instructions
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                custom.or_else(|| {
                    let d = policy.default_instructions.trim();
                    (!d.is_empty()).then_some(d)
                })
            } else {
                None
            };
            let reasoning = req
                .reasoning_effort
                .as_deref()
                .and_then(|eff| map_responses_reasoning_effort(&policy, &req.model, eff))
                .map(|effort| ResponsesReasoning { effort });
            let static_prefix_joined = req.static_prefix.as_ref().and_then(|sp| {
                match (sp.global_text.trim().is_empty(), sp.scope_text.trim().is_empty()) {
                    (true, true) => None,
                    (false, true) => Some(Cow::Borrowed(sp.global_text.as_str())),
                    (true, false) => Some(Cow::Borrowed(sp.scope_text.as_str())),
                    (false, false) => Some(Cow::Owned(format!("{}\n\n{}", sp.global_text, sp.scope_text))),
                }
            });
            let tools = (!req.tools.is_empty()).then_some(ResponsesToolsSeq {
                tools: &req.tools,
                encode_names: policy.encode_wire_tool_names,
            });
            let env = EncodedWireEnvelope {
                protocol: policy.protocol,
                url,
                headers,
                body: ResponsesPayload {
                    model: &req.model,
                    store: is_codex.then_some(false),
                    stream: effective_stream,
                    instructions,
                    input: ResponsesInputSeq {
                        static_prefix: static_prefix_joined.as_deref(),
                        messages: &req.messages,
                        transient_nudge: req.transient_nudge.as_deref(),
                        encode_names: policy.encode_wire_tool_names,
                    },
                    tool_choice: is_codex.then_some("auto"),
                    parallel_tool_calls: is_codex.then_some(true),
                    prompt_cache_key: req.cache_key.as_deref(),
                    previous_response_id: if is_codex {
                        None
                    } else {
                        req.previous_response_id.as_deref()
                    },
                    reasoning,
                    tools,
                    extra: ExtraObjectFields {
                        extra: req.extra_params.as_ref(),
                        reserved: RESPONSES_RESERVED_KEYS,
                    },
                },
                stream: effective_stream,
                wire_to_internal_tools,
                breakpoint_count: 0,
                system_block_count: 0,
                _marker: None,
            };
            serialize_fail_closed(&env, out)
        }
        WireProtocol::OpenAiChat => {
            let headers = build_headers(&policy, &req, req.stream);
            let reasoning_effort = req
                .reasoning_effort
                .as_deref()
                .and_then(|eff| map_responses_reasoning_effort(&policy, &req.model, eff));
            let static_prefix_joined = req.static_prefix.as_ref().and_then(|sp| {
                match (sp.global_text.trim().is_empty(), sp.scope_text.trim().is_empty()) {
                    (true, true) => None,
                    (false, true) => Some(Cow::Borrowed(sp.global_text.as_str())),
                    (true, false) => Some(Cow::Borrowed(sp.scope_text.as_str())),
                    (false, false) => {
                        Some(Cow::Owned(format!("{}\n\n{}", sp.global_text, sp.scope_text)))
                    }
                }
            });
            let tools = (!req.tools.is_empty()).then_some(OpenAiChatToolsSeq {
                tools: &req.tools,
                encode_names: policy.encode_wire_tool_names,
            });
            let env = EncodedWireEnvelope {
                protocol: WireProtocol::OpenAiChat,
                url,
                headers,
                body: OpenAiChatPayload {
                    model: &req.model,
                    stream: req.stream,
                    stream_options: req
                        .stream
                        .then_some(OpenAiChatStreamOptions { include_usage: true }),
                    max_tokens: (req.max_tokens > 0).then_some(req.max_tokens),
                    reasoning_effort,
                    messages: OpenAiChatMessagesSeq {
                        static_prefix: static_prefix_joined.as_deref(),
                        messages: &req.messages,
                        transient_nudge: req.transient_nudge.as_deref(),
                        encode_names: policy.encode_wire_tool_names,
                    },
                    tools,
                    extra: ExtraObjectFields {
                        extra: req.extra_params.as_ref(),
                        reserved: OPENAI_CHAT_RESERVED_KEYS,
                    },
                },
                stream: req.stream,
                wire_to_internal_tools,
                breakpoint_count: 0,
                system_block_count: 0,
                _marker: None,
            };
            serialize_fail_closed(&env, out)
        }
    }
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
    fn encodes_anthropic_with_four_breakpoints_and_tool_wire_map() {
        let table = serde_json::json!({
            "protocol": "anthropic",
            "anthropic_version": "2023-06-01",
            "anthropic_thinking_budgets": [{ "effort": "high", "budget_tokens": 16384 }],
            "anthropic_thinking_model_patterns": [{ "contains_any": ["claude"], "enabled": true }]
        });
        let input = serde_json::json!({
            "base_url": "https://api.anthropic.com",
            "model": "claude-sonnet-4",
            "stream": true,
            "reasoning_effort": "high",
            "static_prefix": { "global_text": "Global rules", "scope_text": "Project rules" },
            "messages": [
                { "role": "user", "content": "first anchor" },
                { "role": "assistant", "content": "ok" },
                { "role": "user", "content": "latest question" }
            ],
            "tools": [{ "name": "fs.read", "description": "Read", "parameters": { "type": "object" } }]
        });
        let mut out = vec![0u8; 16384];
        let n = eval_bytes(
            table.to_string().as_bytes(),
            input.to_string().as_bytes(),
            &mut out,
        );
        assert!(n > 0);
        let parsed: Value = serde_json::from_slice(&out[..n as usize]).unwrap();
        assert_eq!(parsed["url"], "https://api.anthropic.com/v1/messages");
        assert_eq!(parsed["breakpoint_count"], 4);
        assert_eq!(parsed["system_block_count"], 2);
        assert_eq!(parsed["wire_to_internal_tools"]["fs__read"], "fs.read");
        assert_eq!(parsed["body"]["thinking"]["budget_tokens"], 16384);
        assert_eq!(parsed["body"]["max_tokens"], 20480);
    }

    #[test]
    fn fail_closed_on_missing_model_url_or_small_buffer() {
        let mut out = [0xAAu8; 32];
        assert_eq!(
            eval_bytes(br#"{"protocol":"responses"}"#, br#"{"model":""}"#, &mut out),
            ERR_INVALID_INPUT
        );
        assert_eq!(
            eval_bytes(
                br#"{"protocol":"responses"}"#,
                br#"{"base_url":"","model":"gpt-x"}"#,
                &mut out
            ),
            ERR_RULE_REFUSED
        );
        assert_eq!(
            eval_bytes(
                br#"{"protocol":"responses"}"#,
                br#"{"base_url":"https://api.example.com","model":"gpt-x","messages":[]}"#,
                &mut out
            ),
            ERR_OUTPUT_TOO_SMALL
        );
        assert!(out.iter().all(|b| *b == 0xAA));
    }

    #[test]
    fn encodes_openai_chat_with_tools_images_usage_and_url_variants() {
        let table = serde_json::json!({
            "protocol": "openai-chat",
            "session_header_names": ["x-session-id"],
            "responses_reasoning_rules": [
                { "effort": "high", "standard_wire": "high", "xhigh_wire": "high" }
            ],
            "responses_reasoning_model_patterns": [
                { "contains_any": ["gpt-", "qwen"], "enabled": true, "supports_xhigh": false }
            ]
        });
        let input = serde_json::json!({
            "base_url": "https://api.example.com/v1",
            "model": "qwen4-max",
            "stream": true,
            "max_tokens": 2048,
            "reasoning_effort": "high",
            "session_id": "sess-chat",
            "static_prefix": { "global_text": "Base", "scope_text": "Scope" },
            "messages": [
                {
                    "role": "user",
                    "content": "look",
                    "images": [{ "mime_type": "image/png", "data_url": "data:image/png;base64,AAA" }]
                },
                {
                    "role": "assistant",
                    "content": "",
                    "tool_calls": [{ "call_id": "c1", "name": "fs.read", "arguments": { "path": "x" } }]
                },
                { "role": "tool", "tool_call_id": "c1", "content": "file-body" }
            ],
            "tools": [{ "name": "fs.read", "description": "Read", "parameters": { "type": "object" } }]
        });
        let mut out = vec![0u8; 16384];
        let n = eval_bytes(
            table.to_string().as_bytes(),
            input.to_string().as_bytes(),
            &mut out,
        );
        assert!(n > 0);
        let parsed: Value = serde_json::from_slice(&out[..n as usize]).unwrap();
        assert_eq!(parsed["protocol"], "openai-chat");
        assert_eq!(parsed["url"], "https://api.example.com/v1/chat/completions");
        assert_eq!(parsed["body"]["stream_options"]["include_usage"], true);
        assert_eq!(parsed["body"]["max_tokens"], 2048);
        assert_eq!(parsed["body"]["reasoning_effort"], "high");
        assert_eq!(parsed["body"]["messages"][0]["role"], "system");
        assert_eq!(parsed["body"]["messages"][0]["content"], "Base\n\nScope");
        assert_eq!(parsed["body"]["messages"][1]["content"][1]["type"], "image_url");
        assert!(parsed["body"]["messages"][2]["content"].is_null());
        assert_eq!(parsed["body"]["messages"][2]["tool_calls"][0]["function"]["name"], "fs__read");
        assert_eq!(parsed["body"]["messages"][2]["tool_calls"][0]["function"]["arguments"], "{\"path\":\"x\"}");
        assert_eq!(parsed["body"]["messages"][3]["role"], "tool");
        assert_eq!(parsed["body"]["tools"][0]["function"]["name"], "fs__read");
        assert_eq!(parsed["wire_to_internal_tools"]["fs__read"], "fs.read");
    }

    #[test]
    fn ordered_model_patterns_zero_budget_empty_images_and_header_dedup() {
        let table = serde_json::json!({
            "protocol": "anthropic",
            "static_headers": [["X-Custom", "old"]],
            "anthropic_thinking_budgets": [
                { "effort": "low", "budget_tokens": 0 },
                { "effort": "high", "budget_tokens": 4096 }
            ],
            "anthropic_thinking_model_patterns": [
                { "contains_any": ["claude-sonnet-4"], "enabled": true },
                { "contains_any": ["claude"], "enabled": false }
            ]
        });
        let input = serde_json::json!({
            "base_url": "https://api.anthropic.com",
            "model": "claude-sonnet-4",
            "stream": true,
            "reasoning_effort": "high",
            "messages": [
                { "role": "user", "content": "plain text", "images": [{ "mime_type": "image/png", "data_url": "" }] }
            ],
            "extra_headers": { "x-custom": "new" }
        });
        let mut out = vec![0u8; 16384];
        let n = eval_bytes(
            table.to_string().as_bytes(),
            input.to_string().as_bytes(),
            &mut out,
        );
        assert!(n > 0);
        let parsed: Value = serde_json::from_slice(&out[..n as usize]).unwrap();
        assert_eq!(parsed["body"]["thinking"]["budget_tokens"], 4096);
        assert_eq!(parsed["body"]["messages"][0]["content"][0]["type"], "text");
        assert_eq!(
            parsed["body"]["messages"][0]["content"][0]["text"],
            "plain text"
        );
        let headers = parsed["headers"].as_array().unwrap();
        let custom_matches: Vec<_> = headers
            .iter()
            .filter(|h| h[0].as_str().is_some_and(|k| k.eq_ignore_ascii_case("x-custom")))
            .collect();
        assert_eq!(custom_matches.len(), 1);
        assert_eq!(custom_matches[0][1], "new");

        let zero_input = serde_json::json!({
            "base_url": "https://api.anthropic.com",
            "model": "claude-sonnet-4",
            "reasoning_effort": "low",
            "messages": [{ "role": "user", "content": "hi" }]
        });
        let n2 = eval_bytes(
            table.to_string().as_bytes(),
            zero_input.to_string().as_bytes(),
            &mut out,
        );
        assert!(n2 > 0);
        let parsed2: Value = serde_json::from_slice(&out[..n2 as usize]).unwrap();
        assert!(parsed2["body"].get("thinking").is_none());

        assert_eq!(chip_eval(100, 16, 200, 16, 108, 8), ERR_INVALID_POINTER);
    }
}
