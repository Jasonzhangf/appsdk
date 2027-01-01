// @chip:circuit-pure
use crate::operators::facts::policy::matches_flag_row_n;
use pipeline_runtime::operators::{
    flag_lut::{FlagRow, ANY, IS, NOT},
    lut, mux,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReuseVerdict {
    Clean,
    RejectInlineWaiver,
    RejectInvalidWaiver,
    FailTableStandard,
    FailTableOverlap,
    FailCodeDuplicate,
    FailBaselineRegression,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ReuseOutcome {
    pub op: ReuseVerdict,
    pub status: &'static str,
    pub is_clean: bool,
    pub error_code: Option<&'static str>,
}

// Exhaustive, pairwise-disjoint truth table over:
// [has_inline_waiver, has_invalid_waiver, has_new_table_standard, has_new_table_overlap, has_new_code_duplicate, has_baseline_regression]
// @table:decisions id=verify.reuse hit=unique object=ReuseGate module=verify
pub(crate) const REUSE_DECISIONS: &[FlagRow<ReuseOutcome, 6>] = &[
    FlagRow {
        when: [IS, ANY, ANY, ANY, ANY, ANY],
        out: ReuseOutcome {
            op: ReuseVerdict::RejectInlineWaiver,
            status: "blocked",
            is_clean: false,
            error_code: Some("REUSE_INLINE_WAIVER_FORBIDDEN"),
        },
    },
    FlagRow {
        when: [NOT, IS, ANY, ANY, ANY, ANY],
        out: ReuseOutcome {
            op: ReuseVerdict::RejectInvalidWaiver,
            status: "blocked",
            is_clean: false,
            error_code: Some("REUSE_WAIVER_INVALID"),
        },
    },
    FlagRow {
        when: [NOT, NOT, IS, ANY, ANY, ANY],
        out: ReuseOutcome {
            op: ReuseVerdict::FailTableStandard,
            status: "failed",
            is_clean: false,
            error_code: Some("REUSE_TABLE_STANDARD_VIOLATION"),
        },
    },
    FlagRow {
        when: [NOT, NOT, NOT, IS, ANY, ANY],
        out: ReuseOutcome {
            op: ReuseVerdict::FailTableOverlap,
            status: "failed",
            is_clean: false,
            error_code: Some("REUSE_TABLE_OVERLAP"),
        },
    },
    FlagRow {
        when: [NOT, NOT, NOT, NOT, IS, ANY],
        out: ReuseOutcome {
            op: ReuseVerdict::FailCodeDuplicate,
            status: "failed",
            is_clean: false,
            error_code: Some("REUSE_CODE_DUPLICATE"),
        },
    },
    FlagRow {
        when: [NOT, NOT, NOT, NOT, NOT, IS],
        out: ReuseOutcome {
            op: ReuseVerdict::FailBaselineRegression,
            status: "failed",
            is_clean: false,
            error_code: Some("REUSE_BASELINE_REGRESSION"),
        },
    },
    FlagRow {
        when: [NOT, NOT, NOT, NOT, NOT, NOT],
        out: ReuseOutcome {
            op: ReuseVerdict::Clean,
            status: "clean",
            is_clean: true,
            error_code: None,
        },
    },
];

pub(crate) fn evaluate_reuse(facts: [bool; 6]) -> Result<ReuseOutcome, String> {
    lut::pla_unique(
        REUSE_DECISIONS,
        |row| matches_flag_row_n(&row.when, &facts),
        |row| Ok(row.out),
    )
    .map_err(str::to_string)
}

pub(crate) fn verdict_to_result(row: ReuseOutcome, detail: String) -> Result<&'static str, String> {
    mux::select_result(
        row.is_clean,
        row.status,
        format!(
            "{}: {detail}",
            row.error_code.unwrap_or("REUSE_GATE_FAILED")
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expected_verdict(f: [bool; 6]) -> ReuseVerdict {
        let [inline_waiver, invalid_waiver, table_std, table_overlap, code_dup, baseline_reg] = f;
        if inline_waiver {
            ReuseVerdict::RejectInlineWaiver
        } else if invalid_waiver {
            ReuseVerdict::RejectInvalidWaiver
        } else if table_std {
            ReuseVerdict::FailTableStandard
        } else if table_overlap {
            ReuseVerdict::FailTableOverlap
        } else if code_dup {
            ReuseVerdict::FailCodeDuplicate
        } else if baseline_reg {
            ReuseVerdict::FailBaselineRegression
        } else {
            ReuseVerdict::Clean
        }
    }

    #[test]
    fn exhaustive_truth_table_covers_all_64_combinations_uniquely() {
        for mask in 0..64u8 {
            let facts = [
                (mask & 1) != 0,
                (mask & 2) != 0,
                (mask & 4) != 0,
                (mask & 8) != 0,
                (mask & 16) != 0,
                (mask & 32) != 0,
            ];
            let row = evaluate_reuse(facts)
                .unwrap_or_else(|e| panic!("mask={mask} facts={facts:?} err={e}"));
            assert_eq!(
                row.op,
                expected_verdict(facts),
                "mask={mask} facts={facts:?}"
            );
            assert_eq!(row.is_clean, row.op == ReuseVerdict::Clean);
        }
    }

    #[test]
    fn changing_a_table_row_changes_the_evaluated_verdict() {
        let facts = [false, false, false, false, false, true];
        let baseline = lut::pla_unique(
            REUSE_DECISIONS,
            |row| matches_flag_row_n(&row.when, &facts),
            |row| Ok(row.out.op),
        )
        .unwrap();
        assert_eq!(baseline, ReuseVerdict::FailBaselineRegression);

        let mutated: Vec<FlagRow<ReuseOutcome, 6>> = REUSE_DECISIONS
            .iter()
            .map(|row| FlagRow {
                when: row.when,
                out: if row.out.op == ReuseVerdict::FailBaselineRegression {
                    ReuseOutcome {
                        op: ReuseVerdict::Clean,
                        status: "clean",
                        is_clean: true,
                        error_code: None,
                    }
                } else {
                    row.out
                },
            })
            .collect();
        let after = lut::pla_unique(
            &mutated,
            |row| matches_flag_row_n(&row.when, &facts),
            |row| Ok(row.out.op),
        )
        .unwrap();
        assert_eq!(after, ReuseVerdict::Clean);
    }

    #[test]
    fn verdict_to_result_maps_clean_blocked_and_failed() {
        let clean = evaluate_reuse([false; 6]).unwrap();
        assert_eq!(verdict_to_result(clean, String::new()), Ok("clean"));

        let blocked = evaluate_reuse([true, false, false, false, false, false]).unwrap();
        let err = verdict_to_result(blocked, "inline found".into()).unwrap_err();
        assert!(err.starts_with("REUSE_INLINE_WAIVER_FORBIDDEN:"));
        assert_eq!(blocked.status, "blocked");

        let failed = evaluate_reuse([false, false, false, true, false, false]).unwrap();
        let err = verdict_to_result(failed, "overlap found".into()).unwrap_err();
        assert!(err.starts_with("REUSE_TABLE_OVERLAP:"));
        assert_eq!(failed.status, "failed");
    }
}
