//! Unified `inference-sse-decode-chip` (`appsdk-chip-wasm/v1`, version `0.3.0`).
//! Absorbs Anthropic, OpenAI/Codex Responses, and OpenAI Chat Completions SSE & non-streaming JSON
//! state-machine decoders, strict terminal/call-id validation, structured error extraction with
//! bounded `sse_tail`, optional raw chunk boundary preservation, tool wire-name resolution,
//! usage normalization, and zero-temp-string timing.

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
    #[serde(rename = "openai-chat")]
    OpenAiChat,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecodeErrorMode {
    #[default]
    Structured,
    RefuseCode,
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
    #[serde(default)]
    pub unknown_error_retryable: bool,
    #[serde(default)]
    pub error_mode: DecodeErrorMode,
    #[serde(default)]
    pub preserve_chunk_boundaries: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct SseDecodeRequest {
    pub model: String,
    #[serde(default)]
    pub sse_data_lines: Option<Vec<String>>,
    #[serde(default)]
    pub json_response: Option<Value>,
    #[serde(default)]
    pub wire_to_internal_tools: BTreeMap<String, String>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub first_token_ms: Option<u64>,
    #[serde(default)]
    pub preserve_chunk_boundaries: Option<bool>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_chunks: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_chunks: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecodedErrorDetail {
    pub error_code: String,
    pub retryable: bool,
    pub message: String,
    pub sse_tail: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DecodeOutcome {
    Ok(DecodedStepOutput),
    Error(DecodedErrorDetail),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PayloadMode {
    SseStream,
    NonStreamJson,
}

// @table:decisions object=SsePayloadMode module=inference_sse_decode_chip kind=mode
const PAYLOAD_MODE_TABLE: &[(bool, bool, PayloadMode)] = &[
    (true, false, PayloadMode::SseStream),
    (false, true, PayloadMode::NonStreamJson),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum DecodeFailureKind {
    ProviderError,
    ProviderIncomplete,
    ProviderParse,
}

// @table:decisions object=SseDecodeFailure module=inference_sse_decode_chip kind=code
const DECODE_FAILURE_CODE_TABLE: &[(DecodeFailureKind, &str, bool)] = &[
    (DecodeFailureKind::ProviderError, "provider.error", false),
    (DecodeFailureKind::ProviderIncomplete, "provider.incomplete", true),
    (DecodeFailureKind::ProviderParse, "provider.parse", false),
];

#[inline]
fn failure_spec(kind: DecodeFailureKind) -> (&'static str, bool) {
    find_rule(DECODE_FAILURE_CODE_TABLE, |(k, _, _)| *k == kind)
        .ok()
        .flatten()
        .map(|(_, code, retry)| (*code, *retry))
        .unwrap_or(("provider.parse", false))
}

fn make_error_detail(
    kind: DecodeFailureKind,
    retryable_override: Option<bool>,
    message: impl Into<String>,
    sse_tail: Vec<String>,
    upstream_kind: Option<String>,
) -> DecodedErrorDetail {
    let (error_code, default_retryable) = failure_spec(kind);
    DecodedErrorDetail {
        error_code: error_code.to_owned(),
        retryable: retryable_override.unwrap_or(default_retryable),
        message: message.into(),
        sse_tail,
        upstream_kind,
    }
}

fn push_sse_tail(tail: &mut VecDeque<String>, window: usize, evt: &Value) {
    if window == 0 {
        return;
    }
    if let Some(ty) = evt
        .get("type")
        .or_else(|| evt.get("object"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        while tail.len() >= window {
            tail.pop_front();
        }
        tail.push_back(ty.to_owned());
    }
}

fn non_empty_str<'a>(val: Option<&'a Value>) -> Option<&'a str> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn extract_upstream_error(
    policy: &SseDecodePolicyTable,
    evt: &Value,
    fallback_msg: &str,
    force_non_retryable: bool,
    sse_tail: Vec<String>,
) -> DecodedErrorDetail {
    let err_obj = evt
        .get("error")
        .filter(|v| !v.is_null())
        .or_else(|| {
            evt.get("response")
                .and_then(|r| r.get("error"))
                .filter(|v| !v.is_null())
        });

    let upstream_kind = err_obj
        .and_then(|e| non_empty_str(e.get("type")).or_else(|| non_empty_str(e.get("code"))))
        .or_else(|| non_empty_str(evt.get("code")))
        .map(str::to_owned);

    let message = err_obj
        .and_then(|e| non_empty_str(e.get("message")).or_else(|| non_empty_str(Some(e))))
        .or_else(|| non_empty_str(evt.get("message")))
        .or(upstream_kind.as_deref())
        .unwrap_or(fallback_msg)
        .to_owned();

    let retryable = if force_non_retryable {
        false
    } else if let Some(ref kind) = upstream_kind {
        policy
            .transient_error_kinds
            .iter()
            .any(|candidate| candidate.trim().eq_ignore_ascii_case(kind))
    } else {
        policy.unknown_error_retryable
    };

    make_error_detail(
        DecodeFailureKind::ProviderError,
        Some(retryable),
        message,
        sse_tail,
        upstream_kind,
    )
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

// @table:decisions object=ResponsesTerminal module=inference_sse_decode_chip kind=status
const RESPONSES_STATUS_TABLE: &[(&str, TerminalKind)] = &[
    ("completed", TerminalKind::Success),
    ("incomplete", TerminalKind::Incomplete),
    ("in_progress", TerminalKind::Incomplete),
    ("queued", TerminalKind::Incomplete),
    ("failed", TerminalKind::Failed),
    ("cancelled", TerminalKind::Failed),
];

// @table:decisions object=AnthropicTerminal module=inference_sse_decode_chip kind=stop_reason
const ANTHROPIC_STOP_TABLE: &[(&str, TerminalKind)] = &[
    ("end_turn", TerminalKind::Success),
    ("stop_sequence", TerminalKind::Success),
    ("tool_use", TerminalKind::ToolUse),
    ("max_tokens", TerminalKind::Incomplete),
    ("model_context_window_exceeded", TerminalKind::Incomplete),
    ("pause_turn", TerminalKind::Incomplete),
    ("refusal", TerminalKind::Failed),
];

// @table:decisions object=OpenAiChatTerminal module=inference_sse_decode_chip kind=finish_reason
const OPENAI_CHAT_FINISH_TABLE: &[(&str, TerminalKind)] = &[
    ("stop", TerminalKind::Success),
    ("tool_calls", TerminalKind::ToolUse),
    ("function_call", TerminalKind::ToolUse),
    ("length", TerminalKind::Incomplete),
    ("content_filter", TerminalKind::Failed),
];

// @table:transitions object=SseStream module=inference_sse_decode_chip initial=Reading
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

fn advance_stream_phase(
    current: StreamPhase,
    frame: StreamFrame,
    sse_tail: &[String],
) -> Result<StreamPhase, DecodedErrorDetail> {
    if let Some((_, _, to)) = find_rule(STREAM_TRANSITIONS, |(from, on, _)| {
        *from == current && *on == frame
    })
    .ok()
    .flatten()
    {
        return Ok(*to);
    }
    match (current, frame) {
        (StreamPhase::Reading, StreamFrame::Eof) => Err(make_error_detail(
            DecodeFailureKind::ProviderIncomplete,
            None,
            "model stream ended before valid completion terminal",
            sse_tail.to_vec(),
            None,
        )),
        (StreamPhase::TerminalReceived, StreamFrame::Data | StreamFrame::Complete) => {
            Err(make_error_detail(
                DecodeFailureKind::ProviderParse,
                None,
                "unexpected SSE frame received after completion terminal",
                sse_tail.to_vec(),
                None,
            ))
        }
        _ => Err(make_error_detail(
            DecodeFailureKind::ProviderParse,
            None,
            "invalid stream lifecycle transition",
            sse_tail.to_vec(),
            None,
        )),
    }
}

enum TerminalRead {
    RejectObject,
    Failure,
    ExplicitCompletion,
    ReadStatus,
}

// @table:decisions object=TerminalRead module=inference_sse_decode_chip kind=read
const TERMINAL_READ: &[(fn(&Value, &str, bool) -> bool, TerminalRead)] = &[
    (|v, _, _| !v.is_object(), TerminalRead::RejectObject),
    (
        |v, _, _| !v["error"].is_null() || v["type"] == "error",
        TerminalRead::Failure,
    ),
    (
        |v, key, opt| opt && v.get(key).is_none_or(Value::is_null) && !(!v["error"].is_null() || v["type"] == "error"),
        TerminalRead::ExplicitCompletion,
    ),
    (
        |v, key, opt| {
            v.is_object()
                && !(!v["error"].is_null() || v["type"] == "error")
                && !(opt && v.get(key).is_none_or(Value::is_null))
        },
        TerminalRead::ReadStatus,
    ),
];

fn validate_terminal(
    policy: &SseDecodePolicyTable,
    data: &Value,
    field: &str,
    table: &[(&str, TerminalKind)],
    optional: bool,
    sse_tail: &[String],
) -> Result<Option<TerminalKind>, DecodedErrorDetail> {
    let row = find_rule(TERMINAL_READ, |r| r.0(data, field, optional))
        .ok()
        .flatten()
        .ok_or_else(|| {
            make_error_detail(
                DecodeFailureKind::ProviderParse,
                None,
                format!("terminal object invalid for `{field}`"),
                sse_tail.to_vec(),
                None,
            )
        })?;
    match row.1 {
        TerminalRead::RejectObject => {
            return Err(make_error_detail(
                DecodeFailureKind::ProviderParse,
                None,
                "terminal payload must be a JSON object",
                sse_tail.to_vec(),
                None,
            ));
        }
        TerminalRead::Failure => {
            return Err(extract_upstream_error(
                policy,
                data,
                "provider terminal error",
                false,
                sse_tail.to_vec(),
            ));
        }
        TerminalRead::ExplicitCompletion => return Ok(None),
        TerminalRead::ReadStatus => {}
    }
    let val = identity(data, field, sse_tail)?;
    match lookup(table, val) {
        Some(t @ (TerminalKind::Success | TerminalKind::ToolUse)) => Ok(Some(t)),
        Some(TerminalKind::Incomplete) => Err(make_error_detail(
            DecodeFailureKind::ProviderIncomplete,
            None,
            format!("model stopped with incomplete {field}={val}"),
            sse_tail.to_vec(),
            Some(val.to_owned()),
        )),
        Some(TerminalKind::Failed) => {
            if !data["error"].is_null() {
                Err(extract_upstream_error(
                    policy,
                    data,
                    val,
                    false,
                    sse_tail.to_vec(),
                ))
            } else {
                Err(make_error_detail(
                    DecodeFailureKind::ProviderError,
                    Some(false),
                    format!("model failed with {field}={val}"),
                    sse_tail.to_vec(),
                    Some(val.to_owned()),
                ))
            }
        }
        None => Err(make_error_detail(
            DecodeFailureKind::ProviderParse,
            None,
            format!("unknown terminal `{field}` value `{val}`"),
            sse_tail.to_vec(),
            None,
        )),
    }
}

fn parse_err(message: impl Into<String>, sse_tail: &[String]) -> DecodedErrorDetail {
    make_error_detail(
        DecodeFailureKind::ProviderParse,
        None,
        message,
        sse_tail.to_vec(),
        None,
    )
}

fn array<'a>(obj: &'a Value, key: &str, sse_tail: &[String]) -> Result<&'a Vec<Value>, DecodedErrorDetail> {
    obj[key]
        .as_array()
        .ok_or_else(|| parse_err(format!("expected `{key}` array"), sse_tail))
}

fn string<'a>(obj: &'a Value, key: &str, sse_tail: &[String]) -> Result<&'a str, DecodedErrorDetail> {
    obj[key]
        .as_str()
        .ok_or_else(|| parse_err(format!("expected `{key}` string"), sse_tail))
}

fn identity<'a>(obj: &'a Value, key: &str, sse_tail: &[String]) -> Result<&'a str, DecodedErrorDetail> {
    let v = string(obj, key, sse_tail)?;
    if v.trim().is_empty() {
        return Err(parse_err(format!("field `{key}` cannot be empty"), sse_tail));
    }
    Ok(v)
}

