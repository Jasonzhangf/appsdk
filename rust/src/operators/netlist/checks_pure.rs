// @chip:circuit-pure
//! Pure marker & iterator-search helpers for `netlist::checks`.

use super::checks::{read_ident, skip_ws};
use super::scanner::{has_comment_marker, SourceScanner};

const ITER_METHODS: &[&str] = &[".iter()", ".iter_mut()", ".into_iter()"];
const SEARCH_METHODS: &[&str] = &["find", "any", "position"];

pub(super) fn has_circuit_pure_marker(text: &str, is_rust: bool) -> bool {
    has_comment_marker(text, is_rust, "@chip:circuit-pure")
}

pub(super) fn find_iter_search_hits(
    masked: &str,
    scanner: &SourceScanner<'_>,
) -> Vec<(usize, String)> {
    let bytes = masked.as_bytes();
    let mut hits: Vec<(usize, String)> = ITER_METHODS
        .into_iter()
        .flat_map(|pat| {
            masked.match_indices(pat).filter_map(move |(start, _)| {
                let dot = skip_ws(bytes, start + pat.len());
                bytes.get(dot).filter(|b| **b == b'.')?;
                let (method, mend) = read_ident(bytes, skip_ws(bytes, dot + 1));
                SEARCH_METHODS.contains(&method.as_str()).then_some(())?;
                let paren = skip_ws(bytes, mend);
                bytes.get(paren).filter(|b| **b == b'(')?;
                let snippet = masked[start..=paren]
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                Some((scanner.line_of(start), snippet))
            })
        })
        .collect();
    hits.sort_by_key(|(line, _)| *line);
    hits
}
