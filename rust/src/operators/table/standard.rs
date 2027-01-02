//! `appsdk table check-standard` runner delegating rule evaluation to `standard_rust`.

use super::extract::{iter_code_files, match_table_tag_line, parse_tag_attrs};
pub(crate) use super::standard_rust::parse_rust_structs;
use super::standard_rust::{
    classify_tag_kind_finding, eval_rust_table_findings, is_all_true_whitelist,
    parse_const_slice_elem, table_id_key_and_label,
};
use crate::operators::facts::scan::normalize_rel;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

fn record_table_id(
    canon: &str,
    attrs: &BTreeMap<String, String>,
    loc: &str,
    seen_ids: &mut BTreeMap<String, Vec<String>>,
) {
    let get = |k: &str| attrs.get(k).map(|s| s.trim()).unwrap_or("");
    if let Some((_, label)) =
        table_id_key_and_label(canon, get("id"), get("object"), get("module"), get("kind"))
    {
        seen_ids.entry(label).or_default().push(loc.to_string());
    }
}

fn check_rust_table_decl(
    canon: &str,
    text: &str,
    offset: usize,
    rust_structs: &BTreeMap<String, Vec<(String, String)>>,
    loc: &str,
    findings: &mut Vec<Value>,
) {
    let Some((elem_ty, eq_pos)) = parse_const_slice_elem(text, offset) else {
        return;
    };
    let all_true_key = if canon == "decisions" {
        is_all_true_whitelist(text, eq_pos, &elem_ty)
    } else {
        None
    };
    for f in eval_rust_table_findings(canon, "", &elem_ty, all_true_key.as_deref(), rust_structs) {
        findings.push(json!({ "code": f.code, "target": loc, "detail": f.detail }));
    }
}

fn scan_file_standard_tags(
    rel: &str,
    text: &str,
    is_rust: bool,
    findings: &mut Vec<Value>,
    seen_ids: &mut BTreeMap<String, Vec<String>>,
) -> usize {
    let rust_structs = if is_rust {
        parse_rust_structs(text)
    } else {
        BTreeMap::new()
    };
    let (mut offset, mut tag_count) = (0usize, 0usize);
    for line in text.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        let Some((raw_kind, attr_raw)) = match_table_tag_line(line) else {
            continue;
        };
        tag_count += 1;
        let lineno = text[..line_start].bytes().filter(|b| *b == b'\n').count() + 1;
        let loc = format!("{rel}:{lineno}");
        let (canon, kind_finding) = classify_tag_kind_finding(&raw_kind.to_ascii_lowercase());
        if let Some(f) = kind_finding {
            findings.push(json!({ "code": f.code, "target": loc, "detail": f.detail }));
        }
        let Some(canon) = canon else {
            continue;
        };
        record_table_id(canon, &parse_tag_attrs(&attr_raw), &loc, seen_ids);
        if is_rust {
            check_rust_table_decl(canon, text, offset, &rust_structs, &loc, findings);
        }
    }
    tag_count
}

fn append_duplicate_id_findings(
    seen_ids: BTreeMap<String, Vec<String>>,
    findings: &mut Vec<Value>,
) {
    for (label, locs) in seen_ids {
        if locs.len() > 1 {
            findings.push(json!({
                "code": "TABLE_DUPLICATE_ID",
                "target": locs[0],
                "detail": format!("duplicate declaration ({label}) also at: {}", locs[1..].join(", ")),
            }));
        }
    }
}

fn summarize_standard_findings(
    root: &Path,
    files_len: usize,
    tag_count: usize,
    findings: Vec<Value>,
) -> Value {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut samples: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for f in &findings {
        let code = f["code"].as_str().unwrap_or("UNKNOWN").to_string();
        *counts.entry(code.clone()).or_insert(0) += 1;
        let bucket = samples.entry(code).or_default();
        if bucket.len() < 3 {
            bucket.push(f.clone());
        }
    }
    json!({
        "ok": findings.is_empty(),
        "root": root.to_string_lossy(),
        "scanned_files": files_len,
        "table_tags": tag_count,
        "total_findings": findings.len(),
        "counts": counts,
        "samples": samples,
        "findings": findings,
    })
}

pub(crate) fn run_check_standard(root: &Path, subpaths: Option<&[String]>) -> Value {
    let files = iter_code_files(root, subpaths);
    let mut findings: Vec<Value> = Vec::new();
    let mut seen_ids: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut tag_count = 0usize;
    for fp in &files {
        let Ok(text) = fs::read_to_string(fp) else {
            continue;
        };
        if !text.contains("@table:") {
            continue;
        }
        let rel = normalize_rel(root, fp);
        let is_rust = fp.extension().and_then(|s| s.to_str()) == Some("rs");
        tag_count += scan_file_standard_tags(&rel, &text, is_rust, &mut findings, &mut seen_ids);
    }
    append_duplicate_id_findings(seen_ids, &mut findings);
    summarize_standard_findings(root, files.len(), tag_count, findings)
}
