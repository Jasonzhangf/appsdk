//! Shared wire protocol primitives for `inference-*-chip` crates.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::{BTreeMap, VecDeque};

pub const DEFAULT_ANTHROPIC_VERSION: &str = "2023-06-01";

pub fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WireProtocol {
    Anthropic,
    Responses,
    CodexResponses,
    #[serde(rename = "openai-chat")]
    OpenAiChat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct SnakeToolCall {
    pub call_id: String,
    pub name: String,
    #[serde(default)]
    pub arguments: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CamelToolCall {
    pub call_id: String,
    pub name: String,
    #[serde(default)]
    pub arguments: BTreeMap<String, Value>,
}

pub fn trim_non_empty(val: Option<&str>) -> Option<&str> {
    val.map(str::trim).filter(|s| !s.is_empty())
}

pub fn non_empty_str<'a>(val: Option<&'a Value>) -> Option<&'a str> {
    trim_non_empty(val.and_then(Value::as_str))
}

pub fn encode_wire_tool_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else if ch == '.' {
            out.push_str("__");
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "tool".to_string()
    } else {
        out
    }
}

pub fn wire_tool_name<'a>(name: &'a str, encode: bool) -> Cow<'a, str> {
    if encode {
        Cow::Owned(encode_wire_tool_name(name))
    } else {
        Cow::Borrowed(name)
    }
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

/// Bounded ring buffer capturing the most recent SSE event types for error diagnostics.
#[derive(Default)]
pub struct SseTailRing(VecDeque<String>);

impl SseTailRing {
    pub fn push_event(&mut self, window: usize, evt: &Value) {
        if window == 0 {
            return;
        }
        if let Some(ty) = non_empty_str(evt.get("type").or_else(|| evt.get("object"))) {
            while self.0.len() >= window {
                self.0.pop_front();
            }
            self.0.push_back(ty.to_owned());
        }
    }

    pub fn to_vec(&self) -> Vec<String> {
        self.0.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_name_roundtrip_and_fallback() {
        let encoded = encode_wire_tool_name("fs.read file");
        assert_eq!(encoded, "fs__read_file");
        assert_eq!(encode_wire_tool_name(""), "tool");
        let mut map = BTreeMap::new();
        map.insert(encoded.clone(), "fs.read file".to_string());
        assert_eq!(decode_wire_tool_name(&encoded, &map, false), "fs.read file");
        assert_eq!(
            decode_wire_tool_name(&format!("{encoded}_2"), &map, false),
            "fs.read file"
        );
        assert_eq!(decode_wire_tool_name("a__b", &map, true), "a.b");
        assert_eq!(decode_wire_tool_name("a__b", &map, false), "a__b");
    }

    #[test]
    fn sse_tail_ring_respects_window() {
        let mut ring = SseTailRing::default();
        ring.push_event(0, &serde_json::json!({"type": "ignored"}));
        assert!(ring.to_vec().is_empty());
        for ty in ["a", "b", "c"] {
            ring.push_event(2, &serde_json::json!({"type": ty}));
        }
        assert_eq!(ring.to_vec(), vec!["b", "c"]);
        ring.push_event(2, &serde_json::json!({"object": "chat.completion.chunk"}));
        assert_eq!(ring.to_vec(), vec!["c", "chat.completion.chunk"]);
    }
}
