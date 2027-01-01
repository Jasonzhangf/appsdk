use crate::operators::facts::{
    comments::{line_offsets, match_table_tag_line},
    model::SourceLang,
    tokenize::{extract_balanced, split_top_level, strip_comments_preserving_strings},
};

fn count_table_rows_in_array(text: &str, open_bracket: usize, is_rust: bool) -> usize {
    let lang = if is_rust {
        SourceLang::Rust
    } else {
        SourceLang::TypeScript
    };
    extract_balanced(text, open_bracket, b'[', b']', lang)
        .map(|(inner, _)| {
            let cleaned = strip_comments_preserving_strings(&inner, lang);
            split_top_level(&cleaned, b',', false, lang).len()
        })
        .unwrap_or(0)
}

fn match_array_prefix(after_eq: &str, base_pos: usize) -> Option<usize> {
    if after_eq.starts_with("&[") {
        Some(base_pos + 1)
    } else if after_eq.starts_with("checked(&[") {
        Some(base_pos + "checked(&".len())
    } else if after_eq.starts_with('[') {
        Some(base_pos)
    } else {
        None
    }
}

fn find_array_open_bracket(text: &str, start: usize) -> Option<usize> {
    let search_end = (start + 4096).min(text.len());
    let window = &text[start..search_end];
    let mut cursor = 0usize;
    while let Some(eq) = window[cursor..].find('=') {
        let eq_pos = cursor + eq;
        let after_eq = window[eq_pos + 1..].trim_start();
        let ws_len = window[eq_pos + 1..].len() - after_eq.len();
        let val_pos = eq_pos + 1 + ws_len;
        if let Some(off) = match_array_prefix(after_eq, start + val_pos) {
            return Some(off);
        }
        if after_eq.starts_with("=[") || after_eq.starts_with('=') {
            cursor = eq_pos + 2;
            continue;
        }
        if window[eq_pos..].contains(';') && !window[eq_pos..].contains('[') {
            return None;
        }
        cursor = eq_pos + 1;
    }
    None
}

pub(super) fn scan_table_row_counts(
    rel: &str,
    text: &str,
    is_rust: bool,
) -> Vec<(usize, String, usize)> {
    let mut results = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let offsets = line_offsets(text);
    for (idx, line) in lines.iter().enumerate() {
        let Some((table_tag, _)) = match_table_tag_line(line) else {
            continue;
        };
        let start = offsets.get(idx + 1).copied().unwrap_or(text.len());
        if let Some(open) = find_array_open_bracket(text, start) {
            let rows = count_table_rows_in_array(text, open, is_rust);
            results.push((
                idx + 1,
                format!("{rel}:{}:@table:{table_tag}", idx + 1),
                rows,
            ));
        }
    }
    results
}
