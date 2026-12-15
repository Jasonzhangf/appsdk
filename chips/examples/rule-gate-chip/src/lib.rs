//! Reference pure WASM chip implementing `appsdk-chip-wasm/v1` linear-memory ABI.
//! Zero external dependencies, zero host imports, zero heap allocation on hot evaluation.

use std::alloc::{alloc, dealloc, Layout};

pub const ABI_VERSION: u32 = 1;
pub const ERR_INVALID_POINTER: i64 = -1;
pub const ERR_INVALID_TABLE: i64 = -2;
pub const ERR_INVALID_INPUT: i64 = -3;
pub const ERR_OUTPUT_TOO_SMALL: i64 = -4;
pub const ERR_RULE_REFUSED: i64 = -5;

/// Evaluates `input` key against an immutable newline-separated `key=value` cold table.
/// Fails closed with negative error codes and never mutates `out` on error or refusal.
pub fn eval_table(table: &[u8], input: &[u8], out: &mut [u8]) -> i64 {
    if table.is_empty() {
        return ERR_INVALID_TABLE;
    }
    if input.is_empty() {
        return ERR_INVALID_INPUT;
    }
    let Ok(table_str) = std::str::from_utf8(table) else {
        return ERR_INVALID_TABLE;
    };
    let Ok(input_str) = std::str::from_utf8(input) else {
        return ERR_INVALID_INPUT;
    };
    if input_str.trim().is_empty()
        || input_str.contains('\n')
        || input_str.contains('\r')
        || input_str.contains('=')
    {
        return ERR_INVALID_INPUT;
    }

    let mut matched: Option<&str> = None;
    let mut non_empty_rows = 0usize;

    for (idx, raw_line) in table_str.split('\n').enumerate() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.trim().is_empty() {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            return ERR_INVALID_TABLE;
        };
        if k.is_empty() || v.is_empty() || k.trim() != k {
            return ERR_INVALID_TABLE;
        }
        for prev_raw in table_str.split('\n').take(idx) {
            let prev_line = prev_raw.strip_suffix('\r').unwrap_or(prev_raw);
            if prev_line.trim().is_empty() {
                continue;
            }
            if let Some((prev_k, _)) = prev_line.split_once('=') {
                if prev_k == k {
                    return ERR_INVALID_TABLE;
                }
            }
        }
        non_empty_rows += 1;
        if k == input_str {
            matched = Some(v);
        }
    }

    if non_empty_rows == 0 {
        return ERR_INVALID_TABLE;
    }

    let Some(val) = matched else {
        return ERR_RULE_REFUSED;
    };
    let val_bytes = val.as_bytes();
    if val_bytes.len() > out.len() {
        return ERR_OUTPUT_TOO_SMALL;
    }
    out[..val_bytes.len()].copy_from_slice(val_bytes);
    val_bytes.len() as i64
}

#[cfg(target_arch = "wasm32")]
fn within_linear_memory(ptr: u32, len: u32) -> bool {
    if len == 0 {
        return true;
    }
    if ptr == 0 {
        return false;
    }
    let pages = core::arch::wasm32::memory_size(0) as u64;
    let mem_bytes = pages.saturating_mul(65_536);
    (ptr as u64).saturating_add(len as u64) <= mem_bytes
}

#[cfg(not(target_arch = "wasm32"))]
fn within_linear_memory(ptr: u32, len: u32) -> bool {
    len == 0 || ptr != 0
}

#[no_mangle]
pub extern "C" fn chip_abi_version() -> u32 {
    ABI_VERSION
}

#[no_mangle]
pub extern "C" fn chip_alloc(len: u32) -> u32 {
    if len == 0 {
        return 0;
    }
    let Ok(layout) = Layout::from_size_align(len as usize, 1) else {
        return 0;
    };
    // Safety: `layout.size() > 0` and align is 1.
    let ptr = unsafe { alloc(layout) };
    if ptr.is_null() {
        0
    } else {
        ptr as u32
    }
}

#[no_mangle]
pub extern "C" fn chip_dealloc(ptr: u32, len: u32) {
    if ptr == 0 || len == 0 {
        return;
    }
    if let Ok(layout) = Layout::from_size_align(len as usize, 1) {
        // Safety: caller must pass the exact pointer and length returned by `chip_alloc`.
        unsafe { dealloc(ptr as *mut u8, layout) };
    }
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
    if table_len == 0 {
        return ERR_INVALID_TABLE;
    }
    if input_len == 0 {
        return ERR_INVALID_INPUT;
    }
    if !within_linear_memory(table_ptr, table_len)
        || !within_linear_memory(input_ptr, input_len)
        || !within_linear_memory(out_cap_ptr, out_cap_len)
    {
        return ERR_INVALID_POINTER;
    }
    // Safety: bounds and non-null checks succeeded above for non-zero lengths.
    let table = unsafe { std::slice::from_raw_parts(table_ptr as *const u8, table_len as usize) };
    let input = unsafe { std::slice::from_raw_parts(input_ptr as *const u8, input_len as usize) };
    let mut empty_out: [u8; 0] = [];
    let out = if out_cap_len == 0 {
        &mut empty_out[..]
    } else {
        unsafe { std::slice::from_raw_parts_mut(out_cap_ptr as *mut u8, out_cap_len as usize) }
    };
    eval_table(table, input, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legal_lookup_writes_exact_value() {
        let table = b"GET /health=allow:health_handler\nPOST /op=require_auth:op_handler\n";
        let mut out = [0u8; 64];
        let n = eval_table(table, b"POST /op", &mut out);
        assert_eq!(n, 23);
        assert_eq!(&out[..n as usize], b"require_auth:op_handler");
    }

    #[test]
    fn rejects_malformed_and_duplicate_tables_without_touching_output() {
        let mut out = [0xAAu8; 16];
        assert_eq!(eval_table(b"", b"a", &mut out), ERR_INVALID_TABLE);
        assert_eq!(eval_table(b"missing_eq", b"missing_eq", &mut out), ERR_INVALID_TABLE);
        assert_eq!(
            eval_table(b"dup=1\ndup=2\n", b"dup", &mut out),
            ERR_INVALID_TABLE
        );
        assert!(out.iter().all(|b| *b == 0xAA));
    }

    #[test]
    fn rejects_invalid_inputs_unknown_keys_and_small_buffers_fail_closed() {
        let table = b"read_file=allow_readonly\nwrite_file=require_human\n";
        let mut out = [0x55u8; 32];
        assert_eq!(eval_table(table, b"", &mut out), ERR_INVALID_INPUT);
        assert_eq!(eval_table(table, b"a=b", &mut out), ERR_INVALID_INPUT);
        assert_eq!(eval_table(table, b"exec_shell", &mut out), ERR_RULE_REFUSED);
        assert!(out.iter().all(|b| *b == 0x55));

        let mut tiny = [0x77u8; 4];
        assert_eq!(
            eval_table(table, b"read_file", &mut tiny),
            ERR_OUTPUT_TOO_SMALL
        );
        assert!(tiny.iter().all(|b| *b == 0x77));
    }

    #[test]
    fn generalizes_across_independent_domain_tables() {
        let http_table = b"route:v1=handler_http_v1\n";
        let llm_table = b"route:v1=provider_anthropic\n";
        let mut out = [0u8; 64];

        let n1 = eval_table(http_table, b"route:v1", &mut out);
        assert_eq!(&out[..n1 as usize], b"handler_http_v1");

        let n2 = eval_table(llm_table, b"route:v1", &mut out);
        assert_eq!(&out[..n2 as usize], b"provider_anthropic");
    }
}
