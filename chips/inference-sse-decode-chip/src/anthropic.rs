//! Anthropic Messages SSE and non-streaming JSON decoder.

use crate::anthropic_tables::{
    parse_anthropic_usage, AnthropicBlockKind, AnthropicDeltaKind, AnthropicSseKind,
    ANTHROPIC_BLOCK_TABLE, ANTHROPIC_DELTA_TABLE, ANTHROPIC_SSE_TABLE,
};
use crate::model::{DecodedErrorDetail, DecodedToolCall, DecodedUsage, SseDecodePolicyTable};
use crate::protocol::{
    array, decode_wire_tool_name, extract_upstream_error, identity, lookup, parse_err,
    parse_object_json_args, push_sse_tail, string, StreamOutput,
};
use crate::terminal::{validate_terminal, StreamFrame, TerminalKind, ANTHROPIC_STOP_TABLE};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};

struct AnthropicTool {
    id: String,
    name: String,
    input: Option<BTreeMap<String, Value>>,
    partial: Option<String>,
}

#[derive(Default)]
pub(crate) struct AnthropicStreamDecoder {
    pub(crate) output: StreamOutput,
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
    pub(crate) fn new(preserve_chunks: bool) -> Self {
        Self {
            output: StreamOutput::with_preserve_chunks(preserve_chunks),
            ..Self::default()
        }
    }

    pub(crate) fn tail_vec(&self) -> Vec<String> {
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
                                .ok_or_else(|| {
                                    parse_err("Anthropic tool_use `input` must be an object", tail)
                                })
                        })
                        .transpose()?,
                    partial: None,
                });
            }
            Some(AnthropicBlockKind::Text) => {
                let txt = block
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| parse_err("expected `text` string", tail))?;
                self.output.push_text(txt);
            }
            Some(AnthropicBlockKind::Thinking) => {
                let thinking = block
                    .get("thinking")
                    .and_then(Value::as_str)
                    .ok_or_else(|| parse_err("expected `thinking` string", tail))?;
                self.output.push_reasoning(thinking);
            }
            None => {}
        }
        Ok(())
    }

    fn stop_block(
        &mut self,
        index: Option<u64>,
        tail: &[String],
    ) -> Result<(), DecodedErrorDetail> {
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
                None => tool.input.ok_or_else(|| {
                    parse_err("tool_use block stopped without input or partial_json", tail)
                })?,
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

    fn apply_delta(
        &mut self,
        delta: &Value,
        index: Option<u64>,
        tail: &[String],
    ) -> Result<(), DecodedErrorDetail> {
        let Some((dkind, expected)) = lookup(ANTHROPIC_DELTA_TABLE, identity(delta, "type", tail)?)
        else {
            return Ok(());
        };
        let Some((started, block)) = self.block else {
            return Err(parse_err(
                "Anthropic content_block_delta without open content block",
                tail,
            ));
        };
        if started != index || block != Some(expected) {
            return Err(parse_err(
                "Anthropic content_block_delta mismatched active block",
                tail,
            ));
        }
        match dkind {
            AnthropicDeltaKind::ThinkingDelta => {
                self.output.push_reasoning(string(delta, "thinking", tail)?);
            }
            AnthropicDeltaKind::TextDelta => {
                self.output.push_text(string(delta, "text", tail)?);
            }
            AnthropicDeltaKind::InputJsonDelta => {
                let tool = self
                    .current_tool
                    .as_mut()
                    .ok_or_else(|| parse_err("input_json_delta outside tool_use block", tail))?;
                tool.partial
                    .get_or_insert_with(String::new)
                    .push_str(string(delta, "partial_json", tail)?);
            }
        }
        Ok(())
    }

    fn apply_message_delta(
        &mut self,
        policy: &SseDecodePolicyTable,
        evt: &Value,
        tail: &[String],
    ) -> Result<(), DecodedErrorDetail> {
        if let Some(delta) = evt.get("delta") {
            self.stop = validate_terminal(
                policy,
                delta,
                "stop_reason",
                ANTHROPIC_STOP_TABLE,
                false,
                tail,
            )?;
        } else if evt["usage"].get("output_tokens").is_none() {
            return Err(parse_err(
                "message_delta missing `delta` and `usage.output_tokens`",
                tail,
            ));
        }
        if let Some(tokens) = evt["usage"].get("output_tokens") {
            let out_tok = tokens
                .as_u64()
                .ok_or_else(|| parse_err("usage.output_tokens must be u64", tail))?;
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
        Ok(())
    }

    pub(crate) fn fold_event(
        &mut self,
        policy: &SseDecodePolicyTable,
        evt: &Value,
        names: &BTreeMap<String, String>,
    ) -> Result<(), DecodedErrorDetail> {
        if !evt.is_object() {
            return Err(parse_err(
                "Anthropic SSE frame must be a JSON object",
                &self.tail_vec(),
            ));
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
            AnthropicSseKind::ContentBlockDelta => self.apply_delta(&evt["delta"], index, &tail)?,
            AnthropicSseKind::ContentBlockStop => self.stop_block(index, &tail)?,
            AnthropicSseKind::MessageDelta => self.apply_message_delta(policy, evt, &tail)?,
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
                    return Err(parse_err(
                        "Anthropic message_stop reached with unclosed content block",
                        &tail,
                    ));
                }
                if matches!(self.stop, Some(TerminalKind::ToolUse)) && self.output.calls.is_empty()
                {
                    return Err(parse_err(
                        "Anthropic stop_reason=tool_use without tool calls",
                        &tail,
                    ));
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

pub(crate) fn decode_anthropic_json(
    policy: &SseDecodePolicyTable,
    data: &Value,
    names: &BTreeMap<String, String>,
    preserve_chunks: bool,
) -> Result<StreamOutput, DecodedErrorDetail> {
    if !data.is_object() {
        return Err(parse_err("Anthropic JSON response must be an object", &[]));
    }
    if data["type"] == "error" || !data["error"].is_null() {
        return Err(extract_upstream_error(
            policy,
            data,
            "provider error",
            false,
            vec![],
        ));
    }
    let content = array(data, "content", &[])?;
    let stop = validate_terminal(
        policy,
        data,
        "stop_reason",
        ANTHROPIC_STOP_TABLE,
        false,
        &[],
    )?;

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
        return Err(parse_err(
            "Anthropic stop_reason=tool_use without tool calls",
            &[],
        ));
    }
    dec.output.advance(StreamFrame::Complete, &[])?;
    dec.output.finish(&[])
}
