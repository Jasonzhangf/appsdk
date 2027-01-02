use super::policy::SPLIT_NGRAM_SIZE;
use crate::operators::facts::{policy::detect_lang, tokenize::normalize_code_tokens};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

fn tokenized(path: &Path) -> Result<Vec<String>, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let lang = detect_lang(&path.to_string_lossy().replace('\\', "/"));
    Ok(normalize_code_tokens(&text, lang))
}

fn ngram_set(tokens: &[String], k: usize) -> BTreeSet<String> {
    tokens.windows(k).map(|win| win.join(" ")).collect()
}

pub(crate) fn compute_split_similarity(
    a_path: &Path,
    b_path: &Path,
) -> Result<(usize, usize, f64), String> {
    let na = tokenized(a_path)?;
    let nb = tokenized(b_path)?;
    let ga = ngram_set(&na, SPLIT_NGRAM_SIZE);
    let gb = ngram_set(&nb, SPLIT_NGRAM_SIZE);
    let inter = ga.intersection(&gb).count();
    let union = ga.union(&gb).count();
    let jaccard = (union != 0)
        .then(|| inter as f64 / union as f64)
        .unwrap_or(0.0);
    Ok((na.len(), nb.len(), jaccard))
}
