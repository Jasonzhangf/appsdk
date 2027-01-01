//! Normalized code token stream emission for `facts`.

use super::comments::{
    is_rust_char_literal_end, rust_raw_string_hashes, skip_quoted, skip_rust_raw_string,
};
use super::model::SourceLang;
use super::policy::{is_keyword_for, is_ts_or_js};
use super::tokenize::{is_ident_continue, is_ident_start, try_skip_comment};

const TWO_CHAR_OPS: &[&[u8]] = &[
    b"::", b"=>", b"->", b"==", b"!=", b"<=", b">=", b"&&", b"||", b"+=", b"-=", b"*=", b"/=",
    b"%=", b"<<", b">>", b"..",
];

fn skip_rust_tick_span(bytes: &[u8], i: usize) -> (usize, &'static str) {
    if let Some(end) = is_rust_char_literal_end(bytes, i) {
        return (end, "STR");
    }
    let mut j = i + 1;
    while j < bytes.len() && is_ident_continue(bytes[j]) {
        j += 1;
    }
    (j, "LT")
}

pub(super) fn skip_lit_span(
    bytes: &[u8],
    i: usize,
    is_rust: bool,
    is_ts: bool,
    dummy: &mut usize,
) -> Option<(usize, &'static str)> {
    let b = bytes[i];
    if is_rust && (b == b'r' || b == b'b') {
        if let Some((body_start, hashes)) = rust_raw_string_hashes(bytes, i) {
            return Some((
                skip_rust_raw_string(bytes, body_start, hashes, dummy),
                "STR",
            ));
        }
    }
    if b == b'"' || (is_ts && b == b'`') {
        return Some((skip_quoted(bytes, i, b, true, dummy), "STR"));
    }
    if b == b'\'' {
        return Some(if is_rust {
            skip_rust_tick_span(bytes, i)
        } else {
            (skip_quoted(bytes, i, b'\'', true, dummy), "STR")
        });
    }
    None
}

fn read_word_or_num(bytes: &[u8], mut i: usize, lang: SourceLang) -> Option<(usize, String)> {
    let (n, start, b) = (bytes.len(), i, bytes[i]);
    if b.is_ascii_digit() {
        while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.') {
            i += 1;
        }
        return Some((i, "NUM".into()));
    }
    if !is_ident_start(b) {
        return None;
    }
    i += 1;
    while i < n && is_ident_continue(bytes[i]) {
        i += 1;
    }
    let ident = std::str::from_utf8(&bytes[start..i]).unwrap_or("");
    let tok = if is_keyword_for(lang, ident) {
        format!("K:{ident}")
    } else {
        "ID".into()
    };
    Some((i, tok))
}

fn read_punct_token(bytes: &[u8], i: usize) -> (usize, String) {
    if bytes[i..].starts_with(b"...") {
        return (i + 3, "...".into());
    }
    if let Some(two) = bytes.get(i..i + 2).filter(|op| TWO_CHAR_OPS.contains(op)) {
        return (i + 2, String::from_utf8_lossy(two).into_owned());
    }
    (i + 1, (bytes[i] as char).to_string())
}

pub fn normalize_code_tokens(body: &str, lang: SourceLang) -> Vec<String> {
    let bytes = body.as_bytes();
    let (is_rust, is_ts) = (lang == SourceLang::Rust, is_ts_or_js(lang));
    let (mut i, mut dummy, mut tokens) = (0usize, 1usize, Vec::new());
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if let Some(next_i) = try_skip_comment(bytes, i, is_rust, None) {
            i = next_i;
            continue;
        }
        if let Some((next_i, tok)) = skip_lit_span(bytes, i, is_rust, is_ts, &mut dummy) {
            i = next_i;
            tokens.push(tok.into());
            continue;
        }
        let (next_i, tok) =
            read_word_or_num(bytes, i, lang).unwrap_or_else(|| read_punct_token(bytes, i));
        tokens.push(tok);
        i = next_i;
    }
    tokens
}
