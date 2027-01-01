//! Unified `inference-hygiene-chip` (`appsdk-chip-wasm/v1`).
//! Absorbs zero-clone ownership-move 1:1 tool pairing (`sanitize_tool_call_pairing`),
//! configurable head/tail tool output pruning, and consecutive-failure spin breaking.

mod batch;
mod model;
mod pairing;

#[cfg(test)]
mod tests;

pub use crate::batch::{evaluate_hygiene, prune_tool_result_head_tail};
pub use crate::model::{
    HygieneMessage, HygieneOutput, HygienePolicyTable, HygieneRequest, HygieneRole,
    HygieneToolCall, ReduceToolBatchOutput, SanitizePairingOutput, ToolBatchItem,
};
pub use crate::pairing::{
    drop_failed_tool_calls, has_unpaired_tool_calls, sanitize_tool_call_pairing,
};

use chip_wasm_abi::{alloc_bytes, dealloc_bytes, eval_abi};

pub use chip_wasm_abi::{
    ABI_VERSION, ERR_INVALID_INPUT, ERR_INVALID_POINTER, ERR_INVALID_TABLE, ERR_OUTPUT_TOO_SMALL,
    ERR_RULE_REFUSED,
};

pub fn eval_bytes(table: &[u8], input: &[u8], out: &mut [u8]) -> i64 {
    chip_wasm_abi::eval_with_serde!(table, input, out, |p, r| evaluate_hygiene(&p, r))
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
