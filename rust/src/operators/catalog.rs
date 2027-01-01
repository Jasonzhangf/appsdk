//! Zero-disk live catalog discovery and reuse baseline generator.

use super::catalog_docs::{chip_doc_cli, operator_doc_cli};
use crate::config::Args;
use crate::operators::verify::reuse_io;
use crate::skeleton::{atomic_write_json, fail};
use serde::Serialize;
use serde_json::json;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct SearchResult {
    pub kind: &'static str,
    pub name: String,
    pub source: &'static str,
    pub location: String,
    pub detail: String,
}

pub(crate) fn catalog_cli(args: &mut Args) {
    const USAGE: &str = "USAGE: appsdk catalog search <query> [--project <dir>] [--json]\n       appsdk catalog baseline [project] [--write] [--json]\n       appsdk catalog chip [graph] [step] [--refs <dir>]\n       appsdk catalog operator [category] [name] [--full] [--search <kw>] [--refs <dir>]";
    let subcommand = args.next().unwrap_or_else(|| fail(USAGE));
    type Action = fn(&mut Args);
    const ACTIONS: &[(&str, Action)] = &[
        ("search", search_cli),
        ("baseline", baseline_cli),
        ("chip", chip_doc_cli),
        ("operator", operator_doc_cli),
    ];
    let (_, run) = table_engine::find_rule(ACTIONS, |row| row.0 == subcommand)
        .unwrap_or_else(|e| fail(e))
        .unwrap_or_else(|| fail(USAGE));
    run(args)
}

fn matches_query(q: &str, haystack: &str) -> bool {
    q.is_empty() || haystack.to_ascii_lowercase().contains(q)
}

fn push_matching<T>(
    q: &str,
    items: impl IntoIterator<Item = T>,
    results: &mut Vec<SearchResult>,
    to_entry: impl Fn(T) -> (String, SearchResult),
) {
    for item in items {
        let (haystack, entry) = to_entry(item);
        if matches_query(q, &haystack) {
            results.push(entry);
        }
    }
}

fn table_display_name(tbl: &reuse_io::CatalogTableSummary) -> String {
    if !tbl.id.is_empty() {
        tbl.id.clone()
    } else if !tbl.const_name.is_empty() {
        tbl.const_name.clone()
    } else {
        format!("@table:{}", tbl.raw_kind)
    }
}

fn push_operator_matches(q: &str, results: &mut Vec<SearchResult>) {
    push_matching(
        q,
        pipeline_runtime::operators::BASE_OPERATORS.iter().copied(),
        results,
        |spec| {
            let haystack = format!(
                "{} {} {} {}",
                spec.category, spec.name, spec.role, spec.signature
            );
            let entry = SearchResult {
                kind: "operator",
                name: format!("{}::{}", spec.category, spec.name),
                source: "pipeline_runtime::operators",
                location: format!("dagpipe::{}::{}", spec.category, spec.name),
                detail: format!("{} | {}", spec.role, spec.signature),
            };
            (haystack, entry)
        },
    );
}

fn push_table_matches(
    q: &str,
    tables: Vec<reuse_io::CatalogTableSummary>,
    results: &mut Vec<SearchResult>,
) {
    push_matching(q, tables, results, |tbl| {
        let haystack = format!(
            "{} {} {} {} {} {}",
            tbl.raw_kind, tbl.id, tbl.object, tbl.module, tbl.const_name, tbl.rel_path
        );
        let entry = SearchResult {
            kind: "table",
            name: table_display_name(&tbl),
            source: "project",
            location: format!("{}:{}", tbl.rel_path, tbl.line),
            detail: format!(
                "@table:{} object={} module={} entries={}",
                tbl.raw_kind, tbl.object, tbl.module, tbl.entry_count
            ),
        };
        (haystack, entry)
    });
}

fn push_project_match(
    q: &str,
    kind: &'static str,
    name: String,
    rel_path: &str,
    line: usize,
    detail: String,
    extra: &str,
    results: &mut Vec<SearchResult>,
) {
    let haystack = format!("{name} {extra} {rel_path}");
    if matches_query(q, &haystack) {
        results.push(SearchResult {
            kind,
            name,
            source: "project",
            location: format!("{rel_path}:{line}"),
            detail,
        });
    }
}

fn push_chip_matches(
    q: &str,
    chips: Vec<reuse_io::ParsedChipTag>,
    results: &mut Vec<SearchResult>,
) {
    for chip in chips {
        push_project_match(
            q,
            "chip",
            chip.chip_id,
            &chip.rel_path,
            chip.line,
            "annotated @chip".into(),
            "",
            results,
        );
    }
}

