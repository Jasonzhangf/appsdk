use super::{
    scanner, table_rows, BloatConfig, BloatFinding, CheckFlags, FileKind, ScanAccum, ShellEntry,
    WorkspaceMember,
};
use crate::operators::facts::placeholder_scan::{scan_file_placeholders, PlaceholderFinding};
use crate::operators::netlist::scanner::is_test_path;
use crate::operators::verify::bloat_policy::is_forbidden_non_rust_business_file;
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

pub(super) fn push(
    out: &mut Vec<BloatFinding>,
    flag: &mut bool,
    code: &str,
    loc: &str,
    detail: String,
) {
    *flag = true;
    let (code, location) = (code.into(), loc.into());
    out.push(BloatFinding {
        code,
        location,
        detail,
    });
}

fn has_inline_waiver_comment(rel: &str, text: &str) -> bool {
    let lang = crate::operators::facts::policy::detect_lang(rel);
    let needle = concat!("@reuse:", "waiver");
    crate::operators::facts::comments::extract_comments(text, lang)
        .iter()
        .any(|c| c.text.to_ascii_lowercase().contains(needle))
}

pub(super) fn check_zero_debt_files(
    root: &Path,
    flags: &mut CheckFlags,
    out: &mut Vec<BloatFinding>,
) {
    for (rel, label) in [
        (BASELINE_REL_PATH, "reuse baseline file"),
        (WAIVERS_REL_PATH, "reuse waivers file"),
    ] {
        if root.join(rel).exists() {
            let msg = format!("{label} is forbidden when zero_debt=true");
            push(
                out,
                &mut flags.zero_debt_baseline_or_waiver,
                "BLOAT_ZERO_DEBT_BASELINE_OR_WAIVER",
                rel,
                msg,
            );
        }
    }
}

fn code_line_count(text: &str) -> usize {
    text.lines()
        .filter(|l| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with('#') && !t.starts_with("//")
        })
        .count()
}

fn check_content_flags(
    rel: &str,
    text: &str,
    loc: usize,
    cfg: &BloatConfig,
    flags: &mut CheckFlags,
    out: &mut Vec<BloatFinding>,
) {
    if cfg.zero_debt
        && cfg.forbidden_non_rust_business_files
        && is_forbidden_non_rust_business_file(rel, loc, code_line_count(text))
    {
        let msg = format!("non-Rust business file ({loc} LOC) is forbidden when zero_debt=true and forbidden_non_rust_business_files=true");
        push(
            out,
            &mut flags.forbidden_non_rust_file,
            "BLOAT_FORBIDDEN_NON_RUST_FILE",
            rel,
            msg,
        );
    }
    if cfg.zero_debt && !rel.starts_with("docs/") && has_inline_waiver_comment(rel, text) {
        let msg = "inline reuse waiver tag is forbidden when zero_debt=true".into();
        push(
            out,
            &mut flags.zero_debt_baseline_or_waiver,
            "BLOAT_ZERO_DEBT_BASELINE_OR_WAIVER",
            rel,
            msg,
        );
    }
}

fn check_name_flags(
    rel: &str,
    file_name: &str,
    cfg: &BloatConfig,
    seen: &mut BTreeSet<String>,
    flags: &mut CheckFlags,
    out: &mut Vec<BloatFinding>,
) {
    for pat in &cfg.forbidden_file_patterns {
        if scanner::glob_match(pat, file_name) {
            let msg = format!("filename '{file_name}' matches forbidden pattern '{pat}'");
            push(
                out,
                &mut flags.forbidden_filename_pattern,
                "BLOAT_FORBIDDEN_FILENAME_PATTERN",
                rel,
                msg,
            );
        }
    }
    for ng in &cfg.forbidden_crates_or_paths {
        if scanner::path_matches_non_goal(ng, rel) && seen.insert(format!("path:{ng}:{rel}")) {
            let msg = format!("path matches forbidden non-goal '{ng}'");
            push(out, &mut flags.non_goal_hit, "BLOAT_NON_GOAL_HIT", rel, msg);
        }
    }
}

fn check_loc_limits(
    rel: &str,
    loc: usize,
    kind: FileKind,
    entry: Option<&ShellEntry>,
    cfg: &BloatConfig,
    flags: &mut CheckFlags,
    out: &mut Vec<BloatFinding>,
) -> Result<(), String> {
    let limit = tier_limit_for(kind, cfg)?;
    if loc > limit {
        let msg = format!("{kind:?} file has {loc} LOC, limit is {limit}");
        push(
            out,
            &mut flags.file_limit_exceeded,
            "BLOAT_FILE_LIMIT_EXCEEDED",
            rel,
            msg,
        );
    }
    if let Some(e) = entry.filter(|e| loc > e.max_loc) {
        let msg = format!(
            "shell manifest file has {loc} LOC, manifest max_loc is {}",
            e.max_loc
        );
        push(
            out,
            &mut flags.file_limit_exceeded,
            "BLOAT_FILE_LIMIT_EXCEEDED",
            rel,
            msg,
        );
    }
    Ok(())
}

