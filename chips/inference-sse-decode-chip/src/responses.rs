//! OpenAI Responses and Codex Responses SSE and non-streaming JSON decoder.

use crate::model::{DecodedErrorDetail, DecodedToolCall, SseDecodePolicyTable};
use crate::protocol::{
    array, decode_wire_tool_name, extract_upstream_error, identity, lookup, make_error_detail,
    non_empty_str, parse_err, parse_object_json_args, parse_usage_fields, push_sse_tail, string,
    DecodeFailureKind, StreamOutput,
};
use crate::responses_call::{resolve_call, CallFrame, ResponseCall};
use crate::terminal::{validate_terminal, StreamFrame, RESPONSES_STATUS_TABLE};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};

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
    (
        "response.output_text.delta",
        ResponsesSseKind::OutputTextDelta,
    ),
    (
        "response.reasoning_summary_text.delta",
        ResponsesSseKind::ReasoningTextDelta,
    ),
    (
        "response.reasoning_text.delta",
        ResponsesSseKind::ReasoningTextDelta,
    ),
    (
        "response.reasoning.delta",
        ResponsesSseKind::ReasoningTextDelta,
    ),
    (
        "response.output_item.added",
        ResponsesSseKind::OutputItemAdded,
    ),
    (
        "response.function_call_arguments.delta",
        ResponsesSseKind::FunctionCallArgsDelta,
    ),
    (
        "response.function_call_arguments.done",
        ResponsesSseKind::FunctionCallArgsDone,
    ),
    (
        "response.output_item.done",
        ResponsesSseKind::OutputItemDone,
    ),
    ("response.completed", ResponsesSseKind::ResponseCompleted),
    ("response.done", ResponsesSseKind::ResponseCompleted),
    ("response.incomplete", ResponsesSseKind::ResponseIncomplete),
    ("response.cancelled", ResponsesSseKind::ResponseFailed),
    ("response.failed", ResponsesSseKind::ResponseFailed),
    ("error", ResponsesSseKind::ResponseFailed),
];

#[derive(Default)]
pub(crate) struct ResponsesStreamDecoder {
    pub(crate) output: StreamOutput,
    calls: Vec<ResponseCall>,
    sse_tail: VecDeque<String>,
    emitted_reasoning_delta: bool,
    last_msg_text: Option<String>,
    last_msg_chunks: Vec<String>,
}

impl ResponsesStreamDecoder {
    pub(crate) fn new(preserve_chunks: bool) -> Self {
        Self {
            output: StreamOutput::with_preserve_chunks(preserve_chunks),
            ..Self::default()
        }
    }

    pub(crate) fn tail_vec(&self) -> Vec<String> {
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
            return Err(parse_err(
                "pending function_call remained open at response completion",
                tail,
            ));
        }
        self.output.usage = parse_usage_fields(
            data.get("usage"),
            "input_tokens",
            "output_tokens",
            "input_tokens_details",
            None,
            true,
        );
        self.output.advance(StreamFrame::Complete, tail)
    }

    pub(crate) fn fold_event(
        &mut self,
        policy: &SseDecodePolicyTable,
        evt: &Value,
        names: &BTreeMap<String, String>,
    ) -> Result<(), DecodedErrorDetail> {
        if !evt.is_object() {
            return Err(parse_err(
                "Responses SSE frame must be a JSON object",
                &self.tail_vec(),
            ));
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

pub(crate) fn decode_responses_json(
    policy: &SseDecodePolicyTable,
    data: &Value,
    names: &BTreeMap<String, String>,
    preserve_chunks: bool,
) -> Result<StreamOutput, DecodedErrorDetail> {
    if !data.is_object() {
        return Err(parse_err("Responses JSON response must be an object", &[]));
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
