use super::{ParsedTableDecl, ReuseFinding, SourceLang};
use crate::operators::facts::{
    policy::{normalize_atom, sha256_short, strip_as_const},
    tokenize::{
        extract_balanced, find_single_colon, split_top_level_commas,
        strip_comments_preserving_strings,
    },
};
use std::collections::{BTreeSet, HashMap};

const TABLE_OVERLAP_JACCARD_MIN: f64 = 0.60;
const TABLE_SUBSET_MIN_ENTRIES: usize = 3;
const TABLE_SUBSET_CONTAINMENT_MIN: f64 = 0.85;
const MAX_TABLE_OVERLAP_FINDINGS: usize = 5_000;
const MAX_POSTING_BUCKET: usize = 2_048;

fn extract_wrapped_inner(t: &str, open: char, close: char) -> Option<&str> {
    if !t.ends_with(close) {
        return None;
    }
    if t.starts_with(open) {
        return Some(&t[1..t.len() - 1]);
    }
    let pos = t.find(open)?;
    let prefix = t[..pos].trim();
    (!prefix.is_empty()
        && prefix
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b':'))
    .then_some(&t[pos + 1..t.len() - 1])
}

fn normalize_entry_item(raw: &str, lang: SourceLang) -> String {
    let fact_lang = lang.to_fact_lang();
    let cleaned = strip_comments_preserving_strings(raw, fact_lang);
    let t = strip_as_const(&cleaned);
    if let Some(inner) = extract_wrapped_inner(t, '{', '}') {
        let mut kvs: Vec<String> = split_top_level_commas(inner, fact_lang)
            .into_iter()
            .map(|pair| match find_single_colon(&pair) {
                Some(ci) => format!(
                    "{}={}",
                    normalize_atom(&pair[..ci]).to_ascii_lowercase(),
                    normalize_atom(&pair[ci + 1..])
                ),
                None => normalize_atom(&pair),
            })
            .collect();
        kvs.sort();
        return format!("{{{}}}", kvs.join(","));
    }
    let seq_inner =
        extract_wrapped_inner(t, '(', ')').or_else(|| extract_wrapped_inner(t, '[', ']'));
    if let Some(inner) = seq_inner {
        let parts: Vec<String> = split_top_level_commas(inner, fact_lang)
            .into_iter()
            .map(|p| normalize_atom(&p))
            .collect();
        return format!("({})", parts.join(","));
    }
    if let Some(ci) = find_single_colon(t) {
        return format!(
            "{}=>{}",
            normalize_atom(&t[..ci]),
            normalize_entry_item(&t[ci + 1..], lang)
        );
    }
    normalize_atom(t)
}

fn locate_container(text: &str, eq_pos: usize, lang: SourceLang) -> Option<(u8, String)> {
    let fact_lang = lang.to_fact_lang();
    let bytes = text.as_bytes();
    let limit = (eq_pos + 800).min(bytes.len());
    let mut i = eq_pos + 1;
    while i < limit {
        match bytes[i] {
            b';' => return None,
            b'[' => {
                return extract_balanced(text, i, b'[', b']', fact_lang).map(|(s, _)| (b'[', s))
            }
            b'{' => {
                return extract_balanced(text, i, b'{', b'}', fact_lang).map(|(s, _)| (b'{', s))
            }
            b'(' => {
                let (inner, _) = extract_balanced(text, i, b'(', b')', fact_lang)?;
                let trimmed = inner.trim_start();
                if trimmed.starts_with('[') {
                    let off = inner.find('[')?;
                    return extract_balanced(&inner, off, b'[', b']', fact_lang)
                        .map(|(s, _)| (b'[', s));
                }
                if trimmed.starts_with('{') {
                    let off = inner.find('{')?;
                    return extract_balanced(&inner, off, b'{', b'}', fact_lang)
                        .map(|(s, _)| (b'{', s));
                }
                return Some((b'(', inner));
            }
            _ => {}
        }
        i += 1;
    }
    None
}

pub(super) fn extract_table_entries(
    text: &str,
    eq_pos: usize,
    lang: SourceLang,
) -> BTreeSet<String> {
    let Some((_, body)) = locate_container(text, eq_pos, lang) else {
        return BTreeSet::new();
    };
    let fact_lang = lang.to_fact_lang();
    let cleaned = strip_comments_preserving_strings(&body, fact_lang);
    split_top_level_commas(&cleaned, fact_lang)
        .into_iter()
        .map(|item| normalize_entry_item(&item, lang))
        .filter(|norm| !norm.is_empty())
        .collect()
}

