use super::eval::push;
use super::{BloatConfig, BloatFinding, CheckFlags, ScanAccum};

fn opt_cap(
    val: usize,
    max: Option<usize>,
    f: &mut bool,
    out: &mut Vec<BloatFinding>,
    code: &str,
    loc: &str,
    k: &str,
) {
    if let Some(m) = max.filter(|&m| val > m) {
        let msg = format!("{k}={val} exceeds max_{k}={m}");
        push(out, f, code, loc, msg);
    }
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
    let ratio = if den > 0 {
        num as f64 / den as f64
    } else {
        0.0
    };
    if let Some(m) = max.filter(|&m| den > 0 && ratio > m + 1e-12) {
        let msg = format!("{k}={ratio:.4} ({num}/{den}) exceeds max_{k}={m:.4}");
        push(out, f, code, loc, msg);
    }
    ratio
}

fn check_crate_caps(
    cfg: &BloatConfig,
    accum: &ScanAccum,
    flags: &mut CheckFlags,
    out: &mut Vec<BloatFinding>,
) {
    for (key, limit) in &cfg.crate_prod_loc {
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
        if actual > *limit {
            let msg = format!("crate '{key}' has {actual} prod LOC, limit is {limit}");
            push(
                out,
                &mut flags.budget_cap_exceeded,
                "BLOAT_BUDGET_CAP_EXCEEDED",
                key,
                msg,
            );
        }
    }
}

fn check_legacy_ratchet(
    cfg: &BloatConfig,
    prod_loc: usize,
    flag: &mut bool,
    out: &mut Vec<BloatFinding>,
) {
    if let (false, Some(base), Some(cap)) = (
        cfg.zero_debt,
        cfg.legacy_baseline_prod_loc,
        cfg.legacy_max_net_prod_loc,
    ) {
        let net = prod_loc as isize - base as isize;
        if net > cap {
            let msg =
                format!("net_prod_loc={net} ({prod_loc} - {base}) exceeds max_net_prod_loc={cap}");
            push(
                out,
                flag,
                "BLOAT_LEGACY_RATCHET_EXCEEDED",
                ".appsdk/project.json",
                msg,
            );
        }
    }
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

pub(super) fn check_caps_and_ratios(
    cfg: &BloatConfig,
    accum: &ScanAccum,
    rt_loc: usize,
    ws_cnt: usize,
    dep_cnt: usize,
    fl: &mut CheckFlags,
    out: &mut Vec<BloatFinding>,
) -> (f64, f64) {
    check_count_caps(cfg, accum.prod_loc, ws_cnt, dep_cnt, fl, out);
    check_crate_caps(cfg, accum, fl, out);
    let sr = ratio_cap(
        accum.shell_prod_loc,
        rt_loc,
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
