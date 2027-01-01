mod assemble;
pub(crate) mod chains;
mod chains_parse;
pub(crate) mod checks;
mod checks_pure;
mod checks_scan;
pub(crate) mod governance;
pub(crate) mod ontology_checks;
pub(crate) mod policy;
pub(crate) mod registry;
mod reimpl_checks;
pub(crate) mod render;
pub(crate) mod scanner;
mod topology;

use super::facts::model::SourceFileFacts;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::iter::Peekable;
use std::path::{Path, PathBuf};
use std::vec::IntoIter;

#[derive(Debug, Clone, Default)]
pub(crate) struct NetlistOptions {
    pub root: PathBuf,
    pub include_tests: bool,
    pub strict: bool,
    pub require_registry: bool,
    pub enforce_reuse: bool,
    pub enforce_zero_branch: bool,
    pub enforce_shell_complexity: bool,
    pub enforce_sealed_ontology: bool,
    pub enforce_banned_reimpl: bool,
    pub out: Option<PathBuf>,
    pub netlist_path: Option<PathBuf>,
    pub view: String,
    pub object_filter: Option<String>,
    pub circuit_filter: Option<String>,
    pub json_output: bool,
}

/// Public CLI entry point for Wave 3 wiring (`appsdk netlist <subcommand> ...`).
pub(crate) fn netlist_cli(args: &mut Peekable<IntoIter<String>>) -> Result<i32, String> {
    let sub = args.next().unwrap_or_else(|| "build".to_string());
    if matches!(sub.as_str(), "--help" | "-h" | "help") {
        println!("USAGE: appsdk netlist <build|audit|table|render> [--root <dir>] [--strict] [--enforce-shell-complexity] [--enforce-sealed-ontology] [--enforce-banned-reimpl] [--enforce-zero-branch] [--enforce-reuse] [--require-registry] [--out <file>] [--json]");
        return Ok(0);
    }
    let opts = parse_options(args)?;
    match sub.as_str() {
        "build" | "audit" => {
            let (netlist, rc) = build_netlist_dir(&opts.root, &opts)?;
            let text = if opts.json_output || sub == "build" {
                serde_json::to_string_pretty(&netlist).map_err(|e| e.to_string())? + "\n"
            } else {
                render::format_schematic_table(&netlist)
            };
            write_output(&text, opts.out.as_deref())?;
            Ok(rc)
        }
        "table" => {
            let netlist = load_or_build(&opts)?;
            write_output(
                &render::format_schematic_table(&netlist),
                opts.out.as_deref(),
            )?;
            Ok(0)
        }
        "render" => {
            let netlist = load_or_build(&opts)?;
            let view = if opts.view.is_empty() {
                "all"
            } else {
                &opts.view
            };
            let text = render::render_views(
                &netlist,
                view,
                opts.object_filter.as_deref(),
                opts.circuit_filter.as_deref(),
            );
            write_output(&text, opts.out.as_deref())?;
            Ok(0)
        }
        other => Err(format!("NETLIST_UNKNOWN_SUBCOMMAND: {other}")),
    }
}

fn parse_options(args: &mut Peekable<IntoIter<String>>) -> Result<NetlistOptions, String> {
    let mut opts = NetlistOptions {
        root: PathBuf::from("."),
        view: "all".to_string(),
        ..Default::default()
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--root" | "--project" => {
                opts.root = PathBuf::from(args.next().ok_or("MISSING_ARG: --root")?);
            }
            "--out" => opts.out = Some(PathBuf::from(args.next().ok_or("MISSING_ARG: --out")?)),
            "--netlist" => {
                opts.netlist_path =
                    Some(PathBuf::from(args.next().ok_or("MISSING_ARG: --netlist")?));
            }
            "--view" => opts.view = args.next().ok_or("MISSING_ARG: --view")?,
            "--object" => opts.object_filter = Some(args.next().ok_or("MISSING_ARG: --object")?),
            "--circuit" => opts.circuit_filter = Some(args.next().ok_or("MISSING_ARG: --circuit")?),
            "--include-tests" => opts.include_tests = true,
            "--strict" => opts.strict = true,
            "--require-registry" => opts.require_registry = true,
            "--enforce-reuse" => opts.enforce_reuse = true,
            "--enforce-zero-branch" => opts.enforce_zero_branch = true,
            "--enforce-shell-complexity" => opts.enforce_shell_complexity = true,
            "--enforce-sealed-ontology" => opts.enforce_sealed_ontology = true,
            "--enforce-banned-reimpl" => opts.enforce_banned_reimpl = true,
            "--json" => opts.json_output = true,
            other => return Err(format!("NETLIST_UNKNOWN_FLAG: {other}")),
        }
    }
    Ok(opts)
}

fn load_or_build(opts: &NetlistOptions) -> Result<Value, String> {
    if let Some(p) = &opts.netlist_path {
        let raw = fs::read_to_string(p).map_err(|e| format!("NETLIST_READ_ERROR: {e}"))?;
        return serde_json::from_str(&raw).map_err(|e| format!("NETLIST_JSON_ERROR: {e}"));
    }
    Ok(build_netlist_dir(&opts.root, opts)?.0)
}

fn write_output(text: &str, out: Option<&Path>) -> Result<(), String> {
    if let Some(dest) = out {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(dest, text).map_err(|e| e.to_string())
    } else {
        print!("{text}");
        Ok(())
    }
}

/// Adapter for Wave 3 `facts::scan::scan_dir` integration.
pub(crate) fn build_netlist_from_facts(
    root: &Path,
    facts: &[SourceFileFacts],
    opts: &NetlistOptions,
) -> (Value, i32) {
    let tables = tables_from_facts(facts);
    let mut files: Vec<PathBuf> = facts.iter().map(|f| root.join(&f.path)).collect();
    files.sort();
    build_netlist_inner(root, &files, &tables, opts)
}

pub(crate) fn build_netlist_dir(
    root: &Path,
    opts: &NetlistOptions,
) -> Result<(Value, i32), String> {
    let abs_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let files = scanner::collect_source_files(&abs_root, opts.include_tests);
    let tables = json!(super::table::extract::extract_workspace_tables(&abs_root, &files).tables);
    Ok(build_netlist_inner(&abs_root, &files, &tables, opts))
}

fn build_netlist_inner(
    root: &Path,
    files: &[PathBuf],
    tables: &Value,
    opts: &NetlistOptions,
) -> (Value, i32) {
    let parts = assemble::build_netlist_parts(root, files, tables, opts);
    let rc = assemble::compute_netlist_rc(opts, &parts);
    (assemble::assemble_netlist_json(parts), rc)
}

fn tables_from_facts(facts: &[SourceFileFacts]) -> Value {
    let mut map: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for k in [
        "objects",
        "relations",
        "transitions",
        "permissions",
        "protocols",
        "routes",
        "decisions",
        "events",
        "chips",
    ] {
        map.insert(k, Vec::new());
    }
    for f in facts {
        for t in &f.tables {
            if let Some(bucket) = map.get_mut(t.kind.as_str()) {
                bucket.push(json!({
                    "name": t.id.clone().or_else(|| t.object.clone()).unwrap_or_else(|| format!("{}@{}:{}", t.kind, f.path, t.line)),
                    "Object": t.object.clone().unwrap_or_default(),
                    "Source": format!("{}:{}", f.path, t.line),
                    "file": f.path,
                    "line": t.line,
                }));
            }
        }
    }
    json!(map)
}
