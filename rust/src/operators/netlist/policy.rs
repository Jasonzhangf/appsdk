// @chip:circuit-pure
use crate::operators::facts::policy::{any_rule_matches, decide_flag_pla_n};
use pipeline_runtime::operators::{
    flag_lut::{FlagRow, ANY, IS, NOT},
    logic, mux,
};

pub(crate) const DEFAULT_SHELL_MANIFEST: &str = ".appsdk/shell-manifest.json";
pub(crate) const FALLBACK_SHELL_ALLOWLIST: &str = "tools/v4-ast-gate/shell-allowlist.json";
pub(crate) const DEFAULT_SHELL_MAX_LINES: usize = 50;
pub(crate) const DEFAULT_SHELL_MAX_BRANCHES: usize = 6;
pub(crate) const NETLIST_SCHEMA: &str = "appsdk-chip-netlist/v1";
pub(crate) const NETLIST_GENERATED_BY: &str = "appsdk-chip-netlist";

// @table:config id=netlist.banned_reimpl_names object=BannedReimpl module=netlist
pub(crate) const BANNED_REIMPL_FN_NAMES: &[&str] = &[
    "find_rule",
    "eval_pla",
    "transition_reduce",
    "lookup_unique",
    "retry_backoff",
];

// @table:config id=netlist.banned_reimpl_allowlist object=BannedReimpl module=netlist
// (name, match_path, match_crate)
pub(crate) const BANNED_REIMPL_ALLOWLIST: &[(&str, bool, bool)] = &[
    ("pipeline_runtime", true, true),
    ("appsdk-table-engine", false, true),
    ("table-engine", true, true),
    ("table_engine", true, false),
    ("routecodex-v3-fsm", true, true),
];

// @table:config id=netlist.forbidden_ontology_derives object=SealedOntology module=netlist
pub(crate) const FORBIDDEN_ONTOLOGY_DERIVES: &[&str] = &["Deserialize", "Default"];

// @table:config id=netlist.test_path_hints object=SourceFile module=netlist
pub(crate) const TEST_PATH_HINTS: &[&str] = &[
    "/tests/",
    "/__tests__/",
    "_test.rs",
    ".test.",
    ".spec.",
    "/fixtures/",
];

// @table:config id=netlist.scan_exts object=SourceFile module=netlist
pub(crate) const SCAN_EXTS: &[&str] = &["rs", "ts", "tsx", "mts", "cts", "js", "mjs", "cjs"];

// @table:decisions id=netlist.exit_code hit=unique object=NetlistGate module=netlist
pub(crate) const EXIT_CODE_DECISIONS: &[FlagRow<i32, 8>] = &[
    FlagRow {
        when: [IS, ANY, ANY, ANY, ANY, ANY, ANY, ANY],
        out: 2,
    },
    FlagRow {
        when: [NOT, IS, ANY, ANY, ANY, ANY, ANY, ANY],
        out: 2,
    },
    FlagRow {
        when: [NOT, NOT, IS, ANY, ANY, ANY, ANY, ANY],
        out: 2,
    },
    FlagRow {
        when: [NOT, NOT, NOT, IS, ANY, ANY, ANY, ANY],
        out: 2,
    },
    FlagRow {
        when: [NOT, NOT, NOT, NOT, IS, ANY, ANY, ANY],
        out: 2,
    },
    FlagRow {
        when: [NOT, NOT, NOT, NOT, NOT, IS, ANY, ANY],
        out: 2,
    },
    FlagRow {
        when: [NOT, NOT, NOT, NOT, NOT, NOT, IS, ANY],
        out: 2,
    },
    FlagRow {
        when: [NOT, NOT, NOT, NOT, NOT, NOT, NOT, IS],
        out: 2,
    },
    FlagRow {
        when: [NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT],
        out: 0,
    },
];

// Exhaustive decision table mapping [zero_debt, explicit_flag] -> effective enforcement.
// @table:decisions id=netlist.effective_enforce hit=unique object=NetlistGate module=netlist
pub(crate) const EFFECTIVE_ENFORCE_DECISIONS: &[FlagRow<bool, 2>] = &[
    FlagRow {
        when: [IS, ANY],
        out: true,
    },
    FlagRow {
        when: [NOT, IS],
        out: true,
    },
    FlagRow {
        when: [NOT, NOT],
        out: false,
    },
];

