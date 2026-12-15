//! Unified `inference-sse-decode-chip` (`appsdk-chip-wasm/v1`).
//! Absorbs Anthropic & OpenAI/Codex Responses SSE state-machine decoders, strict terminal/call-id
//! validation, tool wire-name resolution, usage normalization, and zero-temp-string timing.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::alloc::{alloc, dealloc, Layout};
use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Write};
use table_engine::find_rule;

pub const ABI_VERSION: u32 = 1;
pub const ERR_INVALID_POINTER: i64 = -1;
pub const ERR_INVALID_TABLE: i64 = -2;
pub const ERR_INVALID_INPUT: i64 = -3;
pub const ERR_OUTPUT_TOO_SMALL: i64 = -4;
pub const ERR_RULE_REFUSED: i64 = -5;

fn default_true() -> bool {
    true
}
fn default_chars_per_token_x10() -> u32 {
    35
}
fn default_min_stream_ms() -> u64 {
    250
}
fn default_sse_tail_window() -> usize {
    3
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DecodeProtocol {
    Anthropic,
    Responses,
    CodexResponses,
}

/// Cold read-only policy table supplied by caller and resident in WASM linear memory.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct SseDecodePolicyTable {
    pub protocol: DecodeProtocol,
    #[serde(default)]
    pub transient_error_kinds: Vec<String>,
    #[serde(default = "default_true")]
    pub allow_double_underscore_tool_fallback: bool,
    #[serde(default = "default_chars_per_token_x10")]
    pub chars_per_token_est_x10: u32,
    #[serde(default = "default_min_stream_ms")]
    pub min_stream_ms_for_tps: u64,
    #[serde(default = "default_sse_tail_window")]
    pub sse_tail_window: usize,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct SseDecodeRequest {
    pub model: String,
    #[serde(default)]
    pub sse_data_lines: Vec<String>,
    #[serde(default)]
    pub wire_to_internal_tools: BTreeMap<String, String>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub first_token_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecodedToolCall {
    pub call_id: String,
    pub name: String,
    #[serde(default)]
    pub arguments: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecodedUsage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecodedTiming {
    pub model: String,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_token_ms: Option<u64>,
    pub output_tokens: u64,
    pub tokens_per_sec: f64,
    pub estimated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_hit_rate: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecodedStepOutput {
    pub text: String,
    pub reasoning: String,
    pub tool_calls: Vec<DecodedToolCall>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<DecodedUsage>,
    pub timing: DecodedTiming,
}

#[inline]
fn lookup<T: Copy>(table: &[(&str, T)], key: &str) -> Option<T> {
    find_rule(table, |(k, _)| *k == key)
        .ok()
        .flatten()
        .map(|(_, v)| *v)
}

pub fn decode_wire_tool_name(
    wire: &str,
    wire_to_internal: &BTreeMap<String, String>,
    allow_double_underscore_fallback: bool,
) -> String {
    let trimmed = wire.trim();
    if let Some(orig) = wire_to_internal.get(trimmed) {
        return orig.clone();
    }
    if let Some((base, suffix)) = trimmed.rsplit_once('_') {
        if !base.is_empty() && !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) {
            if let Some(orig) = wire_to_internal.get(base) {
                return orig.clone();
            }
        }
    }
    if allow_double_underscore_fallback {
        trimmed.replace("__", ".")
    } else {
        trimmed.to_string()
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum StreamPhase {
    #[default]
    Reading,
    TerminalReceived,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StreamFrame {
    Data,
    Complete,
    Eof,
}

#[derive(Clone, Copy)]
enum TerminalKind {
    Success,
    ToolUse,
    Incomplete,
    Failed,
}

const RESPONSES_STATUS_TABLE: &[(&str, TerminalKind)] = &[
    ("completed", TerminalKind::Success),
    ("incomplete", TerminalKind::Incomplete),
    ("in_progress", TerminalKind::Incomplete),
    ("queued", TerminalKind::Incomplete),
    ("failed", TerminalKind::Failed),
    ("cancelled", TerminalKind::Failed),
];

const ANTHROPIC_STOP_TABLE: &[(&str, TerminalKind)] = &[
    ("end_turn", TerminalKind::Success),
    ("stop_sequence", TerminalKind::Success),
    ("tool_use", TerminalKind::ToolUse),
    ("max_tokens", TerminalKind::Incomplete),
    ("model_context_window_exceeded", TerminalKind::Incomplete),
    ("pause_turn", TerminalKind::Incomplete),
    ("refusal", TerminalKind::Failed),
];

const STREAM_TRANSITIONS: &[(StreamPhase, StreamFrame, StreamPhase)] = &[
    (StreamPhase::Reading, StreamFrame::Data, StreamPhase::Reading),
    (
        StreamPhase::Reading,
        StreamFrame::Complete,
        StreamPhase::TerminalReceived,
    ),
    (
        StreamPhase::TerminalReceived,
        StreamFrame::Eof,
        StreamPhase::Done,
    ),
];

fn advance_stream_phase(current: StreamPhase, frame: StreamFrame) -> Result<StreamPhase, i64> {
    find_rule(STREAM_TRANSITIONS, |(from, on, _)| {
        *from == current && *on == frame
    })
    .ok()
    .flatten()
    .map(|(_, _, to)| *to)
    .ok_or(ERR_RULE_REFUSED)
}

enum TerminalRead {
    RejectObject,
    Failure,
    ExplicitCompletion,
    ReadStatus,
}

const TERMINAL_READ: &[(fn(&Value, &str, bool) -> bool, TerminalRead)] = &[
    (|v, _, _| !v.is_object(), TerminalRead::RejectObject),
    (
        |v, _, _| !v["error"].is_null() || v["type"] == "error",
        TerminalRead::Failure,
    ),
    (
        |v, key, opt| opt && v.get(key).is_none() && !(!v["error"].is_null() || v["type"] == "error"),
        TerminalRead::ExplicitCompletion,
    ),
    (
        |v, key, opt| {
            v.is_object()
                && !(!v["error"].is_null() || v["type"] == "error")
                && !(opt && v.get(key).is_none())
        },
        TerminalRead::ReadStatus,
    ),
];

fn validate_terminal(
    data: &Value,
    field: &str,
    table: &[(&str, TerminalKind)],
    optional: bool,
) -> Result<Option<TerminalKind>, i64> {
    let row = find_rule(TERMINAL_READ, |r| r.0(data, field, optional))
        .ok()
        .flatten()
        .ok_or(ERR_RULE_REFUSED)?;
    match row.1 {
        TerminalRead::RejectObject | TerminalRead::Failure => return Err(ERR_RULE_REFUSED),
        TerminalRead::ExplicitCompletion => return Ok(None),
        TerminalRead::ReadStatus => {}
    }
    let val = identity(data, field)?;
    match lookup(table, val) {
        Some(t @ (TerminalKind::Success | TerminalKind::ToolUse)) => Ok(Some(t)),
        Some(TerminalKind::Incomplete | TerminalKind::Failed) | None => Err(ERR_RULE_REFUSED),
    }
}

fn array<'a>(obj: &'a Value, key: &str) -> Result<&'a Vec<Value>, i64> {
    obj[key].as_array().ok_or(ERR_RULE_REFUSED)
}

fn string<'a>(obj: &'a Value, key: &str) -> Result<&'a str, i64> {
    obj[key].as_str().ok_or(ERR_RULE_REFUSED)
}

fn identity<'a>(obj: &'a Value, key: &str) -> Result<&'a str, i64> {
    let v = string(obj, key)?;
    if v.trim().is_empty() {
        return Err(ERR_RULE_REFUSED);
    }
    Ok(v)
}

