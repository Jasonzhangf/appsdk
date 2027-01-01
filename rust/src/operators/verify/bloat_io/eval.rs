use super::{
    scanner, table_rows, BloatConfig, BloatFinding, CheckFlags, FileKind, ScanAccum, ShellEntry,
    WorkspaceMember,
};
use crate::operators::verify::reuse_io::{BASELINE_REL_PATH, WAIVERS_REL_PATH};
use pipeline_runtime::operators::lut;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

// @table:protocols id=verify.bloat_file_roles direction=internal object=BloatGate module=verify
const FILE_ROLE_LIMIT_KEYS: &[(FileKind, fn(&BloatConfig) -> usize)] = &[
    (FileKind::Shell, |c| c.file_limit_shell),
    (FileKind::Table, |c| c.file_limit_table),
    (FileKind::CircuitPure, |c| c.file_limit_circuit_pure),
    (FileKind::TestOrScript, |c| c.file_limit_test_or_script),
];

fn tier_limit_for(kind: FileKind, cfg: &BloatConfig) -> Result<usize, String> {
    lut::lookup_value(FILE_ROLE_LIMIT_KEYS, &kind)
        .map_err(str::to_string)?
        .map(|getter| getter(cfg))
        .ok_or_else(|| "BLOAT_FILE_ROLE_UNDEFINED".to_string())
}

pub(super) fn push_finding(
    findings: &mut Vec<BloatFinding>,
    code: &str,
    location: String,
    detail: String,
) {
    findings.push(BloatFinding {
        code: code.into(),
        location,
        detail,
    });
}

pub(super) fn check_zero_debt_files(
    root: &Path,
    flags: &mut CheckFlags,
    findings: &mut Vec<BloatFinding>,
) {
    for (rel, label) in [
        (BASELINE_REL_PATH, "reuse baseline file"),
        (WAIVERS_REL_PATH, "reuse waivers file"),
    ] {
        if root.join(rel).exists() {
            flags.zero_debt_baseline_or_waiver = true;
            push_finding(
                findings,
                "BLOAT_ZERO_DEBT_BASELINE_OR_WAIVER",
                rel.into(),
                format!("{label} is forbidden when zero_debt=true"),
            );
        }
    }
}

