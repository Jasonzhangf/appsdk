use super::overlap::is_all_true_bool_tuples;
use super::{ReuseFinding, SourceFile};
use crate::operators::facts::{policy::sha256_short, tokenize::split_top_level_fields};
use std::collections::{BTreeMap, BTreeSet};

const STANDARD_RUST_ROW_TYPES: &[&str] = &[
    "AliasRow",
    "PrefixRouteRow",
    "FlagRow",
    "ObjectRule",
    "RelationRule",
    "TransitionRule",
    "TransitionRow",
    "EnabledOpRow",
    "RangeBucketRow",
    "RetryBackoffRow",
];

const FSM_ROW_SUFFIXES: &[&str] = &[
    "TransitionRule",
    "EnabledOpRule",
    "TransitionRow",
    "EnabledOpRow",
];

pub(super) fn std_finding(
    fp_key: String,
    code: &str,
    location: String,
    detail: String,
    remediation: &str,
) -> ReuseFinding {
    ReuseFinding {
        fingerprint: sha256_short(&fp_key),
        code: code.into(),
        category: "table_standard".into(),
        location,
        related_locations: Vec::new(),
        detail,
        remediation: remediation.into(),
    }
}

pub(super) fn strip_ref_lifetime(raw: &str) -> Option<&str> {
    let rest = raw.trim().strip_prefix('&')?.trim_start();
    if rest.starts_with('\'') {
        rest.split_once(char::is_whitespace)
            .map(|(_, after)| after.trim())
    } else {
        Some(rest)
    }
}

fn is_scalar_rust_key(ty: &str) -> bool {
    let t = ty.trim();
    if matches!(
        t,
        "str"
            | "String"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "usize"
            | "isize"
            | "char"
            | "bool"
    ) || strip_ref_lifetime(t) == Some("str")
    {
        return true;
    }
    let mut chars = t.chars();
    chars.next().is_some_and(|c| {
        c.is_ascii_uppercase() && chars.all(|x| x.is_ascii_alphanumeric() || x == '_')
    })
}

pub(super) fn parse_rust_const_decl(decl_head: &str) -> Option<(String, String)> {
    let trimmed = decl_head.trim();
    let rest = if let Some(after_pub) = trimmed.strip_prefix("pub") {
        let mut r = after_pub.trim_start();
        if r.starts_with('(') {
            r = r[r.find(')')? + 1..].trim_start();
        }
        r
    } else {
        trimmed
    };
    let rest = rest
        .strip_prefix("const ")
        .or_else(|| rest.strip_prefix("static "))?
        .trim_start();
    let (name, after_name) = rest.split_once(':')?;
    let name = name.trim();
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return None;
    }
    let (ty, _) = after_name.split_once('=')?;
    let inner = strip_ref_lifetime(ty)?
        .strip_prefix('[')?
        .strip_suffix(']')?
        .trim();
    Some((name.to_string(), inner.to_string()))
}

fn check_std_fsm_misplacement(
    file: &SourceFile,
    loc: &str,
    canonical_kind: &str,
    elem_base: &str,
    const_name: &str,
    std_findings: &mut Vec<ReuseFinding>,
) {
    if canonical_kind == "decisions"
        && matches!(
            elem_base,
            "TransitionRule" | "TransitionRow" | "EnabledOpRow"
        )
    {
        std_findings.push(std_finding(
            format!("TABLE_BESPOKE_FSM_ROW|{}|{const_name}", file.rel_path),
            "TABLE_BESPOKE_FSM_ROW",
            loc.to_string(),
            format!("`{elem_base}` belongs under @table:transitions, not @table:decisions"),
            "Move FSM row declarations under @table:transitions (see table-spec.md).",
        ));
    }
}

pub(super) fn check_rust_table_decl(
    file: &SourceFile,
    loc: &str,
    canon: Option<&'static str>,
    decl_buf: &str,
    eq_global_pos: Option<usize>,
    rust_structs: &BTreeMap<String, Vec<(String, String)>>,
    std_findings: &mut Vec<ReuseFinding>,
) -> String {
    let Some((const_name, elem_ty)) = parse_rust_const_decl(decl_buf) else {
        return String::new();
    };
    let Some(canonical_kind) = canon else {
        return const_name;
    };
    let elem_base = elem_ty.split(['<', '(', ' ']).next().unwrap_or("").trim();
    if canonical_kind == "decisions" {
        check_decision_constant_list(
            file,
            loc,
            &const_name,
            &elem_ty,
            eq_global_pos,
            std_findings,
        );
    }
    if STANDARD_RUST_ROW_TYPES.contains(&elem_base) {
        check_std_fsm_misplacement(
            file,
            loc,
            canonical_kind,
            elem_base,
            &const_name,
            std_findings,
        );
    } else if let Some(fields) = rust_structs.get(elem_base) {
        check_custom_struct_row(
            file,
            loc,
            canonical_kind,
            elem_base,
            &const_name,
            fields,
            std_findings,
        );
    }
    const_name
}