fn optional_id<'a>(obj: &'a Value, key: &str) -> Result<Option<&'a str>, i64> {
    obj.get(key).map(|_| identity(obj, key)).transpose()
}

fn parse_object_json_args(raw: &str) -> Result<BTreeMap<String, Value>, i64> {
    serde_json::from_str(raw).map_err(|_| ERR_RULE_REFUSED)
}

#[derive(Default)]
struct StreamOutput {
    phase: StreamPhase,
    text: String,
    reasoning: String,
    calls: Vec<DecodedToolCall>,
    usage: Option<DecodedUsage>,
}

impl StreamOutput {
    fn advance(&mut self, frame: StreamFrame) -> Result<(), i64> {
        self.phase = advance_stream_phase(self.phase, frame)?;
        Ok(())
    }

    fn push_call(&mut self, call: DecodedToolCall) -> Result<(), i64> {
        if let Some(prev) = self.calls.iter().find(|c| c.call_id == call.call_id) {
            return if prev == &call {
                Ok(())
            } else {
                Err(ERR_RULE_REFUSED)
            };
        }
        self.calls.push(call);
        Ok(())
    }

    fn finish(mut self) -> Result<StreamOutput, i64> {
        self.advance(StreamFrame::Eof)?;
        Ok(self)
    }
}

// --- Anthropic SSE Decoder ---

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnthropicBlockKind {
    Thinking,
    Text,
    ToolUse,
}

