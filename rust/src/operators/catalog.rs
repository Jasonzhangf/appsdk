//! Zero-disk live catalog discovery and reuse baseline generator.

use super::catalog_docs::{chip_doc_cli, operator_doc_cli};
use super::catalog_query::{filter_catalog_index, SearchResult};
use crate::config::Args;
use crate::operators::verify::reuse_io;
use crate::skeleton::{atomic_write_json, fail};
use serde_json::json;
use std::path::PathBuf;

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

pub(crate) fn search_catalog(project_root: &std::path::Path, query: &str) -> Vec<SearchResult> {
    filter_catalog_index(reuse_io::scan_catalog_symbols(project_root), query)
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
