//! Table-driven URL normalization, model pattern matching, reasoning mapping, and headers.

use crate::model::{ModelPatternRule, WireEncodePolicyTable, WireEncodeRequest, WireProtocol};
use crate::{ERR_INVALID_TABLE, ERR_RULE_REFUSED};
use table_engine::find_rule;

#[derive(Clone, Copy)]
enum BasePathKind {
    Keep,
    Versioned,
    Api,
}

struct BasePathRow {
    matches: fn(&str) -> bool,
    kind: BasePathKind,
}

// @table:decisions object=WireUrl module=inference_wire_encode_chip kind=anthropic_base_path
const ANTHROPIC_BASE_PATH_TABLE: &[BasePathRow] = &[
    BasePathRow {
        matches: |b| b.ends_with("/messages"),
        kind: BasePathKind::Keep,
    },
    BasePathRow {
        matches: |b| !b.ends_with("/messages") && b.ends_with("/v1"),
        kind: BasePathKind::Versioned,
    },
    BasePathRow {
        matches: |b| !b.ends_with("/messages") && !b.ends_with("/v1"),
        kind: BasePathKind::Api,
    },
];

// @table:decisions object=WireUrl module=inference_wire_encode_chip kind=responses_base_path
const RESPONSES_BASE_PATH_TABLE: &[BasePathRow] = &[
    BasePathRow {
        matches: |b| b.ends_with("/responses"),
        kind: BasePathKind::Keep,
    },
    BasePathRow {
        matches: |b| !b.ends_with("/responses") && b.ends_with("/v1"),
        kind: BasePathKind::Versioned,
    },
    BasePathRow {
        matches: |b| !b.ends_with("/responses") && !b.ends_with("/v1"),
        kind: BasePathKind::Api,
    },
];

// @table:decisions object=WireUrl module=inference_wire_encode_chip kind=codex_base_path
const CODEX_BASE_PATH_TABLE: &[BasePathRow] = &[
    BasePathRow {
        matches: |b| b.ends_with("/codex/responses"),
        kind: BasePathKind::Keep,
    },
    BasePathRow {
        matches: |b| !b.ends_with("/codex/responses") && b.ends_with("/codex"),
        kind: BasePathKind::Versioned,
    },
    BasePathRow {
        matches: |b| !b.ends_with("/codex/responses") && !b.ends_with("/codex"),
        kind: BasePathKind::Api,
    },
];

// @table:decisions object=WireUrl module=inference_wire_encode_chip kind=openai_chat_base_path
const OPENAI_CHAT_BASE_PATH_TABLE: &[BasePathRow] = &[
    BasePathRow {
        matches: |b| b.ends_with("/chat/completions"),
        kind: BasePathKind::Keep,
    },
    BasePathRow {
        matches: |b| !b.ends_with("/chat/completions") && b.ends_with("/v1"),
        kind: BasePathKind::Versioned,
    },
    BasePathRow {
        matches: |b| !b.ends_with("/chat/completions") && !b.ends_with("/v1"),
        kind: BasePathKind::Api,
    },
];

struct ProtocolSpecRow {
    protocol: WireProtocol,
    base_path_table: &'static [BasePathRow],
    versioned_suffix: &'static str,
    api_suffix: &'static str,
}

// @table:decisions object=ProtocolWire module=inference_wire_encode_chip kind=spec_lookup
const PROTOCOL_SPEC_TABLE: &[ProtocolSpecRow] = &[
    ProtocolSpecRow {
        protocol: WireProtocol::Anthropic,
        base_path_table: ANTHROPIC_BASE_PATH_TABLE,
        versioned_suffix: "/messages",
        api_suffix: "/v1/messages",
    },
    ProtocolSpecRow {
        protocol: WireProtocol::Responses,
        base_path_table: RESPONSES_BASE_PATH_TABLE,
        versioned_suffix: "/responses",
        api_suffix: "/v1/responses",
    },
    ProtocolSpecRow {
        protocol: WireProtocol::CodexResponses,
        base_path_table: CODEX_BASE_PATH_TABLE,
        versioned_suffix: "/responses",
        api_suffix: "/codex/responses",
    },
    ProtocolSpecRow {
        protocol: WireProtocol::OpenAiChat,
        base_path_table: OPENAI_CHAT_BASE_PATH_TABLE,
        versioned_suffix: "/chat/completions",
        api_suffix: "/v1/chat/completions",
    },
];

