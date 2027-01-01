//! Zero-clone ownership-move 1:1 tool-call pairing verification and repair.

use crate::model::{HygieneMessage, HygieneRole};
use std::collections::{HashMap, HashSet};

pub fn has_unpaired_tool_calls(messages: &[HygieneMessage]) -> bool {
    let mut i = 0usize;
    while i < messages.len() {
        let m = &messages[i];
        if m.role == HygieneRole::Assistant && !m.tool_calls.is_empty() {
            let mut expected = HashSet::<&str>::new();
            for tc in &m.tool_calls {
                let cid = tc.call_id.trim();
                if cid.is_empty() || !expected.insert(cid) {
                    return true;
                }
            }
            let mut j = i + 1;
            let mut answered = HashSet::<&str>::new();
            while j < messages.len() && messages[j].role == HygieneRole::Tool {
                if let Some(cid) = messages[j]
                    .tool_call_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if !expected.contains(cid) || answered.contains(cid) {
                        return true;
                    }
                    answered.insert(cid);
                } else {
                    return true;
                }
                j += 1;
            }
            if expected.iter().any(|cid| !answered.contains(cid)) {
                return true;
            }
            i = j;
            continue;
        }
        if m.role == HygieneRole::Tool {
            return true;
        }
        i += 1;
    }
    false
}

pub fn drop_failed_tool_calls(
    messages: &mut Vec<HygieneMessage>,
    failed_call_ids: &HashSet<&str>,
) -> usize {
    if failed_call_ids.is_empty() {
        return 0;
    }
    let before = messages.len();
    let drained = std::mem::take(messages);
    let mut kept = Vec::with_capacity(drained.len());
    for mut msg in drained {
        match msg.role {
            HygieneRole::Tool => {
                if msg
                    .tool_call_id
                    .as_deref()
                    .is_some_and(|cid| failed_call_ids.contains(cid))
                {
                    continue;
                }
                kept.push(msg);
            }
            HygieneRole::Assistant => {
                if !msg.tool_calls.is_empty() {
                    let had = msg.tool_calls.len();
                    msg.tool_calls
                        .retain(|tc| !failed_call_ids.contains(tc.call_id.as_str()));
                    if had > 0 && msg.tool_calls.is_empty() && msg.content.trim().is_empty() {
                        continue;
                    }
                }
                kept.push(msg);
            }
            _ => kept.push(msg),
        }
    }
    *messages = kept;
    before.saturating_sub(messages.len())
}

/// Ownership-move 1:1 pairing repair (zero cloning of retained messages).
pub fn sanitize_tool_call_pairing(
    messages: &mut Vec<HygieneMessage>,
    missing_note_template: &str,
) -> (usize, usize) {
    if !has_unpaired_tool_calls(messages) {
        return (0, 0);
    }
    let drained = std::mem::take(messages);
    let mut out = Vec::with_capacity(drained.len() + 4);
    let mut synthesized = 0usize;
    let mut dropped = 0usize;
    let mut iter = drained.into_iter().peekable();

    while let Some(mut msg) = iter.next() {
        if msg.role == HygieneRole::Assistant && !msg.tool_calls.is_empty() {
            let mut unique_ids = HashSet::<String>::new();
            msg.tool_calls.retain_mut(|tc| {
                let trimmed = tc.call_id.trim();
                if trimmed.is_empty() {
                    return false;
                }
                if trimmed.len() != tc.call_id.len() {
                    tc.call_id = trimmed.to_string();
                }
                unique_ids.insert(tc.call_id.clone())
            });

            let mut provided = HashMap::<String, HygieneMessage>::new();
            while iter.peek().is_some_and(|n| n.role == HygieneRole::Tool) {
                let mut tool_msg = iter.next().expect("peeked Tool");
                if let Some(cid) = tool_msg
                    .tool_call_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let key = cid.to_string();
                    if unique_ids.contains(&key) && !provided.contains_key(&key) {
                        tool_msg.tool_call_id = Some(key.clone());
                        provided.insert(key, tool_msg);
                        continue;
                    }
                }
                dropped += 1;
            }

            if msg.tool_calls.is_empty() && msg.content.trim().is_empty() {
                continue;
            }

            let mut ordered_tools = Vec::with_capacity(msg.tool_calls.len());
            for tc in &msg.tool_calls {
                if let Some(tool_msg) = provided.remove(tc.call_id.as_str()) {
                    ordered_tools.push(tool_msg);
                } else {
                    synthesized += 1;
                    ordered_tools.push(HygieneMessage {
                        role: HygieneRole::Tool,
                        content: missing_note_template.replace("{name}", &tc.name),
                        tool_calls: Vec::new(),
                        tool_call_id: Some(tc.call_id.clone()),
                    });
                }
            }
            out.push(msg);
            out.append(&mut ordered_tools);
        } else if msg.role == HygieneRole::Tool {
            dropped += 1;
        } else {
            out.push(msg);
        }
    }

    *messages = out;
    (synthesized, dropped)
}
