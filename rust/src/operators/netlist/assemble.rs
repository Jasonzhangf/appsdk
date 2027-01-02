use super::policy::{
    decide_exit_code, effective_enforce, should_fail_debt_gate, should_fail_strict,
    NETLIST_GENERATED_BY, NETLIST_SCHEMA,
};
use super::{chains, checks_scan, governance, ontology_checks, registry, NetlistOptions};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub(super) struct DebtScanResult {
    pub pure_files: Vec<String>,
    pub zero_branch_errors: Vec<Value>,
    pub shell_errors: Vec<Value>,
    pub sealed_errors: Vec<Value>,
    pub banned_errors: Vec<Value>,
    pub placeholder_errors: Vec<Value>,
}

pub(super) struct NetlistParts<'a> {
    pub root: &'a Path,
    pub files_len: usize,
    pub zero_debt: bool,
    pub tables: &'a Value,
    pub chip_registry: Vec<Value>,
    pub reuse_metrics: Value,
    pub circuits: Vec<Value>,
    pub sealed_refs: Vec<Value>,
    pub file_index: Value,
    pub topology_errors: Vec<Value>,
    pub registry_errors: Vec<Value>,
    pub reuse_errors: Vec<Value>,
    pub debt: DebtScanResult,
}

pub(super) fn collect_topology_errors(circuits: &mut [Value]) -> Vec<Value> {
    let mut errors = Vec::new();
    for c in circuits {
        errors.extend(chains::validate_topology(c));
    }
    errors
}

fn scan_zero_branch_if_enabled(
    root: &Path,
    files: &[PathBuf],
    gov: &governance::ProjectGovernance,
    opts: &NetlistOptions,
) -> (Vec<String>, Vec<Value>) {
    if !effective_enforce(gov.zero_debt, opts.enforce_zero_branch) {
        return (
            checks_scan::collect_circuit_pure_files(root, files),
            Vec::new(),
        );
    }
    let shell_set: BTreeSet<String> = gov.shell_files.iter().cloned().collect();
    checks_scan::scan_zero_branch_violations(
        root,
        files,
        gov.zero_debt,
        &gov.declared_dirs,
        &shell_set,
    )
}

fn scan_if(zd: bool, flag: bool, f: impl FnOnce() -> Vec<Value>) -> Vec<Value> {
    effective_enforce(zd, flag).then(f).unwrap_or_default()
}

pub(super) fn run_debt_scans(
    root: &Path,
    files: &[PathBuf],
    tables: &Value,
    gov: &governance::ProjectGovernance,
    opts: &NetlistOptions,
) -> DebtScanResult {
    let zd = gov.zero_debt;
    let (pure_files, zero_branch_errors) = scan_zero_branch_if_enabled(root, files, gov, opts);
    DebtScanResult {
        pure_files,
        zero_branch_errors,
        shell_errors: scan_if(zd, opts.enforce_shell_complexity, || {
            checks_scan::scan_shell_complexity(
                root,
                &gov.shell_files,
                gov.max_lines,
                gov.max_branches,
                gov.manifest_error.as_deref(),
            )
        }),
        sealed_errors: scan_if(zd, opts.enforce_sealed_ontology, || {
            ontology_checks::scan_sealed_ontology(root, files, tables)
        }),
        banned_errors: scan_if(zd, opts.enforce_banned_reimpl, || {
            ontology_checks::scan_banned_reimpl(root, files)
        }),
        placeholder_errors: scan_if(zd, opts.enforce_no_placeholder, || {
            ontology_checks::scan_placeholders(root, files)
        }),
    }
}

pub(super) fn build_netlist_summary(p: &NetlistParts<'_>) -> Value {
    let total_chips: usize = p
        .circuits
        .iter()
        .map(|c| c["chips"].as_array().map_or(0, Vec::len))
        .sum();
    let arr_len = |k: &str| p.tables[k].as_array().map_or(0, Vec::len);
    json!({
        "files_scanned": p.files_len,
        "circuits": p.circuits.len(),
        "chips": total_chips,
        "registered_chips": p.chip_registry.len(),
        "circuit_pure_files": p.debt.pure_files.len(),
        "objects": arr_len("objects"),
        "relations": arr_len("relations"),
        "transitions": arr_len("transitions"),
        "permissions": arr_len("permissions"),
        "sealed_refs": p.sealed_refs.len(),
        "indexed_files": p.file_index.as_object().map_or(0, serde_json::Map::len),
        "topology_errors": p.topology_errors.len(),
        "registry_errors": p.registry_errors.len(),
        "reuse_errors": p.reuse_errors.len(),
        "zero_branch_errors": p.debt.zero_branch_errors.len(),
        "shell_complexity_errors": p.debt.shell_errors.len(),
        "sealed_ontology_errors": p.debt.sealed_errors.len(),
        "banned_reimpl_errors": p.debt.banned_errors.len(),
        "placeholder_errors": p.debt.placeholder_errors.len(),
        "spec_warnings": 0,
    })
}

