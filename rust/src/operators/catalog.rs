//! Zero-disk live catalog discovery and reuse baseline generator.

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
    const USAGE: &str =
        "USAGE: appsdk catalog search <query> [--project <dir>] [--json]\n       appsdk catalog baseline [project] [--write] [--json]";
    let subcommand = args.next().unwrap_or_else(|| fail(USAGE));
    type Action = fn(&mut Args);
    const ACTIONS: &[(&str, Action)] = &[("search", search_cli), ("baseline", baseline_cli)];
    let (_, run) = table_engine::find_rule(ACTIONS, |row| row.0 == subcommand)
        .unwrap_or_else(|e| fail(e))
        .unwrap_or_else(|| fail(USAGE));
    run(args)
}

pub(crate) fn search_catalog(project_root: &std::path::Path, query: &str) -> Vec<SearchResult> {
    let q = query.trim().to_ascii_lowercase();
    let mut results = Vec::new();

    // 1. Built-in pipeline_runtime operators (same SSOT as `appsdk dagpipe operators --query`)
    for spec in pipeline_runtime::operators::BASE_OPERATORS {
        let haystack = format!(
            "{} {} {} {}",
            spec.category, spec.name, spec.role, spec.signature
        )
        .to_ascii_lowercase();
        if q.is_empty() || haystack.contains(&q) {
            results.push(SearchResult {
                kind: "operator",
                name: format!("{}::{}", spec.category, spec.name),
                source: "pipeline_runtime::operators",
                location: format!("dagpipe::{}::{}", spec.category, spec.name),
                detail: format!("{} | {}", spec.role, spec.signature),
            });
        }
    }

    // 2. Live project scan (zero disk writes)
    let summary = reuse_io::scan_project(project_root);

    for tbl in summary.tables {
        let name = if !tbl.id.is_empty() {
            tbl.id.clone()
        } else if !tbl.const_name.is_empty() {
            tbl.const_name.clone()
        } else {
            format!("@table:{}", tbl.raw_kind)
        };
        let haystack = format!(
            "{} {} {} {} {} {}",
            tbl.raw_kind, tbl.id, tbl.object, tbl.module, tbl.const_name, tbl.rel_path
        )
        .to_ascii_lowercase();
        if q.is_empty() || haystack.contains(&q) {
            results.push(SearchResult {
                kind: "table",
                name,
                source: "project",
                location: format!("{}:{}", tbl.rel_path, tbl.line),
                detail: format!(
                    "@table:{} object={} module={} entries={}",
                    tbl.raw_kind,
                    tbl.object,
                    tbl.module,
                    tbl.entries.len()
                ),
            });
        }
    }

    for chip in summary.chips {
        let haystack = format!("{} {}", chip.chip_id, chip.rel_path).to_ascii_lowercase();
        if q.is_empty() || haystack.contains(&q) {
            results.push(SearchResult {
                kind: "chip",
                name: chip.chip_id,
                source: "project",
                location: format!("{}:{}", chip.rel_path, chip.line),
                detail: "annotated @chip".into(),
            });
        }
    }

    for func in summary.functions {
        let haystack =
            format!("{} {} {}", func.name, func.signature, func.rel_path).to_ascii_lowercase();
        if q.is_empty() || haystack.contains(&q) {
            results.push(SearchResult {
                kind: "function",
                name: func.name,
                source: "project",
                location: format!("{}:{}", func.rel_path, func.line),
                detail: func.signature,
            });
        }
    }

    results
}

fn search_cli(args: &mut Args) {
    const USAGE: &str = "USAGE: appsdk catalog search <query> [--project <dir>] [--json]";
    let mut query: Option<String> = None;
    let mut project = PathBuf::from(".");
    let mut as_json = false;
    let mut project_set = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--project" => {
                if project_set {
                    fail(USAGE);
                }
                project = PathBuf::from(args.next().unwrap_or_else(|| fail(USAGE)));
                project_set = true;
            }
            "--json" => as_json = true,
            value if value.starts_with('-') => fail(USAGE),
            value => {
                if query.is_some() {
                    fail(USAGE);
                }
                query = Some(value.to_string());
            }
        }
    }

    let query = query.unwrap_or_else(|| fail(USAGE));
    if query.trim().is_empty() {
        fail(USAGE);
    }
    let results = search_catalog(&project, &query);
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
    } else if results.is_empty() {
        println!("No catalog matches for '{query}'.");
    } else {
        for r in results {
            println!(
                "[{}] {} ({}) — {} | {}",
                r.kind, r.name, r.source, r.location, r.detail
            );
        }
    }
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