// Exhaustive decision table mapping [zero_debt, has_marker, in_declared_dir, eligible_ext, not_build_rs, not_test, not_shell]
// -> emit MISSING_CIRCUIT_PURE_MARKER.
// @table:decisions id=netlist.marker_required hit=unique object=CircuitPure module=netlist
pub(crate) const MARKER_REQUIRED_DECISIONS: &[FlagRow<bool, 7>] = &[
    FlagRow {
        when: [IS, NOT, IS, IS, IS, IS, IS],
        out: true,
    },
    FlagRow {
        when: [NOT, ANY, ANY, ANY, ANY, ANY, ANY],
        out: false,
    },
    FlagRow {
        when: [IS, IS, ANY, ANY, ANY, ANY, ANY],
        out: false,
    },
    FlagRow {
        when: [IS, NOT, NOT, ANY, ANY, ANY, ANY],
        out: false,
    },
    FlagRow {
        when: [IS, NOT, IS, NOT, ANY, ANY, ANY],
        out: false,
    },
    FlagRow {
        when: [IS, NOT, IS, IS, NOT, ANY, ANY],
        out: false,
    },
    FlagRow {
        when: [IS, NOT, IS, IS, IS, NOT, ANY],
        out: false,
    },
    FlagRow {
        when: [IS, NOT, IS, IS, IS, IS, NOT],
        out: false,
    },
];

// Exhaustive decision table mapping [strict, has_error] -> should fail build.
// @table:decisions id=netlist.strict_gate hit=unique object=NetlistGate module=netlist
pub(crate) const STRICT_GATE_DECISIONS: &[FlagRow<bool, 2>] = &[
    FlagRow {
        when: [IS, IS],
        out: true,
    },
    FlagRow {
        when: [IS, NOT],
        out: false,
    },
    FlagRow {
        when: [NOT, ANY],
        out: false,
    },
];

// Exhaustive decision table mapping [enforce_flag, zero_debt, has_error] -> should fail build.
// @table:decisions id=netlist.debt_gate hit=unique object=NetlistGate module=netlist
pub(crate) const DEBT_GATE_DECISIONS: &[FlagRow<bool, 3>] = &[
    FlagRow {
        when: [IS, ANY, IS],
        out: true,
    },
    FlagRow {
        when: [NOT, IS, IS],
        out: true,
    },
    FlagRow {
        when: [ANY, ANY, NOT],
        out: false,
    },
    FlagRow {
        when: [NOT, NOT, IS],
        out: false,
    },
];

pub(crate) fn effective_enforce(zero_debt: bool, explicit: bool) -> bool {
    decide_flag_pla_n(EFFECTIVE_ENFORCE_DECISIONS, [zero_debt, explicit], false)
}

pub(crate) fn is_marker_required(facts: [bool; 7]) -> bool {
    decide_flag_pla_n(MARKER_REQUIRED_DECISIONS, facts, false)
}

pub(crate) fn should_fail_strict(strict: bool, has_error: bool) -> bool {
    decide_flag_pla_n(STRICT_GATE_DECISIONS, [strict, has_error], false)
}

pub(crate) fn should_fail_debt_gate(enforce: bool, zero_debt: bool, has_error: bool) -> bool {
    decide_flag_pla_n(DEBT_GATE_DECISIONS, [enforce, zero_debt, has_error], false)
}

pub(crate) fn decide_exit_code(flags: [bool; 8]) -> i32 {
    decide_flag_pla_n(EXIT_CODE_DECISIONS, flags, 2)
}

pub(crate) fn iter_search_enabled(zero_debt: bool) -> bool {
    mux::mux2(zero_debt, true, false)
}

pub(crate) fn is_banned_reimpl_name(name: &str) -> bool {
    BANNED_REIMPL_FN_NAMES.contains(&name)
}

pub(crate) fn is_allowed_reimpl_path(rel_lower: &str) -> bool {
    any_rule_matches(BANNED_REIMPL_ALLOWLIST, |(name, match_path, _)| {
        *match_path && rel_lower.contains(name)
    })
}

pub(crate) fn is_allowed_reimpl_crate(name: &str) -> bool {
    table_engine::find_rule(BANNED_REIMPL_ALLOWLIST, |(entry, _, match_crate)| {
        *match_crate && *entry == name
    })
    .ok()
    .flatten()
    .is_some()
}

pub(crate) fn is_pure_marker_ext(ext: &str) -> bool {
    logic::or3(ext == "rs", ext == "ts", ext == "tsx")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_code_decisions_exhaustive() {
        for mask in 0..256u16 {
            let flags = [
                (mask & 1) != 0,
                (mask & 2) != 0,
                (mask & 4) != 0,
                (mask & 8) != 0,
                (mask & 16) != 0,
                (mask & 32) != 0,
                (mask & 64) != 0,
                (mask & 128) != 0,
            ];
            let expected = if mask == 0 { 0 } else { 2 };
            assert_eq!(decide_exit_code(flags), expected, "mask={mask}");
        }
    }

    #[test]
    fn marker_required_only_when_all_conditions_hold() {
        for mask in 0..128u8 {
            let facts = [
                (mask & 1) != 0,
                (mask & 2) != 0,
                (mask & 4) != 0,
                (mask & 8) != 0,
                (mask & 16) != 0,
                (mask & 32) != 0,
                (mask & 64) != 0,
            ];
            let expected =
                facts[0] && !facts[1] && facts[2] && facts[3] && facts[4] && facts[5] && facts[6];
            assert_eq!(is_marker_required(facts), expected, "mask={mask}");
        }
    }
}
