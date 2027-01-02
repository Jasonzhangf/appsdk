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

use serde_json::{json, Value};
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
    pub enforce_no_placeholder: bool,
    pub out: Option<PathBuf>,
    pub netlist_path: Option<PathBuf>,
    pub view: String,
    pub object_filter: Option<String>,
    pub circuit_filter: Option<String>,
    pub json_output: bool,
}

type NetlistAction = fn(&str, &NetlistOptions) -> Result<i32, String>;

// @table:protocols id=netlist.subcommands hit=unique
const ACTIONS: &[(&str, NetlistAction)] = &[
    ("build", run_build_or_audit),
    ("audit", run_build_or_audit),
    ("table", run_table_view),
    ("render", run_render_view),
];

fn run_build_or_audit(sub: &str, opts: &NetlistOptions) -> Result<i32, String> {
    let (netlist, rc) = build_netlist_dir(&opts.root, opts)?;
    let text = if opts.json_output || sub == "build" {
        serde_json::to_string_pretty(&netlist).map_err(|e| e.to_string())? + "\n"
    } else {
        render::format_schematic_table(&netlist)
    };
    write_output(&text, opts.out.as_deref())?;
    Ok(rc)
}

fn run_table_view(_: &str, opts: &NetlistOptions) -> Result<i32, String> {
    let netlist = load_or_build(opts)?;
    write_output(
        &render::format_schematic_table(&netlist),
        opts.out.as_deref(),
    )?;
    Ok(0)
}

fn run_render_view(_: &str, opts: &NetlistOptions) -> Result<i32, String> {
    let netlist = load_or_build(opts)?;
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

const CLI_SPEC: crate::config::ontology::DomainCliSpec<'static, NetlistAction> =
    crate::config::ontology::DomainCliSpec {
        from: "Project",
        relation: "audits_netlist",
        object: "Netlist",
        rows: ACTIONS,
        default_sub: "build",
        usage: "USAGE: appsdk netlist <build|audit|table|render> [--root <dir>] [--strict] [--enforce-shell-complexity] [--enforce-sealed-ontology] [--enforce-banned-reimpl] [--enforce-no-placeholder] [--enforce-zero-branch] [--enforce-reuse] [--require-registry] [--out <file>] [--json]",
        err_prefix: "NETLIST_UNKNOWN_SUBCOMMAND",
    };

/// Public CLI entry point for Wave 3 wiring (`appsdk netlist <subcommand> ...`).
pub(crate) fn netlist_cli(args: &mut Peekable<IntoIter<String>>) -> Result<i32, String> {
    crate::config::ontology::run_domain_cli(CLI_SPEC, args, |sub, action, rest| {
        action(sub, &parse_options(rest)?)
    })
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
            "--enforce-no-placeholder" => opts.enforce_no_placeholder = true,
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
