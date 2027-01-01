//! Zero-DOM Anthropic Messages wire encoder.

use crate::anthropic_blocks::{
    AnthropicAssistantContent, AnthropicTextBlock, AnthropicToolResultsSeq, AnthropicVisionContent,
};
use crate::anthropic_cache::{plan_anthropic_cache, resolve_anthropic_system_slices};
use crate::format::{
    EncodedWireEnvelope, EphemeralCacheControl, ExtraObjectFields, EPHEMERAL_CACHE_CONTROL,
};
use crate::model::{
    wire_tool_name, WireEncodePolicyTable, WireEncodeRequest, WireMessage, WireProtocol, WireRole,
    WireToolDef,
};
use crate::routing::{build_headers, map_anthropic_thinking_budget};
use chip_wasm_abi::write_fail_closed;
use serde::ser::SerializeSeq;
use serde::{Serialize, Serializer};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;

#[derive(Serialize)]
struct AnthropicThinkingBlock {
    #[serde(rename = "type")]
    kind: &'static str,
    budget_tokens: u64,
}

#[derive(Serialize)]
struct AnthropicSystemBlock<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    text: &'a str,
    cache_control: &'static EphemeralCacheControl,
}

struct AnthropicSystemBlocks<'a> {
    first: Option<&'a str>,
    second: Option<&'a str>,
}

impl Serialize for AnthropicSystemBlocks<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let len = usize::from(self.first.is_some()) + usize::from(self.second.is_some());
        let mut seq = serializer.serialize_seq(Some(len))?;
        for text in [self.first, self.second].into_iter().flatten() {
            seq.serialize_element(&AnthropicSystemBlock {
                kind: "text",
                text,
                cache_control: &EPHEMERAL_CACHE_CONTROL,
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct AnthropicToolDef<'a> {
    name: Cow<'a, str>,
    description: &'a str,
    input_schema: &'a Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<&'static EphemeralCacheControl>,
}

struct AnthropicToolsSeq<'a> {
    tools: &'a [WireToolDef],
    cache_tail: bool,
    encode_names: bool,
}

impl Serialize for AnthropicToolsSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let last_idx = self.tools.len().saturating_sub(1);
        let mut seq = serializer.serialize_seq(Some(self.tools.len()))?;
        for (idx, t) in self.tools.iter().enumerate() {
            seq.serialize_element(&AnthropicToolDef {
                name: wire_tool_name(&t.name, self.encode_names),
                description: &t.description,
                input_schema: &t.parameters,
                cache_control: (self.cache_tail && idx == last_idx)
                    .then_some(&EPHEMERAL_CACHE_CONTROL),
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct AnthropicMergedToolUserMsg<'a> {
    role: &'static str,
    content: AnthropicToolResultsSeq<'a>,
}

#[derive(Serialize)]
struct AnthropicPlainMsg<'a> {
    role: &'static str,
    content: &'a str,
}

#[derive(Serialize)]
struct AnthropicCachedTextArrayMsg<'a> {
    role: &'static str,
    content: [AnthropicTextBlock<'a>; 1],
}

#[derive(Serialize)]
struct AnthropicAssistantBlocksMsg<'a> {
    role: &'static str,
    content: AnthropicAssistantContent<'a>,
}

#[derive(Serialize)]
struct AnthropicVisionMsg<'a> {
    role: &'static str,
    content: AnthropicVisionContent<'a>,
}

struct AnthropicMessagesSeq<'a> {
    messages: &'a [WireMessage],
    transient_nudge: Option<&'a str>,
    bp3_idx: Option<usize>,
    bp4_last_idx: Option<usize>,
    encode_names: bool,
}

