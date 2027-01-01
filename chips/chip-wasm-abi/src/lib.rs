//! Shared zero-dependency linear-memory ABI helpers for `appsdk-chip-wasm/v1` chips.

use std::alloc::{alloc, dealloc, Layout};
use std::io::{self, Write};

pub const ABI_VERSION: u32 = 1;
pub const ERR_INVALID_POINTER: i64 = -1;
pub const ERR_INVALID_TABLE: i64 = -2;
pub const ERR_INVALID_INPUT: i64 = -3;
pub const ERR_OUTPUT_TOO_SMALL: i64 = -4;
pub const ERR_RULE_REFUSED: i64 = -5;

/// Zero-allocation `std::io::Write` byte counter with optional ASCII/non-ASCII split.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteCounter {
    total: usize,
    ascii: usize,
    non_ascii: usize,
    split_ascii: bool,
}

impl ByteCounter {
    pub fn bytes() -> Self {
        Self::default()
    }

    pub fn ascii_split() -> Self {
        Self {
            split_ascii: true,
            ..Self::default()
        }
    }

    pub fn write_slice(&mut self, buf: &[u8]) {
        self.total = self.total.saturating_add(buf.len());
        if self.split_ascii {
            let ascii = buf.iter().filter(|b| b.is_ascii()).count();
            self.ascii = self.ascii.saturating_add(ascii);
            self.non_ascii = self
                .non_ascii
                .saturating_add(buf.len().saturating_sub(ascii));
        }
    }

    pub fn total(&self) -> usize {
        self.total
    }

    pub fn ascii(&self) -> usize {
        self.ascii
    }

    pub fn non_ascii(&self) -> usize {
        self.non_ascii
    }

    pub fn estimate_tokens(&self) -> usize {
        self.ascii
            .div_ceil(4)
            .saturating_add(self.non_ascii.div_ceil(2))
    }
}

impl Write for ByteCounter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Streaming UTF-8 boundary buffer shared by `Write` adapters that must not split codepoints.
#[derive(Default)]
pub struct Utf8ChunkBuffer {
    pending: [u8; 4],
    pending_len: usize,
}

impl Utf8ChunkBuffer {
    pub fn has_pending(&self) -> bool {
        self.pending_len > 0
    }

    pub fn take_pending(&mut self) -> usize {
        std::mem::replace(&mut self.pending_len, 0)
    }

    pub fn push_bytes(
        &mut self,
        buf: &[u8],
        mut on_chunk: impl FnMut(Result<&str, usize>) -> io::Result<()>,
    ) -> io::Result<usize> {
        let mut slice = buf;
        if self.pending_len > 0 {
            while self.pending_len < 4 && !slice.is_empty() {
                self.pending[self.pending_len] = slice[0];
                self.pending_len += 1;
                slice = &slice[1..];
                if let Ok(s) = std::str::from_utf8(&self.pending[..self.pending_len]) {
                    on_chunk(Ok(s))?;
                    self.pending_len = 0;
                    break;
                }
            }
            if self.pending_len == 4 {
                on_chunk(Err(1))?;
                self.pending_len = 0;
            }
        }
        match std::str::from_utf8(slice) {
            Ok(s) => on_chunk(Ok(s))?,
            Err(err) => {
                let valid = err.valid_up_to();
                if valid > 0 {
                    let s = std::str::from_utf8(&slice[..valid])
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                    on_chunk(Ok(s))?;
                }
                let rem = &slice[valid..];
                if err.error_len().is_some() || rem.len() >= 4 {
                    on_chunk(Err(rem.len()))?;
                } else {
                    self.pending[..rem.len()].copy_from_slice(rem);
                    self.pending_len = rem.len();
                }
            }
        }
        Ok(buf.len())
    }
}

struct SliceWriter<'a> {
    buf: &'a mut [u8],
    pos: usize,
}

impl Write for SliceWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let Some(end) = self.pos.checked_add(buf.len()) else {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "overflow"));
        };
        if end > self.buf.len() {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "overflow"));
        }
        self.buf[self.pos..end].copy_from_slice(buf);
        self.pos = end;
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Runs a two-pass streaming writer against `out`, never mutating `out` on error or overflow.
pub fn write_fail_closed<F, E>(out: &mut [u8], mut encode: F) -> i64
where
    F: FnMut(&mut dyn Write) -> Result<(), E>,
{
    let mut counter = ByteCounter::bytes();
    if encode(&mut counter).is_err() {
        return ERR_RULE_REFUSED;
    }
    if counter.total() > out.len() {
        return ERR_OUTPUT_TOO_SMALL;
    }
    let mut writer = SliceWriter { buf: out, pos: 0 };
    if encode(&mut writer).is_err() {
        return ERR_OUTPUT_TOO_SMALL;
    }
    writer.pos as i64
}