fn push_function_matches(
    q: &str,
    functions: Vec<reuse_io::CatalogFunction>,
    results: &mut Vec<SearchResult>,
) {
    for func in functions {
        let extra = func.signature.clone();
        push_project_match(
            q,
            "function",
            func.name,
            &func.rel_path,
            func.line,
            func.signature,
            &extra,
            results,
        );
    }
}

pub(crate) fn search_catalog(project_root: &std::path::Path, query: &str) -> Vec<SearchResult> {
    let q = query.trim().to_ascii_lowercase();
    let mut results = Vec::new();
    push_operator_matches(&q, &mut results);
    let index = reuse_io::scan_catalog_symbols(project_root);
    push_table_matches(&q, index.tables, &mut results);
    push_chip_matches(&q, index.chips, &mut results);
    push_function_matches(&q, index.functions, &mut results);
    results
}

fn parse_search_args(args: &mut Args, usage: &str) -> (String, PathBuf, bool) {
    let mut query: Option<String> = None;
    let mut project: Option<PathBuf> = None;
    let mut as_json = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--project" => {
                if project.is_some() {
                    fail(usage);
                }
                project = Some(PathBuf::from(args.next().unwrap_or_else(|| fail(usage))));
            }
            "--json" => as_json = true,
            value if value.starts_with('-') => fail(usage),
            value => {
                if query.is_some() {
                    fail(usage);
                }
                query = Some(value.to_string());
            }
        }
    }
    let query = query
        .filter(|q| !q.trim().is_empty())
        .unwrap_or_else(|| fail(usage));
    (
        query,
        project.unwrap_or_else(|| PathBuf::from(".")),
        as_json,
    )
}

fn print_search_results(
    query: &str,
    project: &std::path::Path,
    as_json: bool,
    results: Vec<SearchResult>,
) {
    if as_json {
        println!(
            "{}",
            json!({
                "query": query,
                "project": project,
                "disk_writes": false,
                "count": results.len(),
                "results": results,
            })
        );
        return;
    }
    if results.is_empty() {
        println!("No catalog matches for '{query}'.");
        return;
    }
    for r in results {
        println!(
            "[{}] {} ({}) — {} | {}",
            r.kind, r.name, r.source, r.location, r.detail
        );
    }
}

fn search_cli(args: &mut Args) {
    const USAGE: &str = "USAGE: appsdk catalog search <query> [--project <dir>] [--json]";
    let (query, project, as_json) = parse_search_args(args, USAGE);
    let results = search_catalog(&project, &query);
    print_search_results(&query, &project, as_json, results);
}

fn baseline_cli(args: &mut Args) {
    const USAGE: &str = "USAGE: appsdk catalog baseline [project] [--write] [--json]";
    let mut project: Option<PathBuf> = None;
    let mut write = false;
    let mut _as_json = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--write" => write = true,
            "--json" => _as_json = true,
            value if value.starts_with('-') => fail(USAGE),
            value => {
                if project.is_some() {
                    fail(USAGE);
                }
                project = Some(PathBuf::from(value));
            }
        }
    }

    let root = project.unwrap_or_else(|| PathBuf::from("."));
    let baseline = reuse_io::compute_baseline(&root);
    let payload = serde_json::to_value(&baseline).unwrap_or_else(|e| fail(e.to_string()));
    if write {
        let out_path = root.join(reuse_io::BASELINE_REL_PATH);
        atomic_write_json(&out_path, &payload, "CATALOG_BASELINE_WRITE_FAILED");
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&payload).unwrap_or_else(|e| fail(e.to_string()))
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn search_catalog_finds_builtin_and_project_entries_without_writing_files() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("appsdk-catalog-test-{nonce}"));
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("src/lib.rs"),
            concat!(
                "// @",
                "chip:circuit-pure\n// @",
                "table:decisions id=alpha.lookup hit=unique\nconst ALPHA: &[(&str, bool)] = &[(\"a\", false)];\npub fn alpha_helper() -> bool { true }\n"
            ),
        )
        .unwrap();

        let before: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        let project_hits = search_catalog(&dir, "alpha");
        let after: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(before, after, "catalog search must never write files");
        assert!(project_hits
            .iter()
            .any(|r| r.kind == "table" && r.name == "alpha.lookup"));
        assert!(project_hits
            .iter()
            .any(|r| r.kind == "function" && r.name == "alpha_helper"));

        let builtin_hits = search_catalog(&dir, "pla_unique");
        assert!(builtin_hits
            .iter()
            .any(|r| r.kind == "operator" && r.source == "pipeline_runtime::operators"));

        let _ = fs::remove_dir_all(&dir);
    }
}
