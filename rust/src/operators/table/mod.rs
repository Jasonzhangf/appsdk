pub(crate) mod audit;
pub(crate) mod extract;
mod extract_rows;
pub(crate) mod markdown;
pub(crate) mod policy;
pub(crate) mod standard;
pub(crate) mod standard_rust;

use policy::decide_strict_exit;
use serde_json::{json, Value};
use std::iter::Peekable;
use std::path::{Path, PathBuf};
use std::vec::IntoIter;

fn run_extract_cmd(root: &Path, opts: &TableArgs) -> i32 {
    let subpaths = split_paths(&opts.paths);
    let files = extract::iter_code_files(root, subpaths.as_deref());
    let ext = extract::extract_workspace_tables(root, &files);
    let ok = ext.parse_errors.is_empty();
    let payload = json!({
        "ok": ok,
        "root": root.to_string_lossy(),
        "parseErrors": ext.parse_errors,
        "tables": ext.tables,
    });
    print_json_or_summary(&payload, opts.json, "extract");
    decide_strict_exit(opts.strict, ok)
}

fn run_context_cmd(root: &Path, opts: &TableArgs) -> Result<i32, String> {
    if opts.touch.is_empty() {
        return Err("MISSING_ARG: --touch".to_string());
    }
    let files = extract::iter_code_files(root, None);
    let ext = extract::extract_workspace_tables(root, &files);
    let matched = audit::filter_tables(&ext.tables, &opts.touch, "", "", "");
    print_json_or_summary(
        &json!({"ok": true, "touch": opts.touch, "tables": matched}),
        opts.json,
        "context",
    );
    Ok(0)
}

fn run_query_cmd(root: &Path, opts: &TableArgs) -> i32 {
    let files = extract::iter_code_files(root, None);
    let ext = extract::extract_workspace_tables(root, &files);
    let matched = audit::filter_tables(
        &ext.tables,
        &opts.object,
        &opts.module,
        &opts.kind,
        &opts.op,
    );
    print_json_or_summary(&json!({"ok": true, "tables": matched}), opts.json, "query");
    0
}

fn run_dag_cmd(root: &Path, opts: &TableArgs) -> i32 {
    let files = extract::iter_code_files(root, None);
    let ext = extract::extract_workspace_tables(root, &files);
    let view = if opts.view.is_empty() {
        "all"
    } else {
        &opts.view
    };
    print!("{}", audit::render_dag(&ext.tables, view, &opts.object));
    0
}

fn run_check_or_audit(sub: &str, root: &Path, opts: &TableArgs) -> i32 {
    if sub == "check-standard" {
        let subpaths = split_paths(&opts.paths);
        let report = standard::run_check_standard(root, subpaths.as_deref());
        print_standard(&report, opts.json);
        return decide_strict_exit(opts.strict, report["ok"].as_bool() == Some(true));
    }
    let report = audit::run_audit(root, opts.check_code);
    print_json_or_summary(&report, opts.json, "audit");
    decide_strict_exit(opts.strict, report["ok"].as_bool() == Some(true))
}

type TableAction = fn(&str, &Path, &TableArgs) -> Result<i32, String>;

// @table:protocols id=table.subcommands hit=unique
const ACTIONS: &[(&str, TableAction)] = &[
    ("check-standard", |s, r, o| Ok(run_check_or_audit(s, r, o))),
    ("audit", |s, r, o| Ok(run_check_or_audit(s, r, o))),
    ("extract", |_, r, o| Ok(run_extract_cmd(r, o))),
    ("status", run_status_cmd),
    ("context", |_, r, o| run_context_cmd(r, o)),
    ("query", |_, r, o| Ok(run_query_cmd(r, o))),
    ("dag", |_, r, o| Ok(run_dag_cmd(r, o))),
    ("init", |_, r, o| {
        print_json(&audit::run_init(r, o.force)?).map(|_| 0)
    }),
    ("discover", run_discover_cmd),
    ("stamp", |_, r, o| {
        print_json(&audit::run_stamp(r, &o.files)?).map(|_| 0)
    }),
];

fn run_status_cmd(_: &str, root: &Path, opts: &TableArgs) -> Result<i32, String> {
    let statuses = markdown::compute_statuses(root);
    let payload = json!({"ok": true, "root": root.to_string_lossy(), "statuses": statuses});
    print_json_or_summary(&payload, opts.json, "status");
    Ok(0)
}

