use super::super::facts::model::SourceFileFacts;
use super::extract::{iter_code_files, match_table_tag_line, parse_tag_attrs};
use super::policy::{
    classify_tag_kind, has_fsm_row_suffix, is_fsm_row_type, is_standard_row_type, TagKindClass,
    CANONICAL_KINDS,
};
pub(crate) use super::standard_rust::parse_rust_structs;
use super::standard_rust::{
    is_all_true_whitelist, is_plain_str_slice_elem, is_scalar_key_type, parse_const_slice_elem,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

fn resolve_standard_kind(
    lower: &str,
    loc: &str,
    findings: &mut Vec<Value>,
) -> Option<&'static str> {
    match classify_tag_kind(lower) {
        TagKindClass::Canonical(c) => Some(c),
        TagKindClass::DeprecatedAlias(c) => {
            findings.push(json!({
                "code": "TABLE_ALIAS_DEPRECATED",
                "target": loc,
                "detail": format!("@table:{lower} is deprecated; use @table:{c}"),
            }));
            Some(c)
        }
        TagKindClass::Unknown => {
            findings.push(json!({
                "code": "TABLE_UNKNOWN_KIND",
                "target": loc,
                "detail": format!("unknown @table:{lower}; allowed: {}", CANONICAL_KINDS.join(", ")),
            }));
            None
        }
    }
}

fn record_table_id(
    canon: &str,
    attrs: &BTreeMap<String, String>,
    loc: &str,
    seen_ids: &mut BTreeMap<String, Vec<String>>,
) {
    let get = |k: &str| attrs.get(k).map(|s| s.trim()).unwrap_or("");
    let explicit_id = get("id");
    let obj = get("object");
    let id_key = if !explicit_id.is_empty() {
        Some(format!("id={explicit_id}"))
    } else if !obj.is_empty() {
        Some(format!(
            "kind={canon} object={obj} module={} kind={}",
            get("module"),
            get("kind")
        ))
    } else {
        None
    };
    if let Some(k) = id_key {
        seen_ids.entry(k).or_default().push(loc.to_string());
    }
}

fn check_misclassified_decisions(
    text: &str,
    eq_pos: usize,
    elem_ty: &str,
    loc: &str,
    findings: &mut Vec<Value>,
) -> bool {
    if is_plain_str_slice_elem(elem_ty) {
        findings.push(json!({
            "code": "TABLE_MISCLASSIFIED_CONSTANT_LIST",
            "target": loc,
            "detail": format!("@table:decisions annotates plain string slice `&[{elem_ty}]`; drop @table:*"),
        }));
        return true;
    }
    if let Some(key_ty) = is_all_true_whitelist(text, eq_pos, elem_ty) {
        findings.push(json!({
            "code": "TABLE_MISCLASSIFIED_CONSTANT_LIST",
            "target": loc,
            "detail": format!("@table:decisions annotates all-`true` whitelist `&[{elem_ty}]`; use plain `const &[{key_ty}]`"),
        }));
        return true;
    }
    false
}

fn is_bespoke_fsm_struct(elem_base: &str, fields: &[(String, String)]) -> bool {
    let fnames: BTreeSet<&str> = fields.iter().map(|(n, _)| n.as_str()).collect();
    (fnames.contains("allowed_states") && fnames.contains("op"))
        || (fnames.contains("states") && fnames.contains("op") && fnames.contains("action"))
        || has_fsm_row_suffix(elem_base)
}

