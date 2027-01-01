//! Unified `inference-sse-decode-chip` (`appsdk-chip-wasm/v1`, version `0.3.0`).
//! Absorbs Anthropic, OpenAI/Codex Responses, and OpenAI Chat Completions SSE & non-streaming JSON
//! state-machine decoders, strict terminal/call-id validation, structured error extraction with
//! bounded `sse_tail`, optional raw chunk boundary preservation, tool wire-name resolution,
//! usage normalization, and zero-temp-string timing.

mod anthropic;
mod anthropic_tables;
mod model;
mod openai_chat;
mod protocol;
mod responses;
mod responses_call;
mod terminal;
mod timing;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_errors;

pub use crate::model::{
    DecodeErrorMode, DecodeOutcome, DecodeProtocol, DecodedErrorDetail, DecodedStepOutput,
    DecodedTiming, DecodedToolCall, DecodedUsage, SseDecodePolicyTable, SseDecodeRequest,
};
pub use crate::protocol::decode_wire_tool_name;
pub use crate::timing::{compute_model_timing, decode_request};

use chip_wasm_abi::{alloc_bytes, dealloc_bytes, eval_abi, eval_non_empty, write_fail_closed};

pub use chip_wasm_abi::{
    ABI_VERSION, ERR_INVALID_INPUT, ERR_INVALID_POINTER, ERR_INVALID_TABLE, ERR_OUTPUT_TOO_SMALL,
    ERR_RULE_REFUSED,
};

pub fn eval_bytes(table: &[u8], input: &[u8], out: &mut [u8]) -> i64 {
    eval_non_empty(table, input, out, |t, i, o| {
        let Ok(policy) = serde_json::from_slice::<SseDecodePolicyTable>(t) else {
            return ERR_INVALID_TABLE;
        };
        let Ok(req) = serde_json::from_slice::<SseDecodeRequest>(i) else {
            return ERR_INVALID_INPUT;
        };
        let outcome = match decode_request(&policy, &req) {
            Ok(Ok(ok)) => DecodeOutcome::Ok(ok),
            Ok(Err(_)) if policy.error_mode == DecodeErrorMode::RefuseCode => {
                return ERR_RULE_REFUSED;
            }
            Ok(Err(detail)) => DecodeOutcome::Error(detail),
            Err(code) => return code,
        };
        write_fail_closed(o, |w| serde_json::to_writer(w, &outcome))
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
