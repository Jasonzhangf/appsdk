use super::{
    ReuseBaseline, ReuseFinding, ReuseWaiver, SourceFile, BASELINE_REL_PATH, BASELINE_VERSION,
    MIN_WAIVER_REASON_LEN, WAIVERS_REL_PATH,
};
use crate::operators::facts::{comments::extract_comments, policy::sha256_short};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

pub(super) fn check_inline_waivers(file: &SourceFile, out: &mut Vec<ReuseFinding>) {
    let needle = "@reuse:waiver";
    for comment in extract_comments(&file.text, file.lang.to_fact_lang()) {
        if comment.text.to_ascii_lowercase().contains(needle) {
            let loc = format!("{}:{}", file.rel_path, comment.line);
            let fp = sha256_short(&format!("INLINE_WAIVER|{}|{}", file.rel_path, comment.line));
            out.push(ReuseFinding {
                fingerprint: fp,
                code: "REUSE_INLINE_WAIVER_FORBIDDEN".into(),
                category: "inline_waiver".into(),
                location: loc,
                related_locations: Vec::new(),
                detail: "inline @reuse:waiver comment is forbidden".into(),
                remediation: format!(
                    "Remove the inline comment and record justified waivers in {WAIVERS_REL_PATH} with fingerprint, owner, and reason (>= {MIN_WAIVER_REASON_LEN} chars)."
                ),
            });
        }
    }
}

fn waiver_err(
    key: &str,
    detail: String,
    remediation: String,
) -> (Vec<ReuseWaiver>, Vec<ReuseFinding>, bool) {
    (
        Vec::new(),
        vec![ReuseFinding {
            fingerprint: sha256_short(key),
            code: "REUSE_WAIVER_INVALID".into(),
            category: "invalid_waiver".into(),
            location: WAIVERS_REL_PATH.into(),
            related_locations: Vec::new(),
            detail,
            remediation,
        }],
        true,
    )
}

fn parse_waiver_entry(idx: usize, item: &Value) -> Result<ReuseWaiver, ReuseFinding> {
    let Some(obj) = item.as_object() else {
        return Err(invalid_waiver(
            idx,
            "",
            "waiver entry must be a JSON object",
        ));
    };
    let field = |k: &str| {
        obj.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
    };
    let (fp, owner, reason) = (field("fingerprint"), field("owner"), field("reason"));
    if fp.is_empty() || owner.is_empty() || reason.chars().count() < MIN_WAIVER_REASON_LEN {
        return Err(invalid_waiver(
            idx,
            fp,
            &format!(
                "waiver entry requires non-empty fingerprint, non-empty owner, and reason >= {MIN_WAIVER_REASON_LEN} chars"
            ),
        ));
    }
    Ok(ReuseWaiver {
        fingerprint: fp.to_string(),
        owner: owner.to_string(),
        reason: reason.to_string(),
    })
}

pub(super) fn load_waivers(root: &Path) -> (Vec<ReuseWaiver>, Vec<ReuseFinding>, bool) {
    let path = root.join(WAIVERS_REL_PATH);
    if !path.exists() {
        return (Vec::new(), Vec::new(), false);
    }
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(error) => {
            return waiver_err(
                "WAIVERS_READ_ERROR",
                format!("failed to read {WAIVERS_REL_PATH}: {error}"),
                format!("Fix {WAIVERS_REL_PATH} permissions or JSON syntax."),
            );
        }
    };
    let parsed: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(error) => {
            return waiver_err(
                "WAIVERS_MALFORMED_JSON",
                format!("malformed JSON in {WAIVERS_REL_PATH}: {error}"),
                format!(
                    "Provide valid JSON array or `{{\"waivers\": [...]}}` in {WAIVERS_REL_PATH}."
                ),
            );
        }
    };
    let Some(items) = parsed
        .as_array()
        .or_else(|| parsed.get("waivers").and_then(Value::as_array))
    else {
        return waiver_err(
            "WAIVERS_BAD_SCHEMA",
            format!("{WAIVERS_REL_PATH} must be an array or `{{\"waivers\": [...]}}`"),
            format!(
                "Each entry needs non-empty `fingerprint`, `owner`, and `reason` (>= {MIN_WAIVER_REASON_LEN} chars)."
            ),
        );
    };
    let (mut waivers, mut invalid) = (Vec::new(), Vec::new());
    for (idx, item) in items.iter().enumerate() {
        match parse_waiver_entry(idx, item) {
            Ok(w) => waivers.push(w),
            Err(f) => invalid.push(f),
        }
    }
    let has_invalid = !invalid.is_empty();
    (waivers, invalid, has_invalid)
}