fn check_bespoke_row_struct(
    canon: &str,
    elem_base: &str,
    fields: &[(String, String)],
    loc: &str,
    findings: &mut Vec<Value>,
) {
    if fields.len() == 1 {
        findings.push(json!({
            "code": "TABLE_SINGLE_FIELD_WRAPPER",
            "target": loc,
            "detail": format!("struct `{elem_base}` wraps a single field `{}: {}`", fields[0].0, fields[0].1),
        }));
        return;
    }
    if canon == "decisions" && fields.iter().any(|(_, t)| t.contains("[Option<bool>;")) {
        findings.push(json!({
            "code": "TABLE_BESPOKE_FLAG_ROW",
            "target": loc,
            "detail": format!("struct `{elem_base}` duplicates `FlagRow<O, N>`"),
        }));
        return;
    }
    if canon == "decisions" && is_bespoke_fsm_struct(elem_base, fields) {
        findings.push(json!({
            "code": "TABLE_BESPOKE_FSM_ROW",
            "target": loc,
            "detail": format!("struct `{elem_base}` under @table:decisions looks like FSM/enabled_ops"),
        }));
        return;
    }
    if fields.len() == 2 {
        let (_, t0) = &fields[0];
        let (_, t1) = &fields[1];
        if is_scalar_key_type(t0)
            && !t1.contains("[Option<bool>;")
            && !t1.starts_with("&[")
            && !t1.starts_with("&'static [")
        {
            findings.push(json!({
                "code": "TABLE_KV_WRAPPER_STRUCT",
                "target": loc,
                "detail": format!("2-field KV wrapper `{elem_base} {{ {}, {} }}`; use `&[({t0}, {t1})]`", fields[0].0, fields[1].0),
            }));
        }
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
    if canon == "decisions" && check_misclassified_decisions(text, eq_pos, &elem_ty, loc, findings)
    {
        return;
    }
    let elem_base = elem_ty
        .split(|c: char| c == '<' || c == '(' || c.is_whitespace())
        .next()
        .unwrap_or("")
        .trim();
    if is_standard_row_type(elem_base) {
        if canon == "decisions" && is_fsm_row_type(elem_base) {
            findings.push(json!({
                "code": "TABLE_BESPOKE_FSM_ROW",
                "target": loc,
                "detail": format!("`{elem_base}` belongs under @table:transitions, not @table:decisions"),
            }));
        }
        return;
    }
    if let Some(fields) = rust_structs.get(elem_base) {
        check_bespoke_row_struct(canon, elem_base, fields, loc, findings);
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
        let Some(canon) = resolve_standard_kind(&raw_kind.to_ascii_lowercase(), &loc, findings)
        else {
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
    for (key, locs) in seen_ids {
        if locs.len() > 1 {
            findings.push(json!({
                "code": "TABLE_DUPLICATE_ID",
                "target": locs[0],
                "detail": format!("duplicate declaration ({key}) also at: {}", locs[1..].join(", ")),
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
        let rel = fp
            .strip_prefix(root)
            .unwrap_or(fp)
            .to_string_lossy()
            .replace('\\', "/");
        let is_rust = fp.extension().and_then(|s| s.to_str()) == Some("rs");
        tag_count += scan_file_standard_tags(&rel, &text, is_rust, &mut findings, &mut seen_ids);
    }
    append_duplicate_id_findings(seen_ids, &mut findings);
    summarize_standard_findings(root, files.len(), tag_count, findings)
}

fn check_fact_table_decl(
    f: &SourceFileFacts,
    t: &super::super::facts::model::TableDeclFact,
    seen: &mut BTreeMap<String, Vec<String>>,
    findings: &mut Vec<Value>,
) {
    let loc = format!("{}:{}", f.path, t.line);
    let Some(canon) = resolve_standard_kind(&t.kind.to_ascii_lowercase(), &loc, findings) else {
        return;
    };
    if let Some(id) = &t.id {
        seen.entry(format!("id={id}")).or_default().push(loc);
    } else if let Some(obj) = &t.object {
        seen.entry(format!("kind={canon} object={obj}"))
            .or_default()
            .push(loc);
    }
}

/// Adapter for Wave 3 `facts::scan::scan_dir` integration.
pub(crate) fn check_standard_from_facts(root: &Path, facts: &[SourceFileFacts]) -> Value {
    let mut findings = Vec::new();
    let mut seen = BTreeMap::<String, Vec<String>>::new();
    let mut tags = 0usize;
    for f in facts {
        for t in &f.tables {
            tags += 1;
            check_fact_table_decl(f, t, &mut seen, &mut findings);
        }
    }
    append_duplicate_id_findings(seen, &mut findings);
    json!({
        "ok": findings.is_empty(),
        "root": root.to_string_lossy(),
        "scanned_files": facts.len(),
        "table_tags": tags,
        "total_findings": findings.len(),
        "findings": findings,
    })
}
