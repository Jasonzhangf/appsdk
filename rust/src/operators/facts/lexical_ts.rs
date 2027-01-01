//! TypeScript / JavaScript function extractor helper for `facts::lexical`.

use super::comments::{
    is_only_line_ws_before, line_number_at, scan_block_comment_end, skip_line_end, skip_quoted,
};
use super::model::{FunctionFact, SourceLang};
use super::policy::{hash_tokens, is_ts_control_keyword};
use super::tokenize::{extract_balanced, is_ident_continue, is_ident_start, normalize_code_tokens};

fn try_skip_ts_trivia(bytes: &[u8], i: usize) -> Option<usize> {
    let b = bytes[i];
    if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
        return Some(skip_line_end(bytes, i + 2));
    }
    if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
        return Some(scan_block_comment_end(bytes, i + 2, false, None, None).0);
    }
    if matches!(b, b'"' | b'\'' | b'`') {
        let mut dummy = 1usize;
        return Some(skip_quoted(bytes, i, b, true, &mut dummy));
    }
    None
}

pub fn extract_ts_functions_with_sig(
    text: &str,
    lang: SourceLang,
    is_test: bool,
    tokenize: bool,
) -> Vec<(FunctionFact, String)> {
    let (mut out, bytes) = (Vec::new(), text.as_bytes());
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(next_i) = try_skip_ts_trivia(bytes, i) {
            i = next_i;
            continue;
        }
        if let Some((fact, sig, next_i)) = try_ts_fn_decl(text, i, lang, is_test, tokenize)
            .or_else(|| try_ts_arrow_decl(text, i, lang, is_test, tokenize))
            .or_else(|| try_ts_method_decl(text, i, lang, is_test, tokenize))
        {
            out.push((fact, sig));
            i = next_i;
            continue;
        }
        i += 1;
    }
    out
}

fn kw_at(bytes: &[u8], i: usize, kw: &[u8]) -> bool {
    bytes[i..].starts_with(kw) && (i == 0 || !is_ident_continue(bytes[i - 1]))
}

fn skip_ws(bytes: &[u8], mut j: usize) -> usize {
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    j
}

use crate::operators::netlist::checks::read_ident as read_ts_ident;

fn find_body_open(bytes: &[u8], mut j: usize, stop_nl: bool) -> Option<usize> {
    while j < bytes.len() && bytes[j] != b'{' && bytes[j] != b';' && !(stop_nl && bytes[j] == b'\n')
    {
        j += 1;
    }
    (j < bytes.len() && bytes[j] == b'{').then_some(j)
}

