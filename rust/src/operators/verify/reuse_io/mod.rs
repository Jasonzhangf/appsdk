mod duplicates;
mod overlap;
mod state;
mod table_rules;
mod tables;
#[cfg(test)]
mod tests;

use super::reuse_policy::{evaluate_reuse, verdict_to_result};
use crate::operators::facts::{
    model::SourceLang as FactLang,
    policy::detect_lang,
    scan::{collect_source_paths, normalize_rel, ScanOptions},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

pub(crate) const BASELINE_REL_PATH: &str = ".appsdk/reuse-baseline.json";
pub(crate) const WAIVERS_REL_PATH: &str = ".appsdk/reuse-waivers.json";
pub(crate) const BASELINE_VERSION: u32 = 1;
pub(super) const MIN_WAIVER_REASON_LEN: usize = 12;

pub(super) const MAX_SCAN_FILES: usize = 20_000;
pub(super) const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceLang {
    Rust,
    TsJs,
}

impl SourceLang {
    pub(super) fn to_fact_lang(self) -> FactLang {
        match self {
            SourceLang::Rust => FactLang::Rust,
            SourceLang::TsJs => FactLang::TypeScript,
        }
    }

    pub(super) fn from_path(rel_path: &str) -> Option<Self> {
        match detect_lang(rel_path) {
            FactLang::Rust => Some(SourceLang::Rust),
            FactLang::TypeScript | FactLang::JavaScript => Some(SourceLang::TsJs),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ReuseFinding {
    pub fingerprint: String,
    pub code: String,
    pub category: String,
    pub location: String,
    pub related_locations: Vec<String>,
    pub detail: String,
    pub remediation: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct BaselineEntry {
    pub fingerprint: String,
    pub code: String,
    pub location: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ReuseBaseline {
    pub version: u32,
    pub findings: Vec<BaselineEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReuseWaiver {
    pub fingerprint: String,
    pub owner: String,
    pub reason: String,
}

#[derive(Clone, Debug)]
pub(crate) struct ReuseReport {
    pub status: &'static str,
    pub findings_count: usize,
    pub baseline_count: usize,
    pub waiver_count: usize,
    pub findings: Vec<ReuseFinding>,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedTableDecl {
    pub raw_kind: String,
    pub canonical_kind: Option<String>,
    pub id: String,
    pub object: String,
    pub module: String,
    pub kind_attr: String,
    pub rel_path: String,
    pub line: usize,
    pub const_name: String,
    pub entries: BTreeSet<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedChipTag {
    pub chip_id: String,
    pub rel_path: String,
    pub line: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedFunction {
    pub lang: SourceLang,
    pub name: String,
    pub rel_path: String,
    pub line: usize,
    pub signature: String,
    pub tokens: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct SourceFile {
    pub rel_path: String,
    pub lang: SourceLang,
    pub text: String,
    pub is_test_file: bool,
}

pub(crate) struct CatalogTableSummary {
    pub raw_kind: String,
    pub id: String,
    pub object: String,
    pub module: String,
    pub rel_path: String,
    pub line: usize,
    pub const_name: String,
    pub entry_count: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct CatalogFunction {
    pub name: String,
    pub rel_path: String,
    pub line: usize,
    pub signature: String,
}

pub(crate) struct CatalogIndex {
    pub tables: Vec<CatalogTableSummary>,
    pub chips: Vec<ParsedChipTag>,
    pub functions: Vec<CatalogFunction>,
}

pub(crate) struct ScanSummary {
    pub inline_waiver_findings: Vec<ReuseFinding>,
    pub table_standard_findings: Vec<ReuseFinding>,
    pub table_overlap_findings: Vec<ReuseFinding>,
    pub code_duplicate_findings: Vec<ReuseFinding>,
}

fn load_single_source_file(root: &Path, path: &Path) -> Option<SourceFile> {
    let rel = normalize_rel(root, path);
    let lang = SourceLang::from_path(&rel)?;
    let text = fs::read_to_string(path).ok()?;
    Some(SourceFile {
        is_test_file: crate::operators::facts::policy::is_test_path(&rel),
        rel_path: rel,
        lang,
        text,
    })
}

fn scan_opts() -> ScanOptions {
    ScanOptions {
        max_files: MAX_SCAN_FILES,
        max_file_bytes: MAX_FILE_BYTES,
        include_other_langs: false,
        include_tests: true,
        ..Default::default()
    }
}

pub(crate) fn scan_catalog_symbols(root: &Path) -> CatalogIndex {
    let mut tables_out = Vec::new();
    let mut chips = Vec::new();
    let mut functions = Vec::new();
    let mut file_tables = Vec::new();
    let mut dummy_std = Vec::new();

    for path in collect_source_paths(root, &scan_opts()) {
        let Some(file) = load_single_source_file(root, &path) else {
            continue;
        };
        file_tables.clear();
        dummy_std.clear();
        tables::scan_tables_and_chips(&file, &mut file_tables, &mut chips, &mut dummy_std);
        for tbl in file_tables.drain(..) {
            tables_out.push(CatalogTableSummary {
                raw_kind: tbl.raw_kind,
                id: tbl.id,
                object: tbl.object,
                module: tbl.module,
                rel_path: tbl.rel_path,
                line: tbl.line,
                const_name: tbl.const_name,
                entry_count: tbl.entries.len(),
            });
        }
        if !file.is_test_file {
            let parsed_fns = match file.lang {
                SourceLang::Rust => duplicates::extract_rust_functions_with(&file, false, false),
                SourceLang::TsJs => duplicates::extract_ts_functions_with(&file, false),
            };
            functions.extend(parsed_fns.into_iter().map(|func| CatalogFunction {
                name: func.name,
                rel_path: func.rel_path,
                line: func.line,
                signature: func.signature,
            }));
        }
    }
    CatalogIndex {
        tables: tables_out,
        chips,
        functions,
    }
}

pub(crate) fn scan_project(root: &Path) -> ScanSummary {
    let (mut inline_waiver_findings, mut table_standard_findings) = (Vec::new(), Vec::new());
    let (mut table_overlap_findings, mut code_duplicate_findings) = (Vec::new(), Vec::new());
    let (mut parsed_tables, mut chips, mut functions) = (Vec::new(), Vec::new(), Vec::new());

    for path in collect_source_paths(root, &scan_opts()) {
        let Some(file) = load_single_source_file(root, &path) else {
            continue;
        };
        state::check_inline_waivers(&file, &mut inline_waiver_findings);
        tables::scan_tables_and_chips(
            &file,
            &mut parsed_tables,
            &mut chips,
            &mut table_standard_findings,
        );
        if !file.is_test_file {
            match file.lang {
                SourceLang::Rust => {
                    functions.extend(duplicates::extract_rust_functions_with(&file, true, true))
                }
                SourceLang::TsJs => {
                    functions.extend(duplicates::extract_ts_functions_with(&file, true))
                }
            }
        }
    }

    tables::check_duplicate_table_ids(&parsed_tables, &mut table_standard_findings);
    overlap::check_table_overlaps(&parsed_tables, &mut table_overlap_findings);
    duplicates::check_code_duplicates(&functions, &mut code_duplicate_findings);

    ScanSummary {
        inline_waiver_findings,
        table_standard_findings,
        table_overlap_findings,
        code_duplicate_findings,
    }
}

pub(crate) fn compute_baseline(root: &Path) -> ReuseBaseline {
    let summary = scan_project(root);
    let (waivers, _, _) = state::load_waivers(root);
    let waived: BTreeSet<&str> = waivers.iter().map(|w| w.fingerprint.as_str()).collect();
    let mut entries: Vec<BaselineEntry> =
        state::filter_waived(summary.table_standard_findings, &waived)
            .into_iter()
            .chain(state::filter_waived(
                summary.table_overlap_findings,
                &waived,
            ))
            .chain(state::filter_waived(
                summary.code_duplicate_findings,
                &waived,
            ))
            .map(|f| BaselineEntry {
                fingerprint: f.fingerprint,
                code: f.code,
                location: f.location,
            })
            .collect();
    entries.sort_by(|a, b| {
        (&a.fingerprint, &a.code, &a.location).cmp(&(&b.fingerprint, &b.code, &b.location))
    });
    ReuseBaseline {
        version: BASELINE_VERSION,
        findings: entries,
    }
}

pub(crate) fn inspect_and_decide(root: &Path) -> Result<ReuseReport, String> {
    let summary = scan_project(root);
    let (waivers, invalid_waiver, has_invalid_waiver) = state::load_waivers(root);
    let waived: BTreeSet<&str> = waivers.iter().map(|w| w.fingerprint.as_str()).collect();
    let (baseline_opt, baseline_err, baseline_invalid) = state::load_baseline(root);
    let has_base = baseline_opt.is_some();
    let (mut budget, baseline_count) = state::build_baseline_budget(baseline_opt.as_ref());
    let mut take =
        |xs| state::apply_baseline_budget(state::filter_waived(xs, &waived), has_base, &mut budget);
    let new_std = take(summary.table_standard_findings);
    let new_ov = take(summary.table_overlap_findings);
    let new_dup = take(summary.code_duplicate_findings);
    let any_new = !new_std.is_empty() || !new_ov.is_empty() || !new_dup.is_empty();
    let flags = [
        !summary.inline_waiver_findings.is_empty(),
        has_invalid_waiver,
        !new_std.is_empty(),
        !new_ov.is_empty(),
        !new_dup.is_empty(),
        baseline_invalid || (has_base && any_new),
    ];
    let all = state::merge_finding_sets(
        summary.inline_waiver_findings,
        invalid_waiver,
        baseline_err,
        new_std,
        new_ov,
        new_dup,
    );
    let row = evaluate_reuse(flags)?;
    let detail = if row.is_clean {
        String::new()
    } else {
        state::format_reuse_detail(row.status, &all, baseline_count, waivers.len())
    };
    let status = verdict_to_result(row, detail)?;
    Ok(ReuseReport {
        status,
        findings_count: all.len(),
        baseline_count,
        waiver_count: waivers.len(),
        findings: all,
    })
}