const ANTHROPIC_BLOCK_TABLE: &[(&str, AnthropicBlockKind)] = &[
    ("thinking", AnthropicBlockKind::Thinking),
    ("text", AnthropicBlockKind::Text),
    ("tool_use", AnthropicBlockKind::ToolUse),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnthropicSseKind {
    MessageStart,
    ContentBlockStart,
    ContentBlockDelta,
    ContentBlockStop,
    MessageDelta,
    MessageStop,
    Error,
}

const ANTHROPIC_SSE_TABLE: &[(&str, AnthropicSseKind)] = &[
    ("message_start", AnthropicSseKind::MessageStart),
    ("content_block_start", AnthropicSseKind::ContentBlockStart),
    ("content_block_delta", AnthropicSseKind::ContentBlockDelta),
    ("content_block_stop", AnthropicSseKind::ContentBlockStop),
    ("message_delta", AnthropicSseKind::MessageDelta),
    ("message_stop", AnthropicSseKind::MessageStop),
    ("error", AnthropicSseKind::Error),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnthropicDeltaKind {
    ThinkingDelta,
    TextDelta,
    InputJsonDelta,
}

const ANTHROPIC_DELTA_TABLE: &[(&str, (AnthropicDeltaKind, AnthropicBlockKind))] = &[
    (
        "thinking_delta",
        (AnthropicDeltaKind::ThinkingDelta, AnthropicBlockKind::Thinking),
    ),
    (
        "text_delta",
        (AnthropicDeltaKind::TextDelta, AnthropicBlockKind::Text),
    ),
    (
        "input_json_delta",
        (AnthropicDeltaKind::InputJsonDelta, AnthropicBlockKind::ToolUse),
    ),
];

fn parse_anthropic_usage(u: Option<&Value>) -> Option<DecodedUsage> {
    let obj = u?.as_object()?;
    let raw_input = obj.get("input_tokens").and_then(Value::as_u64);
    let cache_creation = obj
        .get("cache_creation_input_tokens")
        .and_then(Value::as_u64);
    let cache_read = obj.get("cache_read_input_tokens").and_then(Value::as_u64);
    let output_tokens = obj.get("output_tokens").and_then(Value::as_u64);
    let input_tokens = if raw_input.is_some() || cache_creation.is_some() || cache_read.is_some() {
        Some(
            raw_input
                .unwrap_or(0)
                .saturating_add(cache_creation.unwrap_or(0))
                .saturating_add(cache_read.unwrap_or(0)),
        )
    } else {
        None
    };
    if input_tokens.is_none() && output_tokens.is_none() {
        return None;
    }
    Some(DecodedUsage {
        input_tokens,
        output_tokens,
        cached_input_tokens: cache_read,
        total_tokens: match (input_tokens, output_tokens) {
            (Some(i), Some(o)) => i.checked_add(o),
            _ => None,
        },
    })
}

struct AnthropicTool {
    id: String,
    name: String,
    input: Option<BTreeMap<String, Value>>,
    partial: Option<String>,
}

#[derive(Default)]
struct AnthropicStreamDecoder {
    output: StreamOutput,
    stop: Option<TerminalKind>,
    block: Option<(Option<u64>, Option<AnthropicBlockKind>)>,
    last_closed_index: Option<u64>,
    current_tool: Option<AnthropicTool>,
    raw_input_tokens: Option<u64>,
    cache_creation_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
}

impl AnthropicStreamDecoder {
    fn start_block(
        &mut self,
        block: &Value,
        index: Option<u64>,
        names: &BTreeMap<String, String>,
        fallback: bool,
    ) -> Result<(), i64> {
        if self.block.is_some() {
            return Err(ERR_RULE_REFUSED);
        }
        let kind = lookup(ANTHROPIC_BLOCK_TABLE, identity(block, "type")?);
        self.block = Some((index, kind));
        match kind {
            Some(AnthropicBlockKind::ToolUse) => {
                self.current_tool = Some(AnthropicTool {
                    id: identity(block, "id")?.into(),
                    name: decode_wire_tool_name(identity(block, "name")?, names, fallback),
                    input: block
                        .get("input")
                        .map(|v| {
                            v.as_object()
                                .map(|m| m.clone().into_iter().collect())
                                .ok_or(ERR_RULE_REFUSED)
                        })
                        .transpose()?,
                    partial: None,
                });
            }
            Some(AnthropicBlockKind::Text) => {
                self.output.text.push_str(string(block, "text")?);
            }
            Some(AnthropicBlockKind::Thinking) => {
                self.output.reasoning.push_str(string(block, "thinking")?);
            }
            None => {}
        }
        Ok(())
    }

    fn stop_block(&mut self, index: Option<u64>) -> Result<(), i64> {
        let (started, _) = self.block.take().ok_or(ERR_RULE_REFUSED)?;
        if started != index {
            return Err(ERR_RULE_REFUSED);
        }
        if index.is_some() {
            self.last_closed_index = index;
        }
        if let Some(tool) = self.current_tool.take() {
            let arguments = match tool.partial {
                Some(raw) => parse_object_json_args(&raw)?,
                None => tool.input.ok_or(ERR_RULE_REFUSED)?,
            };
            self.output.push_call(DecodedToolCall {
                call_id: tool.id,
                name: tool.name,
                arguments,
            })?;
        }
        Ok(())
    }

    fn fold_event(
        &mut self,
        evt: &Value,
        names: &BTreeMap<String, String>,
        fallback: bool,
    ) -> Result<(), i64> {
        let Some(kind) = lookup(ANTHROPIC_SSE_TABLE, identity(evt, "type")?) else {
            return Ok(());
        };
        self.output.advance(StreamFrame::Data)?;
        let index = evt
            .get("index")
            .map(|v| v.as_u64().ok_or(ERR_RULE_REFUSED))
            .transpose()?;
        if matches!((index, self.last_closed_index), (Some(i), Some(last)) if i <= last) {
            return Err(ERR_RULE_REFUSED);
        }
        match kind {
            AnthropicSseKind::MessageStart => {
                let message = evt["message"].as_object().ok_or(ERR_RULE_REFUSED)?;
                if let Some(u) = message.get("usage").and_then(Value::as_object) {
                    self.raw_input_tokens = u.get("input_tokens").and_then(Value::as_u64);
                    self.cache_creation_tokens =
                        u.get("cache_creation_input_tokens").and_then(Value::as_u64);
                    self.cache_read_tokens =
                        u.get("cache_read_input_tokens").and_then(Value::as_u64);
                    self.output.usage = parse_anthropic_usage(message.get("usage"));
                }
            }
            AnthropicSseKind::ContentBlockStart => {
                self.start_block(&evt["content_block"], index, names, fallback)?;
            }
            AnthropicSseKind::ContentBlockDelta => {
                let delta = &evt["delta"];
                let Some((dkind, expected)) =
                    lookup(ANTHROPIC_DELTA_TABLE, identity(delta, "type")?)
                else {
                    return Ok(());
                };
                if let Some((started, block)) = self.block {
                    if started != index || block != Some(expected) {
                        return Err(ERR_RULE_REFUSED);
                    }
                }
                match dkind {
                    AnthropicDeltaKind::ThinkingDelta => {
                        self.output.reasoning.push_str(string(delta, "thinking")?);
                    }
                    AnthropicDeltaKind::TextDelta => {
                        self.output.text.push_str(string(delta, "text")?);
                    }
                    AnthropicDeltaKind::InputJsonDelta => {
                        let tool = self.current_tool.as_mut().ok_or(ERR_RULE_REFUSED)?;
                        tool.partial
                            .get_or_insert_with(String::new)
                            .push_str(string(delta, "partial_json")?);
                    }
                }
            }
            AnthropicSseKind::ContentBlockStop => self.stop_block(index)?,
            AnthropicSseKind::MessageDelta => {
                if let Some(delta) = evt.get("delta") {
                    self.stop =
                        validate_terminal(delta, "stop_reason", ANTHROPIC_STOP_TABLE, false)?;
                } else if evt["usage"].get("output_tokens").is_none() {
                    return Err(ERR_RULE_REFUSED);
                }
                if let Some(tokens) = evt["usage"].get("output_tokens") {
                    let out_tok = tokens.as_u64().ok_or(ERR_RULE_REFUSED)?;
                    let total_in = if self.raw_input_tokens.is_some()
                        || self.cache_creation_tokens.is_some()
                        || self.cache_read_tokens.is_some()
                    {
                        Some(
                            self.raw_input_tokens
                                .unwrap_or(0)
                                .saturating_add(self.cache_creation_tokens.unwrap_or(0))
                                .saturating_add(self.cache_read_tokens.unwrap_or(0)),
                        )
                    } else {
                        None
                    };
                    self.output.usage = Some(DecodedUsage {
                        input_tokens: total_in,
                        output_tokens: Some(out_tok),
                        cached_input_tokens: self.cache_read_tokens,
                        total_tokens: total_in.and_then(|i| i.checked_add(out_tok)),
                    });
                }
            }
            AnthropicSseKind::MessageStop => {
                if let Some(stop) = validate_terminal(evt, "stop_reason", ANTHROPIC_STOP_TABLE, true)?
                {
                    self.stop = Some(stop);
                }
                if self.block.is_some()
                    || (matches!(self.stop, Some(TerminalKind::ToolUse))
                        && self.output.calls.is_empty())
                {
                    return Err(ERR_RULE_REFUSED);
                }
                self.output.advance(StreamFrame::Complete)?;
            }
            AnthropicSseKind::Error => return Err(ERR_RULE_REFUSED),
        }
        Ok(())
    }
}

// --- Responses / Codex SSE Decoder ---

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResponsesItemKind {
    Message,
    FunctionCall,
    Reasoning,
}

const RESPONSES_ITEM_TABLE: &[(&str, ResponsesItemKind)] = &[
    ("message", ResponsesItemKind::Message),
    ("function_call", ResponsesItemKind::FunctionCall),
    ("reasoning", ResponsesItemKind::Reasoning),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResponsesSseKind {
    OutputTextDelta,
    ReasoningTextDelta,
    OutputItemAdded,
    FunctionCallArgsDelta,
    FunctionCallArgsDone,
    OutputItemDone,
    ResponseCompleted,
    ResponseIncomplete,
    ResponseFailed,
}

const RESPONSES_SSE_TABLE: &[(&str, ResponsesSseKind)] = &[
    ("response.output_text.delta", ResponsesSseKind::OutputTextDelta),
    (
        "response.reasoning_summary_text.delta",
        ResponsesSseKind::ReasoningTextDelta,
    ),
    (
        "response.reasoning_text.delta",
        ResponsesSseKind::ReasoningTextDelta,
    ),
    ("response.reasoning.delta", ResponsesSseKind::ReasoningTextDelta),
    ("response.output_item.added", ResponsesSseKind::OutputItemAdded),
    (
        "response.function_call_arguments.delta",
        ResponsesSseKind::FunctionCallArgsDelta,
    ),
    (
        "response.function_call_arguments.done",
        ResponsesSseKind::FunctionCallArgsDone,
    ),
    ("response.output_item.done", ResponsesSseKind::OutputItemDone),
    ("response.completed", ResponsesSseKind::ResponseCompleted),
    ("response.done", ResponsesSseKind::ResponseCompleted),
    ("response.incomplete", ResponsesSseKind::ResponseIncomplete),
    ("response.cancelled", ResponsesSseKind::ResponseFailed),
    ("response.failed", ResponsesSseKind::ResponseFailed),
    ("error", ResponsesSseKind::ResponseFailed),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum CallFrame {
    Start,
    Delta,
    Finish,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CallPhase {
    Unknown,
    Pending,
    Finished,
}

const CALL_TRANSITIONS: &[(CallPhase, CallFrame, CallPhase)] = &[
    (CallPhase::Unknown, CallFrame::Start, CallPhase::Pending),
    (CallPhase::Unknown, CallFrame::Finish, CallPhase::Finished),
    (CallPhase::Pending, CallFrame::Delta, CallPhase::Pending),
    (CallPhase::Pending, CallFrame::Finish, CallPhase::Finished),
    (CallPhase::Finished, CallFrame::Finish, CallPhase::Finished),
];

struct ResponseCall {
    id: String,
    item_id: Option<String>,
    name: String,
    pending: Option<String>,
}

fn resolve_call<'a>(
    calls: &'a mut Vec<ResponseCall>,
    item: &Value,
    frame: CallFrame,
) -> Result<&'a mut ResponseCall, i64> {
    let id = optional_id(item, "call_id")?;
    let item_id = optional_id(item, "item_id")?;
    let output_id = optional_id(item, "id")?;
    if item_id.zip(output_id).is_some_and(|(a, b)| a != b) {
        return Err(ERR_RULE_REFUSED);
    }
    let item_id = item_id.or(output_id);
    let key = id.or(item_id).ok_or(ERR_RULE_REFUSED)?;
    let name = optional_id(item, "name")?;
    let mut matches = calls.iter().enumerate().filter(|(_, call)| {
        [id, item_id]
            .into_iter()
            .flatten()
            .any(|v| call.id == v || call.item_id.as_deref() == Some(v))
    });
    let existing = matches.next();
    if matches.next().is_some() {
        return Err(ERR_RULE_REFUSED);
    }
    let phase = match existing {
        None => CallPhase::Unknown,
        Some((_, c)) if c.pending.is_some() => CallPhase::Pending,
        Some(_) => CallPhase::Finished,
    };
    let next = find_rule(CALL_TRANSITIONS, |(f, on, _)| *f == phase && *on == frame)
        .ok()
        .flatten()
        .map(|(_, _, to)| *to)
        .ok_or(ERR_RULE_REFUSED)?;
    if let Some((i, call)) = existing {
        if id.is_some_and(|v| v != call.id)
            || item_id.zip(call.item_id.as_deref()).is_some_and(|(a, b)| a != b)
            || name.is_some_and(|v| v != call.name)
        {
            return Err(ERR_RULE_REFUSED);
        }
        let call = &mut calls[i];
        if call.item_id.is_none() {
            call.item_id = item_id.map(str::to_owned);
        }
        return Ok(call);
    }
    if next == CallPhase::Finished && item.get("arguments").is_none() {
        return Err(ERR_RULE_REFUSED);
    }
    let idx = calls.len();
    calls.push(ResponseCall {
        id: key.into(),
        item_id: item_id.map(str::to_owned),
        name: name.ok_or(ERR_RULE_REFUSED)?.into(),
        pending: None,
    });
    Ok(&mut calls[idx])
}

fn parse_responses_usage(u: Option<&Value>) -> Option<DecodedUsage> {
    let obj = u?.as_object()?;
    let input_tokens = obj.get("input_tokens").and_then(Value::as_u64);
    let output_tokens = obj.get("output_tokens").and_then(Value::as_u64);
    let total_tokens = obj.get("total_tokens").and_then(Value::as_u64);
    let cached_input_tokens = obj
        .get("input_tokens_details")
        .and_then(|d| d.get("cached_tokens"))
        .and_then(Value::as_u64);
    if input_tokens.is_none() && output_tokens.is_none() {
        return None;
    }
    Some(DecodedUsage {
        input_tokens,
        output_tokens,
        cached_input_tokens,
        total_tokens,
    })
}

#[derive(Default)]
struct ResponsesStreamDecoder {
    output: StreamOutput,
    calls: Vec<ResponseCall>,
    sse_tail: VecDeque<String>,
    emitted_reasoning_delta: bool,
}

impl ResponsesStreamDecoder {
    fn finish_call(
        &mut self,
        item: &Value,
        names: &BTreeMap<String, String>,
        fallback: bool,
    ) -> Result<(), i64> {
        let call = resolve_call(&mut self.calls, item, CallFrame::Finish)?;
        let raw = match (item.get("arguments"), call.pending.as_deref()) {
            (Some(_), _) => string(item, "arguments")?,
            (None, Some(buf)) => buf,
            (None, None) => return Ok(()),
        };
        let decoded = DecodedToolCall {
            call_id: call.id.clone(),
            name: decode_wire_tool_name(&call.name, names, fallback),
            arguments: parse_object_json_args(raw)?,
        };
        call.pending = None;
        self.output.push_call(decoded)
    }

    fn finish_item(
        &mut self,
        item: &Value,
        names: &BTreeMap<String, String>,
        emit_text: bool,
        fallback: bool,
    ) -> Result<(), i64> {
        let kind = lookup(RESPONSES_ITEM_TABLE, identity(item, "type")?);
        if kind.is_some() && item.get("status").is_some() {
            validate_terminal(item, "status", RESPONSES_STATUS_TABLE, false)?;
        }
        match kind {
            Some(ResponsesItemKind::FunctionCall) => self.finish_call(item, names, fallback)?,
            Some(ResponsesItemKind::Message) => {
                for part in array(item, "content")? {
                    if identity(part, "type")? == "output_text" && emit_text {
                        self.output.text.push_str(string(part, "text")?);
                    }
                }
            }
            Some(ResponsesItemKind::Reasoning) if item.get("summary").is_some() => {
                for s in array(item, "summary")? {
                    let delta = string(s, "text")?;
                    if !self.emitted_reasoning_delta && !delta.is_empty() {
                        self.output.reasoning.push_str(delta);
                    }
                }
                self.emitted_reasoning_delta = true;
            }
            _ => {}
        }
        Ok(())
    }

    fn complete(
        &mut self,
        data: &Value,
        names: &BTreeMap<String, String>,
        fallback: bool,
    ) -> Result<(), i64> {
        validate_terminal(data, "status", RESPONSES_STATUS_TABLE, true)?;
        if !data["incomplete_details"].is_null() {
            return Err(ERR_RULE_REFUSED);
        }
        if data.get("output").is_some() {
            let emit_text = self.output.text.is_empty();
            for item in array(data, "output")? {
                self.finish_item(item, names, emit_text, fallback)?;
            }
        }
        if self.calls.iter().any(|c| c.pending.is_some()) {
            return Err(ERR_RULE_REFUSED);
        }
        self.output.usage = parse_responses_usage(data.get("usage"));
        self.output.advance(StreamFrame::Complete)
    }

    fn fold_event(
        &mut self,
        evt: &Value,
        names: &BTreeMap<String, String>,
        fallback: bool,
        tail_window: usize,
    ) -> Result<(), i64> {
        let event_type = identity(evt, "type")?;
        let Some(kind) = lookup(RESPONSES_SSE_TABLE, event_type) else {
            return Ok(());
        };
        self.output.advance(StreamFrame::Data)?;
        if tail_window > 0 {
            if self.sse_tail.len() >= tail_window {
                self.sse_tail.pop_front();
            }
            self.sse_tail.push_back(event_type.to_owned());
        }
        match kind {
            ResponsesSseKind::OutputTextDelta => {
                self.output.text.push_str(string(evt, "delta")?);
            }
            ResponsesSseKind::ReasoningTextDelta => {
                let delta = string(evt, "delta")?;
                if !delta.is_empty() {
                    self.emitted_reasoning_delta = true;
                    self.output.reasoning.push_str(delta);
                }
            }
            ResponsesSseKind::OutputItemAdded => {
                let item = &evt["item"];
                let item_kind = lookup(RESPONSES_ITEM_TABLE, identity(item, "type")?);
                if item_kind == Some(ResponsesItemKind::FunctionCall) {
                    let call = resolve_call(&mut self.calls, item, CallFrame::Start)?;
                    call.pending = Some(match item.get("arguments") {
                        Some(_) => string(item, "arguments")?.into(),
                        None => String::new(),
                    });
                }
            }
            ResponsesSseKind::FunctionCallArgsDelta => {
                let call = resolve_call(&mut self.calls, evt, CallFrame::Delta)?;
                call.pending
                    .as_mut()
                    .ok_or(ERR_RULE_REFUSED)?
                    .push_str(string(evt, "delta")?);
            }
            ResponsesSseKind::FunctionCallArgsDone => {
                self.finish_call(evt, names, fallback)?;
            }
            ResponsesSseKind::OutputItemDone => {
                let emit_text = self.output.text.is_empty();
                self.finish_item(&evt["item"], names, emit_text, fallback)?;
            }
            ResponsesSseKind::ResponseCompleted => {
                validate_terminal(evt, "status", RESPONSES_STATUS_TABLE, true)?;
                self.complete(&evt["response"], names, fallback)?;
            }
            ResponsesSseKind::ResponseIncomplete | ResponsesSseKind::ResponseFailed => {
                return Err(ERR_RULE_REFUSED);
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct CharCountingWriter(usize);
impl Write for CharCountingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Ok(s) = std::str::from_utf8(buf) {
            self.0 += s.chars().count();
        } else {
            self.0 += buf.len();
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn compute_model_timing(
    policy: &SseDecodePolicyTable,
    model: &str,
    text: &str,
    tool_calls: &[DecodedToolCall],
    usage: Option<&DecodedUsage>,
    duration_ms: u64,
    first_token_ms: Option<u64>,
) -> DecodedTiming {
    let u_out = usage.and_then(|u| u.output_tokens).unwrap_or(0);
    let ttft_ms = first_token_ms.unwrap_or(duration_ms);
    let stream_ms = duration_ms.saturating_sub(ttft_ms);
    let (output_tokens, estimated) = if u_out > 0 {
        (u_out, false)
    } else {
        let mut gen_chars = text.chars().count();
        for tc in tool_calls {
            let mut cw = CharCountingWriter::default();
            let _ = serde_json::to_writer(&mut cw, &tc.arguments);
            gen_chars += tc.name.len() + cw.0;
        }
        let divisor = (policy.chars_per_token_est_x10.max(1) as f64) / 10.0;
        let est = ((gen_chars as f64 / divisor).ceil() as u64).max(u64::from(gen_chars > 0));
        (est, true)
    };
    let tokens_per_sec = if output_tokens > 0 {
        let denom_ms = if stream_ms >= policy.min_stream_ms_for_tps {
            stream_ms
        } else {
            duration_ms.max(1)
        };
        ((output_tokens as f64 / (denom_ms as f64 / 1000.0)) * 10.0).round() / 10.0
    } else {
        0.0
    };
    let cached_input_tokens = usage.and_then(|u| u.cached_input_tokens);
    let input_tokens = usage.and_then(|u| u.input_tokens);
    let cache_hit_rate = match (input_tokens, cached_input_tokens) {
        (Some(inp), Some(cached)) if inp > 0 => {
            Some(((cached as f64 / inp as f64) * 1000.0).round() / 10.0)
        }
        (Some(inp), None) if inp > 0 => Some(0.0),
        _ => None,
    };
    DecodedTiming {
        model: model.to_string(),
        duration_ms,
        first_token_ms,
        output_tokens,
        tokens_per_sec,
        estimated,
        cached_input_tokens,
        input_tokens,
        cache_hit_rate,
    }
}

pub fn decode_sse_batch(
    policy: &SseDecodePolicyTable,
    req: &SseDecodeRequest,
) -> Result<DecodedStepOutput, i64> {
    if policy.chars_per_token_est_x10 == 0 {
        return Err(ERR_INVALID_TABLE);
    }
    if req.model.trim().is_empty() {
        return Err(ERR_INVALID_INPUT);
    }
    let finished = match policy.protocol {
        DecodeProtocol::Anthropic => {
            let mut dec = AnthropicStreamDecoder::default();
            for line in &req.sse_data_lines {
                let evt: Value = serde_json::from_str(line).map_err(|_| ERR_INVALID_INPUT)?;
                dec.fold_event(
                    &evt,
                    &req.wire_to_internal_tools,
                    policy.allow_double_underscore_tool_fallback,
                )?;
            }
            dec.output.finish()?
        }
        DecodeProtocol::Responses | DecodeProtocol::CodexResponses => {
            let mut dec = ResponsesStreamDecoder::default();
            for line in &req.sse_data_lines {
                let evt: Value = serde_json::from_str(line).map_err(|_| ERR_INVALID_INPUT)?;
                dec.fold_event(
                    &evt,
                    &req.wire_to_internal_tools,
                    policy.allow_double_underscore_tool_fallback,
                    policy.sse_tail_window,
                )?;
            }
            dec.output.finish()?
        }
    };
    let timing = compute_model_timing(
        policy,
        &req.model,
        &finished.text,
        &finished.calls,
        finished.usage.as_ref(),
        req.duration_ms,
        req.first_token_ms,
    );
    Ok(DecodedStepOutput {
        text: finished.text,
        reasoning: finished.reasoning,
        tool_calls: finished.calls,
        usage: finished.usage,
        timing,
    })
}

struct ByteCounter(usize);
impl Write for ByteCounter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 += buf.len();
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
        let end = self.pos + buf.len();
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
    let Ok(policy) = serde_json::from_slice::<SseDecodePolicyTable>(table) else {
        return ERR_INVALID_TABLE;
    };
    let Ok(req) = serde_json::from_slice::<SseDecodeRequest>(input) else {
        return ERR_INVALID_INPUT;
    };
    let decoded = match decode_sse_batch(&policy, &req) {
        Ok(d) => d,
        Err(code) => return code,
    };
    let mut counter = ByteCounter(0);
    if serde_json::to_writer(&mut counter, &decoded).is_err() {
        return ERR_RULE_REFUSED;
    }
    if counter.0 > out.len() {
        return ERR_OUTPUT_TOO_SMALL;
    }
    let mut writer = SliceWriter { buf: out, pos: 0 };
    if serde_json::to_writer(&mut writer, &decoded).is_err() {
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
    fn decodes_anthropic_stream_with_usage_and_tool_call() {
        let policy = serde_json::json!({ "protocol": "anthropic" });
        let req = serde_json::json!({
            "model": "claude-sonnet-4",
            "duration_ms": 1000,
            "first_token_ms": 200,
            "wire_to_internal_tools": { "fs__read": "fs.read" },
            "sse_data_lines": [
                r#"{"type":"message_start","message":{"usage":{"input_tokens":100,"cache_read_input_tokens":800,"cache_creation_input_tokens":100}}}"#,
                r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"plan"}}"#,
                r#"{"type":"content_block_stop","index":0}"#,
                r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t1","name":"fs__read"}}"#,
                r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"a\"}"}}"#,
                r#"{"type":"content_block_stop","index":1}"#,
                r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":40}}"#,
                r#"{"type":"message_stop"}"#
            ]
        });
        let mut out = vec![0u8; 16384];
        let n = eval_bytes(
            policy.to_string().as_bytes(),
            req.to_string().as_bytes(),
            &mut out,
        );
        assert!(n > 0);
        let parsed: DecodedStepOutput = serde_json::from_slice(&out[..n as usize]).unwrap();
        assert_eq!(parsed.reasoning, "plan");
        assert_eq!(parsed.tool_calls[0].name, "fs.read");
        let usage = parsed.usage.unwrap();
        assert_eq!(usage.input_tokens, Some(1000));
        assert_eq!(usage.cached_input_tokens, Some(800));
        assert_eq!(parsed.timing.cache_hit_rate, Some(80.0));
        assert_eq!(parsed.timing.tokens_per_sec, 50.0);
    }

    #[test]
    fn fail_closed_on_eof_or_malformed_frame() {
        let mut out = [0xAAu8; 32];
        assert_eq!(
            eval_bytes(
                br#"{"protocol":"responses"}"#,
                br#"{"model":"gpt-x","sse_data_lines":["{\"type\":\"response.output_text.delta\",\"delta\":\"hi\"}"]}"#,
                &mut out
            ),
            ERR_RULE_REFUSED
        );
        assert_eq!(
            eval_bytes(
                br#"{"protocol":"responses"}"#,
                br#"{"model":"gpt-x","sse_data_lines":["not-json"]}"#,
                &mut out
            ),
            ERR_INVALID_INPUT
        );
        assert!(out.iter().all(|b| *b == 0xAA));
    }
}
