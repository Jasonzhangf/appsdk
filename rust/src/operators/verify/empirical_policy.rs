// @chip:circuit-pure
use pipeline_runtime::operators::{logic, lut, mux};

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

pub(crate) struct EmpiricalDecisionRow {
    pub state: &'static str,
    pub fact: [Option<bool>; 6],
    pub op: EmpiricalVerdict,
    pub status: Option<&'static str>,
    pub error_code: Option<&'static str>,
}

// Exhaustive, pairwise-disjoint truth table over:
// [declared, skill_present, sections_complete, features_indexed, features_valid, helpers_executable]
// @table:decisions object=VerificationSkill module=verify
pub(crate) const EMPIRICAL_DECISIONS: &[EmpiricalDecisionRow] = &[
    EmpiricalDecisionRow {
        state: "absent",
        fact: [Some(false), Some(false), None, None, None, None],
        op: EmpiricalVerdict::Unconfigured,
        status: Some("unconfigured"),
        error_code: None,
    },
    EmpiricalDecisionRow {
        state: "declared_missing",
        fact: [Some(true), Some(false), None, None, None, None],
        op: EmpiricalVerdict::RejectMissing,
        status: None,
        error_code: Some("VERIFICATION_SKILL_MISSING"),
    },
    EmpiricalDecisionRow {
        state: "sections_incomplete",
        fact: [None, Some(true), Some(false), None, None, None],
        op: EmpiricalVerdict::RejectMissingSections,
        status: None,
        error_code: Some("VERIFICATION_SKILL_SECTIONS_INCOMPLETE"),
    },
    EmpiricalDecisionRow {
        state: "features_unindexed",
        fact: [None, Some(true), Some(true), Some(false), None, None],
        op: EmpiricalVerdict::RejectFeatureIndexDrift,
        status: None,
        error_code: Some("VERIFICATION_FEATURE_INDEX_DRIFT"),
    },
    EmpiricalDecisionRow {
        state: "features_invalid",
        fact: [None, Some(true), Some(true), Some(true), Some(false), None],
        op: EmpiricalVerdict::RejectFeatureContractInvalid,
        status: None,
        error_code: Some("VERIFICATION_FEATURE_CONTRACT_INVALID"),
    },
    EmpiricalDecisionRow {
        state: "helpers_non_executable",
        fact: [
            None,
            Some(true),
            Some(true),
            Some(true),
            Some(true),
            Some(false),
        ],
        op: EmpiricalVerdict::RejectHelperNotExecutable,
        status: None,
        error_code: Some("VERIFICATION_HELPER_NOT_EXECUTABLE"),
    },
    EmpiricalDecisionRow {
        state: "valid",
        fact: [
            None,
            Some(true),
            Some(true),
            Some(true),
            Some(true),
            Some(true),
        ],
        op: EmpiricalVerdict::Configured,
        status: Some("configured"),
        error_code: None,
    },
];

fn row_matches(rule: &[Option<bool>; 6], actual: &[bool; 6]) -> bool {
    logic::all(&[
        lut::cell_eq(rule[0], actual[0]),
        lut::cell_eq(rule[1], actual[1]),
        lut::cell_eq(rule[2], actual[2]),
        lut::cell_eq(rule[3], actual[3]),
        lut::cell_eq(rule[4], actual[4]),
        lut::cell_eq(rule[5], actual[5]),
    ])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EmpiricalOutcome {
    pub op: EmpiricalVerdict,
    pub status: Option<&'static str>,
    pub error_code: Option<&'static str>,
}

pub(crate) fn evaluate_empirical(facts: [bool; 6]) -> Result<EmpiricalOutcome, String> {
    lut::pla_unique(
        EMPIRICAL_DECISIONS,
        |row| row_matches(&row.fact, &facts),
        |row| {
            Ok(EmpiricalOutcome {
                op: row.op,
                status: row.status,
                error_code: row.error_code,
            })
        },
    )
    .map_err(|error| error.to_string())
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
            |row| row_matches(&row.fact, &facts),
            |row| Ok(row.op),
        )
        .unwrap();
        assert_eq!(baseline, EmpiricalVerdict::RejectHelperNotExecutable);

        let mutated: Vec<EmpiricalDecisionRow> = EMPIRICAL_DECISIONS
            .iter()
            .map(|row| EmpiricalDecisionRow {
                state: row.state,
                fact: row.fact,
                op: if row.state == "helpers_non_executable" {
                    EmpiricalVerdict::Configured
                } else {
                    row.op
                },
                status: row.status,
                error_code: row.error_code,
            })
            .collect();
        let after = lut::pla_unique(
            &mutated,
            |row| row_matches(&row.fact, &facts),
            |row| Ok(row.op),
        )
        .unwrap();
        assert_eq!(after, EmpiricalVerdict::Configured);
    }
}
