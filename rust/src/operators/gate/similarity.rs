use super::policy::SPLIT_NGRAM_SIZE;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

pub(crate) fn compute_split_similarity(
    a_path: &Path,
    b_path: &Path,
) -> Result<(usize, usize, f64), String> {
    let ta = fs::read_to_string(a_path).map_err(|e| e.to_string())?;
    let tb = fs::read_to_string(b_path).map_err(|e| e.to_string())?;
    let na = normalize_skeleton(&ta);
    let nb = normalize_skeleton(&tb);
    let ga = ngram_set(&na, SPLIT_NGRAM_SIZE);
    let gb = ngram_set(&nb, SPLIT_NGRAM_SIZE);
    let inter = ga.intersection(&gb).count();
    let union = ga.union(&gb).count();
    let jaccard = if union == 0 {
        0.0
    } else {
        inter as f64 / union as f64
    };
    Ok((na.len(), nb.len(), jaccard))
}

const SKELETON_KEYWORDS: &[&str] = &[
    "fn", "let", "mut", "pub", "struct", "enum", "impl", "return", "if", "else", "match", "for",
    "while", "loop", "const", "static", "function", "class", "export", "import", "async", "await",
];

use crate::operators::netlist::scanner::skip_quoted;

fn consume_number(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
    {
        i += 1;
    }
    i
}

fn consume_word(text: &str, bytes: &[u8], mut i: usize) -> (String, usize) {
    let start = i;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    let word = &text[start..i];
    let tok = if SKELETON_KEYWORDS.contains(&word) {
        word
    } else {
        "$ID"
    };
    (tok.to_string(), i)
}

fn step_skeleton_token(text: &str, bytes: &[u8], i: usize, tokens: &mut Vec<String>) -> usize {
    let ch = bytes[i];
    if ch.is_ascii_whitespace() {
        return i + 1;
    }
    if ch == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
        return bytes[i..]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(bytes.len(), |off| i + off);
    }
    if ch == b'"' || ch == b'\'' {
        tokens.push("$STR".to_string());
        return skip_quoted(bytes, i, ch);
    }
    if ch.is_ascii_digit() {
        tokens.push("$NUM".to_string());
        return consume_number(bytes, i);
    }
    if ch.is_ascii_alphabetic() || ch == b'_' {
        let (tok, next) = consume_word(text, bytes, i);
        tokens.push(tok);
        return next;
    }
    tokens.push((ch as char).to_string());
    i + 1
}

fn normalize_skeleton(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        i = step_skeleton_token(text, bytes, i, &mut tokens);
    }
    tokens
}

fn ngram_set(tokens: &[String], k: usize) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    if tokens.len() < k {
        return set;
    }
    for win in tokens.windows(k) {
        set.insert(win.join(" "));
    }
    set
}