#[cfg(target_arch = "wasm32")]
pub fn within_linear_memory(ptr: u32, len: u32) -> bool {
    if len == 0 {
        return true;
    }
    if ptr == 0 {
        return false;
    }
    let mem_bytes = (core::arch::wasm32::memory_size(0) as u64).saturating_mul(65_536);
    (ptr as u64).saturating_add(len as u64) <= mem_bytes
}

#[cfg(not(target_arch = "wasm32"))]
pub fn within_linear_memory(ptr: u32, len: u32) -> bool {
    len == 0 || ptr != 0
}

pub fn ranges_overlap(a_ptr: u32, a_len: u32, b_ptr: u32, b_len: u32) -> bool {
    if a_len == 0 || b_len == 0 {
        return false;
    }
    let (a_start, b_start) = (a_ptr as u64, b_ptr as u64);
    a_start < b_start.saturating_add(b_len as u64) && b_start < a_start.saturating_add(a_len as u64)
}

pub fn alloc_bytes(len: u32) -> u32 {
    if len == 0 {
        return 0;
    }
    let Ok(layout) = Layout::from_size_align(len as usize, 1) else {
        return 0;
    };
    let ptr = unsafe { alloc(layout) };
    if ptr.is_null() {
        0
    } else {
        ptr as u32
    }
}

pub fn dealloc_bytes(ptr: u32, len: u32) {
    if ptr == 0 || len == 0 {
        return;
    }
    if let Ok(layout) = Layout::from_size_align(len as usize, 1) {
        unsafe { dealloc(ptr as *mut u8, layout) };
    }
}

pub fn eval_decoded<T, I, O, E1, E2, E3>(
    table: &[u8],
    input: &[u8],
    out: &mut [u8],
    parse_table: impl FnOnce(&[u8]) -> Result<T, E1>,
    parse_input: impl FnOnce(&[u8]) -> Result<I, E2>,
    eval: impl FnOnce(T, I) -> Result<O, i64>,
    mut encode: impl FnMut(&mut dyn Write, &O) -> Result<(), E3>,
) -> i64 {
    if table.is_empty() {
        return ERR_INVALID_TABLE;
    }
    if input.is_empty() {
        return ERR_INVALID_INPUT;
    }
    let Ok(t) = parse_table(table) else {
        return ERR_INVALID_TABLE;
    };
    let Ok(i) = parse_input(input) else {
        return ERR_INVALID_INPUT;
    };
    match eval(t, i) {
        Ok(o) => write_fail_closed(out, |w| encode(w, &o)),
        Err(code) => code,
    }
}

/// Invokes `eval_decoded` with a caller-supplied `serde_json` crate without adding dependencies.
#[macro_export]
macro_rules! eval_with_serde {
    ($table:expr, $input:expr, $out:expr, $eval:expr) => {
        $crate::eval_decoded(
            $table,
            $input,
            $out,
            |b| serde_json::from_slice(b),
            |b| serde_json::from_slice(b),
            $eval,
            |w, v| serde_json::to_writer(w, v),
        )
    };
}

pub fn eval_non_empty(
    table: &[u8],
    input: &[u8],
    out: &mut [u8],
    f: fn(&[u8], &[u8], &mut [u8]) -> i64,
) -> i64 {
    if table.is_empty() {
        return ERR_INVALID_TABLE;
    }
    if input.is_empty() {
        return ERR_INVALID_INPUT;
    }
    f(table, input, out)
}

pub fn eval_abi(
    table_ptr: u32,
    table_len: u32,
    input_ptr: u32,
    input_len: u32,
    out_cap_ptr: u32,
    out_cap_len: u32,
    check_overlap: bool,
    f: fn(&[u8], &[u8], &mut [u8]) -> i64,
) -> i64 {
    if table_len == 0 {
        return ERR_INVALID_TABLE;
    }
    if input_len == 0 {
        return ERR_INVALID_INPUT;
    }
    let bad_bounds = !within_linear_memory(table_ptr, table_len)
        || !within_linear_memory(input_ptr, input_len)
        || !within_linear_memory(out_cap_ptr, out_cap_len);
    let bad_overlap = check_overlap
        && (ranges_overlap(out_cap_ptr, out_cap_len, table_ptr, table_len)
            || ranges_overlap(out_cap_ptr, out_cap_len, input_ptr, input_len));
    if bad_bounds || bad_overlap {
        return ERR_INVALID_POINTER;
    }
    let table = unsafe { std::slice::from_raw_parts(table_ptr as *const u8, table_len as usize) };
    let input = unsafe { std::slice::from_raw_parts(input_ptr as *const u8, input_len as usize) };
    let mut empty_out: [u8; 0] = [];
    let out = if out_cap_len == 0 {
        &mut empty_out[..]
    } else {
        unsafe { std::slice::from_raw_parts_mut(out_cap_ptr as *mut u8, out_cap_len as usize) }
    };
    f(table, input, out)
}
