use super::{ParsedFunction, ReuseFinding, SourceFile, SourceLang};
use crate::operators::facts::{
    lexical::extract_ts_functions_with_sig,
    policy::{is_build_rs_path, sha256_short},
    rust_ast::extract_rust_facts_with_meta,
    tokenize::normalize_code_tokens,
};
use std::collections::HashMap;

pub(super) const CODE_DUP_MIN_TOKENS: usize = 40;
pub(super) const CODE_DUP_NGRAM: usize = 5;
pub(super) const CODE_DUP_JACCARD_MIN: f64 = 0.75;
pub(super) const MAX_POSTING_BUCKET: usize = 2_048;
const MAX_DUPS_PER_FUNCTION: usize = 64;
const MAX_CODE_DUP_FINDINGS: usize = 10_000;

const BOILERPLATE_FN_NAMES: &[&str] = &[
    "new",
    "default",
    "fmt",
    "as_str",
    "from",
    "into",
    "clone",
    "eq",
    "ne",
    "hash",
    "drop",
    "deref",
    "deref_mut",
    "index",
    "index_mut",
    "display",
    "debug",
    "partial_cmp",
    "cmp",
    "try_from",
    "try_into",
    "to_string",
    "as_ref",
    "as_mut",
    "borrow",
    "borrow_mut",
    "serialize",
    "deserialize",
    "main",
    "constructor",
];

pub(super) fn extract_rust_functions_with(
    file: &SourceFile,
    tokenize: bool,
    exempt_generated: bool,
) -> Vec<ParsedFunction> {
    if exempt_generated && is_build_rs_path(&file.rel_path) {
        return Vec::new();
    }
    let (_, extras) = extract_rust_facts_with_meta(&file.rel_path, &file.text);
    extras
        .fn_metas
        .into_iter()
        .filter(|m| !m.is_test && !(exempt_generated && m.is_compile_chips))
        .map(|m| ParsedFunction {
            lang: SourceLang::Rust,
            name: m.name,
            rel_path: file.rel_path.clone(),
            line: m.line,
            signature: m.signature,
            tokens: if tokenize {
                normalize_code_tokens(&m.body, crate::operators::facts::model::SourceLang::Rust)
            } else {
                Vec::new()
            },
        })
        .collect()
}

pub(super) fn extract_ts_functions_with(file: &SourceFile, tokenize: bool) -> Vec<ParsedFunction> {
    extract_ts_functions_with_sig(
        &file.text,
        file.lang.to_fact_lang(),
        file.is_test_file,
        tokenize,
    )
    .into_iter()
    .map(|(f, sig)| ParsedFunction {
        lang: SourceLang::TsJs,
        name: f.name,
        rel_path: file.rel_path.clone(),
        line: f.line,
        signature: sig,
        tokens: f.normalized_tokens,
    })
    .collect()
}

fn sorted_intersection_at_least(a: &[u32], b: &[u32], min_inter: usize) -> Option<usize> {
    let (mut ia, mut ib, mut inter) = (0usize, 0usize, 0usize);
    while ia < a.len() && ib < b.len() {
        let rem = (a.len() - ia).min(b.len() - ib);
        if inter + rem < min_inter {
            return None;
        }
        match a[ia].cmp(&b[ib]) {
            std::cmp::Ordering::Less => ia += 1,
            std::cmp::Ordering::Greater => ib += 1,
            std::cmp::Ordering::Equal => {
                inter += 1;
                ia += 1;
                ib += 1;
            }
        }
    }
    (inter >= min_inter).then_some(inter)
}

fn build_code_dup_finding(a: &ParsedFunction, b: &ParsedFunction, jaccard: f64) -> ReuseFinding {
    let mut pair_keys = [
        format!("{}::{}", a.rel_path, a.name),
        format!("{}::{}", b.rel_path, b.name),
    ];
    pair_keys.sort();
    ReuseFinding {
        fingerprint: sha256_short(&format!("CODE_DUPLICATE|{}|{}", pair_keys[0], pair_keys[1])),
        code: "REUSE_CODE_DUPLICATE".into(),
        category: "code_duplicate".into(),
        location: format!("{}:{}", a.rel_path, a.line),
        related_locations: vec![format!("{}:{}", b.rel_path, b.line)],
        detail: format!(
            "near-duplicate function skeleton `{}` ({} tokens) and `{}` ({} tokens): 5-gram jaccard={:.2}",
            a.name,
            a.tokens.len(),
            b.name,
            b.tokens.len(),
            jaccard
        ),
        remediation: format!(
            "Extract shared logic or reuse an existing operator (`appsdk catalog search {}`); if splitting a chip, use `chip-change-gate record-split` / `verify-split`.",
            a.name
        ),
    }
}

