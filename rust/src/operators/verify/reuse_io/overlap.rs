// @chip:circuit-pure
//! Pure `@table:*` entry extraction and overlap/subset detection for `verify::reuse_io`.

use super::{ParsedTableDecl, ReuseFinding, SourceLang};
use crate::operators::facts::{
    model::SourceLang as FactLang,
    policy::{normalize_atom, sha256_short, strip_as_const},
    tokenize::{
        extract_balanced, find_single_colon, split_top_level_commas,
        strip_comments_preserving_strings,
    },
};
use crate::operators::table::standard_rust::is_all_true_tuples_in_body;
use pipeline_runtime::operators::{logic, mux, parse_gate};
use std::collections::{BTreeSet, HashMap};

const TABLE_OVERLAP_JACCARD_MIN: f64 = 0.60;
const TABLE_SUBSET_MIN_ENTRIES: usize = 3;
const TABLE_SUBSET_CONTAINMENT_MIN: f64 = 0.85;
const MAX_TABLE_OVERLAP_FINDINGS: usize = 5_000;
const MAX_POSTING_BUCKET: usize = 2_048;

fn extract_wrapped_inner(t: &str, open: char, close: char) -> Option<&str> {
    let inner_end = mux::gate_opt(t.ends_with(close), t.len().saturating_sub(1))?;
    mux::mux2_lazy(
        t.starts_with(open),
        (t, inner_end),
        |(s, end)| Some(&s[1..end]),
        |(s, end)| {
            let pos = s.find(open)?;
            let prefix = s[..pos].trim();
            let valid = !prefix.is_empty()
                && prefix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b':');
            mux::gate_opt(valid, &s[pos + 1..end])
        },
    )
}

fn format_kv_pair(pair: &str) -> String {
    mux::mux_opt_lazy(
        find_single_colon(pair),
        |ci| {
            format!(
                "{}={}",
                normalize_atom(&pair[..ci]).to_ascii_lowercase(),
                normalize_atom(&pair[ci + 1..])
            )
        },
        || normalize_atom(pair),
    )
}

fn normalize_entry_item(raw: &str, lang: SourceLang) -> String {
    let fact_lang = lang.to_fact_lang();
    let cleaned = strip_comments_preserving_strings(raw, fact_lang);
    let t = strip_as_const(&cleaned);
    let brace = extract_wrapped_inner(t, '{', '}').map(|inner| {
        let mut kvs: Vec<String> = split_top_level_commas(inner, fact_lang)
            .into_iter()
            .map(|p| format_kv_pair(&p))
            .collect();
        kvs.sort();
        format!("{{{}}}", kvs.join(","))
    });
    let seq = mux::mux_opt_lazy(brace, Some, || {
        extract_wrapped_inner(t, '(', ')')
            .or_else(|| extract_wrapped_inner(t, '[', ']'))
            .map(|inner| {
                let parts: Vec<String> = split_top_level_commas(inner, fact_lang)
                    .into_iter()
                    .map(|p| normalize_atom(&p))
                    .collect();
                format!("({})", parts.join(","))
            })
    });
    mux::mux_opt_lazy(
        seq,
        |s| s,
        || {
            mux::mux_opt_lazy(
                find_single_colon(t),
                |ci| {
                    format!(
                        "{}=>{}",
                        normalize_atom(&t[..ci]),
                        normalize_entry_item(&t[ci + 1..], lang)
                    )
                },
                || normalize_atom(t),
            )
        },
    )
}

fn unwrap_paren_container(inner: String, fact_lang: FactLang) -> (u8, String) {
    let trimmed = inner.trim_start();
    let nested = |ch: char, open: u8, close: u8| {
        mux::gate_opt(trimmed.starts_with(ch), ())
            .and_then(|_| inner.find(ch))
            .and_then(|off| extract_balanced(&inner, off, open, close, fact_lang))
            .map(|(s, _)| (open, s))
    };
    nested('[', b'[', b']')
        .or_else(|| nested('{', b'{', b'}'))
        .unwrap_or((b'(', inner))
}

