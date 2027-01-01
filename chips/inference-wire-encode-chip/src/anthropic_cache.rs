//! 4-breakpoint Anthropic KV cache planning and system prefix slicing.

use crate::model::{WireEncodePolicyTable, WireEncodeRequest, WireMessage, WireRole};
use crate::routing::contains_any_marker;

const MAX_ANTHROPIC_BREAKPOINTS: usize = 4;

pub(crate) fn resolve_anthropic_system_slices<'a>(
    policy: &WireEncodePolicyTable,
    req: &'a WireEncodeRequest,
) -> (Option<&'a str>, Option<&'a str>) {
    if let Some(sp) = req.static_prefix.as_ref() {
        let g = (!sp.global_text.trim().is_empty()).then_some(sp.global_text.as_str());
        let s = (!sp.scope_text.trim().is_empty()).then_some(sp.scope_text.as_str());
        match (g, s) {
            (Some(a), Some(b)) => return (Some(a), Some(b)),
            (Some(a), None) => return (Some(a), None),
            (None, Some(b)) => return (Some(b), None),
            (None, None) => {}
        }
    }
    let Some(sys) = req
        .messages
        .iter()
        .find(|m| m.role == WireRole::System && !m.content.trim().is_empty())
        .map(|m| m.content.as_str())
    else {
        return (None, None);
    };
    let split_idx = policy
        .system_split_markers
        .iter()
        .filter(|m| !m.is_empty())
        .filter_map(|m| sys.find(m.as_str()))
        .min();
    match split_idx {
        Some(idx) => {
            let g = sys[..idx].trim();
            let s = sys[idx..].trim_start_matches('\n');
            match (
                (!g.is_empty()).then_some(g),
                (!s.trim().is_empty()).then_some(s),
            ) {
                (Some(a), Some(b)) => (Some(a), Some(b)),
                (Some(a), None) => (Some(a), None),
                (None, Some(b)) => (Some(b), None),
                (None, None) => (None, None),
            }
        }
        None => (Some(sys), None),
    }
}

fn msg_has_cacheable_content(msg: &WireMessage) -> bool {
    match msg.role {
        WireRole::System => false,
        WireRole::Tool => true,
        WireRole::Assistant => !msg.content.is_empty() || !msg.tool_calls.is_empty(),
        WireRole::User => {
            !msg.content.is_empty() || msg.images.iter().any(|img| !img.data_url.is_empty())
        }
    }
}

pub(crate) struct AnthropicCachePlan {
    pub(crate) system_block_count: u8,
    pub(crate) cache_tools_tail: bool,
    pub(crate) bp3_idx: Option<usize>,
    pub(crate) bp4_last_idx: Option<usize>,
    pub(crate) breakpoint_count: u8,
}

pub(crate) fn plan_anthropic_cache(
    policy: &WireEncodePolicyTable,
    req: &WireEncodeRequest,
) -> AnthropicCachePlan {
    let (s0, s1) = resolve_anthropic_system_slices(policy, req);
    let system_block_count = usize::from(s0.is_some()) + usize::from(s1.is_some());
    let cache_tools_tail = !req.tools.is_empty() && system_block_count <= 1;
    let mut remaining = MAX_ANTHROPIC_BREAKPOINTS
        .saturating_sub(system_block_count + usize::from(cache_tools_tail));

    let mut bp3_idx = None;
    if remaining > 0 {
        for (idx, m) in req.messages.iter().enumerate() {
            match m.role {
                WireRole::System => continue,
                WireRole::User => {
                    if contains_any_marker(&m.content, &policy.volatile_prefix_markers) {
                        break;
                    }
                    if msg_has_cacheable_content(m) {
                        bp3_idx = Some(idx);
                    }
                }
                WireRole::Assistant | WireRole::Tool => break,
            }
        }
        if bp3_idx.is_some() {
            remaining = remaining.saturating_sub(1);
        }
    }

    let mut bp4_last_idx = None;
    if remaining > 0 {
        for (idx, m) in req.messages.iter().enumerate().rev() {
            if m.role == WireRole::System
                || contains_any_marker(&m.content, &policy.ephemeral_tail_markers)
            {
                continue;
            }
            if bp3_idx.is_some_and(|a| idx <= a) {
                break;
            }
            if msg_has_cacheable_content(m) {
                bp4_last_idx = Some(idx);
            }
            break;
        }
    }

    let breakpoint_count = (system_block_count
        + usize::from(cache_tools_tail)
        + usize::from(bp3_idx.is_some())
        + usize::from(bp4_last_idx.is_some())) as u8;

    AnthropicCachePlan {
        system_block_count: system_block_count as u8,
        cache_tools_tail,
        bp3_idx,
        bp4_last_idx,
        breakpoint_count,
    }
}
