//! Zero-temp-string timing computation and top-level SSE/JSON decode dispatch.

use crate::anthropic::{decode_anthropic_json, AnthropicStreamDecoder};
use crate::model::{
    DecodeProtocol, DecodedErrorDetail, DecodedStepOutput, DecodedTiming, DecodedToolCall,
    DecodedUsage, SseDecodePolicyTable, SseDecodeRequest,
};
use crate::openai_chat::{decode_openai_chat_json, OpenAiChatStreamDecoder};
use crate::protocol::{parse_err, PayloadMode, StreamOutput, PAYLOAD_MODE_TABLE};
use crate::responses::{decode_responses_json, ResponsesStreamDecoder};
use crate::{ERR_INVALID_INPUT, ERR_INVALID_TABLE};
use chip_wasm_abi::Utf8ChunkBuffer;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{self, Write};
use table_engine::find_rule;

#[derive(Default)]
pub(crate) struct CharCountingWriter {
    chars: usize,
    utf8: Utf8ChunkBuffer,
}

impl CharCountingWriter {
    pub(crate) fn finish(mut self) -> usize {
        if self.utf8.take_pending() > 0 {
            self.chars = self.chars.saturating_add(1);
        }
        self.chars
    }
}

impl Write for CharCountingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let chars = &mut self.chars;
        self.utf8.push_bytes(buf, |chunk| {
            let delta = match chunk {
                Ok(s) => s.chars().count(),
                Err(n) => n,
            };
            *chars = chars.saturating_add(delta);
            Ok(())
        })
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

fn fold_sse_lines<D>(
    lines: &[String],
    mut dec: D,
    tail_of: impl Fn(&D) -> Vec<String>,
    mut fold: impl FnMut(&mut D, &Value) -> Result<(), DecodedErrorDetail>,
    finish: impl FnOnce(D, &[String]) -> Result<StreamOutput, DecodedErrorDetail>,
) -> Result<StreamOutput, DecodedErrorDetail> {
    for line in lines {
        let evt: Value = serde_json::from_str(line)
            .map_err(|e| parse_err(format!("invalid JSON in SSE frame: {e}"), &tail_of(&dec)))?;
        fold(&mut dec, &evt)?;
    }
    let tail = tail_of(&dec);
    finish(dec, &tail)
}

fn decode_sse_stream(
    policy: &SseDecodePolicyTable,
    lines: &[String],
    names: &BTreeMap<String, String>,
    preserve_chunks: bool,
) -> Result<StreamOutput, DecodedErrorDetail> {
    match policy.protocol {
        DecodeProtocol::Anthropic => fold_sse_lines(
            lines,
            AnthropicStreamDecoder::new(preserve_chunks),
            AnthropicStreamDecoder::tail_vec,
            |d, evt| d.fold_event(policy, evt, names),
            |d, tail| d.output.finish(tail),
        ),
        DecodeProtocol::Responses | DecodeProtocol::CodexResponses => fold_sse_lines(
            lines,
            ResponsesStreamDecoder::new(preserve_chunks),
            ResponsesStreamDecoder::tail_vec,
            |d, evt| d.fold_event(policy, evt, names),
            |d, tail| d.output.finish(tail),
        ),
        DecodeProtocol::OpenAiChat => fold_sse_lines(
            lines,
            OpenAiChatStreamDecoder::new(preserve_chunks),
            OpenAiChatStreamDecoder::tail_vec,
            |d, evt| d.fold_event(policy, evt, names),
            |d, tail| d.output.finish(tail),
        ),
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
    let Some((_, _, mode)) = find_rule(PAYLOAD_MODE_TABLE, |(s, j, _)| {
        *s == has_sse && *j == has_json
    })
    .ok()
    .flatten() else {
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
                DecodeProtocol::Responses | DecodeProtocol::CodexResponses => {
                    decode_responses_json(
                        policy,
                        data,
                        &req.wire_to_internal_tools,
                        preserve_chunks,
                    )
                }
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