fn accum_prod(
    rel: &str,
    loc: usize,
    kind: FileKind,
    entry: Option<&ShellEntry>,
    declared: &[String],
    ws: &[WorkspaceMember],
    accum: &mut ScanAccum,
) {
    accum.prod_loc += loc;
    if kind == FileKind::Shell && entry.is_some_and(|e| !e.allowed_effects.is_empty()) {
        accum.shell_prod_loc += loc;
    }
    let in_decl = declared
        .iter()
        .any(|d| rel == d || rel.starts_with(&format!("{d}/")));
    let in_rt = ws
        .iter()
        .any(|m| !m.is_tool && rel.starts_with(&format!("{}/", m.rel_path)));
    if in_decl || in_rt {
        accum.runtime_prod_loc += loc;
    }
    for m in ws
        .iter()
        .filter(|m| rel.starts_with(&format!("{}/", m.rel_path)))
    {
        *accum.crate_loc_accum.entry(m.dir_name.clone()).or_insert(0) += loc;
        if m.rel_path != m.dir_name {
            *accum.crate_loc_accum.entry(m.rel_path.clone()).or_insert(0) += loc;
        }
    }
    accum.prod_files_locs.push((rel.to_string(), loc));
}

fn check_table_rows(
    rel: &str,
    text: &str,
    cfg: &BloatConfig,
    flags: &mut CheckFlags,
    findings: &mut Vec<BloatFinding>,
    warnings: &mut Vec<BloatFinding>,
) {
    for (_line, loc_ref, rows) in table_rows::scan_table_row_counts(rel, text, rel.ends_with(".rs"))
    {
        if rows > cfg.table_row_block {
            let msg = format!(
                "table has {rows} rows, block limit is {}",
                cfg.table_row_block
            );
            push(
                findings,
                &mut flags.table_row_block_exceeded,
                "BLOAT_TABLE_ROW_LIMIT_EXCEEDED",
                &loc_ref,
                msg,
            );
        } else if rows > cfg.table_row_warn {
            let msg = format!(
                "table has {rows} rows, warn threshold is {}",
                cfg.table_row_warn
            );
            push(
                warnings,
                &mut flags.table_row_warn_exceeded,
                "BLOAT_TABLE_ROW_WARN",
                &loc_ref,
                msg,
            );
        }
    }
}

fn push_placeholder_finding(
    f: &PlaceholderFinding,
    cfg: &BloatConfig,
    flags: &mut CheckFlags,
    findings: &mut Vec<BloatFinding>,
    warnings: &mut Vec<BloatFinding>,
) {
    let loc = format!("{}:{}", f.file, f.line);
    let detail = format!("{}: {} — {}", f.kind, f.detail, f.remediation);
    if cfg.zero_debt {
        push(
            findings,
            &mut flags.placeholder_or_mock_hit,
            "BLOAT_PLACEHOLDER_OR_MOCK",
            &loc,
            detail,
        );
    } else {
        warnings.push(BloatFinding {
            code: "BLOAT_PLACEHOLDER_OR_MOCK".into(),
            location: loc,
            detail,
        });
    }
}

fn check_placeholders(
    rel: &str,
    text: &str,
    is_test: bool,
    cfg: &BloatConfig,
    flags: &mut CheckFlags,
    findings: &mut Vec<BloatFinding>,
    warnings: &mut Vec<BloatFinding>,
) {
    for f in scan_file_placeholders(rel, text, is_test) {
        push_placeholder_finding(&f, cfg, flags, findings, warnings);
    }
}

pub(super) fn check_file_and_record(
    root: &Path,
    path: &Path,
    cfg: &BloatConfig,
    shell_map: &BTreeMap<&str, &ShellEntry>,
    declared_dirs: &[String],
    ws: &[WorkspaceMember],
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
    let fname = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let loc = text.lines().count();
    check_content_flags(&rel, &text, loc, cfg, flags, findings);
    check_name_flags(&rel, fname, cfg, &mut accum.non_goal_seen, flags, findings);
    let entry = shell_map.get(rel.as_str()).copied();
    let kind = scanner::classify_file(entry.is_some(), &rel, &text);
    check_loc_limits(&rel, loc, kind, entry, cfg, flags, findings)?;
    if kind == FileKind::TestOrScript {
        if is_test_path(&rel) {
            check_placeholders(&rel, &text, true, cfg, flags, findings, warnings);
        }
        accum.test_loc += loc;
        return Ok(());
    }
    check_placeholders(&rel, &text, false, cfg, flags, findings, warnings);
    accum_prod(&rel, loc, kind, entry, declared_dirs, ws, accum);
    check_table_rows(&rel, &text, cfg, flags, findings, warnings);
    Ok(())
}

pub(super) fn check_non_goals_crates_and_deps(
    cfg: &BloatConfig,
    ws: &[WorkspaceMember],
    all_deps: &BTreeSet<String>,
    seen: &mut BTreeSet<String>,
    flags: &mut CheckFlags,
    out: &mut Vec<BloatFinding>,
) {
    for ng in &cfg.forbidden_crates_or_paths {
        for m in ws {
            let pkg = m.package_name.as_deref().unwrap_or("");
            let matched = scanner::path_matches_non_goal(ng, &m.rel_path)
                || scanner::name_matches_non_goal(ng, &m.dir_name)
                || (!pkg.is_empty() && scanner::name_matches_non_goal(ng, pkg));
            if matched && seen.insert(format!("crate:{ng}:{}", m.rel_path)) {
                let msg = format!("workspace crate matches forbidden non-goal '{ng}'");
                push(
                    out,
                    &mut flags.non_goal_hit,
                    "BLOAT_NON_GOAL_HIT",
                    &m.rel_path,
                    msg,
                );
            }
        }
    }
    for dep_ng in &cfg.forbidden_deps {
        let lower_ng = dep_ng.to_ascii_lowercase();
        for dep in all_deps
            .iter()
            .filter(|d| d.to_ascii_lowercase() == lower_ng)
        {
            let msg = format!("dependency '{dep}' matches forbidden non-goal '{dep_ng}'");
            push(
                out,
                &mut flags.non_goal_hit,
                "BLOAT_NON_GOAL_HIT",
                "Cargo.toml/package.json",
                msg,
            );
        }
    }
}