struct GramIndexBuilder<'a> {
    token_vocab: HashMap<&'a str, u32>,
    gram_vocab: HashMap<[u32; CODE_DUP_NGRAM], u32>,
    gram_raw: Vec<[u32; CODE_DUP_NGRAM]>,
    gram_df: Vec<u32>,
    raw_sets: Vec<Vec<u32>>,
    ids_buf: Vec<u32>,
    seen_grams: Vec<u32>,
}

impl<'a> GramIndexBuilder<'a> {
    fn new(cap: usize) -> Self {
        Self {
            token_vocab: HashMap::new(),
            gram_vocab: HashMap::new(),
            gram_raw: Vec::new(),
            gram_df: Vec::new(),
            raw_sets: Vec::with_capacity(cap),
            ids_buf: Vec::new(),
            seen_grams: Vec::new(),
        }
    }

    fn push_tokens(&mut self, tokens: &'a [String]) {
        self.ids_buf.clear();
        for t in tokens {
            let next = self.token_vocab.len() as u32;
            self.ids_buf
                .push(*self.token_vocab.entry(t.as_str()).or_insert(next));
        }
        self.seen_grams.clear();
        for win in self.ids_buf.windows(CODE_DUP_NGRAM) {
            let gram = [win[0], win[1], win[2], win[3], win[4]];
            let gid = *self.gram_vocab.entry(gram).or_insert_with(|| {
                let id = self.gram_raw.len() as u32;
                self.gram_raw.push(gram);
                self.gram_df.push(0);
                id
            });
            self.seen_grams.push(gid);
        }
        self.seen_grams.sort_unstable();
        self.seen_grams.dedup();
        self.seen_grams.iter().for_each(|&gid| {
            self.gram_df[gid as usize] = self.gram_df[gid as usize].saturating_add(1)
        });
        self.raw_sets.push(std::mem::take(&mut self.seen_grams));
    }

    fn into_ranked_sets(mut self) -> (usize, Vec<Vec<u32>>) {
        let num_grams = self.gram_raw.len();
        if num_grams == 0 {
            return (0, Vec::new());
        }
        let mut order: Vec<u32> = (0..num_grams as u32).collect();
        order
            .sort_unstable_by_key(|&gid| (self.gram_df[gid as usize], self.gram_raw[gid as usize]));
        let mut rank_of = vec![0u32; num_grams];
        for (rank, &gid) in order.iter().enumerate() {
            rank_of[gid as usize] = rank as u32;
        }
        for set in &mut self.raw_sets {
            set.iter_mut().for_each(|gid| *gid = rank_of[*gid as usize]);
            set.sort_unstable();
        }
        (num_grams, self.raw_sets)
    }
}

struct DupMatcher {
    postings: Vec<Vec<usize>>,
    posting_start: Vec<usize>,
    seen_stamp: Vec<u32>,
    stamp: u32,
    candidates: Vec<usize>,
    dup_counts: Vec<usize>,
}

impl DupMatcher {
    fn new(num_grams: usize, fn_count: usize) -> Self {
        Self {
            postings: vec![Vec::new(); num_grams],
            posting_start: vec![0; num_grams],
            seen_stamp: vec![0; fn_count],
            stamp: 0,
            candidates: Vec::new(),
            dup_counts: vec![0; fn_count],
        }
    }

