//! Comment, string-literal, and `@table:*`/`@chip:*` metadata extraction shared
//! across AST, lexical, and governance scanners.

use super::model::{ChipDeclFact, SourceLang, TableDeclFact};
use super::policy::{supports_single_quote_strings, uses_hash_comments, uses_slash_comments};
pub use super::tokenize::{
    is_rust_char_literal_end, rust_raw_string_hashes, skip_quoted, skip_rust_raw_string,
};
pub(super) use super::tokenize::{scan_block_comment_end, skip_line_end};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct CommentSpan {
    pub line: usize,
    pub is_line_comment: bool,
    pub is_line_start: bool,
    pub text: String,
}

pub fn is_only_line_ws_before(bytes: &[u8], pos: usize) -> bool {
    let mut k = pos;
    while k > 0 && bytes[k - 1] != b'\n' {
        if !bytes[k - 1].is_ascii_whitespace() {
            return false;
        }
        k -= 1;
    }
    true
}

pub fn line_number_at(text: &str, byte_pos: usize) -> usize {
    text.as_bytes()[..byte_pos.min(text.len())]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}

pub fn line_offsets(text: &str) -> Vec<usize> {
    let (mut offsets, mut pos) = (Vec::new(), 0usize);
    for ln in text.split_inclusive('\n') {
        offsets.push(pos);
        pos += ln.len();
    }
    if offsets.len() < text.lines().count() {
        offsets.push(pos);
    }
    offsets
}

#[derive(Clone, Copy)]
struct CommentFlags {
    is_rust: bool,
    slash: bool,
    hash: bool,
    single_str: bool,
    template: bool,
    escape: bool,
}

fn scan_line_span(bytes: &[u8], i: usize, prefix_len: usize, line: usize) -> (usize, CommentSpan) {
    let end = skip_line_end(bytes, i + prefix_len);
    let text = String::from_utf8_lossy(&bytes[i + prefix_len..end]).into_owned();
    (
        end,
        CommentSpan {
            line,
            is_line_comment: true,
            is_line_start: is_only_line_ws_before(bytes, i),
            text,
        },
    )
}

fn try_scan_comment(
    bytes: &[u8],
    i: usize,
    f: CommentFlags,
    line: &mut usize,
) -> Option<(usize, CommentSpan)> {
    let next = bytes.get(i + 1).copied();
    if f.slash && bytes[i] == b'/' && next == Some(b'/') {
        return Some(scan_line_span(bytes, i, 2, *line));
    }
    if f.slash && bytes[i] == b'/' && next == Some(b'*') {
        let (start_line, at_start) = (*line, is_only_line_ws_before(bytes, i));
        let (i_end, depth) = scan_block_comment_end(bytes, i + 2, f.is_rust, Some(line), None);
        let text_end = if depth == 0 && i_end >= 2 {
            i_end - 2
        } else {
            i_end
        };
        let text = String::from_utf8_lossy(&bytes[i + 2..text_end]).into_owned();
        return Some((
            i_end,
            CommentSpan {
                line: start_line,
                is_line_comment: false,
                is_line_start: at_start,
                text,
            },
        ));
    }
    if f.hash && bytes[i] == b'#' {
        return Some(scan_line_span(bytes, i, 1, *line));
    }
    None
}

fn try_skip_comment_literal(
    bytes: &[u8],
    i: usize,
    f: CommentFlags,
    line: &mut usize,
) -> Option<usize> {
    let b = bytes[i];
    if f.is_rust && (b == b'r' || b == b'b') {
        if let Some((body_start, hashes)) = rust_raw_string_hashes(bytes, i) {
            return Some(skip_rust_raw_string(bytes, body_start, hashes, line));
        }
    }
    if b == b'"' || (f.template && b == b'`') {
        return Some(skip_quoted(bytes, i, b, f.escape, line));
    }
    if b == b'\'' {
        return Some(if f.is_rust {
            is_rust_char_literal_end(bytes, i).unwrap_or(i + 1)
        } else if f.single_str {
            skip_quoted(bytes, i, b'\'', f.escape, line)
        } else {
            i + 1
        });
    }
    None
}

pub fn extract_comments(text: &str, lang: SourceLang) -> Vec<CommentSpan> {
    let bytes = text.as_bytes();
    let f = CommentFlags {
        is_rust: lang == SourceLang::Rust,
        slash: uses_slash_comments(lang),
        hash: uses_hash_comments(lang),
        single_str: supports_single_quote_strings(lang),
        template: matches!(lang, SourceLang::TypeScript | SourceLang::JavaScript),
        escape: lang != SourceLang::PowerShell,
    };
    let (mut i, mut line, mut comments) = (0usize, 1usize, Vec::new());
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if let Some((next_i, span)) = try_scan_comment(bytes, i, f, &mut line) {
            comments.push(span);
            i = next_i;
            continue;
        }
        i = try_skip_comment_literal(bytes, i, f, &mut line).unwrap_or(i + 1);
    }
    comments
}

fn parse_attr_value(bytes: &[u8], mut i: usize, key: &str) -> Result<(String, usize), String> {
    let n = bytes.len();
    if i >= n {
        return Err(format!("missing value for attribute '{key}'"));
    }
    if bytes[i] == b'"' || bytes[i] == b'\'' {
        let quote = bytes[i];
        i += 1;
        let v_start = i;
        while i < n && bytes[i] != quote {
            i += 1;
        }
        if i >= n {
            return Err(format!("unclosed quote in attribute '{key}'"));
        }
        return Ok((
            String::from_utf8_lossy(&bytes[v_start..i]).into_owned(),
            i + 1,
        ));
    }
    let v_start = i;
    while i < n && !bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    Ok((String::from_utf8_lossy(&bytes[v_start..i]).into_owned(), i))
}