impl Serialize for AnthropicMessagesSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(None)?;
        let mut i = 0usize;
        while i < self.messages.len() {
            let msg = &self.messages[i];
            match msg.role {
                WireRole::System => {
                    i += 1;
                }
                WireRole::Tool => {
                    let start = i;
                    while i < self.messages.len() && self.messages[i].role == WireRole::Tool {
                        i += 1;
                    }
                    let cache_last = self.bp4_last_idx.is_some_and(|bp| bp >= start && bp < i);
                    seq.serialize_element(&AnthropicMergedToolUserMsg {
                        role: "user",
                        content: AnthropicToolResultsSeq {
                            tools: &self.messages[start..i],
                            cache_last,
                        },
                    })?;
                }
                WireRole::Assistant if !msg.tool_calls.is_empty() => {
                    let cache_last = self.bp3_idx == Some(i) || self.bp4_last_idx == Some(i);
                    seq.serialize_element(&AnthropicAssistantBlocksMsg {
                        role: "assistant",
                        content: AnthropicAssistantContent {
                            text: &msg.content,
                            tool_calls: &msg.tool_calls,
                            cache_last,
                            encode_names: self.encode_names,
                        },
                    })?;
                    i += 1;
                }
                WireRole::User if msg.images.iter().any(|img| !img.data_url.is_empty()) => {
                    let cache_last = self.bp3_idx == Some(i) || self.bp4_last_idx == Some(i);
                    seq.serialize_element(&AnthropicVisionMsg {
                        role: "user",
                        content: AnthropicVisionContent {
                            images: &msg.images,
                            text: &msg.content,
                            cache_last,
                        },
                    })?;
                    i += 1;
                }
                role => {
                    let role_str = match role {
                        WireRole::Assistant => "assistant",
                        WireRole::User | WireRole::System | WireRole::Tool => "user",
                    };
                    let cache = self.bp3_idx == Some(i) || self.bp4_last_idx == Some(i);
                    if cache && !msg.content.is_empty() {
                        seq.serialize_element(&AnthropicCachedTextArrayMsg {
                            role: role_str,
                            content: [AnthropicTextBlock {
                                kind: "text",
                                text: &msg.content,
                                cache_control: Some(&EPHEMERAL_CACHE_CONTROL),
                            }],
                        })?;
                    } else {
                        seq.serialize_element(&AnthropicPlainMsg {
                            role: role_str,
                            content: &msg.content,
                        })?;
                    }
                    i += 1;
                }
            }
        }
        if let Some(nudge) = self.transient_nudge.filter(|s| !s.is_empty()) {
            seq.serialize_element(&AnthropicPlainMsg {
                role: "user",
                content: nudge,
            })?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct AnthropicPayload<'a> {
    model: &'a str,
    max_tokens: u64,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<AnthropicSystemBlocks<'a>>,
    messages: AnthropicMessagesSeq<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<AnthropicToolsSeq<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking: Option<AnthropicThinkingBlock>,
    #[serde(flatten)]
    extra: ExtraObjectFields<'a>,
}

const ANTHROPIC_RESERVED_KEYS: &[&str] = &[
    "model",
    "max_tokens",
    "stream",
    "system",
    "messages",
    "tools",
    "thinking",
];

pub(crate) fn encode_anthropic(
    policy: &WireEncodePolicyTable,
    req: &WireEncodeRequest,
    url: String,
    wire_to_internal_tools: BTreeMap<String, String>,
    out: &mut [u8],
) -> i64 {
    let cache = plan_anthropic_cache(policy, req);
    let headers = build_headers(policy, req, req.stream);
    let base_max = if req.max_tokens > 0 {
        req.max_tokens
    } else {
        policy.default_max_tokens.max(1)
    };
    let thinking = req
        .reasoning_effort
        .as_deref()
        .and_then(|eff| map_anthropic_thinking_budget(policy, &req.model, eff))
        .map(|budget_tokens| AnthropicThinkingBlock {
            kind: "enabled",
            budget_tokens,
        });
    let max_tokens = match &thinking {
        Some(t) => base_max.max(t.budget_tokens.saturating_add(4096)),
        None => base_max,
    };
    let (sys0, sys1) = resolve_anthropic_system_slices(policy, req);
    let system = (sys0.is_some() || sys1.is_some()).then_some(AnthropicSystemBlocks {
        first: sys0,
        second: sys1,
    });
    let tools = (!req.tools.is_empty()).then_some(AnthropicToolsSeq {
        tools: &req.tools,
        cache_tail: cache.cache_tools_tail,
        encode_names: policy.encode_wire_tool_names,
    });
    let env = EncodedWireEnvelope {
        protocol: WireProtocol::Anthropic,
        url,
        headers,
        body: AnthropicPayload {
            model: &req.model,
            max_tokens,
            stream: req.stream,
            system,
            messages: AnthropicMessagesSeq {
                messages: &req.messages,
                transient_nudge: req.transient_nudge.as_deref(),
                bp3_idx: cache.bp3_idx,
                bp4_last_idx: cache.bp4_last_idx,
                encode_names: policy.encode_wire_tool_names,
            },
            tools,
            thinking,
            extra: ExtraObjectFields {
                extra: req.extra_params.as_ref(),
                reserved: ANTHROPIC_RESERVED_KEYS,
            },
        },
        stream: req.stream,
        wire_to_internal_tools,
        breakpoint_count: cache.breakpoint_count,
        system_block_count: cache.system_block_count,
        _marker: None,
    };
    write_fail_closed(out, |w| serde_json::to_writer(w, &env))
}
