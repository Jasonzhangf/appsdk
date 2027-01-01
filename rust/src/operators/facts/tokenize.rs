//! Shared balanced-delimiter scanning, comment stripping, and normalized tokenization.

use super::model::SourceLang;
use super::policy::is_ts_or_js;
pub use super::tokenize_norm::normalize_code_tokens;
use super::tokenize_norm::skip_lit_span;

pub fn is_rust_char_literal_end(bytes: &[u8], start: usize) -> Option<usize> {
    if start + 1 >= bytes.len() {
        return None;
    }
    if bytes[start + 1] == b'\\' {
        let mut j = start + 2;
        while j < bytes.len() && j <= start + 12 {
            if bytes[j] == b'\'' {
                return Some(j + 1);
            }
            if bytes[j] == b'\n' {
                return None;
            }
            j += 1;
        }
        return None;
    }
    let ch = std::str::from_utf8(&bytes[start + 1..])
        .ok()?
        .chars()
        .next()?;
    let end = start + 1 + ch.len_utf8();
    (end < bytes.len() && bytes[end] == b'\'').then_some(end + 1)
}

pub fn rust_raw_string_hashes(bytes: &[u8], start: usize) -> Option<(usize, usize)> {
    let mut i = start;
    if bytes[i] == b'b' {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'r' {
        return None;
    }
    if start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        return None;
    }
    i += 1;
    let mut hashes = 0usize;
    while i < bytes.len() && bytes[i] == b'#' {
        hashes += 1;
        i += 1;
    }
    (i < bytes.len() && bytes[i] == b'"').then_some((i + 1, hashes))
}

pub fn skip_rust_raw_string(
    bytes: &[u8],
    body_start: usize,
    hashes: usize,
    line: &mut usize,
) -> usize {
    let n = bytes.len();
    let mut i = body_start;
    while i < n {
        if bytes[i] == b'\n' {
            *line += 1;
        }
        if bytes[i] == b'"' && (0..hashes).all(|k| bytes.get(i + 1 + k) == Some(&b'#')) {
            return i + 1 + hashes;
        }
        i += 1;
    }
    i
}

pub fn skip_quoted(bytes: &[u8], start: usize, quote: u8, escape: bool, line: &mut usize) -> usize {
    let n = bytes.len();
    let mut i = start + 1;
    while i < n {
        if bytes[i] == b'\n' {
            *line += 1;
        }
        if escape && bytes[i] == b'\\' {
            if i + 1 < n && bytes[i + 1] == b'\n' {
                *line += 1;
            }
            i = (i + 2).min(n);
            continue;
        }
        if bytes[i] == quote {
            return i + 1;
        }
        i += 1;
    }
    i
}

pub(super) fn skip_line_end(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i] != b'\n' {
        i += 1;
    }
    i
}

fn note_block_newline(line: &mut Option<&mut usize>, out: &mut Option<&mut Vec<u8>>) {
    if let Some(l) = line.as_deref_mut() {
        *l += 1;
    }
    if let Some(buf) = out.as_deref_mut() {
        buf.push(b'\n');
    }
}

pub(super) fn scan_block_comment_end(
    bytes: &[u8],
    mut i: usize,
    nested: bool,
    mut line: Option<&mut usize>,
    mut out: Option<&mut Vec<u8>>,
) -> (usize, usize) {
    let (n, mut depth) = (bytes.len(), 1usize);
    while i < n && depth > 0 {
        if bytes[i] == b'\n' {
            note_block_newline(&mut line, &mut out);
        }
        if nested && bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            depth += 1;
            i += 2;
            continue;
        }
        if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
            depth -= 1;
            i += 2;
            continue;
        }
        i += 1;
    }
    (i, depth)
}

pub fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

pub fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

pub fn read_ident(bytes: &[u8], start: usize) -> (String, usize) {
    let mut end = start;
    while end < bytes.len() && is_ident_continue(bytes[end]) {
        end += 1;
    }
    (
        String::from_utf8_lossy(&bytes[start..end]).into_owned(),
        end,
    )
}

pub fn skip_ws(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    pos
}

pub fn update_delim_depth(ch: u8, d: &mut [usize; 4]) {
    match ch {
        b'<' => d[0] += 1,
        b'>' => d[0] = d[0].saturating_sub(1),
        b'(' => d[1] += 1,
        b')' => d[1] = d[1].saturating_sub(1),
        b'[' => d[2] += 1,
        b']' => d[2] = d[2].saturating_sub(1),
        b'{' => d[3] += 1,
        b'}' => d[3] = d[3].saturating_sub(1),
        _ => {}
    }
}