fn check_decision_constant_list(
    file: &SourceFile,
    loc: &str,
    const_name: &str,
    elem_ty: &str,
    eq_global_pos: Option<usize>,
    std_findings: &mut Vec<ReuseFinding>,
) {
    if strip_ref_lifetime(elem_ty) == Some("str") {
        std_findings.push(std_finding(
            format!("TABLE_MISCLASSIFIED_CONSTANT_LIST|{}|{const_name}", file.rel_path),
            "TABLE_MISCLASSIFIED_CONSTANT_LIST",
            loc.to_string(),
            format!("@table:decisions annotates plain string slice `&[{elem_ty}]`; drop @table:*"),
            "Remove @table:decisions from plain constant lists; check `appsdk catalog search` before creating new lists.",
        ));
    } else if elem_ty.starts_with('(') && elem_ty.ends_with(')') {
        let tup = split_top_level_fields(&elem_ty[1..elem_ty.len() - 1]);
        if tup.len() == 2
            && tup[1].trim() == "bool"
            && !tup[0].trim().starts_with(['(', '&'])
            && eq_global_pos.is_some_and(|p| is_all_true_bool_tuples(&file.text, p, file.lang))
        {
            std_findings.push(std_finding(
                format!("TABLE_MISCLASSIFIED_CONSTANT_LIST|{}|{const_name}", file.rel_path),
                "TABLE_MISCLASSIFIED_CONSTANT_LIST",
                loc.to_string(),
                format!("@table:decisions annotates all-`true` whitelist `&[{elem_ty}]`; use plain `const &[{}]`", tup[0].trim()),
                "Use a plain `const &[T]` slice without @table:decisions and `lut::contains_key` if lookup is needed.",
            ));
        }
    }
}

fn is_bespoke_fsm_struct(elem_base: &str, names: &BTreeSet<&str>) -> bool {
    (names.contains("allowed_states") && names.contains("op"))
        || (names.contains("states") && names.contains("op") && names.contains("action"))
        || FSM_ROW_SUFFIXES.iter().any(|s| elem_base.ends_with(s))
}

fn is_kv_wrapper_struct(fields: &[(String, String)]) -> bool {
    if fields.len() != 2 {
        return false;
    }
    let (t0, t1) = (&fields[0].1, &fields[1].1);
    is_scalar_rust_key(t0)
        && !t1.contains("[Option<bool>;")
        && !t1.starts_with("&[")
        && !t1.starts_with("&'static [")
}

fn check_decision_struct_finding(
    rel_path: &str,
    loc: &str,
    elem_base: &str,
    const_name: &str,
    fields: &[(String, String)],
    field_names: &BTreeSet<&str>,
) -> Option<ReuseFinding> {
    if fields.iter().any(|(_, t)| t.contains("[Option<bool>;")) {
        return Some(std_finding(
            format!("TABLE_BESPOKE_FLAG_ROW|{rel_path}|{elem_base}|{const_name}"),
            "TABLE_BESPOKE_FLAG_ROW",
            loc.to_string(),
            format!("struct `{elem_base}` duplicates `FlagRow<O, N>`; reuse `pipeline_runtime::operators::flag_lut::FlagRow`"),
            "Replace custom flag row struct with `pipeline_runtime::operators::flag_lut::FlagRow<O, N>` (run `appsdk catalog search FlagRow`).",
        ));
    }
    if is_bespoke_fsm_struct(elem_base, field_names) {
        return Some(std_finding(
            format!("TABLE_BESPOKE_FSM_ROW|{rel_path}|{elem_base}|{const_name}"),
            "TABLE_BESPOKE_FSM_ROW",
            loc.to_string(),
            format!("struct `{elem_base}` under @table:decisions looks like FSM/enabled_ops; move to @table:transitions and reuse TransitionRow/EnabledOpRow/TransitionRule"),
            "Move to @table:transitions and reuse standard FSM row types (run `appsdk catalog search Transition`).",
        ));
    }
    None
}

fn check_custom_struct_row(
    file: &SourceFile,
    loc: &str,
    canonical_kind: &str,
    elem_base: &str,
    const_name: &str,
    fields: &[(String, String)],
    std_findings: &mut Vec<ReuseFinding>,
) {
    let rel = &file.rel_path;
    let field_names: BTreeSet<&str> = fields.iter().map(|(n, _)| n.as_str()).collect();
    if fields.len() == 1 {
        let (f0, t0) = (&fields[0].0, &fields[0].1);
        std_findings.push(std_finding(
            format!("TABLE_SINGLE_FIELD_WRAPPER|{rel}|{elem_base}|{const_name}"),
            "TABLE_SINGLE_FIELD_WRAPPER",
            loc.to_string(),
            format!(
                "struct `{elem_base}` wraps a single field `{f0}: {t0}`; use plain `const &[{t0}]`"
            ),
            "Delete the 1-field wrapper struct and use a plain slice (see table-spec.md).",
        ));
        return;
    }
    if canonical_kind == "decisions" {
        if let Some(f) =
            check_decision_struct_finding(rel, loc, elem_base, const_name, fields, &field_names)
        {
            std_findings.push(f);
            return;
        }
    }
    if is_kv_wrapper_struct(fields) {
        let ((n0, t0), (n1, t1)) = (&fields[0], &fields[1]);
        std_findings.push(std_finding(
            format!("TABLE_KV_WRAPPER_STRUCT|{rel}|{elem_base}|{const_name}"),
            "TABLE_KV_WRAPPER_STRUCT",
            loc.to_string(),
            format!("2-field KV wrapper `{elem_base} {{ {n0}, {n1} }}`; use `&[({t0}, {t1})]` or AliasRow/PrefixRouteRow"),
            "Replace 2-field KV wrapper struct with a tuple slice `&[(K, V)]` or AliasRow/PrefixRouteRow.",
        ));
    }
}
