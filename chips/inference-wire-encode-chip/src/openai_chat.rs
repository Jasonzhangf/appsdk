//! Zero-DOM OpenAI Chat Completions wire encoder.

use crate::format::{
    join_static_prefix, EncodedWireEnvelope, ExtraObjectFields, JsonStringifiedMap,
};
use crate::model::{
    wire_tool_name, WireEncodePolicyTable, WireEncodeRequest, WireImage, WireMessage, WireProtocol,
    WireRole, WireToolCall, WireToolDef,
};
use crate::routing::{build_headers, map_responses_reasoning_effort};
use chip_wasm_abi::write_fail_closed;
use serde::ser::SerializeSeq;
use serde::{Serialize, Serializer};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;

#[derive(Serialize)]
struct OpenAiChatStreamOptions {
    include_usage: bool,
}

#[derive(Serialize)]
struct OpenAiChatTextPart<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    text: &'a str,
}

#[derive(Serialize)]
struct OpenAiChatImageUrl<'a> {
    url: &'a str,
}

#[derive(Serialize)]
struct OpenAiChatImagePart<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    image_url: OpenAiChatImageUrl<'a>,
}

struct OpenAiChatVisionParts<'a> {
    text: &'a str,
    images: &'a [WireImage],
}

impl Serialize for OpenAiChatVisionParts<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let has_text = !self.text.is_empty();
        let imgs = self
            .images
            .iter()
            .filter(|i| !i.data_url.is_empty())
            .count();
        let mut seq = serializer.serialize_seq(Some(usize::from(has_text) + imgs))?;
        if has_text {
            seq.serialize_element(&OpenAiChatTextPart {
                kind: "text",
                text: self.text,
            })?;
        }
        for img in self.images {
            if !img.data_url.is_empty() {
                seq.serialize_element(&OpenAiChatImagePart {
                    kind: "image_url",
                    image_url: OpenAiChatImageUrl { url: &img.data_url },
                })?;
            }
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct OpenAiChatVisionMsg<'a> {
    role: &'static str,
    content: OpenAiChatVisionParts<'a>,
}

#[derive(Serialize)]
struct OpenAiChatRoleTextMsg<'a> {
    role: &'static str,
    content: &'a str,
}

#[derive(Serialize)]
struct OpenAiChatToolMsg<'a> {
    role: &'static str,
    tool_call_id: &'a str,
    content: &'a str,
}

#[derive(Serialize)]
struct OpenAiChatFunctionCallBody<'a> {
    name: Cow<'a, str>,
    arguments: JsonStringifiedMap<'a>,
}

#[derive(Serialize)]
struct OpenAiChatToolCallItem<'a> {
    id: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    function: OpenAiChatFunctionCallBody<'a>,
}

struct OpenAiChatToolCallsSeq<'a> {
    calls: &'a [WireToolCall],
    encode_names: bool,
}

impl Serialize for OpenAiChatToolCallsSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.calls.len()))?;
        for tc in self.calls {
            seq.serialize_element(&OpenAiChatToolCallItem {
                id: &tc.call_id,
                kind: "function",
                function: OpenAiChatFunctionCallBody {
                    name: wire_tool_name(&tc.name, self.encode_names),
                    arguments: JsonStringifiedMap(&tc.arguments),
                },
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct OpenAiChatAssistantToolMsg<'a> {
    role: &'static str,
    content: Option<&'a str>,
    tool_calls: OpenAiChatToolCallsSeq<'a>,
}

struct OpenAiChatMessagesSeq<'a> {
    static_prefix: Option<&'a str>,
    messages: &'a [WireMessage],
    transient_nudge: Option<&'a str>,
    encode_names: bool,
}

impl Serialize for OpenAiChatMessagesSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(None)?;
        if let Some(sp) = self.static_prefix.filter(|s| !s.trim().is_empty()) {
            let already = self
                .messages
                .first()
                .is_some_and(|f| f.role == WireRole::System && f.content == sp);
            if !already {
                seq.serialize_element(&OpenAiChatRoleTextMsg {
                    role: "system",
                    content: sp,
                })?;
            }
        }
        for m in self.messages {
            match m.role {
                WireRole::System => {
                    seq.serialize_element(&OpenAiChatRoleTextMsg {
                        role: "system",
                        content: &m.content,
                    })?;
                }
                WireRole::User if m.images.iter().any(|img| !img.data_url.is_empty()) => {
                    seq.serialize_element(&OpenAiChatVisionMsg {
                        role: "user",
                        content: OpenAiChatVisionParts {
                            text: &m.content,
                            images: &m.images,
                        },
                    })?;
                }
                WireRole::Assistant if !m.tool_calls.is_empty() => {
                    seq.serialize_element(&OpenAiChatAssistantToolMsg {
                        role: "assistant",
                        content: (!m.content.is_empty()).then_some(m.content.as_str()),
                        tool_calls: OpenAiChatToolCallsSeq {
                            calls: &m.tool_calls,
                            encode_names: self.encode_names,
                        },
                    })?;
                }
                WireRole::Tool => {
                    seq.serialize_element(&OpenAiChatToolMsg {
                        role: "tool",
                        tool_call_id: m.tool_call_id.as_deref().unwrap_or(""),
                        content: &m.content,
                    })?;
                }
                role => {
                    let role_str = match role {
                        WireRole::System => "system",
                        WireRole::User | WireRole::Tool => "user",
                        WireRole::Assistant => "assistant",
                    };
                    seq.serialize_element(&OpenAiChatRoleTextMsg {
                        role: role_str,
                        content: &m.content,
                    })?;
                }
            }
        }
        if let Some(nudge) = self.transient_nudge.filter(|s| !s.is_empty()) {
            seq.serialize_element(&OpenAiChatRoleTextMsg {
                role: "user",
                content: nudge,
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct OpenAiChatFunctionDef<'a> {
    name: Cow<'a, str>,
    description: &'a str,
    parameters: &'a Value,
}

#[derive(Serialize)]
struct OpenAiChatToolDef<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    function: OpenAiChatFunctionDef<'a>,
}

struct OpenAiChatToolsSeq<'a> {
    tools: &'a [WireToolDef],
    encode_names: bool,
}

impl Serialize for OpenAiChatToolsSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.tools.len()))?;
        for t in self.tools {
            seq.serialize_element(&OpenAiChatToolDef {
                kind: "function",
                function: OpenAiChatFunctionDef {
                    name: wire_tool_name(&t.name, self.encode_names),
                    description: &t.description,
                    parameters: &t.parameters,
                },
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct OpenAiChatPayload<'a> {
    model: &'a str,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_options: Option<OpenAiChatStreamOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'a str>,
    messages: OpenAiChatMessagesSeq<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<OpenAiChatToolsSeq<'a>>,
    #[serde(flatten)]
    extra: ExtraObjectFields<'a>,
}

const OPENAI_CHAT_RESERVED_KEYS: &[&str] = &[
    "model",
    "stream",
    "stream_options",
    "max_tokens",
    "reasoning_effort",
    "messages",
    "tools",
];

pub(crate) fn encode_openai_chat(
    policy: &WireEncodePolicyTable,
    req: &WireEncodeRequest,
    url: String,
    wire_to_internal_tools: BTreeMap<String, String>,
    out: &mut [u8],
) -> i64 {
    let headers = build_headers(policy, req, req.stream);
    let reasoning_effort = req
        .reasoning_effort
        .as_deref()
        .and_then(|eff| map_responses_reasoning_effort(policy, &req.model, eff));
    let static_prefix_joined = join_static_prefix(req.static_prefix.as_ref());
    let tools = (!req.tools.is_empty()).then_some(OpenAiChatToolsSeq {
        tools: &req.tools,
        encode_names: policy.encode_wire_tool_names,
    });
    let env = EncodedWireEnvelope {
        protocol: WireProtocol::OpenAiChat,
        url,
        headers,
        body: OpenAiChatPayload {
            model: &req.model,
            stream: req.stream,
            stream_options: req.stream.then_some(OpenAiChatStreamOptions {
                include_usage: true,
            }),
            max_tokens: (req.max_tokens > 0).then_some(req.max_tokens),
            reasoning_effort,
            messages: OpenAiChatMessagesSeq {
                static_prefix: static_prefix_joined.as_deref(),
                messages: &req.messages,
                transient_nudge: req.transient_nudge.as_deref(),
                encode_names: policy.encode_wire_tool_names,
            },
            tools,
            extra: ExtraObjectFields {
                extra: req.extra_params.as_ref(),
                reserved: OPENAI_CHAT_RESERVED_KEYS,
            },
        },
        stream: req.stream,
        wire_to_internal_tools,
        breakpoint_count: 0,
        system_block_count: 0,
        _marker: None,
    };
    write_fail_closed(out, |w| serde_json::to_writer(w, &env))
}
