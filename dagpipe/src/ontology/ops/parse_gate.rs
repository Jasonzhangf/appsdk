// @chip:circuit-pure
//! Zero-copy boundary framing gates, string helpers, chunking, MIME lookup, and template rendering.

use super::{cmp, logic, mux};

/// One prefix-to-route entry for binary or wire frame dispatching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrefixRouteRow<A: Copy> {
    pub prefix: &'static [u8],
    pub action: A,
}

/// Dispatch a frame by matching its leading byte prefix uniquely via `table_engine::find_rule`.
#[inline(always)]
pub fn prefix_route_lut<A: Copy>(
    rows: &[PrefixRouteRow<A>],
    frame: &[u8],
) -> Result<A, &'static str> {
    let row = table_engine::find_rule(rows, |r| frame.starts_with(r.prefix))?
        .ok_or("PARSE_PREFIX_NO_MATCH")?;
    Ok(row.action)
}

/// Return `&buf[offset..offset + len]` without panicking on overflow or short buffers.
#[inline(always)]
pub fn bounds_slice_gate(buf: &[u8], offset: usize, len: usize) -> Result<&[u8], &'static str> {
    let end = offset.checked_add(len).ok_or("PARSE_BOUNDS_EXCEEDED")?;
    buf.get(offset..end).ok_or("PARSE_BOUNDS_EXCEEDED")
}

/// Verify that `buf` starts with the exact expected `magic` header bytes.
#[inline(always)]
pub fn magic_header_check(buf: &[u8], magic: &[u8]) -> Result<(), &'static str> {
    buf.starts_with(magic)
        .then_some(())
        .ok_or("PARSE_MAGIC_MISMATCH")
}

/// Pure bitwise IPv4 CIDR membership check (`prefix_len == 0` matches all; `>= 32` requires exact match).
#[inline(always)]
pub const fn ipv4_in_cidr(ip: [u8; 4], network: [u8; 4], prefix_len: u8) -> bool {
    let ip_u32 = u32::from_be_bytes(ip);
    let net_u32 = u32::from_be_bytes(network);
    let shift =
        [32u8.saturating_sub(prefix_len), 0][(prefix_len == 0 || prefix_len >= 32) as usize];
    let mask = u32::MAX << shift;
    let masked = (ip_u32 & mask) == (net_u32 & mask);
    let exact_or_masked = [masked, ip_u32 == net_u32][(prefix_len >= 32) as usize];
    [exact_or_masked, true][(prefix_len == 0) as usize]
}

/// Zero-regex, zero-heap boundary-checked token search using caller-supplied delimiter predicate.
#[inline(always)]
pub fn has_delimited_token(haystack: &str, token: &str, is_delim: fn(u8) -> bool) -> bool {
    let h = haystack.as_bytes();
    let t = token.as_bytes();
    logic::and(logic::not(t.is_empty()), cmp::le(t.len(), h.len()))
        && (0..=(h.len() - t.len())).any(|i| {
            &h[i..i + t.len()] == t
                && (i == 0 || is_delim(h[i - 1]))
                && (i + t.len() == h.len() || is_delim(h[i + t.len()]))
        })
}

/// Return the first trimmed non-empty string slice from an ordered fallback chain.
#[inline(always)]
pub fn first_non_empty<'a>(candidates: &[Option<&'a str>]) -> Option<&'a str> {
    candidates
        .iter()
        .copied()
        .flatten()
        .map(str::trim)
        .find(|s| logic::not(s.is_empty()))
}

/// Return the first trimmed non-empty string slice from `candidates`, or `fallback`.
#[inline(always)]
pub fn first_non_empty_or<'a>(candidates: &[Option<&'a str>], fallback: &'a str) -> &'a str {
    mux::mux_opt(first_non_empty(candidates), fallback)
}

/// Truncate `text` at `max_chars` Unicode scalar values in a single char-boundary pass,
/// appending `suffix` only when truncation occurred. Returns `(output, was_truncated)`.
#[inline(always)]
pub fn truncate_chars(text: &str, max_chars: usize, suffix: &str) -> (String, bool) {
    text.char_indices()
        .nth(max_chars)
        .map(|(byte_idx, _)| {
            let mut out = String::with_capacity(byte_idx.saturating_add(suffix.len()));
            out.push_str(&text[..byte_idx]);
            out.push_str(suffix);
            (out, true)
        })
        .unwrap_or_else(|| (text.to_string(), false))
}

/// Return true when `haystack` contains at least one non-empty needle from `needles`.
#[inline(always)]
pub fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles
        .iter()
        .copied()
        .any(|needle| logic::and(logic::not(needle.is_empty()), haystack.contains(needle)))
}

/// Fail-closed string prefix stripper returning `Err("PARSE_PREFIX_MISMATCH")` on miss.
#[inline(always)]
pub fn strip_prefix_gate<'a>(text: &'a str, prefix: &str) -> Result<&'a str, &'static str> {
    text.strip_prefix(prefix).ok_or("PARSE_PREFIX_MISMATCH")
}

