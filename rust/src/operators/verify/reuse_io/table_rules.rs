// @chip:circuit-pure
//! Thin adapter delegating `@table:*` Rust rule evaluation to `table::standard_rust`.

use super::overlap::is_all_true_bool_tuples;
use super::{ReuseFinding, SourceFile};
use crate::operators::facts::policy::sha256_short;
use crate::operators::table::standard_rust::{
    eval_rust_table_findings, is_all_true_tuple_elem, parse_rust_const_decl, TableRuleFinding,
};
use pipeline_runtime::operators::mux;
use std::collections::BTreeMap;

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

fn from_table_rule(rel_path: &str, loc: &str, finding: TableRuleFinding) -> ReuseFinding {
    let fp_key = format!("{}|{rel_path}|{}", finding.code, finding.fp_suffix);
    std_finding(
        fp_key,
        finding.code,
        loc.to_string(),
        finding.detail,
        &finding.remediation,
    )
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
    let all_true_key = mux::gate_opt(canonical_kind == "decisions", ())
        .and_then(|_| is_all_true_tuple_elem(&elem_ty, file.lang.to_fact_lang()))
        .filter(|_| {
            eq_global_pos.is_some_and(|p| is_all_true_bool_tuples(&file.text, p, file.lang))
        });
    eval_rust_table_findings(
        canonical_kind,
        &const_name,
        &elem_ty,
        all_true_key.as_deref(),
        rust_structs,
    )
    .into_iter()
    .for_each(|f| std_findings.push(from_table_rule(&file.rel_path, loc, f)));
    const_name
}
