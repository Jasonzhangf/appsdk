// @chip:circuit-pure
use crate::operators::facts::policy::matches_flag_row_n;
use pipeline_runtime::operators::{
    flag_lut::{FlagRow, ANY, IS, NOT},
    logic, lut, mux,
};

pub(crate) const DEFAULT_CIRCUIT_PURE_MAX_LOC: usize = 450;
pub(crate) const DEFAULT_TABLE_MAX_LOC: usize = 550;
pub(crate) const DEFAULT_SHELL_MAX_LOC: usize = 400;
pub(crate) const DEFAULT_TEST_OR_SCRIPT_MAX_LOC: usize = 600;
pub(crate) const DEFAULT_MAX_SHELL_RATIO: f64 = 0.25;
pub(crate) const DEFAULT_MAX_TEST_TO_PROD_RATIO: f64 = 0.8;
pub(crate) const DEFAULT_TABLE_ROW_WARN: usize = 80;
pub(crate) const DEFAULT_TABLE_ROW_BLOCK: usize = 120;
pub(crate) const DEFAULT_FORBIDDEN_FILE_PATTERNS: &[&str] =
    &["*_part[0-9]*", "*_helpers.*", "*_utils.*"];
pub(crate) const NON_RUST_BUSINESS_EXTS: &[&str] = &["py", "js", "mjs", "ts", "sh", "ps1"];
pub(crate) const BOOTSTRAP_SCRIPT_NAMES: &[&str] = &["install.sh", "install.ps1"];
pub(crate) const BOOTSTRAP_SCRIPT_MAX_LOC: usize = 30;
pub(crate) const GIT_HOOK_MAX_CODE_LINES: usize = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BloatVerdict {
    Pass,
    PassWithWarnings,
    Block,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BloatOutcome {
    pub op: BloatVerdict,
    pub status: &'static str,
    pub is_ok: bool,
    pub error_code: Option<&'static str>,
}

// Exhaustive, pairwise-disjoint truth table over:
// [
//   0: zero_debt_baseline_or_waiver_present,
//   1: file_limit_exceeded,
//   2: budget_cap_exceeded,
//   3: shell_ratio_exceeded,
//   4: test_ratio_exceeded,
//   5: crate_or_dep_cap_exceeded,
//   6: forbidden_filename_pattern,
//   7: non_goal_hit,
//   8: shell_checks_scope_escape,
//   9: table_row_block_exceeded,
//  10: table_row_warn_exceeded,
//  11: legacy_ratchet_exceeded,
//  12: forbidden_non_rust_file,
//  13: placeholder_or_mock_hit,
// ]
// @table:decisions id=verify.bloat hit=unique object=BloatGate module=verify
pub(crate) const BLOAT_DECISIONS: &[FlagRow<BloatOutcome, 14>] = &[
    FlagRow {
        when: [
            IS, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY,
        ],
        out: BloatOutcome {
            op: BloatVerdict::Block,
            status: "blocked",
            is_ok: false,
            error_code: Some("BLOAT_ZERO_DEBT_BASELINE_OR_WAIVER"),
        },
    },
    FlagRow {
        when: [
            NOT, IS, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY,
        ],
        out: BloatOutcome {
            op: BloatVerdict::Block,
            status: "blocked",
            is_ok: false,
            error_code: Some("BLOAT_FILE_LIMIT_EXCEEDED"),
        },
    },
    FlagRow {
        when: [
            NOT, NOT, IS, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY,
        ],
        out: BloatOutcome {
            op: BloatVerdict::Block,
            status: "blocked",
            is_ok: false,
            error_code: Some("BLOAT_BUDGET_CAP_EXCEEDED"),
        },
    },
    FlagRow {
        when: [
            NOT, NOT, NOT, IS, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY,
        ],
        out: BloatOutcome {
            op: BloatVerdict::Block,
            status: "blocked",
            is_ok: false,
            error_code: Some("BLOAT_SHELL_RATIO_EXCEEDED"),
        },
    },
    FlagRow {
        when: [
            NOT, NOT, NOT, NOT, IS, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY,
        ],
        out: BloatOutcome {
            op: BloatVerdict::Block,
            status: "blocked",
            is_ok: false,
            error_code: Some("BLOAT_TEST_RATIO_EXCEEDED"),
        },
    },
    FlagRow {
        when: [
            NOT, NOT, NOT, NOT, NOT, IS, ANY, ANY, ANY, ANY, ANY, ANY, ANY, ANY,
        ],
        out: BloatOutcome {
            op: BloatVerdict::Block,
            status: "blocked",
            is_ok: false,
            error_code: Some("BLOAT_CRATE_OR_DEP_CAP_EXCEEDED"),
        },
    },
    FlagRow {
        when: [
            NOT, NOT, NOT, NOT, NOT, NOT, IS, ANY, ANY, ANY, ANY, ANY, ANY, ANY,
        ],
        out: BloatOutcome {
            op: BloatVerdict::Block,
            status: "blocked",
            is_ok: false,
            error_code: Some("BLOAT_FORBIDDEN_FILENAME_PATTERN"),
        },
    },
    FlagRow {
        when: [
            NOT, NOT, NOT, NOT, NOT, NOT, NOT, IS, ANY, ANY, ANY, ANY, ANY, ANY,
        ],
        out: BloatOutcome {
            op: BloatVerdict::Block,
            status: "blocked",
            is_ok: false,
            error_code: Some("BLOAT_NON_GOAL_HIT"),
        },
    },
    FlagRow {
        when: [
            NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, IS, ANY, ANY, ANY, ANY, ANY,
        ],
        out: BloatOutcome {
            op: BloatVerdict::Block,
            status: "blocked",
            is_ok: false,
            error_code: Some("BLOAT_SHELL_CHECKS_SCOPE_ESCAPE"),
        },
    },
    FlagRow {
        when: [
            NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, IS, ANY, ANY, ANY, ANY,
        ],
        out: BloatOutcome {
            op: BloatVerdict::Block,
            status: "blocked",
            is_ok: false,
            error_code: Some("BLOAT_TABLE_ROW_LIMIT_EXCEEDED"),
        },
    },
    FlagRow {
        when: [
            NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, ANY, IS, ANY, ANY,
        ],
        out: BloatOutcome {
            op: BloatVerdict::Block,
            status: "blocked",
            is_ok: false,
            error_code: Some("BLOAT_LEGACY_RATCHET_EXCEEDED"),
        },
    },
    FlagRow {
        when: [
            NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, ANY, NOT, IS, ANY,
        ],
        out: BloatOutcome {
            op: BloatVerdict::Block,
            status: "blocked",
            is_ok: false,
            error_code: Some("BLOAT_FORBIDDEN_NON_RUST_FILE"),
        },
    },
    FlagRow {
        when: [
            NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, ANY, NOT, NOT, IS,
        ],
        out: BloatOutcome {
            op: BloatVerdict::Block,
            status: "blocked",
            is_ok: false,
            error_code: Some("BLOAT_PLACEHOLDER_OR_MOCK"),
        },
    },
    FlagRow {
        when: [
            NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, IS, NOT, NOT, NOT,
        ],
        out: BloatOutcome {
            op: BloatVerdict::PassWithWarnings,
            status: "ok_with_warnings",
            is_ok: true,
            error_code: None,
        },
    },
    FlagRow {
        when: [
            NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT, NOT,
        ],
        out: BloatOutcome {
            op: BloatVerdict::Pass,
            status: "clean",
            is_ok: true,
            error_code: None,
        },
    },
];

pub(super) fn flag_row_matches_14(rule: &[Option<bool>; 14], actual: &[bool; 14]) -> bool {
    matches_flag_row_n(rule, actual)
}

pub(crate) fn is_non_rust_business_ext(rel: &str) -> bool {
    let ext = rel
        .rsplit('/')
        .next()
        .unwrap_or(rel)
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    NON_RUST_BUSINESS_EXTS.contains(&ext.as_str())
}

pub(crate) fn is_forbidden_non_rust_business_file(
    rel: &str,
    total_loc: usize,
    non_comment_loc: usize,
) -> bool {
    let lower = rel.replace('\\', "/").to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let is_bootstrap =
        BOOTSTRAP_SCRIPT_NAMES.contains(&name) && total_loc <= BOOTSTRAP_SCRIPT_MAX_LOC;
    let in_githooks = logic::any(&[
        lower.starts_with(".githooks/"),
        lower.contains("/.githooks/"),
        lower.starts_with("githooks/"),
        lower.contains("/githooks/"),
    ]);
    let is_one_line_hook = in_githooks && non_comment_loc <= GIT_HOOK_MAX_CODE_LINES;
    logic::all(&[
        is_non_rust_business_ext(&lower),
        !is_bootstrap,
        !is_one_line_hook,
    ])
}

pub(crate) fn evaluate_bloat(facts: [bool; 14]) -> Result<BloatOutcome, String> {
    lut::pla_unique(
        BLOAT_DECISIONS,
        |row| flag_row_matches_14(&row.when, &facts),
        |row| Ok(row.out),
    )
    .map_err(str::to_string)
}

pub(crate) fn verdict_to_result(row: BloatOutcome, detail: String) -> Result<&'static str, String> {
    mux::select_result(
        row.is_ok,
        row.status,
        format!(
            "{}: {detail}",
            row.error_code.unwrap_or("BLOAT_GATE_FAILED")
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expected_outcome(f: [bool; 14]) -> BloatVerdict {
        if f[0]
            || f[1]
            || f[2]
            || f[3]
            || f[4]
            || f[5]
            || f[6]
            || f[7]
            || f[8]
            || f[9]
            || f[11]
            || f[12]
            || f[13]
        {
            BloatVerdict::Block
        } else if f[10] {
            BloatVerdict::PassWithWarnings
        } else {
            BloatVerdict::Pass
        }
    }

    #[test]
    fn exhaustive_truth_table_covers_all_16384_combinations_uniquely() {
        for mask in 0..16384u16 {
            let mut facts = [false; 14];
            for (bit, slot) in facts.iter_mut().enumerate() {
                *slot = (mask & (1u16 << bit)) != 0;
            }
            let row = evaluate_bloat(facts)
                .unwrap_or_else(|e| panic!("mask={mask} facts={facts:?} err={e}"));
            let want = expected_outcome(facts);
            assert_eq!(row.op, want, "mask={mask} facts={facts:?}");
            assert_eq!(row.is_ok, want != BloatVerdict::Block);
        }
    }

    #[test]
    fn non_rust_business_file_rule_exempts_thin_bootstraps_and_one_line_hooks() {
        assert!(is_forbidden_non_rust_business_file("src/tool.py", 5, 5));
        assert!(is_forbidden_non_rust_business_file(
            "scripts/build.sh",
            10,
            8
        ));
        assert!(is_forbidden_non_rust_business_file("web/app.ts", 10, 8));
        assert!(is_forbidden_non_rust_business_file(
            "scripts/install.sh",
            31,
            20
        ));
        assert!(is_forbidden_non_rust_business_file(
            ".githooks/pre-commit.sh",
            4,
            2
        ));
        assert!(!is_forbidden_non_rust_business_file(
            "scripts/install.sh",
            30,
            20
        ));
        assert!(!is_forbidden_non_rust_business_file(
            "scripts/install.ps1",
            12,
            10
        ));
        assert!(!is_forbidden_non_rust_business_file(
            ".githooks/pre-commit.sh",
            2,
            1
        ));
        assert!(!is_forbidden_non_rust_business_file("src/lib.rs", 200, 150));
    }

    #[test]
    fn changing_a_table_row_changes_the_evaluated_verdict() {
        let mut facts = [false; 14];
        facts[9] = true;
        assert_eq!(evaluate_bloat(facts).unwrap().op, BloatVerdict::Block);

        let mutated: Vec<FlagRow<BloatOutcome, 14>> = BLOAT_DECISIONS
            .iter()
            .map(|row| FlagRow {
                when: row.when,
                out: if row.out.error_code == Some("BLOAT_TABLE_ROW_LIMIT_EXCEEDED") {
                    BloatOutcome {
                        op: BloatVerdict::PassWithWarnings,
                        status: "ok_with_warnings",
                        is_ok: true,
                        error_code: None,
                    }
                } else {
                    row.out
                },
            })
            .collect();
        let after = lut::pla_unique(
            &mutated,
            |row| flag_row_matches_14(&row.when, &facts),
            |row| Ok(row.out.op),
        )
        .unwrap();
        assert_eq!(after, BloatVerdict::PassWithWarnings);
    }

    #[test]
    fn verdict_to_result_maps_pass_warn_and_block() {
        let pass = evaluate_bloat([false; 14]).unwrap();
        assert_eq!(verdict_to_result(pass, String::new()), Ok("clean"));

        let mut warn_facts = [false; 14];
        warn_facts[10] = true;
        assert_eq!(
            verdict_to_result(evaluate_bloat(warn_facts).unwrap(), "table warn".into()),
            Ok("ok_with_warnings")
        );

        let mut block_facts = [false; 14];
        block_facts[12] = true;
        let err = verdict_to_result(evaluate_bloat(block_facts).unwrap(), "py".into()).unwrap_err();
        assert!(err.starts_with("BLOAT_FORBIDDEN_NON_RUST_FILE:"));

        let mut mock_facts = [false; 14];
        mock_facts[13] = true;
        let err =
            verdict_to_result(evaluate_bloat(mock_facts).unwrap(), "mock".into()).unwrap_err();
        assert!(err.starts_with("BLOAT_PLACEHOLDER_OR_MOCK:"));
    }
}