fn run_discover_cmd(_: &str, root: &Path, opts: &TableArgs) -> Result<i32, String> {
    let subpaths = split_paths(&opts.paths);
    print_json_or_summary(
        &audit::run_discover(root, subpaths.as_deref()),
        opts.json,
        "discover",
    );
    Ok(0)
}

const CLI_SPEC: crate::config::ontology::DomainCliSpec<'static, TableAction> =
    crate::config::ontology::DomainCliSpec {
        from: "Project",
        relation: "governs_tables",
        object: "Table",
        rows: ACTIONS,
        default_sub: "status",
        usage: "USAGE: appsdk table <check-standard|extract|audit|status|context|query|dag|init|discover|stamp> [--root <dir>] [--strict] [--json]",
        err_prefix: "TABLE_UNKNOWN_SUBCOMMAND",
    };

/// Public CLI entry point for Wave 3 wiring (`appsdk table <subcommand> ...`).
pub(crate) fn table_cli(args: &mut Peekable<IntoIter<String>>) -> Result<i32, String> {
    crate::config::ontology::run_domain_cli(CLI_SPEC, args, |sub, action, rest| {
        let opts = parse_args(rest)?;
        let root = opts
            .root
            .canonicalize()
            .unwrap_or_else(|_| opts.root.clone());
        action(sub, &root, &opts)
    })
}

#[derive(Default)]
struct TableArgs {
    root: PathBuf,
    paths: String,
    touch: String,
    object: String,
    module: String,
    kind: String,
    op: String,
    view: String,
    strict: bool,
    json: bool,
    check_code: bool,
    force: bool,
    files: Vec<String>,
}

fn parse_args(args: &mut Peekable<IntoIter<String>>) -> Result<TableArgs, String> {
    let mut o = TableArgs {
        root: PathBuf::from("."),
        view: "all".to_string(),
        ..Default::default()
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--root" => o.root = PathBuf::from(args.next().ok_or("MISSING_ARG: --root")?),
            "--paths" => o.paths = args.next().ok_or("MISSING_ARG: --paths")?,
            "--touch" => o.touch = args.next().ok_or("MISSING_ARG: --touch")?,
            "--object" => o.object = args.next().ok_or("MISSING_ARG: --object")?,
            "--module" => o.module = args.next().ok_or("MISSING_ARG: --module")?,
            "--kind" => o.kind = args.next().ok_or("MISSING_ARG: --kind")?,
            "--op" => o.op = args.next().ok_or("MISSING_ARG: --op")?,
            "--view" => o.view = args.next().ok_or("MISSING_ARG: --view")?,
            "--from" | "--to" => {
                let _ = args.next();
            }
            "--strict" => o.strict = true,
            "--json" => o.json = true,
            "--live" | "--write" | "--write-draft" => {}
            "--check-code" => o.check_code = true,
            "--force" => o.force = true,
            other if !other.starts_with('-') => o.files.push(other.to_string()),
            other => return Err(format!("TABLE_UNKNOWN_FLAG: {other}")),
        }
    }
    Ok(o)
}

fn split_paths(raw: &str) -> Option<Vec<String>> {
    let items: Vec<String> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if items.is_empty() {
        None
    } else {
        Some(items)
    }
}

fn print_json(val: &Value) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string_pretty(val).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn print_json_or_summary(val: &Value, json_mode: bool, label: &str) {
    if json_mode {
        if let Ok(s) = serde_json::to_string_pretty(val) {
            println!("{s}");
        }
    } else {
        println!("table {label}: ok={}", val["ok"].as_bool().unwrap_or(false));
    }
}

fn print_standard(report: &Value, json_mode: bool) {
    if json_mode {
        if let Ok(s) = serde_json::to_string_pretty(report) {
            println!("{s}");
        }
        return;
    }
    let ok = report["ok"].as_bool().unwrap_or(false);
    println!(
        "Table Standard v1 Check: {}",
        if ok { "PASS" } else { "FINDINGS" }
    );
    println!(
        "Root: {} | Files: {} | @table tags: {} | Findings: {}",
        report["root"].as_str().unwrap_or(""),
        report["scanned_files"],
        report["table_tags"],
        report["total_findings"]
    );
    if let Some(counts) = report["counts"].as_object() {
        for (code, count) in counts {
            println!("  - {code}: {count}");
        }
    }
}
