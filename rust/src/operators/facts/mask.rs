//! Source masking helpers that blank out comments, literals, and `#[cfg(test)]` items
//! while preserving exact newline positions.

use super::model::SourceLang;
use super::tokenize::{find_matching, skip_ws, try_skip_comment};
use super::tokenize_norm::skip_lit_span;

fn mask_slice(buf: &mut [u8], start: usize, end: usize) {
    let clamped = end.min(buf.len());
    for b in &mut buf[start..clamped] {
        if *b != b'\n' {
            *b = b' ';
        }
    }
}

fn is_cfg_test_attr(raw: &str) -> bool {
    let inner: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    inner == "cfg(test)"
}

fn skip_ws_and_attrs(masked: &str, mut cursor: usize) -> usize {
    let bytes = masked.as_bytes();
    cursor = skip_ws(bytes, cursor);
    while cursor + 1 < bytes.len() && bytes[cursor] == b'#' && bytes[cursor + 1] == b'[' {
        let Some(e) = masked[cursor..].find(']') else {
            break;
        };
        cursor = skip_ws(bytes, cursor + e + 1);
    }
    cursor
}

fn find_item_end(masked: &str, cursor: usize) -> usize {
    let bytes = masked.as_bytes();
    let mut end = cursor;
    while end < bytes.len() {
        if bytes[end] == b'{' {
            return find_matching(masked, end, b'{', b'}', SourceLang::Rust)
                .map_or(bytes.len(), |c| c + 1);
        }
        if bytes[end] == b';' {
            return end + 1;
        }
        end += 1;
    }
    end
}

fn mask_cfg_test_items(masked: &str, out: &mut [u8]) {
    let mut pos = 0;
    while let Some(rel) = masked[pos..].find("#[") {
        let attr_start = pos + rel;
        let Some(attr_end) = masked[attr_start..].find(']') else {
            break;
        };
        pos = attr_start + attr_end + 1;
        if !is_cfg_test_attr(&masked[attr_start + 2..attr_start + attr_end]) {
            continue;
        }
        let cursor = skip_ws_and_attrs(masked, pos);
        let end = find_item_end(masked, cursor);
        mask_slice(out, attr_start, end);
        pos = end;
    }
}

pub fn mask_non_code_and_cfg_test(text: &str, is_rust: bool) -> String {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let (mut i, mut dummy) = (0usize, 1usize);
    while i < bytes.len() {
        if let Some(end) = try_skip_comment(bytes, i, is_rust, None) {
            mask_slice(&mut out, i, end);
            i = end;
            continue;
        }
        if let Some((end, kind)) = skip_lit_span(bytes, i, is_rust, !is_rust, &mut dummy) {
            if kind != "LT" {
                mask_slice(&mut out, i, end);
                i = end;
                continue;
            }
        }
        i += 1;
    }
    if is_rust {
        let masked_str = String::from_utf8_lossy(&out).into_owned();
        mask_cfg_test_items(&masked_str, &mut out);
    }
    String::from_utf8_lossy(&out).into_owned()
}