fn parse_one_attr(bytes: &[u8], mut i: usize) -> Option<Result<(String, String, usize), String>> {
    let n = bytes.len();
    while i < n && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= n {
        return None;
    }
    let key_start = i;
    while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'-') {
        i += 1;
    }
    if i == key_start || i >= n || bytes[i] != b'=' {
        let bad = String::from_utf8_lossy(&bytes[key_start..n])
            .trim()
            .to_string();
        return Some(Err(format!(
            "invalid attribute token '{bad}' in @table header"
        )));
    }
    let key = String::from_utf8_lossy(&bytes[key_start..i]).to_ascii_lowercase();
    let res = parse_attr_value(bytes, i + 1, &key).and_then(|(val, next)| {
        if key == "id" && val.trim().is_empty() {
            Err("empty id= attribute in @table header".into())
        } else {
            Ok((key, val, next))
        }
    });
    Some(res)
}

pub fn has_comment_marker(text: &str, lang: SourceLang, marker: &str) -> bool {
    extract_comments(text, lang)
        .into_iter()
        .any(|c| c.text.contains(marker))
}

pub fn match_table_tag_line(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim_start();
    let rest = trimmed
        .strip_prefix("//")
        .or_else(|| trimmed.strip_prefix('#'))
        .or_else(|| trimmed.strip_prefix("/*"))
        .or_else(|| trimmed.strip_prefix('*'))?;
    let after = rest.trim_start().strip_prefix("@table:")?;
    let end = after
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(after.len());
    (end > 0).then(|| (after[..end].to_string(), after[end..].to_string()))
}

pub fn parse_tag_attrs(raw: &str) -> (BTreeMap<String, String>, Option<String>) {
    let (mut attrs, bytes, mut i) = (BTreeMap::new(), raw.as_bytes(), 0usize);
    while let Some(res) = parse_one_attr(bytes, i) {
        match res {
            Ok((key, val, next)) => {
                attrs.insert(key, val);
                i = next;
            }
            Err(err) => return (attrs, Some(err)),
        }
    }
    (attrs, None)
}

pub fn prod_line_count(text: &str, lang: SourceLang) -> usize {
    let (hash, slash) = (uses_hash_comments(lang), uses_slash_comments(lang));
    text.lines()
        .filter(|ln| {
            let t = ln.trim();
            !t.is_empty()
                && !(hash && t.starts_with('#'))
                && !(slash && (t.starts_with("//") || t.starts_with("/*") || t.starts_with('*')))
        })
        .count()
}

fn parse_chip_marker(rest: &str, line: usize) -> Option<ChipDeclFact> {
    let tok = rest.split_whitespace().next().unwrap_or("").trim();
    if tok.is_empty() {
        return None;
    }
    let is_pure = tok == "circuit-pure";
    Some(ChipDeclFact {
        name: tok.to_string(),
        kind: if is_pure { "circuit-pure" } else { "chip" }.into(),
        is_pure,
        line,
        signature: None,
        module_path: None,
    })
}

fn find_table_symbol(lines: &[&str], after_line: usize) -> Option<String> {
    const PREFIX_KWS: &[&str] = &[
        "pub",
        "pub(crate)",
        "const",
        "static",
        "export",
        "let",
        "var",
    ];
    lines.get(after_line..)?.iter().take(12).find_map(|ln| {
        let s = ln.trim();
        let skip = s.is_empty() || s.starts_with("//") || s.starts_with("#[") || s.starts_with('#');
        (!skip).then(|| {
            s.split_whitespace()
                .find(|w| !PREFIX_KWS.contains(w))
                .map(|w| w.trim_end_matches([':', '=', ',']).to_string())
                .filter(|w| !w.is_empty())
        })?
    })
}

fn parse_table_marker(rest: &str, trimmed: &str, line: usize, lines: &[&str]) -> TableDeclFact {
    let kind_len = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
        .count();
    let kind = rest[..kind_len].to_ascii_lowercase();
    let (attrs, _) = parse_tag_attrs(&rest[kind_len..]);
    TableDeclFact {
        id: attrs.get("id").cloned(),
        kind,
        object: attrs.get("object").cloned(),
        module: attrs.get("module").cloned(),
        symbol: find_table_symbol(lines, line),
        fields: Vec::new(),
        row_count: 0,
        line,
        raw_header: trimmed.trim().to_string(),
    }
}

pub fn extract_markers_from_comments(
    text: &str,
    lang: SourceLang,
) -> (Vec<TableDeclFact>, Vec<ChipDeclFact>, bool) {
    let (comments, lines) = (
        extract_comments(text, lang),
        text.lines().collect::<Vec<_>>(),
    );
    let (mut tables, mut chips, mut has_circuit_pure) = (Vec::new(), Vec::new(), false);
    for c in comments
        .into_iter()
        .filter(|c| c.is_line_comment && c.is_line_start)
    {
        let trimmed = c.text.trim_start();
        if let Some(rest) = trimmed.strip_prefix("@chip:") {
            if let Some(chip) = parse_chip_marker(rest, c.line) {
                has_circuit_pure |= chip.is_pure;
                chips.push(chip);
            }
        } else if let Some(rest) = trimmed.strip_prefix("@table:") {
            tables.push(parse_table_marker(rest, trimmed, c.line, &lines));
        }
    }
    (tables, chips, has_circuit_pure)
}
