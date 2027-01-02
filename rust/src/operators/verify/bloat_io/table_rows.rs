// @chip:circuit-pure
use crate::operators::facts::{
    comments::{line_offsets, match_table_tag_line},
    model::SourceLang,
    tokenize::{extract_balanced, split_top_level, strip_comments_preserving_strings},
};
use pipeline_runtime::operators::{lut, mux};
use std::ops::ControlFlow;

// @table:config id=verify.bloat_array_prefixes object=BloatGate module=verify
const ARRAY_PREFIX_OFFSETS: &[(&str, usize)] =
    &[("&[", 1), ("checked(&[", "checked(&".len()), ("[", 0)];

fn count_table_rows_in_array(text: &str, open_bracket: usize, is_rust: bool) -> usize {
    let lang = mux::mux2(is_rust, SourceLang::Rust, SourceLang::TypeScript);
    extract_balanced(text, open_bracket, b'[', b']', lang).map_or(0, |(inner, _)| {
        let cleaned = strip_comments_preserving_strings(&inner, lang);
        split_top_level(&cleaned, b',', false, lang).len()
    })
}

fn match_array_prefix(after_eq: &str, base_pos: usize) -> Option<usize> {
    lut::pla_ordered(
        ARRAY_PREFIX_OFFSETS,
        |(prefix, _)| after_eq.starts_with(prefix),
        |(_, off)| Ok(base_pos + off),
    )
    .ok()
}

fn step_array_eq(
    window: &str,
    start: usize,
    skip_until: usize,
    eq_pos: usize,
) -> ControlFlow<Option<usize>, usize> {
    let advance = || {
        let raw_after = &window[eq_pos + 1..];
        let after_eq = raw_after.trim_start();
        let val_pos = eq_pos + 1 + (raw_after.len() - after_eq.len());
        let tail = &window[eq_pos..];
        let is_cmp_or_assign = after_eq.starts_with("=[") || after_eq.starts_with('=');
        let hit_stmt_end = tail.contains(';') && !tail.contains('[');
        match_array_prefix(after_eq, start + val_pos).map_or_else(
            || {
                mux::priority_mux(
                    [
                        (is_cmp_or_assign, ControlFlow::Continue(eq_pos + 2)),
                        (hit_stmt_end, ControlFlow::Break(None)),
                    ],
                    ControlFlow::Continue(eq_pos + 1),
                )
            },
            |off| ControlFlow::Break(Some(off)),
        )
    };
    mux::mux2_lazy(
        eq_pos < skip_until,
        (),
        |()| ControlFlow::Continue(skip_until),
        |()| advance(),
    )
}

fn find_array_open_bracket(text: &str, start: usize) -> Option<usize> {
    let window = &text[start..(start + 4096).min(text.len())];
    let flow = window
        .match_indices('=')
        .try_fold(0usize, |skip_until, (eq_pos, _)| {
            step_array_eq(window, start, skip_until, eq_pos)
        });
    mux::mux_opt_lazy(flow.break_value(), |found| found, || None)
}

pub(super) fn scan_table_row_counts(
    rel: &str,
    text: &str,
    is_rust: bool,
) -> Vec<(usize, String, usize)> {
    let offsets = line_offsets(text);
    text.lines()
        .enumerate()
        .filter_map(|(idx, line)| {
            let (table_tag, _) = match_table_tag_line(line)?;
            let start = offsets.get(idx + 1).copied().unwrap_or(text.len());
            let open = find_array_open_bracket(text, start)?;
            let rows = count_table_rows_in_array(text, open, is_rust);
            Some((
                idx + 1,
                format!("{rel}:{}:@table:{table_tag}", idx + 1),
                rows,
            ))
        })
        .collect()
}