pub(super) fn check_file_and_record(
    root: &Path,
    path: &Path,
    cfg: &BloatConfig,
    shell_map: &BTreeMap<&str, &ShellEntry>,
    declared_dirs: &[String],
    workspace_members: &[WorkspaceMember],
    accum: &mut ScanAccum,
    flags: &mut CheckFlags,
    findings: &mut Vec<BloatFinding>,
    warnings: &mut Vec<BloatFinding>,
) -> Result<(), String> {
    let Ok(text) = fs::read_to_string(path) else {
        return Ok(());
    };
    let rel = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let loc = text.lines().count();
    let inline_waiver_tag = concat!("@reuse:", "waiver");

    if cfg.zero_debt
        && !rel.starts_with("docs/")
        && text.to_ascii_lowercase().contains(inline_waiver_tag)
    {
        flags.zero_debt_baseline_or_waiver = true;
        push_finding(
            findings,
            "BLOAT_ZERO_DEBT_BASELINE_OR_WAIVER",
            rel.clone(),
            "inline reuse waiver tag is forbidden when zero_debt=true".into(),
        );
    }

    for pattern in &cfg.forbidden_file_patterns {
        if scanner::glob_match(pattern, file_name) {
            flags.forbidden_filename_pattern = true;
            push_finding(
                findings,
                "BLOAT_FORBIDDEN_FILENAME_PATTERN",
                rel.clone(),
                format!("filename '{file_name}' matches forbidden pattern '{pattern}'"),
            );
        }
    }

    for ng in &cfg.forbidden_crates_or_paths {
        if scanner::path_matches_non_goal(ng, &rel)
            && accum.non_goal_seen.insert(format!("path:{ng}:{rel}"))
        {
            flags.non_goal_hit = true;
            push_finding(
                findings,
                "BLOAT_NON_GOAL_HIT",
                rel.clone(),
                format!("path matches forbidden non-goal '{ng}'"),
            );
        }
    }

    let shell_entry = shell_map.get(rel.as_str()).copied();
    let kind = scanner::classify_file(shell_entry.is_some(), &rel, &text);
    let tier_limit = tier_limit_for(kind, cfg)?;
    if loc > tier_limit {
        flags.file_limit_exceeded = true;
        push_finding(
            findings,
            "BLOAT_FILE_LIMIT_EXCEEDED",
            rel.clone(),
            format!("{kind:?} file has {loc} LOC, limit is {tier_limit}"),
        );
    }
    if let Some(entry) = shell_entry {
        if loc > entry.max_loc {
            flags.file_limit_exceeded = true;
            push_finding(
                findings,
                "BLOAT_FILE_LIMIT_EXCEEDED",
                rel.clone(),
                format!(
                    "shell manifest file has {loc} LOC, manifest max_loc is {}",
                    entry.max_loc
                ),
            );
        }
    }

    if kind == FileKind::TestOrScript {
        accum.test_loc += loc;
        return Ok(());
    }

    accum.prod_loc += loc;
    if kind == FileKind::Shell {
        accum.shell_prod_loc += loc;
    }
    let in_declared = declared_dirs
        .iter()
        .any(|d| rel == *d || rel.starts_with(&format!("{d}/")));
    let in_non_tool_ws = workspace_members
        .iter()
        .any(|m| !m.is_tool && rel.starts_with(&format!("{}/", m.rel_path)));
    if in_declared || in_non_tool_ws {
        accum.runtime_prod_loc += loc;
    }
    for m in workspace_members {
        if rel.starts_with(&format!("{}/", m.rel_path)) {
            *accum.crate_loc_accum.entry(m.dir_name.clone()).or_insert(0) += loc;
            if m.rel_path != m.dir_name {
                *accum.crate_loc_accum.entry(m.rel_path.clone()).or_insert(0) += loc;
            }
        }
    }
    accum.prod_files_locs.push((rel.clone(), loc));

    let is_rust = rel.ends_with(".rs");
    for (_line, loc_ref, row_count) in table_rows::scan_table_row_counts(&rel, &text, is_rust) {
        if row_count > cfg.table_row_block {
            flags.table_row_block_exceeded = true;
            push_finding(
                findings,
                "BLOAT_TABLE_ROW_LIMIT_EXCEEDED",
                loc_ref,
                format!(
                    "table has {row_count} rows, block limit is {}",
                    cfg.table_row_block
                ),
            );
        } else if row_count > cfg.table_row_warn {
            flags.table_row_warn_exceeded = true;
            push_finding(
                warnings,
                "BLOAT_TABLE_ROW_WARN",
                loc_ref,
                format!(
                    "table has {row_count} rows, warn threshold is {}",
                    cfg.table_row_warn
                ),
            );
        }
    }
    Ok(())
}

pub(super) fn check_non_goals_crates_and_deps(
    cfg: &BloatConfig,
    workspace_members: &[WorkspaceMember],
    all_deps: &BTreeSet<String>,
    non_goal_seen: &mut BTreeSet<String>,
    flags: &mut CheckFlags,
    findings: &mut Vec<BloatFinding>,
) {
    for ng in &cfg.forbidden_crates_or_paths {
        for m in workspace_members {
            let pkg = m.package_name.as_deref().unwrap_or("");
            let matched = scanner::path_matches_non_goal(ng, &m.rel_path)
                || scanner::name_matches_non_goal(ng, &m.dir_name)
                || (!pkg.is_empty() && scanner::name_matches_non_goal(ng, pkg));
            if matched && non_goal_seen.insert(format!("crate:{ng}:{}", m.rel_path)) {
                flags.non_goal_hit = true;
                push_finding(
                    findings,
                    "BLOAT_NON_GOAL_HIT",
                    m.rel_path.clone(),
                    format!("workspace crate matches forbidden non-goal '{ng}'"),
                );
            }
        }
    }
    for dep_ng in &cfg.forbidden_deps {
        let lower_ng = dep_ng.to_ascii_lowercase();
        for dep in all_deps {
            if dep.to_ascii_lowercase() == lower_ng {
                flags.non_goal_hit = true;
                push_finding(
                    findings,
                    "BLOAT_NON_GOAL_HIT",
                    "Cargo.toml/package.json".into(),
                    format!("dependency '{dep}' matches forbidden non-goal '{dep_ng}'"),
                );
            }
        }
    }
}