pub(super) fn is_all_true_bool_tuples(text: &str, eq_pos: usize, lang: SourceLang) -> bool {
    let Some((_, body)) = locate_container(text, eq_pos, lang) else {
        return false;
    };
    let fact_lang = lang.to_fact_lang();
    let cleaned = strip_comments_preserving_strings(&body, fact_lang);
    let items = split_top_level_commas(&cleaned, fact_lang);
    if items.is_empty() {
        return false;
    }
    items.into_iter().all(|item| {
        item.trim()
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
            .is_some_and(|inner| {
                let parts = split_top_level_commas(inner, fact_lang);
                parts.len() == 2 && parts[1].trim() == "true"
            })
    })
}

fn build_inverted_index<'a>(candidates: &[&'a ParsedTableDecl]) -> HashMap<&'a str, Vec<usize>> {
    let mut inverted: HashMap<&'a str, Vec<usize>> = HashMap::new();
    for (idx, tbl) in candidates.iter().enumerate() {
        for entry in &tbl.entries {
            let bucket = inverted.entry(entry.as_str()).or_default();
            if bucket.len() < MAX_POSTING_BUCKET {
                bucket.push(idx);
            }
        }
    }
    inverted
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
    if *stamp == 0 {
        seen_stamp.fill(0);
        *stamp = 1;
    }
    out.clear();
    for entry in entries {
        let Some(bucket) = inverted.get(entry.as_str()) else {
            continue;
        };
        for &j in bucket {
            if j > i && seen_stamp[j] != *stamp {
                seen_stamp[j] = *stamp;
                out.push(j);
            }
        }
    }
    out.sort_unstable();
}

fn table_label(t: &ParsedTableDecl) -> &str {
    if t.const_name.is_empty() {
        t.id.as_str()
    } else {
        t.const_name.as_str()
    }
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
    let term = [
        a.object.as_str(),
        a.const_name.as_str(),
        a.raw_kind.as_str(),
    ]
    .into_iter()
    .find(|s| !s.is_empty())
    .unwrap_or("");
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
    for &j in candidate_indices {
        if out.len() >= MAX_TABLE_OVERLAP_FINDINGS {
            break;
        }
        let b = candidates[j];
        let inter = a.entries.intersection(&b.entries).count();
        if inter == 0 {
            continue;
        }
        let union = a.entries.len() + b.entries.len() - inter;
        let min_len = a.entries.len().min(b.entries.len());
        let (jaccard, containment) = (inter as f64 / union as f64, inter as f64 / min_len as f64);
        let hits_overlap = jaccard >= TABLE_OVERLAP_JACCARD_MIN
            || (min_len >= TABLE_SUBSET_MIN_ENTRIES && containment >= TABLE_SUBSET_CONTAINMENT_MIN);
        if hits_overlap {
            out.push(build_overlap_finding(a, b, inter, jaccard, containment));
        }
    }
}

pub(super) fn check_table_overlaps(tables: &[ParsedTableDecl], out: &mut Vec<ReuseFinding>) {
    let candidates: Vec<&ParsedTableDecl> = tables
        .iter()
        .filter(|t| t.entries.len() >= 2 && t.canonical_kind.is_some())
        .collect();
    if candidates.len() < 2 {
        return;
    }
    let inverted = build_inverted_index(&candidates);
    let mut seen_stamp: Vec<u32> = vec![0; candidates.len()];
    let mut stamp: u32 = 0;
    let mut candidate_indices: Vec<usize> = Vec::new();
    for (i, &a) in candidates.iter().enumerate() {
        if out.len() >= MAX_TABLE_OVERLAP_FINDINGS {
            break;
        }
        collect_overlap_candidates(
            i,
            &a.entries,
            &inverted,
            &mut seen_stamp,
            &mut stamp,
            &mut candidate_indices,
        );
        record_overlap_pairs(a, &candidates, &candidate_indices, out);
    }
    out.sort_by(|a, b| {
        (&a.fingerprint, &a.location, &a.related_locations).cmp(&(
            &b.fingerprint,
            &b.location,
            &b.related_locations,
        ))
    });
}
