// @chip:circuit-pure
//! Pure query filtering and projection for live catalog search.

use crate::operators::verify::reuse_io;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct SearchResult {
    pub kind: &'static str,
    pub name: String,
    pub source: &'static str,
    pub location: String,
    pub detail: String,
}

fn matches_query(q: &str, haystack: &str) -> bool {
    q.is_empty() || haystack.to_ascii_lowercase().contains(q)
}

fn push_project_matches<T>(
    q: &str,
    items: impl IntoIterator<Item = T>,
    results: &mut Vec<SearchResult>,
    to_entry: impl Fn(T) -> (String, SearchResult),
) {
    results.extend(
        items
            .into_iter()
            .map(to_entry)
            .filter(|(hay, _)| matches_query(q, hay))
            .map(|(_, entry)| entry),
    );
}

fn table_display_name(tbl: &reuse_io::CatalogTableSummary) -> String {
    let name = pipeline_runtime::operators::parse_gate::first_non_empty_or(
        &[Some(tbl.id.as_str()), Some(tbl.const_name.as_str())],
        "",
    );
    pipeline_runtime::operators::mux::mux2_owned(
        name.is_empty(),
        format!("@table:{}", tbl.raw_kind),
        name.to_string(),
    )
}

fn build_search_entry(
    kind: &'static str,
    name: String,
    source: &'static str,
    location: String,
    detail: String,
    haystack: String,
) -> (String, SearchResult) {
    (
        haystack,
        SearchResult {
            kind,
            name,
            source,
            location,
            detail,
        },
    )
}

fn operator_search_entry(
    spec: pipeline_runtime::operators::BaseOperatorSpec,
) -> (String, SearchResult) {
    build_search_entry(
        "operator",
        format!("{}::{}", spec.category, spec.name),
        "pipeline_runtime::operators",
        format!("dagpipe::{}::{}", spec.category, spec.name),
        format!("{} | {}", spec.role, spec.signature),
        format!(
            "{} {} {} {}",
            spec.category, spec.name, spec.role, spec.signature
        ),
    )
}

fn table_search_entry(tbl: reuse_io::CatalogTableSummary) -> (String, SearchResult) {
    build_search_entry(
        "table",
        table_display_name(&tbl),
        "project",
        format!("{}:{}", tbl.rel_path, tbl.line),
        format!(
            "@table:{} object={} module={} entries={}",
            tbl.raw_kind, tbl.object, tbl.module, tbl.entry_count
        ),
        format!(
            "{} {} {} {} {} {}",
            tbl.raw_kind, tbl.id, tbl.object, tbl.module, tbl.const_name, tbl.rel_path
        ),
    )
}

pub(crate) fn filter_catalog_index(
    index: reuse_io::CatalogIndex,
    query: &str,
) -> Vec<SearchResult> {
    let q = query.trim().to_ascii_lowercase();
    let mut results = Vec::new();
    let ops = pipeline_runtime::operators::BASE_OPERATORS.iter().copied();
    push_project_matches(&q, ops, &mut results, operator_search_entry);
    push_project_matches(&q, index.tables, &mut results, table_search_entry);
    push_project_matches(&q, index.chips, &mut results, |chip| {
        let hay = format!("{} {}", chip.chip_id, chip.rel_path);
        let loc = format!("{}:{}", chip.rel_path, chip.line);
        (
            hay,
            SearchResult {
                kind: "chip",
                name: chip.chip_id,
                source: "project",
                location: loc,
                detail: "annotated @chip".into(),
            },
        )
    });
    push_project_matches(&q, index.functions, &mut results, |func| {
        let hay = format!("{} {} {}", func.name, func.signature, func.rel_path);
        let loc = format!("{}:{}", func.rel_path, func.line);
        (
            hay,
            SearchResult {
                kind: "function",
                name: func.name,
                source: "project",
                location: loc,
                detail: func.signature,
            },
        )
    });
    results
}
