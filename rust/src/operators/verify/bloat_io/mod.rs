mod checks_toml;
mod config;
mod eval;
mod scanner;
mod table_rows;

pub(crate) use checks_toml::emit_shell_rules;

use super::bloat_policy::{evaluate_bloat, verdict_to_result};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct BloatFinding {
    pub code: String,
    pub location: String,
    pub detail: String,
}

#[derive(Clone, Debug)]
pub(crate) struct BloatReport {
    pub status: &'static str,
    pub findings_count: usize,
    pub warnings_count: usize,
    pub metrics: Value,
    pub findings: Vec<BloatFinding>,
    pub warnings: Vec<BloatFinding>,
}

impl BloatReport {
    fn not_configured() -> Self {
        Self {
            status: "not_configured",
            findings_count: 0,
            warnings_count: 0,
            metrics: json!({}),
            findings: Vec::new(),
            warnings: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct ShellEntry {
    pub path: String,
    pub max_loc: usize,
    pub allowed_effects: BTreeSet<String>,
}

#[derive(Clone, Debug)]
pub(super) struct BloatConfig {
    pub zero_debt: bool,
    pub shell_manifest_rel: String,
    pub shell_manifest_explicit: bool,
    pub file_limit_circuit_pure: usize,
    pub file_limit_table: usize,
    pub file_limit_shell: usize,
    pub file_limit_test_or_script: usize,
    pub max_prod_loc: Option<usize>,
    pub crate_prod_loc: BTreeMap<String, usize>,
    pub max_shell_ratio: Option<f64>,
    pub max_test_to_prod_ratio: Option<f64>,
    pub max_workspace_crates: Option<usize>,
    pub max_direct_dependencies: Option<usize>,
    pub forbidden_file_patterns: Vec<String>,
    pub forbidden_crates_or_paths: Vec<String>,
    pub forbidden_deps: Vec<String>,
    pub table_row_warn: usize,
    pub table_row_block: usize,
    pub legacy_baseline_prod_loc: Option<usize>,
    pub legacy_max_net_prod_loc: Option<isize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FileKind {
    Shell,
    Table,
    CircuitPure,
    TestOrScript,
}

#[derive(Clone, Debug)]
pub(super) struct WorkspaceMember {
    pub rel_path: String,
    pub dir_name: String,
    pub package_name: Option<String>,
    pub is_tool: bool,
}

#[derive(Default)]
pub(super) struct CheckFlags {
    pub zero_debt_baseline_or_waiver: bool,
    pub file_limit_exceeded: bool,
    pub budget_cap_exceeded: bool,
    pub shell_ratio_exceeded: bool,
    pub test_ratio_exceeded: bool,
    pub crate_or_dep_cap_exceeded: bool,
    pub forbidden_filename_pattern: bool,
    pub non_goal_hit: bool,
    pub shell_checks_scope_escape: bool,
    pub table_row_block_exceeded: bool,
    pub table_row_warn_exceeded: bool,
    pub legacy_ratchet_exceeded: bool,
}

impl CheckFlags {
    fn as_array(&self) -> [bool; 12] {
        [
            self.zero_debt_baseline_or_waiver,
            self.file_limit_exceeded,
            self.budget_cap_exceeded,
            self.shell_ratio_exceeded,
            self.test_ratio_exceeded,
            self.crate_or_dep_cap_exceeded,
            self.forbidden_filename_pattern,
            self.non_goal_hit,
            self.shell_checks_scope_escape,
            self.table_row_block_exceeded,
            self.table_row_warn_exceeded,
            self.legacy_ratchet_exceeded,
        ]
    }
}

pub(super) struct ScanAccum {
    pub prod_loc: usize,
    pub shell_prod_loc: usize,
    pub runtime_prod_loc: usize,
    pub test_loc: usize,
    pub crate_loc_accum: BTreeMap<String, usize>,
    pub prod_files_locs: Vec<(String, usize)>,
    pub non_goal_seen: BTreeSet<String>,
}

impl ScanAccum {
    fn new() -> Self {
        Self {
            prod_loc: 0,
            shell_prod_loc: 0,
            runtime_prod_loc: 0,
            test_loc: 0,
            crate_loc_accum: BTreeMap::new(),
            prod_files_locs: Vec::new(),
            non_goal_seen: BTreeSet::new(),
        }
    }
}

pub(crate) fn inspect_and_decide(root: &Path, config: &Value) -> Result<BloatReport, String> {
    let Some(cfg) = config::parse_bloat_config(config)? else {
        return Ok(BloatReport::not_configured());
    };
    let manifest =
        config::load_shell_manifest(root, &cfg.shell_manifest_rel, cfg.shell_manifest_explicit)?;
    let shell_map: BTreeMap<&str, &ShellEntry> =
        manifest.iter().map(|e| (e.path.as_str(), e)).collect();

    let mut flags = CheckFlags::default();
    let mut findings = Vec::new();
    let mut warnings = Vec::new();
    if cfg.zero_debt {
        eval::check_zero_debt_files(root, &mut flags, &mut findings);
    }

    let workspace_members = scanner::parse_workspace_members(root);
    let (direct_dep_count, mut all_deps) = scanner::collect_direct_deps(root);
    scanner::collect_workspace_member_deps(root, &workspace_members, &mut all_deps);

    let declared_dirs: Vec<String> = ["skeleton", "operators", "config"]
        .iter()
        .filter_map(|k| config::dir_prefix(config, k))
        .collect();
    let mut file_paths = Vec::new();
    scanner::walk_bloat_files(root, root, &mut file_paths);

    let mut accum = ScanAccum::new();
    for path in file_paths {
        eval::check_file_and_record(
            root,
            &path,
            &cfg,
            &shell_map,
            &declared_dirs,
            &workspace_members,
            &mut accum,
            &mut flags,
            &mut findings,
            &mut warnings,
        )?;
    }

    let runtime_prod_loc = if accum.runtime_prod_loc == 0 {
        accum.prod_loc
    } else {
        accum.runtime_prod_loc
    };
    eval::check_non_goals_crates_and_deps(
        &cfg,
        &workspace_members,
        &all_deps,
        &mut accum.non_goal_seen,
        &mut flags,
        &mut findings,
    );
    let ws_crate_count = workspace_members.len();
    let (shell_ratio, test_to_prod_ratio) = eval::check_caps_and_ratios(
        &cfg,
        &accum,
        runtime_prod_loc,
        ws_crate_count,
        direct_dep_count,
        &mut flags,
        &mut findings,
    );
    checks_toml::cross_check_nncode_checks(root, &manifest, &mut findings, &mut flags);

    let outcome = evaluate_bloat(flags.as_array())?;
    let detail = if outcome.is_ok {
        String::new()
    } else {
        let msgs: Vec<String> = findings
            .iter()
            .map(|f| format!("[{}] {}: {}", f.code, f.location, f.detail))
            .collect();
        format!(
            "bloat_status={} findings={} warnings={}; {}",
            outcome.status,
            findings.len(),
            warnings.len(),
            msgs.join(" || ")
        )
    };
    let status = verdict_to_result(outcome, detail)?;
    let metrics = json!({
        "zero_debt": cfg.zero_debt,
        "prod_loc": accum.prod_loc,
        "runtime_prod_loc": runtime_prod_loc,
        "shell_prod_loc": accum.shell_prod_loc,
        "test_loc": accum.test_loc,
        "shell_ratio": shell_ratio,
        "test_to_prod_ratio": test_to_prod_ratio,
        "workspace_crates": ws_crate_count,
        "direct_dependencies": direct_dep_count,
        "shell_manifest_entries": manifest.len(),
    });
    Ok(BloatReport {
        status,
        findings_count: findings.len(),
        warnings_count: warnings.len(),
        metrics,
        findings,
        warnings,
    })
}