fn locate_container(text: &str, eq_pos: usize, lang: SourceLang) -> Option<(u8, String)> {
    let fact_lang = lang.to_fact_lang();
    let bytes = text.as_bytes();
    let limit = (eq_pos + 800).min(bytes.len());
    (eq_pos + 1..limit)
        .take_while(|&i| bytes[i] != b';')
        .find_map(|i| {
            let b = bytes[i];
            let brk = mux::gate_opt(b == b'[', ())
                .and_then(|_| extract_balanced(text, i, b'[', b']', fact_lang))
                .map(|(s, _)| (b'[', s));
            let brc = mux::gate_opt(b == b'{', ())
                .and_then(|_| extract_balanced(text, i, b'{', b'}', fact_lang))
                .map(|(s, _)| (b'{', s));
            let par = mux::gate_opt(b == b'(', ())
                .and_then(|_| extract_balanced(text, i, b'(', b')', fact_lang))
                .map(|(inner, _)| unwrap_paren_container(inner, fact_lang));
            brk.or(brc).or(par)
        })
}

pub(super) fn extract_table_entries(
    text: &str,
    eq_pos: usize,
    lang: SourceLang,
) -> BTreeSet<String> {
    locate_container(text, eq_pos, lang)
        .map(|(_, body)| {
            let fact_lang = lang.to_fact_lang();
            let cleaned = strip_comments_preserving_strings(&body, fact_lang);
            split_top_level_commas(&cleaned, fact_lang)
                .into_iter()
                .map(|item| normalize_entry_item(&item, lang))
                .filter(|norm| !norm.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn is_all_true_bool_tuples(text: &str, eq_pos: usize, lang: SourceLang) -> bool {
    locate_container(text, eq_pos, lang)
        .is_some_and(|(_, body)| is_all_true_tuples_in_body(&body, lang.to_fact_lang()))
}

fn build_inverted_index<'a>(candidates: &[&'a ParsedTableDecl]) -> HashMap<&'a str, Vec<usize>> {
    candidates
        .iter()
        .enumerate()
        .fold(HashMap::new(), |mut inverted, (idx, tbl)| {
            tbl.entries.iter().for_each(|entry| {
                let bucket = inverted.entry(entry.as_str()).or_default();
                mux::gate_opt(bucket.len() < MAX_POSTING_BUCKET, ())
                    .into_iter()
                    .for_each(|_| bucket.push(idx));
            });
            inverted
        })
}

fn collect_overlap_candidates(
    i: usize,
    entries: &BTreeSet<String>,
    inverted: &HashMap<&str, Vec<usize>>,
    seen_stamp: &mut [u32],
    stamp: &mut u32,
    out: &mut Vec<usize>,
) {
    *stamp = stamp.wrapping_add(1);
    mux::gate_opt(*stamp == 0, ()).into_iter().for_each(|_| {
        seen_stamp.fill(0);
        *stamp = 1;
    });
    out.clear();
    entries.iter().for_each(|entry| {
        inverted
            .get(entry.as_str())
            .into_iter()
            .flatten()
            .for_each(|&j| {
                let take = logic::all(&[j > i, seen_stamp[j] != *stamp]);
                mux::gate_opt(take, ()).into_iter().for_each(|_| {
                    seen_stamp[j] = *stamp;
                    out.push(j);
                });
            });
    });
    out.sort_unstable();
}

fn table_label(t: &ParsedTableDecl) -> &str {
    mux::mux2(
        t.const_name.is_empty(),
        t.id.as_str(),
        t.const_name.as_str(),
    )
}

fn build_overlap_finding(
    a: &ParsedTableDecl,
    b: &ParsedTableDecl,
    inter: usize,
    jaccard: f64,
    containment: f64,
) -> ReuseFinding {
    let mut pair_keys = [
        format!("{}::{}::{}", a.rel_path, a.const_name, a.id),
        format!("{}::{}::{}", b.rel_path, b.const_name, b.id),
    ];
    pair_keys.sort();
    let term = parse_gate::first_non_empty_or(
        &[
            Some(a.object.as_str()),
            Some(a.const_name.as_str()),
            Some(a.raw_kind.as_str()),
        ],
        "",
    );
    ReuseFinding {
        fingerprint: sha256_short(&format!("TABLE_OVERLAP|{}|{}", pair_keys[0], pair_keys[1])),
        code: "REUSE_TABLE_OVERLAP".into(),
        category: "table_overlap".into(),
        location: format!("{}:{}", a.rel_path, a.line),
        related_locations: vec![format!("{}:{}", b.rel_path, b.line)],
        detail: format!(
            "table overlap between `{}` ({} entries) and `{}` ({} entries): shared={}, jaccard={:.2}, containment={:.2}",
            table_label(a),
            a.entries.len(),
            table_label(b),
            b.entries.len(),
            inter,
            jaccard,
            containment,
        ),
        remediation: format!(
            "Consolidate shared table entries into `config/` and run `appsdk catalog search {term}` before adding new tables."
        ),
    }
}

fn record_overlap_pairs(
    a: &ParsedTableDecl,
    candidates: &[&ParsedTableDecl],
    candidate_indices: &[usize],
    out: &mut Vec<ReuseFinding>,
) {
    let _ = candidate_indices.iter().try_for_each(|&j| {
        mux::gate_opt(out.len() < MAX_TABLE_OVERLAP_FINDINGS, ()).ok_or(())?;
        let b = candidates[j];
        let inter = a.entries.intersection(&b.entries).count();
        mux::gate_opt(inter > 0, ()).into_iter().for_each(|_| {
            let union = a.entries.len() + b.entries.len() - inter;
            let min_len = a.entries.len().min(b.entries.len());
            let (jaccard, containment) =
                (inter as f64 / union as f64, inter as f64 / min_len as f64);
            let hits_overlap = logic::any(&[
                jaccard >= TABLE_OVERLAP_JACCARD_MIN,
                min_len >= TABLE_SUBSET_MIN_ENTRIES && containment >= TABLE_SUBSET_CONTAINMENT_MIN,
            ]);
            mux::gate_opt(hits_overlap, ())
                .into_iter()
                .for_each(|_| out.push(build_overlap_finding(a, b, inter, jaccard, containment)));
        });
        Ok::<(), ()>(())
    });
}

pub(super) fn check_table_overlaps(tables: &[ParsedTableDecl], out: &mut Vec<ReuseFinding>) {
    let candidates: Vec<&ParsedTableDecl> = tables
        .iter()
        .filter(|t| logic::all(&[t.entries.len() >= 2, t.canonical_kind.is_some()]))
        .collect();
    mux::gate_opt(candidates.len() >= 2, ())
        .into_iter()
        .for_each(|_| {
            let inverted = build_inverted_index(&candidates);
            let mut seen_stamp: Vec<u32> = vec![0; candidates.len()];
            let mut stamp: u32 = 0;
            let mut candidate_indices: Vec<usize> = Vec::new();
            let _ = candidates.iter().enumerate().try_for_each(|(i, &a)| {
                mux::gate_opt(out.len() < MAX_TABLE_OVERLAP_FINDINGS, ()).ok_or(())?;
                collect_overlap_candidates(
                    i,
                    &a.entries,
                    &inverted,
                    &mut seen_stamp,
                    &mut stamp,
                    &mut candidate_indices,
                );
                record_overlap_pairs(a, &candidates, &candidate_indices, out);
                Ok::<(), ()>(())
            });
            out.sort_by(|a, b| {
                (&a.fingerprint, &a.location, &a.related_locations).cmp(&(
                    &b.fingerprint,
                    &b.location,
                    &b.related_locations,
                ))
            });
        });
}