    fn gather_candidates(&mut self, set_b: &[u32], raw_sets: &[Vec<u32>], fn_order: &[usize]) {
        let len_b = set_b.len();
        let probe_prefix = (len_b - (3 * len_b).div_ceil(4) + 1).min(len_b);
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            self.seen_stamp.fill(0);
            self.stamp = 1;
        }
        self.candidates.clear();
        for &gram in &set_b[..probe_prefix] {
            let g = gram as usize;
            let bucket = &self.postings[g];
            let mut start = self.posting_start[g];
            while start < bucket.len() && 4 * raw_sets[fn_order[bucket[start]]].len() < 3 * len_b {
                start += 1;
            }
            self.posting_start[g] = start;
            for &pos_a in &bucket[start..] {
                if self.seen_stamp[pos_a] != self.stamp {
                    self.seen_stamp[pos_a] = self.stamp;
                    self.candidates.push(pos_a);
                }
            }
        }
    }

    fn score_candidates(
        &mut self,
        pos_b: usize,
        eligible: &[&ParsedFunction],
        raw_sets: &[Vec<u32>],
        fn_order: &[usize],
        out: &mut Vec<ReuseFinding>,
    ) {
        let orig_b = fn_order[pos_b];
        let set_b = &raw_sets[orig_b];
        let len_b = set_b.len();
        for &pos_a in &self.candidates {
            if out.len() >= MAX_CODE_DUP_FINDINGS || self.dup_counts[pos_b] >= MAX_DUPS_PER_FUNCTION
            {
                break;
            }
            if self.dup_counts[pos_a] >= MAX_DUPS_PER_FUNCTION {
                continue;
            }
            let orig_a = fn_order[pos_a];
            let set_a = &raw_sets[orig_a];
            let min_inter = (3 * (set_a.len() + len_b)).div_ceil(7);
            let Some(inter) = sorted_intersection_at_least(set_a, set_b, min_inter) else {
                continue;
            };
            let union = set_a.len() + len_b - inter;
            let jaccard = (union > 0)
                .then(|| inter as f64 / union as f64)
                .unwrap_or(0.0);
            if jaccard >= CODE_DUP_JACCARD_MIN {
                out.push(build_code_dup_finding(
                    eligible[orig_a],
                    eligible[orig_b],
                    jaccard,
                ));
                self.dup_counts[pos_a] += 1;
                self.dup_counts[pos_b] += 1;
            }
        }
    }

    fn index_prefix(&mut self, pos_b: usize, set_b: &[u32], posting_bucket_cap: usize) {
        let len_b = set_b.len();
        let index_prefix = (len_b - (6 * len_b).div_ceil(7) + 1).min(len_b);
        for &gram in &set_b[..index_prefix] {
            let bucket = &mut self.postings[gram as usize];
            if bucket.len() < posting_bucket_cap {
                bucket.push(pos_b);
            }
        }
    }
}

pub(super) fn check_code_duplicates_for_lang(
    eligible: &[&ParsedFunction],
    out: &mut Vec<ReuseFinding>,
    posting_bucket_cap: usize,
) {
    if eligible.len() < 2 || out.len() >= MAX_CODE_DUP_FINDINGS {
        return;
    }
    let mut builder = GramIndexBuilder::new(eligible.len());
    eligible
        .iter()
        .for_each(|func| builder.push_tokens(&func.tokens));
    let (num_grams, raw_sets) = builder.into_ranked_sets();
    if num_grams == 0 {
        return;
    }
    let mut fn_order: Vec<usize> = (0..eligible.len()).collect();
    fn_order.sort_unstable_by_key(|&idx| (raw_sets[idx].len(), idx));
    let mut matcher = DupMatcher::new(num_grams, fn_order.len());
    for pos_b in 0..fn_order.len() {
        if out.len() >= MAX_CODE_DUP_FINDINGS {
            break;
        }
        let set_b = &raw_sets[fn_order[pos_b]];
        if set_b.is_empty() {
            continue;
        }
        matcher.gather_candidates(set_b, &raw_sets, &fn_order);
        matcher.score_candidates(pos_b, eligible, &raw_sets, &fn_order, out);
        matcher.index_prefix(pos_b, set_b, posting_bucket_cap);
    }
}

pub(super) fn check_code_duplicates(functions: &[ParsedFunction], out: &mut Vec<ReuseFinding>) {
    let mut rust_fns = Vec::new();
    let mut ts_fns = Vec::new();
    for f in functions {
        if BOILERPLATE_FN_NAMES.contains(&f.name.as_str()) || f.tokens.len() < CODE_DUP_MIN_TOKENS {
            continue;
        }
        match f.lang {
            SourceLang::Rust => rust_fns.push(f),
            SourceLang::TsJs => ts_fns.push(f),
        }
    }
    check_code_duplicates_for_lang(&rust_fns, out, MAX_POSTING_BUCKET);
    check_code_duplicates_for_lang(&ts_fns, out, MAX_POSTING_BUCKET);
    out.sort_by(|a, b| {
        (&a.fingerprint, &a.location, &a.related_locations).cmp(&(
            &b.fingerprint,
            &b.location,
            &b.related_locations,
        ))
    });
}
