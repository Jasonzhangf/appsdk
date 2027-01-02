//! Unified `inference-wire-encode-chip` (`appsdk-chip-wasm/v1`).
//! Absorbs zero-DOM streaming encoders (`FmtWriteAdapter`), 4-breakpoint Anthropic KV cache
//! planning, table-driven URL normalization, and tool wire-name mapping. Zero host imports.

mod anthropic;
mod anthropic_blocks;
mod anthropic_cache;
mod format;
mod model;
mod openai_chat;
mod responses;
mod routing;

#[cfg(test)]
mod tests;

pub use crate::model::{
    build_wire_tool_name_map, encode_wire_tool_name, ModelPatternRule, ReasoningEffortRule,
    StaticPrefixInput, ThinkingBudgetRule, WireEncodePolicyTable, WireEncodeRequest, WireImage,
    WireMessage, WireProtocol, WireRole, WireToolCall, WireToolDef,
};

use crate::anthropic::encode_anthropic;
use crate::openai_chat::encode_openai_chat;
use crate::responses::encode_responses;
use crate::routing::resolve_url;
use chip_wasm_abi::{alloc_bytes, dealloc_bytes, eval_abi, eval_non_empty};
use std::collections::BTreeMap;
use table_engine::find_rule;

type WireEncoderFn = fn(
    &WireEncodePolicyTable,
    &WireEncodeRequest,
    String,
    BTreeMap<String, String>,
    &mut [u8],
) -> i64;

// @table:protocols id=inference_wire_encode_chip.protocol_routes hit=unique direction=route
const PROTOCOL_ROUTES: &[(WireProtocol, WireEncoderFn)] = &[
    (WireProtocol::Anthropic, encode_anthropic),
    (WireProtocol::Responses, encode_responses),
    (WireProtocol::CodexResponses, encode_responses),
    (WireProtocol::OpenAiChat, encode_openai_chat),
];

pub use chip_wasm_abi::{
    ABI_VERSION, ERR_INVALID_INPUT, ERR_INVALID_POINTER, ERR_INVALID_TABLE, ERR_OUTPUT_TOO_SMALL,
    ERR_RULE_REFUSED,
};

pub fn eval_bytes(table: &[u8], input: &[u8], out: &mut [u8]) -> i64 {
    eval_non_empty(table, input, out, |t, i, o| {
        let Ok(policy) = serde_json::from_slice::<WireEncodePolicyTable>(t) else {
            return ERR_INVALID_TABLE;
        };
        let Ok(req) = serde_json::from_slice::<WireEncodeRequest>(i) else {
            return ERR_INVALID_INPUT;
        };
        if req.model.trim().is_empty() {
            return ERR_INVALID_INPUT;
        }
        let url = match resolve_url(&policy, &req.base_url) {
            Ok(u) => u,
            Err(code) => return code,
        };
        let wire_to_internal_tools =
            build_wire_tool_name_map(&req.tools, &req.messages, policy.encode_wire_tool_names);
        let Some((_, encode)) = find_rule(PROTOCOL_ROUTES, |(p, _)| *p == policy.protocol)
            .ok()
            .flatten()
        else {
            return ERR_INVALID_TABLE;
        };
        encode(&policy, &req, url, wire_to_internal_tools, o)
    })
}

#[no_mangle]
pub extern "C" fn chip_abi_version() -> u32 {
    ABI_VERSION
}

#[no_mangle]
pub extern "C" fn chip_alloc(len: u32) -> u32 {
    alloc_bytes(len)
}

#[no_mangle]
pub extern "C" fn chip_dealloc(ptr: u32, len: u32) {
    dealloc_bytes(ptr, len);
}

#[no_mangle]
pub extern "C" fn chip_eval(
    table_ptr: u32,
    table_len: u32,
    input_ptr: u32,
    input_len: u32,
    out_cap_ptr: u32,
    out_cap_len: u32,
) -> i64 {
    eval_abi(
        table_ptr,
        table_len,
        input_ptr,
        input_len,
        out_cap_ptr,
        out_cap_len,
        true,
        eval_bytes,
    )
}