fn finish_ts_fn(
    text: &str,
    start: usize,
    body_open: usize,
    sig_end: usize,
    name: String,
    lang: SourceLang,
    is_test: bool,
    tokenize: bool,
) -> Option<(FunctionFact, String, usize)> {
    let (body, end_brace) = extract_balanced(text, body_open, b'{', b'}', lang)?;
    let sig = text[start..sig_end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    Some((
        make_fn_fact(name, text, start, end_brace, &body, lang, is_test, tokenize),
        sig,
        end_brace + 1,
    ))
}

fn make_fn_fact(
    name: String,
    text: &str,
    start: usize,
    end_brace: usize,
    body: &str,
    lang: SourceLang,
    is_test: bool,
    tokenize: bool,
) -> FunctionFact {
    let tokens = if tokenize {
        normalize_code_tokens(body, lang)
    } else {
        Vec::new()
    };
    let is_pub = start >= 7 && text[..start].trim_end().ends_with("export");
    FunctionFact {
        name,
        line: line_number_at(text, start),
        end_line: line_number_at(text, end_brace),
        is_pub,
        is_test,
        body_token_count: tokens.len(),
        body_hash: hash_tokens(&tokens),
        normalized_tokens: tokens,
    }
}

fn try_ts_fn_decl(
    text: &str,
    i: usize,
    lang: SourceLang,
    is_test: bool,
    tokenize: bool,
) -> Option<(FunctionFact, String, usize)> {
    let bytes = text.as_bytes();
    if !kw_at(bytes, i, b"function")
        || !bytes
            .get(i + 8)
            .is_some_and(|&b| b.is_ascii_whitespace() || b == b'*')
    {
        return None;
    }
    let mut j = i + 8;
    while j < bytes.len() && (bytes[j].is_ascii_whitespace() || bytes[j] == b'*') {
        j += 1;
    }
    let (name, after_name) = read_ts_ident(bytes, j);
    if name.is_empty() {
        return None;
    }
    let paren = skip_ws_and_generics(bytes, after_name);
    if bytes.get(paren) != Some(&b'(') {
        return None;
    }
    let (_, close_p) = extract_balanced(text, paren, b'(', b')', lang)?;
    let open = find_body_open(bytes, close_p + 1, false)?;
    finish_ts_fn(text, i, open, open, name, lang, is_test, tokenize)
}

fn arrow_kw_len(bytes: &[u8], i: usize) -> Option<usize> {
    [b"const".as_slice(), b"let", b"var"]
        .into_iter()
        .find(|kw| {
            kw_at(bytes, i, kw) && bytes.get(i + kw.len()).is_some_and(u8::is_ascii_whitespace)
        })
        .map(<[u8]>::len)
}

fn find_arrow_pos(bytes: &[u8], start: usize) -> Option<usize> {
    let limit = (start + 600).min(bytes.len());
    let mut k = start;
    while k + 1 < limit {
        if bytes[k] == b';' {
            return None;
        }
        if bytes[k] == b'=' && bytes[k + 1] == b'>' {
            return Some(k);
        }
        k += 1;
    }
    None
}

fn try_ts_arrow_decl(
    text: &str,
    i: usize,
    lang: SourceLang,
    is_test: bool,
    tokenize: bool,
) -> Option<(FunctionFact, String, usize)> {
    let bytes = text.as_bytes();
    let kw_len = arrow_kw_len(bytes, i)?;
    let (name, mut j) = read_ts_ident(bytes, skip_ws(bytes, i + kw_len));
    if name.is_empty() {
        return None;
    }
    while j < bytes.len() && bytes[j] != b'=' && bytes[j] != b';' && bytes[j] != b'\n' {
        j += 1;
    }
    if bytes.get(j) != Some(&b'=') || bytes.get(j + 1) == Some(&b'=') {
        return None;
    }
    let ap = find_arrow_pos(bytes, j + 1)?;
    let bpos = skip_ws(bytes, ap + 2);
    if bytes.get(bpos) != Some(&b'{') {
        return None;
    }
    finish_ts_fn(text, i, bpos, ap + 2, name, lang, is_test, tokenize)
}

fn unwrap_method_modifier(bytes: &[u8], name: String, j: usize) -> (String, usize) {
    if !matches!(
        name.as_str(),
        "async" | "static" | "public" | "private" | "protected" | "override"
    ) {
        return (name, j);
    }
    let (next_name, next_j) = read_ts_ident(bytes, skip_ws(bytes, j));
    if next_name.is_empty() {
        (name, next_j)
    } else {
        (next_name, next_j)
    }
}

fn try_ts_method_decl(
    text: &str,
    i: usize,
    lang: SourceLang,
    is_test: bool,
    tokenize: bool,
) -> Option<(FunctionFact, String, usize)> {
    let bytes = text.as_bytes();
    if !is_ident_start(bytes[i]) || !is_only_line_ws_before(bytes, i) {
        return None;
    }
    let (raw_name, raw_j) = read_ts_ident(bytes, i + 1);
    if is_ts_control_keyword(&raw_name) {
        return None;
    }
    let (name, j) = unwrap_method_modifier(bytes, raw_name, raw_j);
    if is_ts_control_keyword(&name) {
        return None;
    }
    let paren = skip_ws(bytes, j);
    if bytes.get(paren) != Some(&b'(') {
        return None;
    }
    let (_, close_p) = extract_balanced(text, paren, b'(', b')', lang)?;
    let open = find_body_open(bytes, close_p + 1, true)?;
    finish_ts_fn(text, i, open, open, name, lang, is_test, tokenize)
}

fn skip_ws_and_generics(bytes: &[u8], mut j: usize) -> usize {
    let n = bytes.len();
    while j < n && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if j < n && bytes[j] == b'<' {
        let mut depth = 1usize;
        j += 1;
        while j < n && depth > 0 {
            if bytes[j] == b'<' {
                depth += 1;
            } else if bytes[j] == b'>' {
                depth -= 1;
            }
            j += 1;
        }
        while j < n && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
    }
    j
}
