// @chip:circuit-pure
use pipeline_runtime::operators::{
    flag_lut::{FlagRow, ANY, IS, NOT},
    logic, lut, mux,
};

pub(crate) const REQUIRED_SKILL_SECTIONS: &[&str] = &[
    "## Launch",
    "## Doctor",
    "## Drive",
    "## Evidence",
    "## Cleanup",
];

pub(crate) const REQUIRED_FEATURE_HEADINGS: &[&str] = &[
    "## Sub-features",
    "## How to get to it (user POV)",
    "## Driving it with ",
    "## Gotchas",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EmpiricalVerdict {
    Unconfigured,
    Configured,
    RejectMissing,
    RejectMissingSections,
    RejectFeatureIndexDrift,
    RejectFeatureContractInvalid,
    RejectHelperNotExecutable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EmpiricalOutcome {
    pub op: EmpiricalVerdict,
    pub status: Option<&'static str>,
    pub error_code: Option<&'static str>,
}

// Exhaustive, pairwise-disjoint truth table over:
// [declared, skill_present, sections_complete, features_indexed, features_valid, helpers_executable]
// @table:decisions id=verify.empirical hit=unique object=VerificationSkill module=verify
pub(crate) const EMPIRICAL_DECISIONS: &[FlagRow<EmpiricalOutcome, 6>] = &[
    FlagRow {
        when: [NOT, NOT, ANY, ANY, ANY, ANY],
        out: EmpiricalOutcome {
            op: EmpiricalVerdict::Unconfigured,
            status: Some("unconfigured"),
            error_code: None,
        },
    },
    FlagRow {
        when: [IS, NOT, ANY, ANY, ANY, ANY],
        out: EmpiricalOutcome {
            op: EmpiricalVerdict::RejectMissing,
            status: None,
            error_code: Some("VERIFICATION_SKILL_MISSING"),
        },
    },
    FlagRow {
        when: [ANY, IS, NOT, ANY, ANY, ANY],
        out: EmpiricalOutcome {
            op: EmpiricalVerdict::RejectMissingSections,
            status: None,
            error_code: Some("VERIFICATION_SKILL_SECTIONS_INCOMPLETE"),
        },
    },
    FlagRow {
        when: [ANY, IS, IS, NOT, ANY, ANY],
        out: EmpiricalOutcome {
            op: EmpiricalVerdict::RejectFeatureIndexDrift,
            status: None,
            error_code: Some("VERIFICATION_FEATURE_INDEX_DRIFT"),
        },
    },
    FlagRow {
        when: [ANY, IS, IS, IS, NOT, ANY],
        out: EmpiricalOutcome {
            op: EmpiricalVerdict::RejectFeatureContractInvalid,
            status: None,
            error_code: Some("VERIFICATION_FEATURE_CONTRACT_INVALID"),
        },
    },
    FlagRow {
        when: [ANY, IS, IS, IS, IS, NOT],
        out: EmpiricalOutcome {
            op: EmpiricalVerdict::RejectHelperNotExecutable,
            status: None,
            error_code: Some("VERIFICATION_HELPER_NOT_EXECUTABLE"),
        },
    },
    FlagRow {
        when: [ANY, IS, IS, IS, IS, IS],
        out: EmpiricalOutcome {
            op: EmpiricalVerdict::Configured,
            status: Some("configured"),
            error_code: None,
        },
    },
];

pub(super) fn flag_row_matches_6(rule: &[Option<bool>; 6], actual: &[bool; 6]) -> bool {
    logic::all(&[
        lut::cell_eq(rule[0], actual[0]),
        lut::cell_eq(rule[1], actual[1]),
        lut::cell_eq(rule[2], actual[2]),
        lut::cell_eq(rule[3], actual[3]),
        lut::cell_eq(rule[4], actual[4]),
        lut::cell_eq(rule[5], actual[5]),
    ])
}

pub(crate) fn evaluate_empirical(facts: [bool; 6]) -> Result<EmpiricalOutcome, String> {
    lut::pla_unique(
        EMPIRICAL_DECISIONS,
        |row| flag_row_matches_6(&row.when, &facts),
        |row| Ok(row.out),
    )
    .map_err(str::to_string)
}

pub(crate) fn verdict_to_result(
    row: EmpiricalOutcome,
    detail: String,
) -> Result<&'static str, String> {
    mux::select_result(
        row.status.is_some(),
        row.status.unwrap_or("unconfigured"),
        format!(
            "{}: {detail}",
            row.error_code.unwrap_or("VERIFICATION_SKILL_INVALID")
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expected_verdict(f: [bool; 6]) -> EmpiricalVerdict {
        let [declared, present, sections, indexed, valid, exec] = f;
        if !present {
            if declared {
                EmpiricalVerdict::RejectMissing
            } else {
                EmpiricalVerdict::Unconfigured
            }
        } else if !sections {
            EmpiricalVerdict::RejectMissingSections
        } else if !indexed {
            EmpiricalVerdict::RejectFeatureIndexDrift
        } else if !valid {
            EmpiricalVerdict::RejectFeatureContractInvalid
        } else if !exec {
            EmpiricalVerdict::RejectHelperNotExecutable
        } else {
            EmpiricalVerdict::Configured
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
            let row = evaluate_empirical(facts)
                .unwrap_or_else(|e| panic!("mask={mask} facts={facts:?} err={e}"));
            assert_eq!(
                row.op,
                expected_verdict(facts),
                "mask={mask} facts={facts:?}"
            );
        }
    }

    #[test]
    fn changing_a_table_row_changes_the_evaluated_verdict() {
        let facts = [true, true, true, true, true, false];
        let baseline = lut::pla_unique(
            EMPIRICAL_DECISIONS,
            |row| flag_row_matches_6(&row.when, &facts),
            |row| Ok(row.out.op),
        )
        .unwrap();
        assert_eq!(baseline, EmpiricalVerdict::RejectHelperNotExecutable);

        let mutated: Vec<FlagRow<EmpiricalOutcome, 6>> = EMPIRICAL_DECISIONS
            .iter()
            .map(|row| FlagRow {
                when: row.when,
                out: if row.out.op == EmpiricalVerdict::RejectHelperNotExecutable {
                    EmpiricalOutcome {
                        op: EmpiricalVerdict::Configured,
                        ..row.out
                    }
                } else {
                    row.out
                },
            })
            .collect();
        let after = lut::pla_unique(
            &mutated,
            |row| flag_row_matches_6(&row.when, &facts),
            |row| Ok(row.out.op),
        )
        .unwrap();
        assert_eq!(after, EmpiricalVerdict::Configured);
    }
}