fn optional_id<'a>(
    obj: &'a Value,
    key: &str,
    sse_tail: &[String],
) -> Result<Option<&'a str>, DecodedErrorDetail> {
    obj.get(key)
        .filter(|v| !v.is_null())
        .map(|_| identity(obj, key, sse_tail))
        .transpose()
}

fn parse_object_json_args(
    raw: &str,
    sse_tail: &[String],
) -> Result<BTreeMap<String, Value>, DecodedErrorDetail> {
    serde_json::from_str(raw)
        .map_err(|e| parse_err(format!("invalid tool arguments JSON object: {e}"), sse_tail))
}

#[derive(Default)]
struct StreamOutput {
    phase: StreamPhase,
    text: String,
    reasoning: String,
    preserve_chunks: bool,
    text_chunks: Vec<String>,
    reasoning_chunks: Vec<String>,
    calls: Vec<DecodedToolCall>,
    usage: Option<DecodedUsage>,
}

impl StreamOutput {
    fn with_preserve_chunks(preserve_chunks: bool) -> Self {
        Self {
            preserve_chunks,
            ..Self::default()
        }
    }

    fn push_text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.text.push_str(s);
        if self.preserve_chunks {
            self.text_chunks.push(s.to_owned());
        }
    }

    fn push_reasoning(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.reasoning.push_str(s);
        if self.preserve_chunks {
            self.reasoning_chunks.push(s.to_owned());
        }
    }

    fn advance(&mut self, frame: StreamFrame, sse_tail: &[String]) -> Result<(), DecodedErrorDetail> {
        self.phase = advance_stream_phase(self.phase, frame, sse_tail)?;
        Ok(())
    }

    fn push_call(&mut self, call: DecodedToolCall, sse_tail: &[String]) -> Result<(), DecodedErrorDetail> {
        if let Some(prev) = self.calls.iter().find(|c| c.call_id == call.call_id) {
            return if prev == &call {
                Ok(())
            } else {
                Err(parse_err(
                    format!("conflicting duplicate tool call `{}`", call.call_id),
                    sse_tail,
                ))
            };
        }
        self.calls.push(call);
        Ok(())
    }

    fn finish(mut self, sse_tail: &[String]) -> Result<StreamOutput, DecodedErrorDetail> {
        self.advance(StreamFrame::Eof, sse_tail)?;
        Ok(self)
    }
}

// --- Anthropic Decoder ---

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnthropicBlockKind {
    Thinking,
    Text,
    ToolUse,
}

// @table:decisions object=AnthropicBlock module=inference_sse_decode_chip kind=block_type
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

// @table:decisions object=AnthropicSse module=inference_sse_decode_chip kind=event_type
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

// @table:decisions object=AnthropicDelta module=inference_sse_decode_chip kind=delta_type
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
    sse_tail: VecDeque<String>,
}

impl AnthropicStreamDecoder {
    fn new(preserve_chunks: bool) -> Self {
        Self {
            output: StreamOutput::with_preserve_chunks(preserve_chunks),
            ..Self::default()
        }
    }

    fn tail_vec(&self) -> Vec<String> {
        self.sse_tail.iter().cloned().collect()
    }

    fn start_block(
        &mut self,
        block: &Value,
        index: Option<u64>,
        names: &BTreeMap<String, String>,
        fallback: bool,
        tail: &[String],
    ) -> Result<(), DecodedErrorDetail> {
        if self.block.is_some() {
            return Err(parse_err("nested Anthropic content_block_start", tail));
        }
        let kind = lookup(ANTHROPIC_BLOCK_TABLE, identity(block, "type", tail)?);
        self.block = Some((index, kind));
        match kind {
            Some(AnthropicBlockKind::ToolUse) => {
                self.current_tool = Some(AnthropicTool {
                    id: identity(block, "id", tail)?.into(),
                    name: decode_wire_tool_name(identity(block, "name", tail)?, names, fallback),
                    input: block
                        .get("input")
                        .map(|v| {
                            v.as_object()
                                .map(|m| m.clone().into_iter().collect())
                                .ok_or_else(|| parse_err("Anthropic tool_use `input` must be an object", tail))
                        })
                        .transpose()?,
                    partial: None,
                });
            }
            Some(AnthropicBlockKind::Text) => {
                if let Some(txt) = block.get("text") {
                    let s = txt
                        .as_str()
                        .ok_or_else(|| parse_err("expected `text` string", tail))?;
                    self.output.push_text(s);
                } else {
                    return Err(parse_err("expected `text` string", tail));
                }
            }
            Some(AnthropicBlockKind::Thinking) => {
                if let Some(thinking) = block.get("thinking") {
                    let s = thinking
                        .as_str()
                        .ok_or_else(|| parse_err("expected `thinking` string", tail))?;
                    self.output.push_reasoning(s);
                } else {
                    return Err(parse_err("expected `thinking` string", tail));
                }
            }
            None => {}
        }
        Ok(())
    }

    fn stop_block(&mut self, index: Option<u64>, tail: &[String]) -> Result<(), DecodedErrorDetail> {
        let (started, _) = self
            .block
            .take()
            .ok_or_else(|| parse_err("content_block_stop without open content block", tail))?;
        if started != index {
            return Err(parse_err("content_block_stop index mismatch", tail));
        }
        if index.is_some() {
            self.last_closed_index = index;
        }
        if let Some(tool) = self.current_tool.take() {
            let arguments = match tool.partial {
                Some(raw) => parse_object_json_args(&raw, tail)?,
                None => tool
                    .input
                    .ok_or_else(|| parse_err("tool_use block stopped without input or partial_json", tail))?,
            };
            self.output.push_call(
                DecodedToolCall {
                    call_id: tool.id,
                    name: tool.name,
                    arguments,
                },
                tail,
            )?;
        }
        Ok(())
    }

