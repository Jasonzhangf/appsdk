// @chip:circuit-pure
//! Pure policy circuit for CI scope selection, governance table specs, and decision-log sanitization.

pub(crate) const FULL_FLAGS: &str = "app_sdk_full resources windows_appsdk";
pub(crate) const RELEASE_FLAGS: &str =
    "app_sdk_full resources windows_appsdk installer dagpipe dagpipe_installer rust_ontology_governance windows_dagpipe workflow_contract";
pub(crate) const LEGACY_DELETION_PATHS: &str =
    "rust/tests/cli_smoke/part_07.rs rust/tests/cli_smoke/part_08.rs rust/tests/sdk_resource_refresh_cli.rs";

pub(crate) const VERIFY_PIPELINE_STEPS: &[&str] = &[
    "load_project",
    "check_contract",
    "check_layout",
    "check_ledger",
    "check_verification",
    "check_reuse",
    "check_bloat",
    "produce_receipt",
];

// @table:config id=ci.scope_rules hit=ordered
pub(crate) const SCOPE_RULES: &[(&str, &str, bool)] = &[
    (
        ".github/workflows/verify.yml scripts/ci/* scripts/tests/test-verify-selector.sh scripts/tests/test-governance-reference-distribution.sh",
        "workflow_contract",
        false,
    ),
    ("scripts/install-global-appsdk.sh", "resources installer", false),
    ("scripts/tests/test-install-global-appsdk.sh", "installer", false),
    (
        "scripts/install-global-dagpipe.sh",
        "dagpipe dagpipe_installer windows_dagpipe",
        false,
    ),
    (
        "scripts/tests/test-windows-dagpipe.ps1",
        "dagpipe_installer windows_dagpipe",
        false,
    ),
    ("scripts/tests/test-windows-appsdk-reset.ps1", "windows_appsdk", false),
    (
        "scripts/check-worktree-limit.sh scripts/install-project-commit-gate.sh scripts/tests/test-worktree-commit-gate.sh",
        "workflow_contract",
        false,
    ),
    (
        "Cargo.toml Cargo.lock",
        "app_sdk_full dagpipe dagpipe_installer windows_appsdk windows_dagpipe",
        false,
    ),
    (
        "rust/release-version rust/Cargo.toml rust/build.rs contracts/sdk-bundle.manifest.json contracts/migrations/* templates/minimal/.appsdk/project.json templates/minimal/.appsdk/sdk.lock",
        FULL_FLAGS,
        false,
    ),
    (LEGACY_DELETION_PATHS, "rust_verify_foundation", true),
    (
        "rust/src/operators/memory/* contracts/memory/* docs/dagpipe/graphs/project-memory-rule-promotion.graph.json rust/src/bin/project-memory.rs",
        "rust_memory",
        false,
    ),
    (
        ".appsdk/requirements.json rust/tests/cli_smoke/*",
        "rust_cli_smoke windows_appsdk",
        false,
    ),
    (
        "rust/src/* rust/tests/*",
        "app_sdk_full windows_appsdk",
        false,
    ),
    ("table-engine/*", "app_sdk_full dagpipe windows_appsdk windows_dagpipe", false),
    ("dagpipe/docs/* dagpipe/*.md", "docs", false),
    ("dagpipe/Cargo.toml", "dagpipe dagpipe_installer windows_dagpipe windows_appsdk", false),
    ("dagpipe/src/bin/*", "dagpipe dagpipe_installer windows_dagpipe", false),
    ("dagpipe/src/*", "dagpipe windows_dagpipe windows_appsdk", false),
    ("dagpipe/*", "dagpipe dagpipe_installer windows_dagpipe", false),
    ("chips/*", "app_sdk_full windows_appsdk", false),
    (".agents/skills/appsdk-dev/* .agents/skills/verify-appsdk/*", "docs", false),
    (
        "sdk-skill-sources/project-memory/*",
        "resources rust_memory installer windows_appsdk",
        false,
    ),
    (
        "sdk-skill-sources/*",
        "resources rust_guidance installer windows_appsdk",
        false,
    ),
    ("templates/minimal/AGENTS.md", "docs rust_cli_smoke windows_appsdk", false),
    ("templates/*", "resources rust_guidance windows_appsdk", false),
    ("contracts/*", FULL_FLAGS, false),
    ("docs/* README.md MEMORY.md *.md", "docs", false),
    ("*", "app_sdk_full dagpipe_installer windows_appsdk windows_dagpipe", false),
];

// @table:config id=ci.required_engine_calls hit=all
pub(crate) const REQUIRED_ENGINE_CALLS: &[(&str, &str)] = &[
    (
        "rust/src/operators/requirements.rs",
        "table_engine::find_rule",
    ),
    ("rust/src/operators/catalog.rs", "table_engine::find_rule"),
    (
        "rust/src/operators/dagpipe/mod.rs",
        "table_engine::find_rule",
    ),
    ("dagpipe/src/catalog.rs", "table_engine::find_rule"),
];

