//! Anthropic Messages SSE decision tables and usage normalization.

use crate::model::DecodedUsage;
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnthropicBlockKind {
    Thinking,
    Text,
    ToolUse,
}

// @table:decisions object=AnthropicBlock module=inference_sse_decode_chip kind=block_type
pub(crate) const ANTHROPIC_BLOCK_TABLE: &[(&str, AnthropicBlockKind)] = &[
    ("thinking", AnthropicBlockKind::Thinking),
    ("text", AnthropicBlockKind::Text),
    ("tool_use", AnthropicBlockKind::ToolUse),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnthropicSseKind {
    MessageStart,
    ContentBlockStart,
    ContentBlockDelta,
    ContentBlockStop,
    MessageDelta,
    MessageStop,
    Error,
}

// @table:decisions object=AnthropicSse module=inference_sse_decode_chip kind=event_type
pub(crate) const ANTHROPIC_SSE_TABLE: &[(&str, AnthropicSseKind)] = &[
    ("message_start", AnthropicSseKind::MessageStart),
    ("content_block_start", AnthropicSseKind::ContentBlockStart),
    ("content_block_delta", AnthropicSseKind::ContentBlockDelta),
    ("content_block_stop", AnthropicSseKind::ContentBlockStop),
    ("message_delta", AnthropicSseKind::MessageDelta),
    ("message_stop", AnthropicSseKind::MessageStop),
    ("error", AnthropicSseKind::Error),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnthropicDeltaKind {
    ThinkingDelta,
    TextDelta,
    InputJsonDelta,
}

// @table:decisions object=AnthropicDelta module=inference_sse_decode_chip kind=delta_type
pub(crate) const ANTHROPIC_DELTA_TABLE: &[(&str, (AnthropicDeltaKind, AnthropicBlockKind))] = &[
    (
        "thinking_delta",
        (
            AnthropicDeltaKind::ThinkingDelta,
            AnthropicBlockKind::Thinking,
        ),
    ),
    (
        "text_delta",
        (AnthropicDeltaKind::TextDelta, AnthropicBlockKind::Text),
    ),
    (
        "input_json_delta",
        (
            AnthropicDeltaKind::InputJsonDelta,
            AnthropicBlockKind::ToolUse,
        ),
    ),
];

pub(crate) fn compute_anthropic_usage(
    raw_input: Option<u64>,
    cache_creation: Option<u64>,
    cache_read: Option<u64>,
    output_tokens: Option<u64>,
) -> Option<DecodedUsage> {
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
        total_tokens: input_tokens
            .zip(output_tokens)
            .and_then(|(i, o)| i.checked_add(o)),
    })
}

pub(crate) fn parse_anthropic_usage(u: Option<&Value>) -> Option<DecodedUsage> {
    let obj = u?.as_object()?;
    compute_anthropic_usage(
        obj.get("input_tokens").and_then(Value::as_u64),
        obj.get("cache_creation_input_tokens")
            .and_then(Value::as_u64),
        obj.get("cache_read_input_tokens").and_then(Value::as_u64),
        obj.get("output_tokens").and_then(Value::as_u64),
    )
}
