//! Shared SSE decoding helpers: payload mode table, structured errors, JSON readers, and output accumulator.

use crate::model::{DecodedErrorDetail, DecodedToolCall, DecodedUsage, SseDecodePolicyTable};
use crate::terminal::{advance_stream_phase, StreamFrame, StreamPhase};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use table_engine::find_rule;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PayloadMode {
    SseStream,
    NonStreamJson,
}

// @table:decisions object=SsePayloadMode module=inference_sse_decode_chip kind=mode
pub(crate) const PAYLOAD_MODE_TABLE: &[(bool, bool, PayloadMode)] = &[
    (true, false, PayloadMode::SseStream),
    (false, true, PayloadMode::NonStreamJson),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DecodeFailureKind {
    ProviderError,
    ProviderIncomplete,
    ProviderParse,
}

// @table:decisions object=SseDecodeFailure module=inference_sse_decode_chip kind=code
const DECODE_FAILURE_CODE_TABLE: &[(DecodeFailureKind, &str, bool)] = &[
    (DecodeFailureKind::ProviderError, "provider.error", false),
    (
        DecodeFailureKind::ProviderIncomplete,
        "provider.incomplete",
        true,
    ),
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

pub(crate) fn make_error_detail(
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

pub(crate) fn push_sse_tail(tail: &mut VecDeque<String>, window: usize, evt: &Value) {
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

pub(crate) fn non_empty_str<'a>(val: Option<&'a Value>) -> Option<&'a str> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(crate) fn extract_upstream_error(
    policy: &SseDecodePolicyTable,
    evt: &Value,
    fallback_msg: &str,
    force_non_retryable: bool,
    sse_tail: Vec<String>,
) -> DecodedErrorDetail {
    let err_obj = evt.get("error").filter(|v| !v.is_null()).or_else(|| {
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
pub(crate) fn lookup<T: Copy>(table: &[(&str, T)], key: &str) -> Option<T> {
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

pub(crate) fn parse_err(message: impl Into<String>, sse_tail: &[String]) -> DecodedErrorDetail {
    make_error_detail(
        DecodeFailureKind::ProviderParse,
        None,
        message,
        sse_tail.to_vec(),
        None,
    )
}

pub(crate) fn array<'a>(
    obj: &'a Value,
    key: &str,
    sse_tail: &[String],
) -> Result<&'a Vec<Value>, DecodedErrorDetail> {
    obj[key]
        .as_array()
        .ok_or_else(|| parse_err(format!("expected `{key}` array"), sse_tail))
}

pub(crate) fn string<'a>(
    obj: &'a Value,
    key: &str,
    sse_tail: &[String],
) -> Result<&'a str, DecodedErrorDetail> {
    obj[key]
        .as_str()
        .ok_or_else(|| parse_err(format!("expected `{key}` string"), sse_tail))
}

pub(crate) fn identity<'a>(
    obj: &'a Value,
    key: &str,
    sse_tail: &[String],
) -> Result<&'a str, DecodedErrorDetail> {
    let v = string(obj, key, sse_tail)?;
    if v.trim().is_empty() {
        return Err(parse_err(
            format!("field `{key}` cannot be empty"),
            sse_tail,
        ));
    }
    Ok(v)
}

pub(crate) fn optional_id<'a>(
    obj: &'a Value,
    key: &str,
    sse_tail: &[String],
) -> Result<Option<&'a str>, DecodedErrorDetail> {
    obj.get(key)
        .filter(|v| !v.is_null())
        .map(|_| identity(obj, key, sse_tail))
        .transpose()
}

pub(crate) fn parse_object_json_args(
    raw: &str,
    sse_tail: &[String],
) -> Result<BTreeMap<String, Value>, DecodedErrorDetail> {
    serde_json::from_str(raw)
        .map_err(|e| parse_err(format!("invalid tool arguments JSON object: {e}"), sse_tail))
}

pub(crate) fn parse_usage_fields(
    u: Option<&Value>,
    input_key: &str,
    output_key: &str,
    cached_details_key: &str,
    cached_fallback_key: Option<&str>,
    require_input_or_output: bool,
) -> Option<DecodedUsage> {
    let obj = u?.as_object()?;
    let input_tokens = obj.get(input_key).and_then(Value::as_u64);
    let output_tokens = obj.get(output_key).and_then(Value::as_u64);
    let total_tokens = obj.get("total_tokens").and_then(Value::as_u64);
    let cached_input_tokens = obj
        .get(cached_details_key)
        .and_then(|d| d.get("cached_tokens"))
        .or_else(|| cached_fallback_key.and_then(|k| obj.get(k)))
        .and_then(Value::as_u64);
    let empty = input_tokens.is_none()
        && output_tokens.is_none()
        && (require_input_or_output || total_tokens.is_none());
    if empty {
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
pub(crate) struct StreamOutput {
    phase: StreamPhase,
    pub(crate) text: String,
    pub(crate) reasoning: String,
    pub(crate) preserve_chunks: bool,
    pub(crate) text_chunks: Vec<String>,
    pub(crate) reasoning_chunks: Vec<String>,
    pub(crate) calls: Vec<DecodedToolCall>,
    pub(crate) usage: Option<DecodedUsage>,
}

impl StreamOutput {
    pub(crate) fn with_preserve_chunks(preserve_chunks: bool) -> Self {
        Self {
            preserve_chunks,
            ..Self::default()
        }
    }

    pub(crate) fn push_text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.text.push_str(s);
        if self.preserve_chunks {
            self.text_chunks.push(s.to_owned());
        }
    }

    pub(crate) fn push_reasoning(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.reasoning.push_str(s);
        if self.preserve_chunks {
            self.reasoning_chunks.push(s.to_owned());
        }
    }

    pub(crate) fn advance(
        &mut self,
        frame: StreamFrame,
        sse_tail: &[String],
    ) -> Result<(), DecodedErrorDetail> {
        self.phase = advance_stream_phase(self.phase, frame, sse_tail)?;
        Ok(())
    }

    pub(crate) fn push_call(
        &mut self,
        call: DecodedToolCall,
        sse_tail: &[String],
    ) -> Result<(), DecodedErrorDetail> {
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

    pub(crate) fn finish(
        mut self,
        sse_tail: &[String],
    ) -> Result<StreamOutput, DecodedErrorDetail> {
        self.advance(StreamFrame::Eof, sse_tail)?;
        Ok(self)
    }
}
