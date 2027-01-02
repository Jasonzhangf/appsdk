// @chip:circuit-pure
use super::eval::push;
use super::{BloatConfig, BloatFinding, CheckFlags, ScanAccum, ShellEntry};
use pipeline_runtime::operators::{cmp, mux};

pub(super) fn count_zero_effect_shell_entries(manifest: &[ShellEntry]) -> usize {
    manifest
        .iter()
        .filter(|e| e.allowed_effects.is_empty())
        .count()
}

fn opt_cap(
    val: usize,
    max: Option<usize>,
    f: &mut bool,
    out: &mut Vec<BloatFinding>,
    code: &str,
    loc: &str,
    k: &str,
) {
    max.filter(|&m| cmp::gt(val, m))
        .into_iter()
        .for_each(|m| push(out, f, code, loc, format!("{k}={val} exceeds max_{k}={m}")));
}

fn ratio_cap(
    num: usize,
    den: usize,
    max: Option<f64>,
    f: &mut bool,
    out: &mut Vec<BloatFinding>,
    code: &str,
    loc: &str,
    k: &str,
) -> f64 {
    let has_den = cmp::gt(den, 0);
    let ratio = mux::mux2(has_den, num as f64 / den.max(1) as f64, 0.0);
    max.filter(|&m| has_den && cmp::gt(ratio, m + 1e-12))
        .into_iter()
        .for_each(|m| {
            let msg = format!("{k}={ratio:.4} ({num}/{den}) exceeds max_{k}={m:.4}");
            push(out, f, code, loc, msg);
        });
    ratio
}

fn check_crate_caps(
    cfg: &BloatConfig,
    accum: &ScanAccum,
    flags: &mut CheckFlags,
    out: &mut Vec<BloatFinding>,
) {
    cfg.crate_prod_loc.iter().for_each(|(key, limit)| {
        let actual = accum.crate_loc_accum.get(key).copied().unwrap_or_else(|| {
            accum
                .prod_files_locs
                .iter()
                .filter(|(r, _)| {
                    r.starts_with(&format!("{key}/")) || r.starts_with(&format!("crates/{key}/"))
                })
                .map(|(_, l)| *l)
                .sum()
        });
        cmp::gt(actual, *limit).then(|| {
            let msg = format!("crate '{key}' has {actual} prod LOC, limit is {limit}");
            push(
                out,
                &mut flags.budget_cap_exceeded,
                "BLOAT_BUDGET_CAP_EXCEEDED",
                key,
                msg,
            );
        });
    });
}

fn check_legacy_ratchet(
    cfg: &BloatConfig,
    prod_loc: usize,
    flag: &mut bool,
    out: &mut Vec<BloatFinding>,
) {
    (!cfg.zero_debt)
        .then_some(())
        .zip(cfg.legacy_baseline_prod_loc)
        .zip(cfg.legacy_max_net_prod_loc)
        .into_iter()
        .for_each(|(((), base), cap)| {
            let net = prod_loc as isize - base as isize;
            cmp::gt(net, cap).then(|| {
                let msg = format!(
                    "net_prod_loc={net} ({prod_loc} - {base}) exceeds max_net_prod_loc={cap}"
                );
                push(
                    out,
                    flag,
                    "BLOAT_LEGACY_RATCHET_EXCEEDED",
                    ".appsdk/project.json",
                    msg,
                );
            });
        });
}

fn check_zero_effect_shell_cap(
    cfg: &BloatConfig,
    count: usize,
    flag: &mut bool,
    findings: &mut Vec<BloatFinding>,
    warnings: &mut Vec<BloatFinding>,
) {
    mux::mux_opt_lazy(
        cfg.max_zero_effect_shell_entries
            .filter(|&m| cmp::gt(count, m)),
        |m| {
            let code = "BLOAT_ZERO_EFFECT_SHELL_CAP_EXCEEDED";
            let detail = format!(
                "zero_effect_shell_entries={count} exceeds max_zero_effect_shell_entries={m}"
            );
            mux::mux2_lazy(
                cfg.zero_debt,
                (findings, warnings, flag, detail),
                |(out, _, fl, msg)| push(out, fl, code, &cfg.shell_manifest_rel, msg),
                |(_, out, _, msg)| {
                    out.push(BloatFinding {
                        code: code.into(),
                        location: cfg.shell_manifest_rel.clone(),
                        detail: msg,
                    });
                },
            );
        },
        || {},
    );
}

fn check_count_caps(
    cfg: &BloatConfig,
    prod_loc: usize,
    ws_cnt: usize,
    dep_cnt: usize,
    fl: &mut CheckFlags,
    out: &mut Vec<BloatFinding>,
) {
    const P: &str = ".appsdk/project.json";
    let (bc, cc) = (
        "BLOAT_BUDGET_CAP_EXCEEDED",
        "BLOAT_CRATE_OR_DEP_CAP_EXCEEDED",
    );
    opt_cap(
        prod_loc,
        cfg.max_prod_loc,
        &mut fl.budget_cap_exceeded,
        out,
        bc,
        P,
        "prod_loc",
    );
    opt_cap(
        ws_cnt,
        cfg.max_workspace_crates,
        &mut fl.crate_or_dep_cap_exceeded,
        out,
        cc,
        "Cargo.toml",
        "workspace_crates",
    );
    opt_cap(
        dep_cnt,
        cfg.max_direct_dependencies,
        &mut fl.crate_or_dep_cap_exceeded,
        out,
        cc,
        "Cargo.toml/package.json",
        "direct_dependencies",
    );
}

pub(super) struct CapCounts {
    pub rt_loc: usize,
    pub ws_cnt: usize,
    pub dep_cnt: usize,
    pub zero_eff_cnt: usize,
}

pub(super) fn check_caps_and_ratios(
    cfg: &BloatConfig,
    accum: &ScanAccum,
    counts: CapCounts,
    fl: &mut CheckFlags,
    out: &mut Vec<BloatFinding>,
    warnings: &mut Vec<BloatFinding>,
) -> (f64, f64) {
    check_count_caps(cfg, accum.prod_loc, counts.ws_cnt, counts.dep_cnt, fl, out);
    check_crate_caps(cfg, accum, fl, out);
    check_zero_effect_shell_cap(
        cfg,
        counts.zero_eff_cnt,
        &mut fl.zero_effect_shell_cap_exceeded,
        out,
        warnings,
    );
    let sr = ratio_cap(
        accum.shell_prod_loc,
        counts.rt_loc,
        cfg.max_shell_ratio,
        &mut fl.shell_ratio_exceeded,
        out,
        "BLOAT_SHELL_RATIO_EXCEEDED",
        &cfg.shell_manifest_rel,
        "shell_ratio",
    );
    let tr = ratio_cap(
        accum.test_loc,
        accum.prod_loc,
        cfg.max_test_to_prod_ratio,
        &mut fl.test_ratio_exceeded,
        out,
        "BLOAT_TEST_RATIO_EXCEEDED",
        ".appsdk/project.json",
        "test_to_prod_ratio",
    );
    check_legacy_ratchet(cfg, accum.prod_loc, &mut fl.legacy_ratchet_exceeded, out);
    (sr, tr)
}