// @table:config id=ci.formula_prefixes hit=ordered
pub(crate) const FORMULA_PREFIXES: &[char] = &['=', '+', '-', '@'];

pub(crate) fn is_release_event(event: &str, ref_type: &str) -> bool {
    event == "workflow_dispatch" || ref_type == "tag"
}

pub(crate) fn initial_scope_flags(release: bool, paths_empty: bool) -> &'static str {
    release
        .then_some(RELEASE_FLAGS)
        .or_else(|| paths_empty.then_some("app_sdk_full resources windows_appsdk installer dagpipe dagpipe_installer rust_ontology_governance windows_dagpipe workflow_contract docs"))
        .unwrap_or("")
}

pub(crate) fn select_flags_for_path<'a>(
    matches_pattern: impl Fn(&str) -> bool,
    deletion_only: bool,
) -> &'a str {
    table_engine::decide(
        SCOPE_RULES,
        table_engine::Mode::Ordered,
        |(patterns, _, requires_del)| matches_pattern(patterns) && (!requires_del || deletion_only),
        |(_, flags, _)| Ok(*flags),
    )
    .ok()
    .and_then(|mut plans| plans.pop())
    .unwrap_or("")
}

pub(crate) fn all_known_scope_flags() -> Vec<&'static str> {
    let mut flags: Vec<&'static str> = SCOPE_RULES
        .iter()
        .flat_map(|(_, group, _)| group.split_whitespace())
        .collect();
    flags.sort_unstable();
    flags.dedup();
    flags
}

pub(crate) fn sanitize_tsv_cell(raw: &str) -> String {
    let flat: String = raw
        .chars()
        .map(|ch| {
            let is_ws = ch == '\r' || ch == '\n' || ch == '\t';
            is_ws.then_some(' ').unwrap_or(ch)
        })
        .collect();
    let needs_prefix = flat
        .chars()
        .next()
        .is_some_and(|ch| FORMULA_PREFIXES.contains(&ch));
    needs_prefix.then(|| format!("'{flat}")).unwrap_or(flat)
}

pub(crate) fn format_decision_row(
    ts: &str,
    phase: &str,
    decision: &str,
    why: &str,
    evidence: &str,
    result: &str,
) -> String {
    format!(
        "{ts}\t{}\t{}\t{}\t{}\t{}\n",
        sanitize_tsv_cell(phase),
        sanitize_tsv_cell(decision),
        sanitize_tsv_cell(why),
        sanitize_tsv_cell(evidence),
        sanitize_tsv_cell(result),
    )
}

pub(crate) fn is_pure_policy_call_present(source: &str, needle: &str) -> bool {
    source.contains(needle)
}

fn strip_double_quoted(line: &str) -> String {
    line.split('"')
        .enumerate()
        .filter(|(idx, _)| idx % 2 == 0)
        .map(|(_, seg)| seg)
        .collect::<Vec<_>>()
        .join("")
}

pub(crate) fn is_forbidden_local_table_engine(rel_path: &str, content: &str) -> bool {
    let bad_name = rel_path.ends_with("/table_engine.rs")
        || rel_path == "table_engine.rs"
        || rel_path.contains("/table_engine/");
    let bad_ref = content.lines().any(|line| {
        let stripped = strip_double_quoted(line);
        let s = stripped.trim();
        let is_code = !s.starts_with("//");
        is_code
            && (s.starts_with("mod table_engine")
                || s.starts_with("pub mod table_engine")
                || s.starts_with("pub(crate) mod table_engine")
                || s.contains(" as table_engine;")
                || s.contains("crate::table_engine::"))
    });
    bad_name || bad_ref
}

pub(crate) fn glob_match(pattern: &str, text: &str) -> bool {
    let pb = pattern.as_bytes();
    let tb = text.as_bytes();
    let step = (0..=pb.len()).fold(
        {
            let mut v = vec![false; tb.len() + 1];
            v[0] = true;
            v
        },
        |prev, pi| {
            let p_done = pi == 0;
            p_done.then_some(prev.clone()).unwrap_or_else(|| {
                let pch = pb[pi - 1];
                (0..=tb.len()).fold(vec![false; tb.len() + 1], |mut cur, ti| {
                    cur[ti] = match_step(pch, &prev, &cur, tb, ti);
                    cur
                })
            })
        },
    );
    step[tb.len()]
}

fn match_step(pch: u8, prev: &[bool], cur: &[bool], tb: &[u8], ti: usize) -> bool {
    let is_star = pch == b'*';
    let is_q = pch == b'?';
    let star_val = prev[ti] || (ti > 0 && cur[ti - 1]);
    let single_val = ti > 0 && prev[ti - 1] && (is_q || tb[ti - 1] == pch);
    is_star.then_some(star_val).unwrap_or(single_val)
}
