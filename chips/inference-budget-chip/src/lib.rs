//! Unified `inference-budget-chip` (`appsdk-chip-wasm/v1`).
//! Absorbs O(delta) `TokenCursor`, zero-allocation `TokenCountingWriter`, and table-driven
//! admission/rotation rules via `appsdk-table-engine`. Zero host imports, zero heap output alloc.

mod model;
mod policy;

#[cfg(test)]
mod tests;

pub use crate::model::{
    BudgetAction, BudgetEvalInput, BudgetMessage, BudgetPolicyTable, BudgetStage, BudgetStepPlan,
    BudgetToolCall, BudgetToolSchema, PlanAction, RotationReason, TokenCursor,
};
pub use crate::policy::{estimate_text_tokens, evaluate_budget};

#[cfg(test)]
use chip_wasm_abi::ranges_overlap;
use chip_wasm_abi::{alloc_bytes, dealloc_bytes, eval_abi};

pub use chip_wasm_abi::{
    ABI_VERSION, ERR_INVALID_INPUT, ERR_INVALID_POINTER, ERR_INVALID_TABLE, ERR_OUTPUT_TOO_SMALL,
    ERR_RULE_REFUSED,
};

pub fn eval_bytes(table: &[u8], input: &[u8], out: &mut [u8]) -> i64 {
    chip_wasm_abi::eval_with_serde!(table, input, out, |p, r| evaluate_budget(&p, &r))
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