pub(super) fn try_skip_comment(
    bytes: &[u8],
    i: usize,
    is_rust: bool,
    out: Option<&mut Vec<u8>>,
) -> Option<usize> {
    if bytes[i] != b'/' {
        return None;
    }
    match bytes.get(i + 1) {
        Some(b'/') => Some(skip_line_end(bytes, i + 2)),
        Some(b'*') => Some(skip_block_comment(bytes, i + 2, is_rust, out)),
        _ => None,
    }
}

fn step_balanced_lit(bytes: &[u8], i: usize, is_rust: bool, is_ts: bool) -> Option<usize> {
    let mut dummy = 1usize;
    let (next_i, kind) = skip_lit_span(bytes, i, is_rust, is_ts, &mut dummy)?;
    Some(if kind == "LT" { i + 1 } else { next_i })
}

pub fn find_matching(
    text: &str,
    open_pos: usize,
    open_b: u8,
    close_b: u8,
    lang: SourceLang,
) -> Option<usize> {
    extract_balanced(text, open_pos, open_b, close_b, lang).map(|(_, close)| close)
}

pub fn extract_balanced(
    text: &str,
    open_pos: usize,
    open_b: u8,
    close_b: u8,
    lang: SourceLang,
) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    if bytes.get(open_pos) != Some(&open_b) {
        return None;
    }
    let (is_rust, is_ts) = (lang == SourceLang::Rust, is_ts_or_js(lang));
    let (mut i, mut depth) = (open_pos + 1, 1usize);
    while i < bytes.len() {
        if let Some(next_i) = try_skip_comment(bytes, i, is_rust, None)
            .or_else(|| step_balanced_lit(bytes, i, is_rust, is_ts))
        {
            i = next_i;
            continue;
        }
        depth = update_balanced_depth(bytes[i], open_b, close_b, depth);
        if depth == 0 {
            return Some((
                String::from_utf8_lossy(&bytes[open_pos + 1..i]).into_owned(),
                i,
            ));
        }
        i += 1;
    }
    None
}

fn update_balanced_depth(b: u8, open_b: u8, close_b: u8, depth: usize) -> usize {
    if b == open_b {
        depth + 1
    } else if b == close_b {
        depth - 1
    } else {
        depth
    }
}

pub(super) fn skip_block_comment(
    bytes: &[u8],
    i: usize,
    nested: bool,
    preserve_newlines: Option<&mut Vec<u8>>,
) -> usize {
    scan_block_comment_end(bytes, i, nested, None, preserve_newlines).0
}

pub fn strip_comments_preserving_strings(text: &str, lang: SourceLang) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let (is_rust, is_ts) = (lang == SourceLang::Rust, is_ts_or_js(lang));
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(next_i) = try_skip_comment(bytes, i, is_rust, Some(&mut out)) {
            if bytes.get(i + 1) == Some(&b'*') {
                out.push(b' ');
            }
            i = next_i;
            continue;
        }
        if let Some(end) = step_balanced_lit(bytes, i, is_rust, is_ts) {
            out.extend_from_slice(&bytes[i..end]);
            i = end;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn split_top_level(body: &str, sep: u8, track_angles: bool, lang: SourceLang) -> Vec<String> {
    let (mut out, bytes) = (Vec::new(), body.as_bytes());
    let (is_rust, is_ts) = (lang == SourceLang::Rust, is_ts_or_js(lang));
    let (mut start, mut i, mut d) = (0usize, 0usize, [0usize; 4]);
    while i < bytes.len() {
        if let Some(next_i) = try_skip_comment(bytes, i, is_rust, None)
            .or_else(|| step_balanced_lit(bytes, i, is_rust, is_ts))
        {
            i = next_i;
            continue;
        }
        let at_top = if track_angles {
            d == [0, 0, 0, 0]
        } else {
            d[1..] == [0, 0, 0]
        };
        if bytes[i] == sep && at_top {
            let piece = body[start..i].trim();
            if !piece.is_empty() {
                out.push(piece.to_string());
            }
            start = i + 1;
        } else {
            update_delim_depth(bytes[i], &mut d);
        }
        i += 1;
    }
    let tail = body[start..].trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

pub fn split_top_level_fields(body: &str) -> Vec<String> {
    split_top_level(body, b',', true, SourceLang::Rust)
}

pub fn split_top_level_commas(body: &str, lang: SourceLang) -> Vec<String> {
    split_top_level(body, b',', false, lang)
}

pub fn find_single_colon(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let (mut i, mut paren, mut bracket, mut brace, mut dummy) =
        (0usize, 0usize, 0usize, 0usize, 1usize);
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' | b'`' => {
                i = skip_quoted(bytes, i, bytes[i], true, &mut dummy);
                continue;
            }
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b':' if paren == 0 && bracket == 0 && brace == 0 => {
                let prev = i > 0 && bytes[i - 1] == b':';
                let next = bytes.get(i + 1) == Some(&b':');
                if !prev && !next {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}
