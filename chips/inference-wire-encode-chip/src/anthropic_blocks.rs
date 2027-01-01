//! Zero-DOM Anthropic content block serializers.

use crate::format::{EphemeralCacheControl, EPHEMERAL_CACHE_CONTROL};
use crate::model::{wire_tool_name, WireImage, WireMessage, WireToolCall};
use serde::ser::SerializeSeq;
use serde::{Serialize, Serializer};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;

#[derive(Serialize)]
pub(crate) struct AnthropicTextBlock<'a> {
    #[serde(rename = "type")]
    pub(crate) kind: &'static str,
    pub(crate) text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cache_control: Option<&'static EphemeralCacheControl>,
}

#[derive(Serialize)]
struct AnthropicImageSource<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    media_type: &'a str,
    data: &'a str,
}

#[derive(Serialize)]
struct AnthropicImageBlock<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    source: AnthropicImageSource<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<&'static EphemeralCacheControl>,
}

#[derive(Serialize)]
struct AnthropicToolUseBlock<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    id: &'a str,
    name: Cow<'a, str>,
    input: &'a BTreeMap<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<&'static EphemeralCacheControl>,
}

#[derive(Serialize)]
struct AnthropicToolResultBlock<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    tool_use_id: &'a str,
    content: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<&'static EphemeralCacheControl>,
}

pub(crate) struct AnthropicToolResultsSeq<'a> {
    pub(crate) tools: &'a [WireMessage],
    pub(crate) cache_last: bool,
}

impl Serialize for AnthropicToolResultsSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let last_idx = self.tools.len().saturating_sub(1);
        let mut seq = serializer.serialize_seq(Some(self.tools.len()))?;
        for (idx, m) in self.tools.iter().enumerate() {
            seq.serialize_element(&AnthropicToolResultBlock {
                kind: "tool_result",
                tool_use_id: m.tool_call_id.as_deref().unwrap_or("tool"),
                content: &m.content,
                cache_control: (self.cache_last && idx == last_idx)
                    .then_some(&EPHEMERAL_CACHE_CONTROL),
            })?;
        }
        seq.end()
    }
}

pub(crate) struct AnthropicAssistantContent<'a> {
    pub(crate) text: &'a str,
    pub(crate) tool_calls: &'a [WireToolCall],
    pub(crate) cache_last: bool,
    pub(crate) encode_names: bool,
}

impl Serialize for AnthropicAssistantContent<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let has_text = !self.text.is_empty();
        let last_tc = self.tool_calls.len().saturating_sub(1);
        let mut seq =
            serializer.serialize_seq(Some(usize::from(has_text) + self.tool_calls.len()))?;
        if has_text {
            seq.serialize_element(&AnthropicTextBlock {
                kind: "text",
                text: self.text,
                cache_control: (self.cache_last && self.tool_calls.is_empty())
                    .then_some(&EPHEMERAL_CACHE_CONTROL),
            })?;
        }
        for (idx, tc) in self.tool_calls.iter().enumerate() {
            seq.serialize_element(&AnthropicToolUseBlock {
                kind: "tool_use",
                id: &tc.call_id,
                name: wire_tool_name(&tc.name, self.encode_names),
                input: &tc.arguments,
                cache_control: (self.cache_last && idx == last_tc)
                    .then_some(&EPHEMERAL_CACHE_CONTROL),
            })?;
        }
        seq.end()
    }
}

pub(crate) struct AnthropicVisionContent<'a> {
    pub(crate) images: &'a [WireImage],
    pub(crate) text: &'a str,
    pub(crate) cache_last: bool,
}

impl Serialize for AnthropicVisionContent<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let imgs = self
            .images
            .iter()
            .filter(|i| !i.data_url.is_empty())
            .count();
        let has_text = !self.text.is_empty();
        let mut seq = serializer.serialize_seq(Some(imgs + usize::from(has_text)))?;
        let mut emitted = 0usize;
        for img in self.images {
            if img.data_url.is_empty() {
                continue;
            }
            emitted += 1;
            let data = img
                .data_url
                .split_once(',')
                .map(|(_, b)| b)
                .unwrap_or(img.data_url.as_str());
            let media_type = if img.mime_type.is_empty() {
                "image/png"
            } else {
                img.mime_type.as_str()
            };
            seq.serialize_element(&AnthropicImageBlock {
                kind: "image",
                source: AnthropicImageSource {
                    kind: "base64",
                    media_type,
                    data,
                },
                cache_control: (self.cache_last && !has_text && emitted == imgs)
                    .then_some(&EPHEMERAL_CACHE_CONTROL),
            })?;
        }
        if has_text {
            seq.serialize_element(&AnthropicTextBlock {
                kind: "text",
                text: self.text,
                cache_control: self.cache_last.then_some(&EPHEMERAL_CACHE_CONTROL),
            })?;
        }
        seq.end()
    }
}