pub(super) fn compute_netlist_rc(opts: &NetlistOptions, p: &NetlistParts<'_>) -> i32 {
    let zd = p.zero_debt;
    let d = &p.debt;
    let has = |v: &[Value]| !v.is_empty();
    let debt_has = [
        (opts.enforce_zero_branch, has(&d.zero_branch_errors)),
        (opts.enforce_shell_complexity, has(&d.shell_errors)),
        (opts.enforce_sealed_ontology, has(&d.sealed_errors)),
        (opts.enforce_banned_reimpl, has(&d.banned_errors)),
        (opts.enforce_no_placeholder, has(&d.placeholder_errors)),
    ];
    let any_strict_err = has(&p.topology_errors) || debt_has.iter().any(|&(_, bad)| bad);
    decide_exit_code([
        should_fail_strict(opts.strict, any_strict_err),
        opts.require_registry && has(&p.registry_errors),
        opts.enforce_reuse && has(&p.reuse_errors),
        should_fail_debt_gate(debt_has[0].0, zd, debt_has[0].1),
        should_fail_debt_gate(debt_has[1].0, zd, debt_has[1].1),
        should_fail_debt_gate(debt_has[2].0, zd, debt_has[2].1),
        should_fail_debt_gate(debt_has[3].0, zd, debt_has[3].1),
        should_fail_debt_gate(debt_has[4].0, zd, debt_has[4].1),
    ])
}

pub(super) fn assemble_netlist_json(p: NetlistParts<'_>) -> Value {
    let summary = build_netlist_summary(&p);
    json!({
        "schema": NETLIST_SCHEMA,
        "generated_by": NETLIST_GENERATED_BY,
        "repo_root": p.root.to_string_lossy(),
        "zero_debt": p.zero_debt,
        "tables": p.tables,
        "chip_registry": p.chip_registry,
        "reuse_metrics": p.reuse_metrics,
        "circuit_pure_files": p.debt.pure_files,
        "circuits": p.circuits,
        "sealed_refs": p.sealed_refs,
        "file_index": p.file_index,
        "topology_errors": p.topology_errors,
        "registry_errors": p.registry_errors,
        "reuse_errors": p.reuse_errors,
        "zero_branch_errors": p.debt.zero_branch_errors,
        "shell_complexity_errors": p.debt.shell_errors,
        "sealed_ontology_errors": p.debt.sealed_errors,
        "banned_reimpl_errors": p.debt.banned_errors,
        "placeholder_errors": p.debt.placeholder_errors,
        "spec_warnings": [],
        "summary": summary,
    })
}

pub(super) fn build_netlist_parts<'a>(
    root: &'a Path,
    files: &[PathBuf],
    tables: &'a Value,
    opts: &NetlistOptions,
) -> NetlistParts<'a> {
    let gov = governance::load_project_governance(root);
    let (mut circuits, sealed_refs) = chains::extract_circuits_and_sealed(root, files);
    let topology_errors = collect_topology_errors(&mut circuits);
    let chip_registry =
        registry::normalize_chip_registry(tables.get("chips").and_then(Value::as_array));
    let (registry_errors, reuse_errors, reuse_metrics) =
        registry::compute_registry_and_reuse(&chip_registry, &circuits, opts.require_registry);
    let debt = run_debt_scans(root, files, tables, &gov, opts);
    let file_index = registry::build_file_index(&circuits, tables, &sealed_refs, &debt.pure_files);
    NetlistParts {
        root,
        files_len: files.len(),
        zero_debt: gov.zero_debt,
        tables,
        chip_registry,
        reuse_metrics,
        circuits,
        sealed_refs,
        file_index,
        topology_errors,
        registry_errors,
        reuse_errors,
        debt,
    }
}
