//! Markdown heading slug extraction and source-reference resolution for project-memory.

use super::policy::is_canonical_repo_source_ref_pure;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

fn update_fence_state(cand: &str, fence: &mut Option<(char, usize)>) -> bool {
    if let Some((fc, open_len)) = *fence {
        if cand.starts_with(fc) {
            let count = cand.chars().take_while(|&c| c == fc).count();
            if count >= open_len && cand[count..].trim().is_empty() {
                *fence = None;
            }
        }
        return true;
    }
    if cand.starts_with("```") || cand.starts_with("~~~") {
        let Some(fc) = cand.chars().next() else {
            return false;
        };
        let count = cand.chars().take_while(|&c| c == fc).count();
        if fc == '~' || !cand[count..].contains('`') {
            *fence = Some((fc, count));
        }
        return true;
    }
    false
}

fn heading_to_slug_base(cand: &str) -> Option<String> {
    let hashes = cand.chars().take_while(|&c| c == '#').count();
    let rest = cand.get(hashes..)?;
    if !(1..=6).contains(&hashes) || (!rest.starts_with(' ') && !rest.starts_with('\t')) {
        return None;
    }
    let heading = rest.trim().trim_end_matches('#').trim();
    let mut base = String::new();
    for ch in heading.chars() {
        if ch == ' ' {
            base.push('-');
        } else if ch == '-' || ch == '_' || ch.is_alphanumeric() {
            base.extend(ch.to_lowercase());
        }
    }
    (!base.is_empty()).then_some(base)
}

fn markdown_heading_slugs(contents: &str) -> BTreeSet<String> {
    let mut slugs = BTreeSet::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut fence: Option<(char, usize)> = None;
    for line in contents.lines() {
        let leading = line.bytes().take_while(|b| *b == b' ').count();
        let cand = &line[leading..];
        if leading > 3 || cand.starts_with('\t') || update_fence_state(cand, &mut fence) {
            continue;
        }
        let Some(base) = heading_to_slug_base(cand) else {
            continue;
        };
        let count = counts.entry(base.clone()).or_insert(0);
        slugs.insert(if *count == 0 {
            base
        } else {
            format!("{base}-{}", *count)
        });
        *count += 1;
    }
    slugs
}

pub(super) fn resolve_source_refs(root: &Path, id: &str, source_refs: &[String]) -> Option<Value> {
    let canonical: Vec<_> = source_refs
        .iter()
        .filter(|r| is_canonical_repo_source_ref_pure(r))
        .collect();
    if canonical.is_empty() {
        return None;
    }
    let mut resolved = Vec::new();
    let mut stale = Vec::new();
    for reference in canonical {
        let (rel_path, anchor) = reference
            .split_once('#')
            .map_or((reference.as_str(), None), |(p, a)| (p, Some(a)));
        let target = root.join(rel_path);
        if !target.is_file() {
            stale.push(json!({"diagnostic":"stale-reference","id":id,"ref":reference,"path":rel_path,"anchor":anchor,"status":"stale-reference","reason":"missing target file"}));
            continue;
        }
        if let Some(anchor_name) = anchor {
            let is_md = Path::new(rel_path)
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("md"));
            if is_md
                && !fs::read_to_string(&target)
                    .map(|t| markdown_heading_slugs(&t).contains(anchor_name))
                    .unwrap_or(false)
            {
                stale.push(json!({"diagnostic":"stale-reference","id":id,"ref":reference,"path":rel_path,"anchor":anchor_name,"status":"stale-reference","reason":"missing target anchor"}));
                continue;
            }
        }
        resolved.push(
            json!({"id":id,"ref":reference,"path":rel_path,"anchor":anchor,"status":"resolved"}),
        );
    }
    Some(
        json!({"status": if stale.is_empty() { "resolved" } else { "stale-reference" }, "resolved_refs": resolved, "stale_references": stale}),
    )
}