    fn fold_event(
        &mut self,
        policy: &SseDecodePolicyTable,
        evt: &Value,
        names: &BTreeMap<String, String>,
    ) -> Result<(), DecodedErrorDetail> {
        if !evt.is_object() {
            return Err(parse_err("Anthropic SSE frame must be a JSON object", &self.tail_vec()));
        }
        push_sse_tail(&mut self.sse_tail, policy.sse_tail_window, evt);
        let tail = self.tail_vec();

        if !evt["error"].is_null() {
            return Err(extract_upstream_error(policy, evt, "error", false, tail));
        }

        let Some(kind) = lookup(ANTHROPIC_SSE_TABLE, identity(evt, "type", &tail)?) else {
            return Ok(());
        };
        self.output.advance(StreamFrame::Data, &tail)?;
        let index = evt
            .get("index")
            .map(|v| {
                v.as_u64()
                    .ok_or_else(|| parse_err("Anthropic SSE `index` must be u64", &tail))
            })
            .transpose()?;
        if matches!((index, self.last_closed_index), (Some(i), Some(last)) if i <= last) {
            return Err(parse_err("Anthropic content block index regressed", &tail));
        }
        match kind {
            AnthropicSseKind::MessageStart => {
                let message = evt["message"]
                    .as_object()
                    .ok_or_else(|| parse_err("message_start missing `message` object", &tail))?;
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
                self.start_block(
                    &evt["content_block"],
                    index,
                    names,
                    policy.allow_double_underscore_tool_fallback,
                    &tail,
                )?;
            }
            AnthropicSseKind::ContentBlockDelta => {
                let delta = &evt["delta"];
                let Some((dkind, expected)) =
                    lookup(ANTHROPIC_DELTA_TABLE, identity(delta, "type", &tail)?)
                else {
                    return Ok(());
                };
                let Some((started, block)) = self.block else {
                    return Err(parse_err(
                        "Anthropic content_block_delta without open content block",
                        &tail,
                    ));
                };
                if started != index || block != Some(expected) {
                    return Err(parse_err(
                        "Anthropic content_block_delta mismatched active block",
                        &tail,
                    ));
                }
                match dkind {
                    AnthropicDeltaKind::ThinkingDelta => {
                        self.output.push_reasoning(string(delta, "thinking", &tail)?);
                    }
                    AnthropicDeltaKind::TextDelta => {
                        self.output.push_text(string(delta, "text", &tail)?);
                    }
                    AnthropicDeltaKind::InputJsonDelta => {
                        let tool = self
                            .current_tool
                            .as_mut()
                            .ok_or_else(|| parse_err("input_json_delta outside tool_use block", &tail))?;
                        tool.partial
                            .get_or_insert_with(String::new)
                            .push_str(string(delta, "partial_json", &tail)?);
                    }
                }
            }
            AnthropicSseKind::ContentBlockStop => self.stop_block(index, &tail)?,
            AnthropicSseKind::MessageDelta => {
                if let Some(delta) = evt.get("delta") {
                    self.stop = validate_terminal(
                        policy,
                        delta,
                        "stop_reason",
                        ANTHROPIC_STOP_TABLE,
                        false,
                        &tail,
                    )?;
                } else if evt["usage"].get("output_tokens").is_none() {
                    return Err(parse_err("message_delta missing `delta` and `usage.output_tokens`", &tail));
                }
                if let Some(tokens) = evt["usage"].get("output_tokens") {
                    let out_tok = tokens
                        .as_u64()
                        .ok_or_else(|| parse_err("usage.output_tokens must be u64", &tail))?;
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
                if let Some(stop) = validate_terminal(
                    policy,
                    evt,
                    "stop_reason",
                    ANTHROPIC_STOP_TABLE,
                    true,
                    &tail,
                )? {
                    self.stop = Some(stop);
                }
                if self.block.is_some() {
                    return Err(parse_err("Anthropic message_stop reached with unclosed content block", &tail));
                }
                if matches!(self.stop, Some(TerminalKind::ToolUse)) && self.output.calls.is_empty() {
                    return Err(parse_err("Anthropic stop_reason=tool_use without tool calls", &tail));
                }
                self.output.advance(StreamFrame::Complete, &tail)?;
            }
            AnthropicSseKind::Error => {
                return Err(extract_upstream_error(policy, evt, "error", false, tail));
            }
        }
        Ok(())
    }
}

fn decode_anthropic_json(
    policy: &SseDecodePolicyTable,
    data: &Value,
    names: &BTreeMap<String, String>,
    preserve_chunks: bool,
) -> Result<StreamOutput, DecodedErrorDetail> {
    if !data.is_object() {
        return Err(parse_err("Anthropic JSON response must be an object", &[]));
    }
    if data["type"] == "error" || !data["error"].is_null() {
        return Err(extract_upstream_error(policy, data, "provider error", false, vec![]));
    }
    let content = array(data, "content", &[])?;
    let stop = validate_terminal(policy, data, "stop_reason", ANTHROPIC_STOP_TABLE, false, &[])?;

    let mut dec = AnthropicStreamDecoder::new(preserve_chunks);
    dec.stop = stop;
    if let Some(u) = data.get("usage").filter(|v| !v.is_null()) {
        if !u.is_object() {
            return Err(parse_err("Anthropic JSON `usage` must be an object", &[]));
        }
        dec.output.usage = parse_anthropic_usage(Some(u));
    }
    for (idx, block) in content.iter().enumerate() {
        let i = Some(idx as u64);
        dec.start_block(
            block,
            i,
            names,
            policy.allow_double_underscore_tool_fallback,
            &[],
        )?;
        dec.stop_block(i, &[])?;
    }
    if matches!(dec.stop, Some(TerminalKind::ToolUse)) && dec.output.calls.is_empty() {
        return Err(parse_err("Anthropic stop_reason=tool_use without tool calls", &[]));
    }
    dec.output.advance(StreamFrame::Complete, &[])?;
    dec.output.finish(&[])
}

// --- Responses / Codex Decoder ---

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResponsesItemKind {
    Message,
    FunctionCall,
    Reasoning,
}

// @table:decisions object=ResponsesItem module=inference_sse_decode_chip kind=item_type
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

// @table:decisions object=ResponsesSse module=inference_sse_decode_chip kind=event_type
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

// @table:transitions object=ResponsesCall module=inference_sse_decode_chip initial=Unknown
const CALL_TRANSITIONS: &[(CallPhase, CallFrame, CallPhase)] = &[
    (CallPhase::Unknown, CallFrame::Start, CallPhase::Pending),
    (CallPhase::Unknown, CallFrame::Finish, CallPhase::Finished),
    (CallPhase::Pending, CallFrame::Delta, CallPhase::Pending),
    (CallPhase::Pending, CallFrame::Finish, CallPhase::Finished),
    (CallPhase::Finished, CallFrame::Finish, CallPhase::Finished),
];

struct ResponseCall {
    id: String,
    has_explicit_call_id: bool,
    provisional_id: Option<String>,
    item_id: Option<String>,
    name: String,
    pending: Option<String>,
}

fn resolve_call<'a>(
    calls: &'a mut Vec<ResponseCall>,
    item: &Value,
    frame: CallFrame,
    sse_tail: &[String],
) -> Result<&'a mut ResponseCall, DecodedErrorDetail> {
    let id = optional_id(item, "call_id", sse_tail)?;
    let item_id = optional_id(item, "item_id", sse_tail)?;
    let output_id = optional_id(item, "id", sse_tail)?;
    if item_id.zip(output_id).is_some_and(|(a, b)| a != b) {
        return Err(parse_err("function_call item_id conflicts with id", sse_tail));
    }
    let item_id = item_id.or(output_id);
    let key = id
        .or(item_id)
        .ok_or_else(|| parse_err("function_call missing call_id and item_id", sse_tail))?;
    let name = optional_id(item, "name", sse_tail)?;
    let mut matches = calls.iter().enumerate().filter(|(_, call)| {
        [id, item_id]
            .into_iter()
            .flatten()
            .any(|v| {
                call.id == v
                    || call.item_id.as_deref() == Some(v)
                    || call.provisional_id.as_deref() == Some(v)
            })
    });
    let existing = matches.next();
    if matches.next().is_some() {
        return Err(parse_err("ambiguous function_call matching multiple open calls", sse_tail));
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
        .ok_or_else(|| parse_err("invalid function_call state transition", sse_tail))?;
    if let Some((i, call)) = existing {
        let explicit_id_conflict = call.has_explicit_call_id && id.is_some_and(|v| v != call.id);
        if explicit_id_conflict
            || item_id.zip(call.item_id.as_deref()).is_some_and(|(a, b)| a != b)
            || name.is_some_and(|v| v != call.name)
        {
            return Err(parse_err("function_call metadata conflicts with prior event", sse_tail));
        }
        let call = &mut calls[i];
        if !call.has_explicit_call_id {
            if let Some(real_id) = id {
                if real_id != call.id && call.provisional_id.is_none() {
                    call.provisional_id = Some(call.id.clone());
                }
                call.id = real_id.to_owned();
                call.has_explicit_call_id = true;
            }
        }
        if call.item_id.is_none() {
            call.item_id = item_id.map(str::to_owned);
        }
        return Ok(call);
    }
    if next == CallPhase::Finished && item.get("arguments").is_none() {
        return Err(parse_err("finished function_call missing arguments", sse_tail));
    }
    let idx = calls.len();
    calls.push(ResponseCall {
        id: key.into(),
        has_explicit_call_id: id.is_some(),
        provisional_id: None,
        item_id: item_id.map(str::to_owned),
        name: name
            .ok_or_else(|| parse_err("new function_call missing name", sse_tail))?
            .into(),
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
    last_msg_text: Option<String>,
    last_msg_chunks: Vec<String>,
}

impl ResponsesStreamDecoder {
    fn new(preserve_chunks: bool) -> Self {
        Self {
            output: StreamOutput::with_preserve_chunks(preserve_chunks),
            ..Self::default()
        }
    }

    fn tail_vec(&self) -> Vec<String> {
        self.sse_tail.iter().cloned().collect()
    }

    fn finish_call(
        &mut self,
        item: &Value,
        names: &BTreeMap<String, String>,
        fallback: bool,
        tail: &[String],
    ) -> Result<(), DecodedErrorDetail> {
        let call = resolve_call(&mut self.calls, item, CallFrame::Finish, tail)?;
        let raw = match (item.get("arguments"), call.pending.as_deref()) {
            (Some(_), _) => string(item, "arguments", tail)?,
            (None, Some(buf)) => buf,
            (None, None) => return Ok(()),
        };
        let call_id = call.id.clone();
        let promoted_from = call.provisional_id.clone();
        let decoded = DecodedToolCall {
            call_id: call_id.clone(),
            name: decode_wire_tool_name(&call.name, names, fallback),
            arguments: parse_object_json_args(raw, tail)?,
        };
        call.pending = None;
        if let Some(old_id) = promoted_from {
            if let Some(prev) = self.output.calls.iter_mut().find(|c| c.call_id == old_id) {
                prev.call_id = call_id;
            }
        }
        self.output.push_call(decoded, tail)
    }

    fn finish_item(
        &mut self,
        policy: &SseDecodePolicyTable,
        item: &Value,
        names: &BTreeMap<String, String>,
        emit_text: bool,
        tail: &[String],
    ) -> Result<(), DecodedErrorDetail> {
        let kind = lookup(RESPONSES_ITEM_TABLE, identity(item, "type", tail)?);
        if kind.is_some() && item.get("status").is_some_and(|v| !v.is_null()) {
            validate_terminal(policy, item, "status", RESPONSES_STATUS_TABLE, false, tail)?;
        }
        match kind {
            Some(ResponsesItemKind::FunctionCall) => {
                self.finish_call(
                    item,
                    names,
                    policy.allow_double_underscore_tool_fallback,
                    tail,
                )?;
            }
            Some(ResponsesItemKind::Message) => {
                let mut msg_text = String::new();
                let mut msg_chunks = Vec::new();
                for part in array(item, "content", tail)? {
                    if identity(part, "type", tail)? == "output_text" {
                        let s = string(part, "text", tail)?;
                        msg_text.push_str(s);
                        if self.output.preserve_chunks && !s.is_empty() {
                            msg_chunks.push(s.to_owned());
                        }
                        if emit_text {
                            self.output.push_text(s);
                        }
                    }
                }
                if emit_text {
                    self.last_msg_text = Some(msg_text);
                    if self.output.preserve_chunks {
                        self.last_msg_chunks = msg_chunks;
                    }
                }
            }
            Some(ResponsesItemKind::Reasoning)
                if item.get("summary").is_some_and(|v| !v.is_null()) =>
            {
                for s in array(item, "summary", tail)? {
                    let delta = string(s, "text", tail)?;
                    if !self.emitted_reasoning_delta && !delta.is_empty() {
                        self.output.push_reasoning(delta);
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
        policy: &SseDecodePolicyTable,
        data: &Value,
        names: &BTreeMap<String, String>,
        tail: &[String],
    ) -> Result<(), DecodedErrorDetail> {
        validate_terminal(policy, data, "status", RESPONSES_STATUS_TABLE, true, tail)?;
        if !data["incomplete_details"].is_null() {
            return Err(make_error_detail(
                DecodeFailureKind::ProviderIncomplete,
                None,
                "response terminated with incomplete_details",
                tail.to_vec(),
                None,
            ));
        }
        if data.get("output").is_some_and(|v| !v.is_null()) {
            let emit_text = self.output.text.is_empty();
            for item in array(data, "output", tail)? {
                self.finish_item(policy, item, names, emit_text, tail)?;
            }
        }
        if self.calls.iter().any(|c| c.pending.is_some()) {
            return Err(parse_err("pending function_call remained open at response completion", tail));
        }
        self.output.usage = parse_responses_usage(data.get("usage"));
        self.output.advance(StreamFrame::Complete, tail)
    }

    fn fold_event(
        &mut self,
        policy: &SseDecodePolicyTable,
        evt: &Value,
        names: &BTreeMap<String, String>,
    ) -> Result<(), DecodedErrorDetail> {
        if !evt.is_object() {
            return Err(parse_err("Responses SSE frame must be a JSON object", &self.tail_vec()));
        }
        push_sse_tail(&mut self.sse_tail, policy.sse_tail_window, evt);
        let tail = self.tail_vec();

        if !evt["error"].is_null()
            || evt
                .get("response")
                .and_then(|r| r.get("error"))
                .is_some_and(|v| !v.is_null())
        {
            let fallback = non_empty_str(evt.get("type")).unwrap_or("provider error");
            return Err(extract_upstream_error(policy, evt, fallback, false, tail));
        }

        let event_type = identity(evt, "type", &tail)?;
        let Some(kind) = lookup(RESPONSES_SSE_TABLE, event_type) else {
            return Ok(());
        };
        self.output.advance(StreamFrame::Data, &tail)?;

        match kind {
            ResponsesSseKind::OutputTextDelta => {
                self.output.push_text(string(evt, "delta", &tail)?);
            }
            ResponsesSseKind::ReasoningTextDelta => {
                let delta = string(evt, "delta", &tail)?;
                if !delta.is_empty() {
                    self.emitted_reasoning_delta = true;
                    self.output.push_reasoning(delta);
                }
            }
            ResponsesSseKind::OutputItemAdded => {
                let item = &evt["item"];
                let item_kind = lookup(RESPONSES_ITEM_TABLE, identity(item, "type", &tail)?);
                if item_kind == Some(ResponsesItemKind::FunctionCall) {
                    let call = resolve_call(&mut self.calls, item, CallFrame::Start, &tail)?;
                    call.pending = Some(match item.get("arguments") {
                        Some(_) => string(item, "arguments", &tail)?.into(),
                        None => String::new(),
                    });
                }
            }
            ResponsesSseKind::FunctionCallArgsDelta => {
                let call = resolve_call(&mut self.calls, evt, CallFrame::Delta, &tail)?;
                call.pending
                    .as_mut()
                    .ok_or_else(|| parse_err("function_call delta without pending call", &tail))?
                    .push_str(string(evt, "delta", &tail)?);
            }
            ResponsesSseKind::FunctionCallArgsDone => {
                self.finish_call(
                    evt,
                    names,
                    policy.allow_double_underscore_tool_fallback,
                    &tail,
                )?;
            }
            ResponsesSseKind::OutputItemDone => {
                let emit_text = self.output.text.is_empty();
                self.finish_item(policy, &evt["item"], names, emit_text, &tail)?;
            }
            ResponsesSseKind::ResponseCompleted => {
                validate_terminal(policy, evt, "status", RESPONSES_STATUS_TABLE, true, &tail)?;
                self.complete(policy, &evt["response"], names, &tail)?;
            }
            ResponsesSseKind::ResponseIncomplete => {
                return Err(make_error_detail(
                    DecodeFailureKind::ProviderIncomplete,
                    None,
                    "model stream ended with response.incomplete",
                    tail,
                    Some("response.incomplete".to_owned()),
                ));
            }
            ResponsesSseKind::ResponseFailed => {
                return Err(extract_upstream_error(policy, evt, event_type, false, tail));
            }
        }
        Ok(())
    }
}

fn decode_responses_json(
    policy: &SseDecodePolicyTable,
    data: &Value,
    names: &BTreeMap<String, String>,
    preserve_chunks: bool,
) -> Result<StreamOutput, DecodedErrorDetail> {
    if !data.is_object() {
        return Err(parse_err("Responses JSON response must be an object", &[]));
    }
    if data["type"] == "error" || !data["error"].is_null() {
        return Err(extract_upstream_error(policy, data, "provider error", false, vec![]));
    }
    if data.get("status").is_none_or(Value::is_null) {
        return Err(make_error_detail(
            DecodeFailureKind::ProviderIncomplete,
            None,
            "Responses JSON response missing terminal `status`",
            vec![],
            None,
        ));
    }

    let mut dec = ResponsesStreamDecoder::new(preserve_chunks);
    dec.complete(policy, data, names, &[])?;

    if let Some(declared_raw) = data.get("output_text").filter(|v| !v.is_null()) {
        let declared = declared_raw
            .as_str()
            .ok_or_else(|| parse_err("Responses JSON `output_text` must be a string", &[]))?;
        if declared != dec.output.text {
            if dec.last_msg_text.as_deref() == Some(declared) {
                dec.output.text = dec.last_msg_text.take().unwrap_or_default();
                if dec.output.preserve_chunks {
                    dec.output.text_chunks = std::mem::take(&mut dec.last_msg_chunks);
                }
            } else {
                return Err(parse_err(
                    "Responses JSON `output_text` disagrees with output messages",
                    &[],
                ));
            }
        }
    }

    dec.output.finish(&[])
}

// --- OpenAI Chat Completions Decoder ---

fn parse_openai_chat_usage(u: Option<&Value>) -> Option<DecodedUsage> {
    let obj = u?.as_object()?;
    let input_tokens = obj.get("prompt_tokens").and_then(Value::as_u64);
    let output_tokens = obj.get("completion_tokens").and_then(Value::as_u64);
    let total_tokens = obj.get("total_tokens").and_then(Value::as_u64);
    let cached_input_tokens = obj
        .get("prompt_tokens_details")
        .and_then(|d| d.get("cached_tokens"))
        .or_else(|| obj.get("prompt_cache_hit_tokens"))
        .and_then(Value::as_u64);
    if input_tokens.is_none() && output_tokens.is_none() && total_tokens.is_none() {
        return None;
    }
    Some(DecodedUsage {
        input_tokens,
        output_tokens,
        cached_input_tokens,
        total_tokens,
    })
}

struct OpenAiChatPendingTool {
    index: u64,
    id: String,
    name: String,
    arguments: String,
}

#[derive(Default)]
struct OpenAiChatStreamDecoder {
    output: StreamOutput,
    tools: Vec<OpenAiChatPendingTool>,
    sse_tail: VecDeque<String>,
}

impl OpenAiChatStreamDecoder {
    fn new(preserve_chunks: bool) -> Self {
        Self {
            output: StreamOutput::with_preserve_chunks(preserve_chunks),
            ..Self::default()
        }
    }

    fn tail_vec(&self) -> Vec<String> {
        self.sse_tail.iter().cloned().collect()
    }

    fn flush_tools(
        &mut self,
        names: &BTreeMap<String, String>,
        fallback: bool,
        tail: &[String],
    ) -> Result<(), DecodedErrorDetail> {
        self.tools.sort_by_key(|t| t.index);
        let tools = std::mem::take(&mut self.tools);
        for t in tools {
            if t.id.trim().is_empty() {
                return Err(parse_err("OpenAI chat tool_call missing `id`", tail));
            }
            if t.name.trim().is_empty() {
                return Err(parse_err("OpenAI chat tool_call missing `function.name`", tail));
            }
            let args = if t.arguments.trim().is_empty() {
                BTreeMap::new()
            } else {
                parse_object_json_args(&t.arguments, tail)?
            };
            self.output.push_call(
                DecodedToolCall {
                    call_id: t.id,
                    name: decode_wire_tool_name(&t.name, names, fallback),
                    arguments: args,
                },
                tail,
            )?;
        }
        Ok(())
    }

    fn fold_event(
        &mut self,
        policy: &SseDecodePolicyTable,
        evt: &Value,
        names: &BTreeMap<String, String>,
    ) -> Result<(), DecodedErrorDetail> {
        if !evt.is_object() {
            return Err(parse_err(
                "OpenAI chat SSE frame must be a JSON object",
                &self.tail_vec(),
            ));
        }
        push_sse_tail(&mut self.sse_tail, policy.sse_tail_window, evt);
        let tail = self.tail_vec();

        if !evt["error"].is_null() || evt["type"] == "error" {
            return Err(extract_upstream_error(
                policy,
                evt,
                "provider error",
                false,
                tail,
            ));
        }
        if let Some(usage) = parse_openai_chat_usage(evt.get("usage")) {
            self.output.usage = Some(usage);
        }

        let Some(choices) = evt.get("choices").and_then(Value::as_array) else {
            return if evt.get("choices").is_some_and(|v| !v.is_null()) {
                Err(parse_err("expected `choices` array", &tail))
            } else {
                Ok(())
            };
        };
        if choices.is_empty() {
            return Ok(());
        }
        let choice = choices
            .first()
            .filter(|c| c.is_object())
            .ok_or_else(|| parse_err("OpenAI chat choice[0] must be a JSON object", &tail))?;

        if let Some(delta) = choice.get("delta").filter(|v| !v.is_null()) {
            let delta_obj = delta
                .as_object()
                .ok_or_else(|| parse_err("expected `delta` object", &tail))?;
            if let Some(content) = delta_obj.get("content").and_then(Value::as_str) {
                if !content.is_empty() {
                    self.output.advance(StreamFrame::Data, &tail)?;
                    self.output.push_text(content);
                }
            }
            if let Some(reasoning) = delta_obj
                .get("reasoning_content")
                .or_else(|| delta_obj.get("reasoning"))
                .and_then(Value::as_str)
            {
                if !reasoning.is_empty() {
                    self.output.advance(StreamFrame::Data, &tail)?;
                    self.output.push_reasoning(reasoning);
                }
            }
            if let Some(tc_arr) = delta_obj.get("tool_calls").filter(|v| !v.is_null()) {
                let items = tc_arr
                    .as_array()
                    .ok_or_else(|| parse_err("expected `delta.tool_calls` array", &tail))?;
                if !items.is_empty() {
                    self.output.advance(StreamFrame::Data, &tail)?;
                }
                for (pos, tc) in items.iter().enumerate() {
                    let index = tc
                        .get("index")
                        .and_then(Value::as_u64)
                        .unwrap_or(pos as u64);
                    let id_opt = optional_id(tc, "id", &tail)?;
                    let func = tc.get("function");
                    let name_opt = func.and_then(|f| optional_id(f, "name", &tail).transpose()).transpose()?;
                    let args_opt = func
                        .and_then(|f| f.get("arguments"))
                        .and_then(Value::as_str);

                    if let Some(existing) = self.tools.iter_mut().find(|t| t.index == index) {
                        if let Some(id) = id_opt {
                            if existing.id.is_empty() {
                                existing.id = id.to_owned();
                            } else if existing.id != id {
                                return Err(parse_err(
                                    "conflicting tool_call id in delta",
                                    &tail,
                                ));
                            }
                        }
                        if let Some(name) = name_opt {
                            if existing.name.is_empty() {
                                existing.name = name.to_owned();
                            } else if existing.name != name {
                                return Err(parse_err(
                                    "conflicting tool_call name in delta",
                                    &tail,
                                ));
                            }
                        }
                        if let Some(args) = args_opt {
                            existing.arguments.push_str(args);
                        }
                    } else {
                        self.tools.push(OpenAiChatPendingTool {
                            index,
                            id: id_opt.unwrap_or_default().to_owned(),
                            name: name_opt.unwrap_or_default().to_owned(),
                            arguments: args_opt.unwrap_or_default().to_owned(),
                        });
                    }
                }
            }
        }

        if let Some(finish_reason) = optional_id(choice, "finish_reason", &tail)? {
            match lookup(OPENAI_CHAT_FINISH_TABLE, finish_reason) {
                Some(kind @ (TerminalKind::Success | TerminalKind::ToolUse)) => {
                    self.flush_tools(names, policy.allow_double_underscore_tool_fallback, &tail)?;
                    if matches!(kind, TerminalKind::ToolUse) && self.output.calls.is_empty() {
                        return Err(parse_err(
                            "OpenAI chat finish_reason=tool_calls without tool calls",
                            &tail,
                        ));
                    }
                    self.output.advance(StreamFrame::Complete, &tail)?;
                }
                Some(TerminalKind::Incomplete) => {
                    return Err(make_error_detail(
                        DecodeFailureKind::ProviderIncomplete,
                        None,
                        format!("model stopped with incomplete finish_reason={finish_reason}"),
                        tail,
                        Some(finish_reason.to_owned()),
                    ));
                }
                Some(TerminalKind::Failed) => {
                    return Err(make_error_detail(
                        DecodeFailureKind::ProviderError,
                        Some(false),
                        format!("model failed with finish_reason={finish_reason}"),
                        tail,
                        Some(finish_reason.to_owned()),
                    ));
                }
                None => {
                    return Err(parse_err(
                        format!("unknown terminal `finish_reason` value `{finish_reason}`"),
                        &tail,
                    ));
                }
            }
        }
        Ok(())
    }
}

fn decode_openai_chat_json(
    policy: &SseDecodePolicyTable,
    data: &Value,
    names: &BTreeMap<String, String>,
    preserve_chunks: bool,
) -> Result<StreamOutput, DecodedErrorDetail> {
    if !data.is_object() {
        return Err(parse_err("terminal payload must be a JSON object", &[]));
    }
    if !data["error"].is_null() || data["type"] == "error" {
        return Err(extract_upstream_error(
            policy,
            data,
            "provider terminal error",
            false,
            vec![],
        ));
    }
    let choices = array(data, "choices", &[])?;
    let choice = choices
        .first()
        .filter(|c| c.is_object())
        .ok_or_else(|| parse_err("OpenAI chat JSON response missing `choices[0]`", &[]))?;
    let term_kind = validate_terminal(
        policy,
        choice,
        "finish_reason",
        OPENAI_CHAT_FINISH_TABLE,
        false,
        &[],
    )?;

    let mut output = StreamOutput::with_preserve_chunks(preserve_chunks);
    output.usage = parse_openai_chat_usage(data.get("usage"));

    let msg = choice
        .get("message")
        .filter(|m| m.is_object())
        .ok_or_else(|| parse_err("OpenAI chat JSON choice[0] missing `message` object", &[]))?;
    if let Some(reasoning) = msg
        .get("reasoning_content")
        .or_else(|| msg.get("reasoning"))
        .and_then(Value::as_str)
    {
        output.push_reasoning(reasoning);
    }
    if let Some(content) = msg.get("content").and_then(Value::as_str) {
        output.push_text(content);
    } else if msg.get("content").is_some_and(|v| !v.is_null()) {
        return Err(parse_err("expected `message.content` string or null", &[]));
    }
    if let Some(tc_arr) = msg.get("tool_calls").filter(|v| !v.is_null()) {
        let items = tc_arr
            .as_array()
            .ok_or_else(|| parse_err("expected `message.tool_calls` array", &[]))?;
        for tc in items {
            let id = identity(tc, "id", &[])?;
            let func = tc
                .get("function")
                .filter(|f| f.is_object())
                .ok_or_else(|| parse_err("OpenAI chat tool_call missing `function` object", &[]))?;
            let raw_name = identity(func, "name", &[])?;
            let args = match func.get("arguments") {
                None | Some(Value::Null) => BTreeMap::new(),
                Some(Value::String(raw)) => {
                    if raw.trim().is_empty() {
                        BTreeMap::new()
                    } else {
                        parse_object_json_args(raw, &[])?
                    }
                }
                Some(Value::Object(obj)) => obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                Some(_) => {
                    return Err(parse_err(
                        "OpenAI chat tool_call `function.arguments` must be JSON string or object",
                        &[],
                    ));
                }
            };
            output.push_call(
                DecodedToolCall {
                    call_id: id.to_owned(),
                    name: decode_wire_tool_name(
                        raw_name,
                        names,
                        policy.allow_double_underscore_tool_fallback,
                    ),
                    arguments: args,
                },
                &[],
            )?;
        }
    }
    if matches!(term_kind, Some(TerminalKind::ToolUse)) && output.calls.is_empty() {
        return Err(parse_err(
            "OpenAI chat finish_reason=tool_calls without tool calls",
            &[],
        ));
    }
    output.advance(StreamFrame::Complete, &[])?;
    output.finish(&[])
}

// --- Timing & Envelope Assembly ---

#[derive(Default)]
struct CharCountingWriter {
    chars: usize,
    pending: [u8; 4],
    pending_len: usize,
}
impl CharCountingWriter {
    fn count_str(&mut self, s: &str) {
        self.chars = self.chars.saturating_add(s.chars().count());
    }
    fn finish(mut self) -> usize {
        if self.pending_len > 0 {
            self.chars = self.chars.saturating_add(1);
            self.pending_len = 0;
        }
        self.chars
    }
}
impl Write for CharCountingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut slice = buf;
        if self.pending_len > 0 {
            while self.pending_len < 4 && !slice.is_empty() {
                self.pending[self.pending_len] = slice[0];
                self.pending_len += 1;
                slice = &slice[1..];
                if let Ok(s) = std::str::from_utf8(&self.pending[..self.pending_len]) {
                    self.chars = self.chars.saturating_add(s.chars().count());
                    self.pending_len = 0;
                    break;
                }
            }
            if self.pending_len == 4 {
                self.chars = self.chars.saturating_add(1);
                self.pending_len = 0;
            }
        }
        match std::str::from_utf8(slice) {
            Ok(s) => self.count_str(s),
            Err(err) => {
                let valid = err.valid_up_to();
                if valid > 0 {
                    if let Ok(s) = std::str::from_utf8(&slice[..valid]) {
                        self.count_str(s);
                    }
                }
                let rem = &slice[valid..];
                if err.error_len().is_some() || rem.len() >= 4 {
                    self.chars = self.chars.saturating_add(rem.len());
                } else {
                    self.pending[..rem.len()].copy_from_slice(rem);
                    self.pending_len = rem.len();
                }
            }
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
            gen_chars = gen_chars
                .saturating_add(tc.name.chars().count())
                .saturating_add(cw.finish());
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

fn decode_sse_stream(
    policy: &SseDecodePolicyTable,
    lines: &[String],
    names: &BTreeMap<String, String>,
    preserve_chunks: bool,
) -> Result<StreamOutput, DecodedErrorDetail> {
    match policy.protocol {
        DecodeProtocol::Anthropic => {
            let mut dec = AnthropicStreamDecoder::new(preserve_chunks);
            for line in lines {
                let evt: Value = serde_json::from_str(line).map_err(|e| {
                    parse_err(format!("invalid JSON in SSE frame: {e}"), &dec.tail_vec())
                })?;
                dec.fold_event(policy, &evt, names)?;
            }
            let tail = dec.tail_vec();
            dec.output.finish(&tail)
        }
        DecodeProtocol::Responses | DecodeProtocol::CodexResponses => {
            let mut dec = ResponsesStreamDecoder::new(preserve_chunks);
            for line in lines {
                let evt: Value = serde_json::from_str(line).map_err(|e| {
                    parse_err(format!("invalid JSON in SSE frame: {e}"), &dec.tail_vec())
                })?;
                dec.fold_event(policy, &evt, names)?;
            }
            let tail = dec.tail_vec();
            dec.output.finish(&tail)
        }
        DecodeProtocol::OpenAiChat => {
            let mut dec = OpenAiChatStreamDecoder::new(preserve_chunks);
            for line in lines {
                let evt: Value = serde_json::from_str(line).map_err(|e| {
                    parse_err(format!("invalid JSON in SSE frame: {e}"), &dec.tail_vec())
                })?;
                dec.fold_event(policy, &evt, names)?;
            }
            let tail = dec.tail_vec();
            dec.output.finish(&tail)
        }
    }
}

pub fn decode_request(
    policy: &SseDecodePolicyTable,
    req: &SseDecodeRequest,
) -> Result<Result<DecodedStepOutput, DecodedErrorDetail>, i64> {
    if policy.chars_per_token_est_x10 == 0 {
        return Err(ERR_INVALID_TABLE);
    }
    if req.model.trim().is_empty() {
        return Err(ERR_INVALID_INPUT);
    }
    let has_sse = req.sse_data_lines.is_some();
    let has_json = req.json_response.is_some();
    let Some((_, _, mode)) = find_rule(PAYLOAD_MODE_TABLE, |(s, j, _)| *s == has_sse && *j == has_json)
        .ok()
        .flatten()
    else {
        return Err(ERR_INVALID_INPUT);
    };

    let preserve_chunks = req
        .preserve_chunk_boundaries
        .unwrap_or(policy.preserve_chunk_boundaries);

    let stream_res = match mode {
        PayloadMode::SseStream => {
            let lines = req.sse_data_lines.as_deref().unwrap_or(&[]);
            decode_sse_stream(policy, lines, &req.wire_to_internal_tools, preserve_chunks)
        }
        PayloadMode::NonStreamJson => {
            let data = req.json_response.as_ref().unwrap_or(&Value::Null);
            match policy.protocol {
                DecodeProtocol::Anthropic => decode_anthropic_json(
                    policy,
                    data,
                    &req.wire_to_internal_tools,
                    preserve_chunks,
                ),
                DecodeProtocol::Responses | DecodeProtocol::CodexResponses => decode_responses_json(
                    policy,
                    data,
                    &req.wire_to_internal_tools,
                    preserve_chunks,
                ),
                DecodeProtocol::OpenAiChat => decode_openai_chat_json(
                    policy,
                    data,
                    &req.wire_to_internal_tools,
                    preserve_chunks,
                ),
            }
        }
    };

    let finished = match stream_res {
        Ok(f) => f,
        Err(detail) => return Ok(Err(detail)),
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
    Ok(Ok(DecodedStepOutput {
        text: finished.text,
        reasoning: finished.reasoning,
        tool_calls: finished.calls,
        usage: finished.usage,
        timing,
        text_chunks: preserve_chunks.then_some(finished.text_chunks),
        reasoning_chunks: preserve_chunks.then_some(finished.reasoning_chunks),
    }))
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
    let Ok(policy) = serde_json::from_slice::<SseDecodePolicyTable>(table) else {
        return ERR_INVALID_TABLE;
    };
    let Ok(req) = serde_json::from_slice::<SseDecodeRequest>(input) else {
        return ERR_INVALID_INPUT;
    };
    let outcome = match decode_request(&policy, &req) {
        Ok(Ok(ok)) => DecodeOutcome::Ok(ok),
        Ok(Err(detail)) => {
            if policy.error_mode == DecodeErrorMode::RefuseCode {
                return ERR_RULE_REFUSED;
            }
            DecodeOutcome::Error(detail)
        }
        Err(code) => return code,
    };
    let mut counter = ByteCounter(0);
    if serde_json::to_writer(&mut counter, &outcome).is_err() {
        return ERR_RULE_REFUSED;
    }
    if counter.0 > out.len() {
        return ERR_OUTPUT_TOO_SMALL;
    }
    let mut writer = SliceWriter { buf: out, pos: 0 };
    if serde_json::to_writer(&mut writer, &outcome).is_err() {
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

    fn run_eval(policy: Value, req: Value) -> DecodeOutcome {
        let mut out = vec![0u8; 32_768];
        let n = eval_bytes(
            policy.to_string().as_bytes(),
            req.to_string().as_bytes(),
            &mut out,
        );
        assert!(n > 0, "expected positive byte count, got {n}");
        serde_json::from_slice(&out[..n as usize]).unwrap()
    }

    #[test]
    fn decodes_anthropic_stream_with_chunks_usage_and_timing() {
        let policy = serde_json::json!({
            "protocol": "anthropic",
            "preserve_chunk_boundaries": true
        });
        let req = serde_json::json!({
            "model": "claude-sonnet-4",
            "duration_ms": 1000,
            "first_token_ms": 200,
            "wire_to_internal_tools": { "fs__read": "fs.read" },
            "sse_data_lines": [
                r#"{"type":"message_start","message":{"usage":{"input_tokens":100,"cache_read_input_tokens":800,"cache_creation_input_tokens":100}}}"#,
                r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"plan"}}"#,
                r#"{"type":"content_block_stop","index":0}"#,
                r#"{"type":"content_block_start","index":1,"content_block":{"type":"text","text":"a"}}"#,
                r#"{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"b"}}"#,
                r#"{"type":"content_block_stop","index":1}"#,
                r#"{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"t1","name":"fs__read"}}"#,
                r#"{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"a\"}"}}"#,
                r#"{"type":"content_block_stop","index":2}"#,
                r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":40}}"#,
                r#"{"type":"message_stop"}"#
            ]
        });
        let DecodeOutcome::Ok(parsed) = run_eval(policy, req) else {
            panic!("expected DecodeOutcome::Ok");
        };
        assert_eq!(parsed.text, "ab");
        assert_eq!(parsed.text_chunks, Some(vec!["a".into(), "b".into()]));
        assert_eq!(parsed.reasoning, "plan");
        assert_eq!(parsed.reasoning_chunks, Some(vec!["plan".into()]));
        assert_eq!(parsed.tool_calls[0].name, "fs.read");
        let usage = parsed.usage.unwrap();
        assert_eq!(usage.input_tokens, Some(1000));
        assert_eq!(usage.cached_input_tokens, Some(800));
        assert_eq!(parsed.timing.cache_hit_rate, Some(80.0));
        assert_eq!(parsed.timing.tokens_per_sec, 50.0);
    }

    #[test]
    fn decodes_responses_stream_and_preserves_chunk_boundaries() {
        let policy = serde_json::json!({
            "protocol": "responses",
            "preserve_chunk_boundaries": true
        });
        let req = serde_json::json!({
            "model": "gpt-test",
            "duration_ms": 500,
            "first_token_ms": 100,
            "sse_data_lines": [
                r#"{"type":"response.reasoning.delta","delta":"step1 "}"#,
                r#"{"type":"response.reasoning_text.delta","delta":"step2"}"#,
                r#"{"type":"response.output_text.delta","delta":"hello "}"#,
                r#"{"type":"response.output_text.delta","delta":"world"}"#,
                r#"{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":50,"output_tokens":20}}}"#
            ]
        });
        let DecodeOutcome::Ok(parsed) = run_eval(policy, req) else {
            panic!("expected DecodeOutcome::Ok");
        };
        assert_eq!(parsed.text, "hello world");
        assert_eq!(parsed.text_chunks, Some(vec!["hello ".into(), "world".into()]));
        assert_eq!(parsed.reasoning, "step1 step2");
        assert_eq!(parsed.reasoning_chunks, Some(vec!["step1 ".into(), "step2".into()]));
    }

    #[test]
    fn decodes_direct_non_stream_anthropic_json_and_errors() {
        let policy = serde_json::json!({
            "protocol": "anthropic",
            "allow_double_underscore_tool_fallback": true
        });
        let req = serde_json::json!({
            "model": "claude-sonnet-4",
            "duration_ms": 200,
            "json_response": {
                "stop_reason": "tool_use",
                "usage": { "input_tokens": 20, "cache_read_input_tokens": 80, "output_tokens": 10 },
                "content": [
                    { "type": "thinking", "thinking": "check" },
                    { "type": "text", "text": "ok" },
                    { "type": "tool_use", "id": "tu1", "name": "fs__stat", "input": { "path": "." } }
                ]
            }
        });
        let DecodeOutcome::Ok(parsed) = run_eval(policy.clone(), req) else {
            panic!("expected DecodeOutcome::Ok");
        };
        assert_eq!(parsed.text, "ok");
        assert_eq!(parsed.reasoning, "check");
        assert_eq!(parsed.tool_calls[0].name, "fs.stat");
        assert_eq!(parsed.text_chunks, None);

        let max_tok = serde_json::json!({
            "model": "claude-sonnet-4",
            "json_response": {
                "stop_reason": "max_tokens",
                "content": [{ "type": "text", "text": "cut" }]
            }
        });
        let DecodeOutcome::Error(err) = run_eval(policy.clone(), max_tok) else {
            panic!("expected error");
        };
        assert_eq!(err.error_code, "provider.incomplete");
        assert!(err.retryable);

        let refused = serde_json::json!({
            "model": "claude-sonnet-4",
            "json_response": {
                "stop_reason": "refusal",
                "content": []
            }
        });
        let DecodeOutcome::Error(err) = run_eval(policy.clone(), refused) else {
            panic!("expected error");
        };
        assert_eq!(err.error_code, "provider.error");
        assert!(!err.retryable);

        let missing_content = serde_json::json!({
            "model": "claude-sonnet-4",
            "json_response": { "stop_reason": "end_turn" }
        });
        let DecodeOutcome::Error(err) = run_eval(policy, missing_content) else {
            panic!("expected error");
        };
        assert_eq!(err.error_code, "provider.parse");
        assert!(!err.retryable);
    }

    #[test]
    fn decodes_direct_non_stream_responses_json_reconciles_output_text_and_errors() {
        let policy = serde_json::json!({
            "protocol": "responses",
            "transient_error_kinds": ["rate_limit_error"]
        });
        let multi_msg = serde_json::json!({
            "model": "gpt-test",
            "preserve_chunk_boundaries": true,
            "json_response": {
                "status": "completed",
                "output_text": "final answer",
                "output": [
                    { "type": "message", "content": [{ "type": "output_text", "text": "preamble" }] },
                    { "type": "message", "content": [{ "type": "output_text", "text": "final answer" }] }
                ],
                "usage": { "input_tokens": 100, "output_tokens": 10 }
            }
        });
        let DecodeOutcome::Ok(parsed) = run_eval(policy.clone(), multi_msg) else {
            panic!("expected ok");
        };
        assert_eq!(parsed.text, "final answer");
        assert_eq!(parsed.text_chunks, Some(vec!["final answer".into()]));

        let conflict = serde_json::json!({
            "model": "gpt-test",
            "json_response": {
                "status": "completed",
                "output_text": "different",
                "output": [
                    { "type": "message", "content": [{ "type": "output_text", "text": "actual" }] }
                ]
            }
        });
        let DecodeOutcome::Error(err) = run_eval(policy.clone(), conflict) else {
            panic!("expected error");
        };
        assert_eq!(err.error_code, "provider.parse");
        assert!(!err.retryable);

        let missing_status = serde_json::json!({
            "model": "gpt-test",
            "json_response": { "output": [] }
        });
        let DecodeOutcome::Error(err) = run_eval(policy.clone(), missing_status) else {
            panic!("expected error");
        };
        assert_eq!(err.error_code, "provider.incomplete");
        assert!(err.retryable);

        let upstream_err = serde_json::json!({
            "model": "gpt-test",
            "json_response": {
                "error": { "type": "rate_limit_error", "message": "slow down" }
            }
        });
        let DecodeOutcome::Error(err) = run_eval(policy, upstream_err) else {
            panic!("expected error");
        };
        assert_eq!(err.error_code, "provider.error");
        assert!(err.retryable);
        assert_eq!(err.message, "slow down");
        assert_eq!(err.upstream_kind.as_deref(), Some("rate_limit_error"));
    }

    #[test]
    fn structured_sse_errors_include_tail_window_and_respect_refuse_code_mode() {
        let policy = serde_json::json!({
            "protocol": "responses",
            "transient_error_kinds": ["rate_limit_error"],
            "sse_tail_window": 2
        });
        let req = serde_json::json!({
            "model": "gpt-x",
            "sse_data_lines": [
                r#"{"type":"response.created"}"#,
                r#"{"type":"response.output_text.delta","delta":"hi"}"#,
                r#"{"type":"response.failed","response":{"error":{"type":"rate_limit_error","message":"quota exceeded"}}}"#
            ]
        });
        let DecodeOutcome::Error(err) = run_eval(policy.clone(), req) else {
            panic!("expected structured error");
        };
        assert_eq!(err.error_code, "provider.error");
        assert!(err.retryable);
        assert_eq!(err.message, "quota exceeded");
        assert_eq!(
            err.sse_tail,
            vec!["response.output_text.delta", "response.failed"]
        );

        let ant_policy = serde_json::json!({
            "protocol": "anthropic",
            "transient_error_kinds": ["overloaded_error"],
            "sse_tail_window": 2
        });
        let ant_err_req = serde_json::json!({
            "model": "claude-x",
            "sse_data_lines": [
                r#"{"type":"ping"}"#,
                r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":"h"}}"#,
                r#"{"type":"error","error":{"type":"overloaded_error","message":"busy"}}"#
            ]
        });
        let DecodeOutcome::Error(ant_err) = run_eval(ant_policy, ant_err_req) else {
            panic!("expected anthropic error");
        };
        assert_eq!(ant_err.error_code, "provider.error");
        assert!(ant_err.retryable);
        assert_eq!(ant_err.sse_tail, vec!["content_block_start", "error"]);

        let mut out = [0xAAu8; 64];
        assert_eq!(
            eval_bytes(
                br#"{"protocol":"responses","error_mode":"refuse_code"}"#,
                br#"{"model":"gpt-x","sse_data_lines":["{\"type\":\"response.output_text.delta\",\"delta\":\"hi\"}"]}"#,
                &mut out
            ),
            ERR_RULE_REFUSED
        );
        assert_eq!(
            eval_bytes(
                br#"{"protocol":"responses"}"#,
                br#"{"model":"gpt-x"}"#,
                &mut out
            ),
            ERR_INVALID_INPUT
        );
        assert_eq!(
            eval_bytes(
                br#"{"protocol":"responses"}"#,
                br#"{"model":"gpt-x","sse_data_lines":[],"json_response":{}}"#,
                &mut out
            ),
            ERR_INVALID_INPUT
        );
        assert!(out.iter().all(|b| *b == 0xAA));
    }

    #[test]
    fn decodes_openai_chat_stream_json_and_errors() {
        let policy = serde_json::json!({
            "protocol": "openai-chat",
            "allow_double_underscore_tool_fallback": true,
            "preserve_chunk_boundaries": true,
            "transient_error_kinds": ["rate_limit_error"]
        });
        let req = serde_json::json!({
            "model": "qwen4-max",
            "duration_ms": 1000,
            "first_token_ms": 200,
            "wire_to_internal_tools": { "fs__read": "fs.read" },
            "sse_data_lines": [
                r#"{"object":"chat.completion.chunk","choices":[{"index":0,"delta":{"reasoning_content":"step 1"}}]}"#,
                r#"{"object":"chat.completion.chunk","choices":[{"index":0,"delta":{"content":"hello "}}]}"#,
                r#"{"object":"chat.completion.chunk","choices":[{"index":0,"delta":{"content":"world"}}]}"#,
                r#"{"object":"chat.completion.chunk","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"fs__read","arguments":"{\"path\":"}}]}}]}"#,
                r#"{"object":"chat.completion.chunk","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"a.rs\"}"}}]}}]}"#,
                r#"{"object":"chat.completion.chunk","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#,
                r#"{"object":"chat.completion.chunk","choices":[],"usage":{"prompt_tokens":100,"completion_tokens":20,"total_tokens":120,"prompt_tokens_details":{"cached_tokens":80}}}"#
            ]
        });
        let DecodeOutcome::Ok(parsed) = run_eval(policy.clone(), req) else {
            panic!("expected openai-chat ok");
        };
        assert_eq!(parsed.text, "hello world");
        assert_eq!(parsed.text_chunks, Some(vec!["hello ".into(), "world".into()]));
        assert_eq!(parsed.reasoning, "step 1");
        assert_eq!(parsed.reasoning_chunks, Some(vec!["step 1".into()]));
        assert_eq!(parsed.tool_calls[0].call_id, "call_1");
        assert_eq!(parsed.tool_calls[0].name, "fs.read");
        assert_eq!(parsed.tool_calls[0].arguments["path"], "a.rs");
        assert_eq!(parsed.usage.as_ref().unwrap().cached_input_tokens, Some(80));
        assert_eq!(parsed.timing.cache_hit_rate, Some(80.0));

        let json_req = serde_json::json!({
            "model": "qwen4-max",
            "duration_ms": 500,
            "json_response": {
                "choices": [{
                    "finish_reason": "stop",
                    "message": {
                        "role": "assistant",
                        "reasoning_content": "thought",
                        "content": "done"
                    }
                }],
                "usage": { "prompt_tokens": 50, "completion_tokens": 10, "prompt_cache_hit_tokens": 25 }
            }
        });
        let DecodeOutcome::Ok(json_out) = run_eval(policy.clone(), json_req) else {
            panic!("expected openai-chat non-stream json ok");
        };
        assert_eq!(json_out.text, "done");
        assert_eq!(json_out.reasoning, "thought");
        assert_eq!(json_out.usage.unwrap().cached_input_tokens, Some(25));

        let length_req = serde_json::json!({
            "model": "qwen4-max",
            "sse_data_lines": [
                r#"{"choices":[{"index":0,"delta":{"content":"cut"},"finish_reason":"length"}]}"#
            ]
        });
        let DecodeOutcome::Error(err) = run_eval(policy.clone(), length_req) else {
            panic!("expected incomplete");
        };
        assert_eq!(err.error_code, "provider.incomplete");
        assert!(err.retryable);

        let eof_req = serde_json::json!({
            "model": "qwen4-max",
            "sse_data_lines": [
                r#"{"choices":[{"index":0,"delta":{"content":"partial"}}]}"#
            ]
        });
        let DecodeOutcome::Error(eof_err) = run_eval(policy, eof_req) else {
            panic!("expected eof incomplete");
        };
        assert_eq!(eof_err.error_code, "provider.incomplete");
        assert!(eof_err.retryable);
    }

    #[test]
    fn responses_interleaved_calls_promote_late_call_id_and_reject_true_conflict() {
        let policy = serde_json::json!({
            "protocol": "responses",
            "preserve_chunks": false,
            "allow_double_underscore_tool_fallback": false,
            "strict_mode": true,
            "tool_name_map": {}
        });
        let req = serde_json::json!({
            "model": "auto",
            "sse_data_lines": [
                r#"{"type":"response.created","response":{"id":"resp_1"}}"#,
                r#"{"type":"response.output_item.added","item":{"type":"function_call","id":"fc_1","name":"fs_read"}}"#,
                r#"{"type":"response.function_call_arguments.delta","item_id":"fc_1","delta":"{\"path\":\"a.rs\"}"}"#,
                r#"{"type":"response.output_item.added","item":{"type":"function_call","id":"fc_2","name":"fs_read"}}"#,
                r#"{"type":"response.function_call_arguments.delta","item_id":"fc_2","delta":"{\"path\":\"b.rs\"}"}"#,
                r#"{"type":"response.output_item.added","item":{"type":"message","id":"msg_1"}}"#,
                r#"{"type":"response.content_part.added","item_id":"msg_1","part":{"type":"output_text","text":""}}"#,
                r#"{"type":"response.output_text.delta","item_id":"msg_1","delta":"checking"}"#,
                r#"{"type":"response.output_text.done","item_id":"msg_1","text":"checking"}"#,
                r#"{"type":"response.content_part.done","item_id":"msg_1","part":{"type":"output_text","text":"checking"}}"#,
                r#"{"type":"response.output_item.done","item":{"type":"message","id":"msg_1","status":"completed","content":[{"type":"output_text","text":"checking"}]}}"#,
                r#"{"type":"response.function_call_arguments.done","item_id":"fc_1","arguments":"{\"path\":\"a.rs\"}"}"#,
                r#"{"type":"response.output_item.done","item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"fs_read","status":"completed","arguments":"{\"path\":\"a.rs\"}"}}"#,
                r#"{"type":"response.function_call_arguments.done","item_id":"fc_2","arguments":"{\"path\":\"b.rs\"}"}"#,
                r#"{"type":"response.output_item.done","item":{"type":"function_call","id":"fc_2","call_id":"call_2","name":"fs_read","status":"completed","arguments":"{\"path\":\"b.rs\"}"}}"#,
                r#"{"type":"response.completed","response":{"status":"completed"}}"#
            ]
        });
        let DecodeOutcome::Ok(parsed) = run_eval(policy.clone(), req) else {
            panic!("expected late call_id promotion to decode cleanly");
        };
        assert_eq!(parsed.text, "checking");
        assert_eq!(parsed.tool_calls.len(), 2);
        assert_eq!(parsed.tool_calls[0].call_id, "call_1");
        assert_eq!(parsed.tool_calls[0].arguments["path"], "a.rs");
        assert_eq!(parsed.tool_calls[1].call_id, "call_2");
        assert_eq!(parsed.tool_calls[1].arguments["path"], "b.rs");

        // True conflict: two explicit, different call_ids for the same item MUST still error.
        let conflict_req = serde_json::json!({
            "model": "auto",
            "sse_data_lines": [
                r#"{"type":"response.created","response":{"id":"resp_2"}}"#,
                r#"{"type":"response.output_item.added","item":{"type":"function_call","id":"fc_9","call_id":"call_a","name":"fs_read"}}"#,
                r#"{"type":"response.output_item.done","item":{"type":"function_call","id":"fc_9","call_id":"call_b","name":"fs_read","status":"completed","arguments":"{}"}}"#,
                r#"{"type":"response.completed","response":{"status":"completed"}}"#
            ]
        });
        let DecodeOutcome::Error(err) = run_eval(policy, conflict_req) else {
            panic!("expected explicit call_id conflict error");
        };
        assert!(err.message.contains("function_call metadata conflicts with prior event"));
    }

    #[test]
    fn enforces_open_block_null_summary_tool_calls_duplicate_transient_and_split_utf8() {
        // 1. Orphan Anthropic content_block_delta fails closed.
        let ant_policy = serde_json::json!({ "protocol": "anthropic" });
        let orphan_delta = serde_json::json!({
            "model": "claude-x",
            "sse_data_lines": [
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"orphan"}}"#,
                r#"{"type":"message_stop"}"#
            ]
        });
        let DecodeOutcome::Error(err) = run_eval(ant_policy, orphan_delta) else {
            panic!("expected orphan content_block_delta error");
        };
        assert_eq!(err.error_code, "provider.parse");
        assert!(err.message.contains("without open content block"));

        // 2. Responses reasoning item with null summary succeeds cleanly.
        let resp_policy = serde_json::json!({
            "protocol": "responses",
            "transient_error_kinds": ["rate_limit_error", "RATE_LIMIT_ERROR"]
        });
        let null_summary = serde_json::json!({
            "model": "gpt-x",
            "json_response": {
                "status": "completed",
                "output": [
                    { "type": "reasoning", "summary": null },
                    { "type": "message", "content": [{ "type": "output_text", "text": "ok" }] }
                ]
            }
        });
        let DecodeOutcome::Ok(parsed) = run_eval(resp_policy.clone(), null_summary) else {
            panic!("expected null summary to be accepted");
        };
        assert_eq!(parsed.text, "ok");

        // 3. Duplicate transient_error_kinds still marks error retryable.
        let dup_transient = serde_json::json!({
            "model": "gpt-x",
            "json_response": {
                "error": { "type": "rate_limit_error", "message": "busy" }
            }
        });
        let DecodeOutcome::Error(terr) = run_eval(resp_policy, dup_transient) else {
            panic!("expected upstream error");
        };
        assert!(terr.retryable);

        // 4. OpenAI chat finish_reason=tool_calls without calls fails closed in SSE and JSON.
        let chat_policy = serde_json::json!({ "protocol": "openai-chat" });
        let chat_sse = serde_json::json!({
            "model": "gpt-x",
            "sse_data_lines": [
                r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#
            ]
        });
        let DecodeOutcome::Error(ce1) = run_eval(chat_policy.clone(), chat_sse) else {
            panic!("expected empty tool_calls SSE error");
        };
        assert_eq!(ce1.error_code, "provider.parse");
        let chat_json = serde_json::json!({
            "model": "gpt-x",
            "json_response": {
                "choices": [{
                    "finish_reason": "tool_calls",
                    "message": { "role": "assistant", "content": "" }
                }]
            }
        });
        let DecodeOutcome::Error(ce2) = run_eval(chat_policy, chat_json) else {
            panic!("expected empty tool_calls JSON error");
        };
        assert_eq!(ce2.error_code, "provider.parse");

        // 5. CharCountingWriter buffers split multi-byte UTF-8 and overlap returns ERR_INVALID_POINTER.
        let mut cw = CharCountingWriter::default();
        let bytes = "中".as_bytes();
        cw.write_all(&bytes[..1]).unwrap();
        cw.write_all(&bytes[1..]).unwrap();
        assert_eq!(cw.finish(), 1);
        assert_eq!(chip_eval(100, 16, 200, 16, 108, 8), ERR_INVALID_POINTER);
    }
}