pub(crate) fn resolve_url(policy: &WireEncodePolicyTable, req_base: &str) -> Result<String, i64> {
    let raw = req_base.trim();
    let base = if raw.is_empty() {
        policy.default_base_url.trim()
    } else {
        raw
    };
    if base.is_empty() {
        return Err(ERR_RULE_REFUSED);
    }
    let normalized = base.trim_end_matches('/');
    let spec = find_rule(PROTOCOL_SPEC_TABLE, |r| r.protocol == policy.protocol)
        .map_err(|_| ERR_INVALID_TABLE)?
        .ok_or(ERR_INVALID_TABLE)?;
    let row = find_rule(spec.base_path_table, |r| (r.matches)(normalized))
        .map_err(|_| ERR_INVALID_TABLE)?
        .ok_or(ERR_INVALID_TABLE)?;
    Ok(match row.kind {
        BasePathKind::Keep => normalized.to_string(),
        BasePathKind::Versioned => format!("{normalized}{}", spec.versioned_suffix),
        BasePathKind::Api => format!("{normalized}{}", spec.api_suffix),
    })
}

pub(crate) fn contains_any_marker(text: &str, markers: &[String]) -> bool {
    markers
        .iter()
        .any(|m| !m.is_empty() && text.contains(m.as_str()))
}

fn match_model_pattern<'a>(
    model: &str,
    patterns: &'a [ModelPatternRule],
) -> Option<&'a ModelPatternRule> {
    let lower = model.trim().to_ascii_lowercase();
    let stride = std::mem::size_of::<ModelPatternRule>();
    let base = patterns.as_ptr() as usize;
    let mut selected = table_engine::decide(
        patterns,
        table_engine::Mode::Ordered,
        |row| {
            row.contains_any
                .iter()
                .any(|pat| !pat.is_empty() && lower.contains(&pat.to_ascii_lowercase()))
        },
        |row| {
            let idx = if stride == 0 {
                0
            } else {
                ((row as *const ModelPatternRule as usize) - base) / stride
            };
            Ok(idx)
        },
    )
    .ok()?;
    selected.truncate(1);
    let idx = selected.pop()?;
    patterns.get(idx)
}

pub(crate) fn map_anthropic_thinking_budget(
    policy: &WireEncodePolicyTable,
    model: &str,
    effort: &str,
) -> Option<u64> {
    if !policy.anthropic_thinking_model_patterns.is_empty() {
        let matched = match_model_pattern(model, &policy.anthropic_thinking_model_patterns)?;
        if !matched.enabled {
            return None;
        }
    }
    let trimmed = effort.trim();
    find_rule(&policy.anthropic_thinking_budgets, |r| {
        r.effort.eq_ignore_ascii_case(trimmed)
    })
    .ok()
    .flatten()
    .and_then(|r| r.budget_tokens)
    .filter(|&b| b > 0)
}

pub(crate) fn map_responses_reasoning_effort<'a>(
    policy: &'a WireEncodePolicyTable,
    model: &str,
    effort: &str,
) -> Option<&'a str> {
    let supports_xhigh = if policy.responses_reasoning_model_patterns.is_empty() {
        policy.protocol == WireProtocol::CodexResponses
    } else {
        let matched = match_model_pattern(model, &policy.responses_reasoning_model_patterns)?;
        if !matched.enabled {
            return None;
        }
        matched.supports_xhigh
    };
    let trimmed = effort.trim();
    let row = find_rule(&policy.responses_reasoning_rules, |r| {
        r.effort.eq_ignore_ascii_case(trimmed)
    })
    .ok()
    .flatten()?;
    if supports_xhigh {
        row.xhigh_wire.as_deref()
    } else {
        row.standard_wire.as_deref()
    }
}

fn push_header(headers: &mut Vec<(String, String)>, key: String, val: String) {
    if let Some((_, existing)) = headers
        .iter_mut()
        .find(|(k, _)| k.eq_ignore_ascii_case(&key))
    {
        *existing = val;
    } else {
        headers.push((key, val));
    }
}

pub(crate) fn build_headers(
    policy: &WireEncodePolicyTable,
    req: &WireEncodeRequest,
    effective_stream: bool,
) -> Vec<(String, String)> {
    let mut headers = vec![("content-type".to_string(), "application/json".to_string())];
    if policy.protocol == WireProtocol::Anthropic {
        push_header(
            &mut headers,
            "anthropic-version".to_string(),
            policy.anthropic_version.clone(),
        );
    }
    if effective_stream {
        push_header(
            &mut headers,
            "accept".to_string(),
            "text/event-stream".to_string(),
        );
    }
    for (k, v) in &policy.static_headers {
        push_header(&mut headers, k.clone(), v.clone());
    }
    if let Some(sid) = req
        .session_id
        .as_deref()
        .or(req.cache_key.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        for h in &policy.session_header_names {
            if !h.trim().is_empty() {
                push_header(&mut headers, h.clone(), sid.to_string());
            }
        }
        if let Some(ts_header) = policy
            .sticky_turn_state_header
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(ts_val) = req
                .turn_state
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if !req
                    .extra_headers
                    .keys()
                    .any(|k| k.eq_ignore_ascii_case(ts_header))
                {
                    push_header(&mut headers, ts_header.to_string(), ts_val.to_string());
                }
            }
        }
    }
    for (k, v) in &req.extra_headers {
        push_header(&mut headers, k.clone(), v.clone());
    }
    headers
}