/// Split a line at the first `sep`, trimming both sides. Rejects missing `sep` or empty key.
#[inline(always)]
pub fn split_kv_pair<'a>(line: &'a str, sep: char) -> Result<(&'a str, &'a str), &'static str> {
    let (k, v) = line.split_once(sep).ok_or("PARSE_KV_INVALID")?;
    let key = k.trim();
    mux::require(logic::not(key.is_empty()), "PARSE_KV_INVALID")?;
    Ok((key, v.trim()))
}

/// Parse a trimmed pure-ASCII-digit `u64` and verify inclusive bounds `[lo..=hi]`.
#[inline(always)]
pub fn parse_bounded_u64(raw: &str, lo: u64, hi: u64) -> Result<u64, &'static str> {
    let trimmed = raw.trim();
    let valid_digits = logic::and(
        logic::not(trimmed.is_empty()),
        trimmed.bytes().all(|b| b.is_ascii_digit()),
    );
    mux::require(valid_digits, "PARSE_INT_INVALID")?;
    let v = trimmed.parse::<u64>().map_err(|_| "PARSE_INT_INVALID")?;
    mux::require(cmp::in_range_incl(v, lo, hi), "PARSE_RANGE_EXCEEDED")?;
    Ok(v)
}

/// Split `data` into contiguous borrowed slices of at most `chunk_size` bytes.
/// Rejects `chunk_size == 0` with `Err("PARSE_CHUNK_SIZE_INVALID")`.
#[inline(always)]
pub fn split_chunks(data: &[u8], chunk_size: usize) -> Result<Vec<&[u8]>, &'static str> {
    mux::require(chunk_size != 0, "PARSE_CHUNK_SIZE_INVALID")?;
    Ok(data.chunks(chunk_size).collect())
}

/// Fail-closed byte chunk reassembly: returns `Err("PARSE_CHUNK_MISSING")` if any slot is `None`.
pub fn reassemble_chunks<T: AsRef<[u8]>>(chunks: &[Option<T>]) -> Result<Vec<u8>, &'static str> {
    let total = chunks.iter().try_fold(0usize, |acc, slot| {
        let bytes = slot.as_ref().ok_or("PARSE_CHUNK_MISSING")?.as_ref();
        Ok::<usize, &'static str>(acc.saturating_add(bytes.len()))
    })?;
    Ok(chunks
        .iter()
        .fold(Vec::with_capacity(total), |mut out, slot| {
            slot.as_ref()
                .map(|chunk| out.extend_from_slice(chunk.as_ref()));
            out
        }))
}

/// One extension-to-MIME mapping row for common raster image formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageMimeRule {
    pub ext: &'static str,
    pub mime: &'static str,
}

/// Normalize an extension (trim, strip one leading dot, ASCII lowercase) and resolve the
/// image MIME type for common raster image formats via `table_engine`.
#[inline(always)]
pub fn image_mime_for_ext(raw: &str) -> Option<&'static str> {
    const ROWS: &[ImageMimeRule] = &[
        ImageMimeRule {
            ext: "png",
            mime: "image/png",
        },
        ImageMimeRule {
            ext: "jpg",
            mime: "image/jpeg",
        },
        ImageMimeRule {
            ext: "jpeg",
            mime: "image/jpeg",
        },
        ImageMimeRule {
            ext: "webp",
            mime: "image/webp",
        },
        ImageMimeRule {
            ext: "gif",
            mime: "image/gif",
        },
    ];
    let trimmed = raw.trim();
    let normalized = trimmed
        .strip_prefix('.')
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    table_engine::find_rule(ROWS, |row| row.ext == normalized)
        .ok()
        .flatten()
        .map(|row| row.mime)
}

/// Render `{name}` placeholders in a template with a single pass over the template text.
/// Placeholder values are inserted verbatim and never re-scanned; unknown tokens and stray
/// braces remain literal. Duplicate placeholder keys fail closed.
pub fn render_template(
    template: &str,
    placeholders: &[(&str, &str)],
) -> Result<String, &'static str> {
    placeholders
        .iter()
        .enumerate()
        .try_for_each(|(idx, (key, _))| {
            let dup = table_engine::contains_key(&placeholders[..idx], key);
            mux::require(logic::not(dup), "PARSE_TEMPLATE_DUPLICATE_KEY")
        })?;
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    std::iter::from_fn(|| {
        rest.find('{').map(|open| {
            let prefix = &rest[..open];
            let after_open = &rest[open + 1..];
            let matched = after_open.find('}').and_then(|close| {
                let key = &after_open[..close];
                table_engine::lookup_value(placeholders, key)
                    .map(|value| (value, &after_open[close + 1..]))
            });
            let (replacement, next_rest) = matched.unwrap_or(("{", after_open));
            rest = next_rest;
            (prefix, replacement)
        })
    })
    .for_each(|(prefix, replacement)| {
        out.push_str(prefix);
        out.push_str(replacement);
    });
    out.push_str(rest);
    Ok(out)
}