fn invalid_waiver(idx: usize, fp: &str, detail: &str) -> ReuseFinding {
    ReuseFinding {
        fingerprint: sha256_short(&format!("WAIVER_INVALID_ENTRY|{idx}|{fp}")),
        code: "REUSE_WAIVER_INVALID".into(),
        category: "invalid_waiver".into(),
        location: format!("{WAIVERS_REL_PATH}[{idx}]"),
        related_locations: Vec::new(),
        detail: detail.into(),
        remediation: format!(
            "Update {WAIVERS_REL_PATH}[{idx}] with valid `fingerprint`, `owner`, and `reason` (>= {MIN_WAIVER_REASON_LEN} chars)."
        ),
    }
}

pub(super) fn load_baseline(root: &Path) -> (Option<ReuseBaseline>, Vec<ReuseFinding>, bool) {
    let path = root.join(BASELINE_REL_PATH);
    if !path.exists() {
        return (None, Vec::new(), false);
    }
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(error) => {
            return baseline_err(
                "BASELINE_READ_ERROR",
                format!("failed to read {BASELINE_REL_PATH}: {error}"),
            );
        }
    };
    match serde_json::from_str::<ReuseBaseline>(&raw) {
        Ok(b) if b.version == BASELINE_VERSION => (Some(b), Vec::new(), false),
        Ok(b) => baseline_err(
            "BASELINE_VERSION_ERROR",
            format!(
                "unsupported baseline version {} (expected {BASELINE_VERSION})",
                b.version
            ),
        ),
        Err(error) => baseline_err(
            "BASELINE_MALFORMED_JSON",
            format!("malformed JSON in {BASELINE_REL_PATH}: {error}"),
        ),
    }
}

fn baseline_err(key: &str, detail: String) -> (Option<ReuseBaseline>, Vec<ReuseFinding>, bool) {
    (
        None,
        vec![ReuseFinding {
            fingerprint: sha256_short(key),
            code: "REUSE_BASELINE_INVALID".into(),
            category: "baseline_regression".into(),
            location: BASELINE_REL_PATH.into(),
            related_locations: Vec::new(),
            detail,
            remediation: "Regenerate with `appsdk catalog baseline --write`.".into(),
        }],
        true,
    )
}

pub(super) fn filter_waived(
    findings: Vec<ReuseFinding>,
    waived: &BTreeSet<&str>,
) -> Vec<ReuseFinding> {
    findings
        .into_iter()
        .filter(|f| !waived.contains(f.fingerprint.as_str()))
        .collect()
}

pub(super) fn build_baseline_budget(
    baseline_opt: Option<&ReuseBaseline>,
) -> (std::collections::BTreeMap<String, usize>, usize) {
    let mut budget = std::collections::BTreeMap::new();
    let Some(baseline) = baseline_opt else {
        return (budget, 0);
    };
    for entry in &baseline.findings {
        *budget.entry(entry.fingerprint.clone()).or_insert(0) += 1;
    }
    (budget, baseline.findings.len())
}

pub(super) fn apply_baseline_budget(
    items: Vec<ReuseFinding>,
    has_baseline: bool,
    budget: &mut std::collections::BTreeMap<String, usize>,
) -> Vec<ReuseFinding> {
    if !has_baseline {
        return items;
    }
    let mut new_items = Vec::new();
    for item in items {
        let count = budget.entry(item.fingerprint.clone()).or_insert(0);
        if *count > 0 {
            *count -= 1;
        } else {
            new_items.push(item);
        }
    }
    new_items
}

pub(super) fn merge_finding_sets(
    inline_waiver: Vec<ReuseFinding>,
    invalid_waiver: Vec<ReuseFinding>,
    baseline_err: Vec<ReuseFinding>,
    table_std: Vec<ReuseFinding>,
    table_overlap: Vec<ReuseFinding>,
    code_dup: Vec<ReuseFinding>,
) -> Vec<ReuseFinding> {
    let mut all = Vec::new();
    all.extend(inline_waiver);
    all.extend(invalid_waiver);
    all.extend(baseline_err);
    all.extend(table_std);
    all.extend(table_overlap);
    all.extend(code_dup);
    all
}

pub(super) fn format_reuse_detail(
    status: &str,
    all_findings: &[ReuseFinding],
    baseline_count: usize,
    waiver_count: usize,
) -> String {
    let details: Vec<String> = all_findings
        .iter()
        .map(|f| {
            let rel = if f.related_locations.is_empty() {
                String::new()
            } else {
                format!(" (related: {})", f.related_locations.join(", "))
            };
            format!(
                "[{} fp={}] {}{}: {} | remediation: {}",
                f.code, f.fingerprint, f.location, rel, f.detail, f.remediation
            )
        })
        .collect();
    format!(
        "reuse_status={status} findings={} baseline={baseline_count} waivers={waiver_count}; {}",
        all_findings.len(),
        details.join(" || ")
    )
}