pub(super) fn check_caps_and_ratios(
    cfg: &BloatConfig,
    accum: &ScanAccum,
    runtime_prod_loc: usize,
    ws_crate_count: usize,
    direct_dep_count: usize,
    flags: &mut CheckFlags,
    findings: &mut Vec<BloatFinding>,
) -> (f64, f64) {
    if let Some(max_prod) = cfg.max_prod_loc {
        if accum.prod_loc > max_prod {
            flags.budget_cap_exceeded = true;
            push_finding(
                findings,
                "BLOAT_BUDGET_CAP_EXCEEDED",
                ".appsdk/project.json".into(),
                format!(
                    "prod_loc={} exceeds max_prod_loc={max_prod}",
                    accum.prod_loc
                ),
            );
        }
    }
    for (crate_key, limit) in &cfg.crate_prod_loc {
        let actual = accum
            .crate_loc_accum
            .get(crate_key)
            .copied()
            .unwrap_or_else(|| {
                accum
                    .prod_files_locs
                    .iter()
                    .filter(|(rel, _)| {
                        rel.starts_with(&format!("{crate_key}/"))
                            || rel.starts_with(&format!("crates/{crate_key}/"))
                    })
                    .map(|(_, loc)| *loc)
                    .sum()
            });
        if actual > *limit {
            flags.budget_cap_exceeded = true;
            push_finding(
                findings,
                "BLOAT_BUDGET_CAP_EXCEEDED",
                crate_key.clone(),
                format!("crate '{crate_key}' has {actual} prod LOC, limit is {limit}"),
            );
        }
    }

    let shell_ratio = if runtime_prod_loc > 0 {
        accum.shell_prod_loc as f64 / runtime_prod_loc as f64
    } else {
        0.0
    };
    if let Some(max_sr) = cfg.max_shell_ratio {
        if runtime_prod_loc > 0 && shell_ratio > max_sr + 1e-12 {
            flags.shell_ratio_exceeded = true;
            push_finding(
                findings,
                "BLOAT_SHELL_RATIO_EXCEEDED",
                cfg.shell_manifest_rel.clone(),
                format!(
                    "shell_ratio={shell_ratio:.4} ({}/{runtime_prod_loc}) exceeds max_shell_ratio={max_sr:.4}",
                    accum.shell_prod_loc
                ),
            );
        }
    }

    let test_to_prod_ratio = if accum.prod_loc > 0 {
        accum.test_loc as f64 / accum.prod_loc as f64
    } else {
        0.0
    };
    if let Some(max_tr) = cfg.max_test_to_prod_ratio {
        if accum.prod_loc > 0 && test_to_prod_ratio > max_tr + 1e-12 {
            flags.test_ratio_exceeded = true;
            push_finding(
                findings,
                "BLOAT_TEST_RATIO_EXCEEDED",
                ".appsdk/project.json".into(),
                format!(
                    "test_to_prod_ratio={test_to_prod_ratio:.4} ({}/{}) exceeds max_test_to_prod_ratio={max_tr:.4}",
                    accum.test_loc, accum.prod_loc
                ),
            );
        }
    }

    if let Some(max_crates) = cfg.max_workspace_crates {
        if ws_crate_count > max_crates {
            flags.crate_or_dep_cap_exceeded = true;
            push_finding(
                findings,
                "BLOAT_CRATE_OR_DEP_CAP_EXCEEDED",
                "Cargo.toml".into(),
                format!(
                    "workspace_crates={ws_crate_count} exceeds max_workspace_crates={max_crates}"
                ),
            );
        }
    }
    if let Some(max_deps) = cfg.max_direct_dependencies {
        if direct_dep_count > max_deps {
            flags.crate_or_dep_cap_exceeded = true;
            push_finding(
                findings,
                "BLOAT_CRATE_OR_DEP_CAP_EXCEEDED",
                "Cargo.toml/package.json".into(),
                format!("direct_dependencies={direct_dep_count} exceeds max_direct_dependencies={max_deps}"),
            );
        }
    }

    if !cfg.zero_debt {
        if let (Some(base), Some(net_cap)) =
            (cfg.legacy_baseline_prod_loc, cfg.legacy_max_net_prod_loc)
        {
            let net = accum.prod_loc as isize - base as isize;
            if net > net_cap {
                flags.legacy_ratchet_exceeded = true;
                push_finding(
                    findings,
                    "BLOAT_LEGACY_RATCHET_EXCEEDED",
                    ".appsdk/project.json".into(),
                    format!(
                        "net_prod_loc={net} ({} - {base}) exceeds max_net_prod_loc={net_cap}",
                        accum.prod_loc
                    ),
                );
            }
        }
    }
    (shell_ratio, test_to_prod_ratio)
}
