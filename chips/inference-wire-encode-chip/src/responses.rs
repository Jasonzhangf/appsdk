//! Zero-DOM OpenAI Responses and Codex Responses wire encoder.

use crate::format::{
    join_static_prefix, EncodedWireEnvelope, ExtraObjectFields, JsonStringifiedMap,
};
use crate::model::{
    wire_tool_name, WireEncodePolicyTable, WireEncodeRequest, WireImage, WireMessage, WireProtocol,
    WireRole, WireToolDef,
};
use crate::routing::{build_headers, map_responses_reasoning_effort};
use chip_wasm_abi::write_fail_closed;
use serde::ser::SerializeSeq;
use serde::{Serialize, Serializer};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;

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
        let imgs = self
            .images
            .iter()
            .filter(|i| !i.data_url.is_empty())
            .count();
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

pub(crate) fn encode_responses(
    policy: &WireEncodePolicyTable,
    req: &WireEncodeRequest,
    url: String,
    wire_to_internal_tools: BTreeMap<String, String>,
    out: &mut [u8],
) -> i64 {
    let is_codex = policy.protocol == WireProtocol::CodexResponses;
    let effective_stream = req.stream || is_codex;
    let headers = build_headers(policy, req, effective_stream);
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
        .and_then(|eff| map_responses_reasoning_effort(policy, &req.model, eff))
        .map(|effort| ResponsesReasoning { effort });
    let static_prefix_joined = join_static_prefix(req.static_prefix.as_ref());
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
    write_fail_closed(out, |w| serde_json::to_writer(w, &env))
}
