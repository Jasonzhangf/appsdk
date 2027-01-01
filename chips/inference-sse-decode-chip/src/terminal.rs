//! Stream lifecycle FSM and terminal status validation tables.

use crate::model::{DecodedErrorDetail, SseDecodePolicyTable};
use crate::protocol::{
    extract_upstream_error, identity, lookup, make_error_detail, DecodeFailureKind,
};
use serde_json::Value;
use table_engine::find_rule;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum StreamPhase {
    #[default]
    Reading,
    TerminalReceived,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StreamFrame {
    Data,
    Complete,
    Eof,
}

#[derive(Clone, Copy)]
pub(crate) enum TerminalKind {
    Success,
    ToolUse,
    Incomplete,
    Failed,
}

// @table:decisions object=ResponsesTerminal module=inference_sse_decode_chip kind=status
pub(crate) const RESPONSES_STATUS_TABLE: &[(&str, TerminalKind)] = &[
    ("completed", TerminalKind::Success),
    ("incomplete", TerminalKind::Incomplete),
    ("in_progress", TerminalKind::Incomplete),
    ("queued", TerminalKind::Incomplete),
    ("failed", TerminalKind::Failed),
    ("cancelled", TerminalKind::Failed),
];

// @table:decisions object=AnthropicTerminal module=inference_sse_decode_chip kind=stop_reason
pub(crate) const ANTHROPIC_STOP_TABLE: &[(&str, TerminalKind)] = &[
    ("end_turn", TerminalKind::Success),
    ("stop_sequence", TerminalKind::Success),
    ("tool_use", TerminalKind::ToolUse),
    ("max_tokens", TerminalKind::Incomplete),
    ("model_context_window_exceeded", TerminalKind::Incomplete),
    ("pause_turn", TerminalKind::Incomplete),
    ("refusal", TerminalKind::Failed),
];

// @table:decisions object=OpenAiChatTerminal module=inference_sse_decode_chip kind=finish_reason
pub(crate) const OPENAI_CHAT_FINISH_TABLE: &[(&str, TerminalKind)] = &[
    ("stop", TerminalKind::Success),
    ("tool_calls", TerminalKind::ToolUse),
    ("function_call", TerminalKind::ToolUse),
    ("length", TerminalKind::Incomplete),
    ("content_filter", TerminalKind::Failed),
];

// @table:transitions object=SseStream module=inference_sse_decode_chip initial=Reading
const STREAM_TRANSITIONS: &[(StreamPhase, StreamFrame, StreamPhase)] = &[
    (
        StreamPhase::Reading,
        StreamFrame::Data,
        StreamPhase::Reading,
    ),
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

pub(crate) fn advance_stream_phase(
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
        |v, key, opt| {
            opt && v.get(key).is_none_or(Value::is_null)
                && !(!v["error"].is_null() || v["type"] == "error")
        },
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

pub(crate) fn validate_terminal(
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
