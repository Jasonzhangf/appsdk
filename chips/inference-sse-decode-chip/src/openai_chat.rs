//! OpenAI Chat Completions SSE and non-streaming JSON decoder.

use crate::model::{DecodedErrorDetail, DecodedToolCall, SseDecodePolicyTable};
use crate::protocol::{
    array, decode_wire_tool_name, extract_upstream_error, identity, lookup, make_error_detail,
    optional_id, parse_err, parse_object_json_args, parse_usage_fields, push_sse_tail,
    DecodeFailureKind, StreamOutput,
};
use crate::terminal::{validate_terminal, StreamFrame, TerminalKind, OPENAI_CHAT_FINISH_TABLE};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};

struct OpenAiChatPendingTool {
    index: u64,
    id: String,
    name: String,
    arguments: String,
}

#[derive(Default)]
pub(crate) struct OpenAiChatStreamDecoder {
    pub(crate) output: StreamOutput,
    tools: Vec<OpenAiChatPendingTool>,
    sse_tail: VecDeque<String>,
}

impl OpenAiChatStreamDecoder {
    pub(crate) fn new(preserve_chunks: bool) -> Self {
        Self {
            output: StreamOutput::with_preserve_chunks(preserve_chunks),
            ..Self::default()
        }
    }

    pub(crate) fn tail_vec(&self) -> Vec<String> {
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
                return Err(parse_err(
                    "OpenAI chat tool_call missing `function.name`",
                    tail,
                ));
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

    fn fold_tool_call_deltas(
        &mut self,
        items: &[Value],
        tail: &[String],
    ) -> Result<(), DecodedErrorDetail> {
        if !items.is_empty() {
            self.output.advance(StreamFrame::Data, tail)?;
        }
        for (pos, tc) in items.iter().enumerate() {
            let index = tc
                .get("index")
                .and_then(Value::as_u64)
                .unwrap_or(pos as u64);
            let id_opt = optional_id(tc, "id", tail)?;
            let func = tc.get("function");
            let name_opt = func
                .and_then(|f| optional_id(f, "name", tail).transpose())
                .transpose()?;
            let args_opt = func
                .and_then(|f| f.get("arguments"))
                .and_then(Value::as_str);

            if let Some(existing) = self.tools.iter_mut().find(|t| t.index == index) {
                if let Some(id) = id_opt {
                    if existing.id.is_empty() {
                        existing.id = id.to_owned();
                    } else if existing.id != id {
                        return Err(parse_err("conflicting tool_call id in delta", tail));
                    }
                }
                if let Some(name) = name_opt {
                    if existing.name.is_empty() {
                        existing.name = name.to_owned();
                    } else if existing.name != name {
                        return Err(parse_err("conflicting tool_call name in delta", tail));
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
        if let Some(usage) = parse_usage_fields(
            evt.get("usage"),
            "prompt_tokens",
            "completion_tokens",
            "prompt_tokens_details",
            Some("prompt_cache_hit_tokens"),
            false,
        ) {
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
                self.fold_tool_call_deltas(items, &tail)?;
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

pub(crate) fn decode_openai_chat_json(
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
    output.usage = parse_usage_fields(
        data.get("usage"),
        "prompt_tokens",
        "completion_tokens",
        "prompt_tokens_details",
        Some("prompt_cache_hit_tokens"),
        false,
    );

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
                Some(Value::Object(obj)) => {
                    obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
                }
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
