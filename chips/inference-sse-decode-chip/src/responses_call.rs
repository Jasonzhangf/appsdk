//! Responses/Codex `function_call` identity promotion and lifecycle FSM.

use crate::model::DecodedErrorDetail;
use crate::protocol::{optional_id, parse_err};
use serde_json::Value;
use table_engine::find_rule;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallFrame {
    Start,
    Delta,
    Finish,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CallPhase {
    Unknown,
    Pending,
    Finished,
}

// @table:transitions object=ResponsesCall module=inference_sse_decode_chip initial=Unknown
const CALL_TRANSITIONS: &[(CallPhase, CallFrame, CallPhase)] = &[
    (CallPhase::Unknown, CallFrame::Start, CallPhase::Pending),
    (CallPhase::Unknown, CallFrame::Finish, CallPhase::Finished),
    (CallPhase::Pending, CallFrame::Delta, CallPhase::Pending),
    (CallPhase::Pending, CallFrame::Finish, CallPhase::Finished),
    (CallPhase::Finished, CallFrame::Finish, CallPhase::Finished),
];

pub(crate) struct ResponseCall {
    pub(crate) id: String,
    has_explicit_call_id: bool,
    pub(crate) provisional_id: Option<String>,
    item_id: Option<String>,
    pub(crate) name: String,
    pub(crate) pending: Option<String>,
}

pub(crate) fn resolve_call<'a>(
    calls: &'a mut Vec<ResponseCall>,
    item: &Value,
    frame: CallFrame,
    sse_tail: &[String],
) -> Result<&'a mut ResponseCall, DecodedErrorDetail> {
    let id = optional_id(item, "call_id", sse_tail)?;
    let item_id = optional_id(item, "item_id", sse_tail)?;
    let output_id = optional_id(item, "id", sse_tail)?;
    if item_id.zip(output_id).is_some_and(|(a, b)| a != b) {
        return Err(parse_err(
            "function_call item_id conflicts with id",
            sse_tail,
        ));
    }
    let item_id = item_id.or(output_id);
    let key = id
        .or(item_id)
        .ok_or_else(|| parse_err("function_call missing call_id and item_id", sse_tail))?;
    let name = optional_id(item, "name", sse_tail)?;
    let mut matches = calls.iter().enumerate().filter(|(_, call)| {
        [id, item_id].into_iter().flatten().any(|v| {
            call.id == v
                || call.item_id.as_deref() == Some(v)
                || call.provisional_id.as_deref() == Some(v)
        })
    });
    let existing = matches.next();
    if matches.next().is_some() {
        return Err(parse_err(
            "ambiguous function_call matching multiple open calls",
            sse_tail,
        ));
    }
    let phase = match existing {
        None => CallPhase::Unknown,
        Some((_, c)) if c.pending.is_some() => CallPhase::Pending,
        Some(_) => CallPhase::Finished,
    };
    let next = find_rule(CALL_TRANSITIONS, |(f, on, _)| *f == phase && *on == frame)
        .ok()
        .flatten()
        .map(|(_, _, to)| *to)
        .ok_or_else(|| parse_err("invalid function_call state transition", sse_tail))?;
    if let Some((i, call)) = existing {
        let explicit_id_conflict = call.has_explicit_call_id && id.is_some_and(|v| v != call.id);
        if explicit_id_conflict
            || item_id
                .zip(call.item_id.as_deref())
                .is_some_and(|(a, b)| a != b)
            || name.is_some_and(|v| v != call.name)
        {
            return Err(parse_err(
                "function_call metadata conflicts with prior event",
                sse_tail,
            ));
        }
        let call = &mut calls[i];
        if !call.has_explicit_call_id {
            if let Some(real_id) = id {
                if real_id != call.id && call.provisional_id.is_none() {
                    call.provisional_id = Some(call.id.clone());
                }
                call.id = real_id.to_owned();
                call.has_explicit_call_id = true;
            }
        }
        if call.item_id.is_none() {
            call.item_id = item_id.map(str::to_owned);
        }
        return Ok(call);
    }
    if next == CallPhase::Finished && item.get("arguments").is_none() {
        return Err(parse_err(
            "finished function_call missing arguments",
            sse_tail,
        ));
    }
    let idx = calls.len();
    calls.push(ResponseCall {
        id: key.into(),
        has_explicit_call_id: id.is_some(),
        provisional_id: None,
        item_id: item_id.map(str::to_owned),
        name: name
            .ok_or_else(|| parse_err("new function_call missing name", sse_tail))?
            .into(),
        pending: None,
    });
    Ok(&mut calls[idx])
}
