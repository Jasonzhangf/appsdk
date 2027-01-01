// @chip:circuit-pure
use crate::operators::facts::policy::decide_flag_pla_n;
use pipeline_runtime::operators::{
    flag_lut::{FlagRow, ANY, IS, NOT},
    logic, mux,
};

pub(crate) const RECEIPT_SCHEMA: &str = "appsdk-chip-change-receipt/v1";
pub(crate) const RECEIPT_KIND_BUGFIX: &str = "bugfix";
pub(crate) const RECEIPT_KIND_SPLIT: &str = "split";
pub(crate) const SPLIT_MIN_TARGETS: usize = 2;
pub(crate) const SPLIT_REASON_MIN_LEN: usize = 12;
pub(crate) const SPLIT_SIMILARITY_MIN_TOKENS: usize = 40;
pub(crate) const SPLIT_SIMILARITY_THRESHOLD: f64 = 0.75;
pub(crate) const SPLIT_NGRAM_SIZE: usize = 5;

// @table:config id=gate.root_cause_layers object=BugReceipt module=gate
pub(crate) const ROOT_CAUSE_LAYERS: &[&str] = &[
    "ontology",
    "fsm_transition",
    "permission",
    "cold_table",
    "chip_operator",
    "circuit_wiring",
];

// @table:config id=gate.managed_hook_script object=CommitHook module=gate
pub(crate) const MANAGED_HOOK_CONTENT: &str = "#!/usr/bin/env bash\nexec appsdk gate pre-commit\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreCommitVerdict {
    AllowSkip,
    Allow,
    WarnAllowMissingBin,
    BlockMissingBin,
    BlockRc1,
    BlockRc4,
    WarnAllowRc2,
    BlockRc2Strict,
    BlockUnexpected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PreCommitOutcome {
    pub verdict: PreCommitVerdict,
    pub exit_code: i32,
}

// Exhaustive decision table over:
// [has_config, bin_found, nn_required, rc_is_0, rc_is_1, rc_is_4, rc_is_2, strict_incomplete]
// @table:decisions id=gate.precommit hit=unique object=PreCommitGate module=gate
pub(crate) const PRECOMMIT_DECISIONS: &[FlagRow<PreCommitOutcome, 8>] = &[
    FlagRow {
        when: [NOT, ANY, ANY, ANY, ANY, ANY, ANY, ANY],
        out: PreCommitOutcome {
            verdict: PreCommitVerdict::AllowSkip,
            exit_code: 0,
        },
    },
    FlagRow {
        when: [IS, NOT, IS, ANY, ANY, ANY, ANY, ANY],
        out: PreCommitOutcome {
            verdict: PreCommitVerdict::BlockMissingBin,
            exit_code: 1,
        },
    },
    FlagRow {
        when: [IS, NOT, NOT, ANY, ANY, ANY, ANY, ANY],
        out: PreCommitOutcome {
            verdict: PreCommitVerdict::WarnAllowMissingBin,
            exit_code: 0,
        },
    },
    FlagRow {
        when: [IS, IS, ANY, IS, ANY, ANY, ANY, ANY],
        out: PreCommitOutcome {
            verdict: PreCommitVerdict::Allow,
            exit_code: 0,
        },
    },
    FlagRow {
        when: [IS, IS, ANY, NOT, IS, ANY, ANY, ANY],
        out: PreCommitOutcome {
            verdict: PreCommitVerdict::BlockRc1,
            exit_code: 1,
        },
    },
    FlagRow {
        when: [IS, IS, ANY, NOT, NOT, IS, ANY, ANY],
        out: PreCommitOutcome {
            verdict: PreCommitVerdict::BlockRc4,
            exit_code: 4,
        },
    },
    FlagRow {
        when: [IS, IS, ANY, NOT, NOT, NOT, IS, IS],
        out: PreCommitOutcome {
            verdict: PreCommitVerdict::BlockRc2Strict,
            exit_code: 2,
        },
    },
    FlagRow {
        when: [IS, IS, ANY, NOT, NOT, NOT, IS, NOT],
        out: PreCommitOutcome {
            verdict: PreCommitVerdict::WarnAllowRc2,
            exit_code: 0,
        },
    },
    FlagRow {
        when: [IS, IS, ANY, NOT, NOT, NOT, NOT, ANY],
        out: PreCommitOutcome {
            verdict: PreCommitVerdict::BlockUnexpected,
            exit_code: 1,
        },
    },
];

// Exhaustive decision table over [omitted_staged_chip, touches_chip]
// @table:decisions id=gate.check_scope hit=unique object=ChipGate module=gate
pub(crate) const CHECK_SCOPE_DECISIONS: &[FlagRow<&'static str, 2>] = &[
    FlagRow {
        when: [IS, ANY],
        out: "OMITTED_STAGED_CHIP",
    },
    FlagRow {
        when: [NOT, NOT],
        out: "pass_non_chip",
    },
    FlagRow {
        when: [NOT, IS],
        out: "check_chip",
    },
];

// Exhaustive decision table over [whitebox_red, blackbox_red, whitebox_green, blackbox_green]
// @table:decisions id=gate.bug_red_green hit=unique object=BugReceipt module=gate
pub(crate) const BUG_RED_GREEN_DECISIONS: &[FlagRow<bool, 4>] = &[
    FlagRow {
        when: [IS, IS, IS, IS],
        out: true,
    },
    FlagRow {
        when: [NOT, ANY, ANY, ANY],
        out: false,
    },
    FlagRow {
        when: [IS, NOT, ANY, ANY],
        out: false,
    },
    FlagRow {
        when: [IS, IS, NOT, ANY],
        out: false,
    },
    FlagRow {
        when: [IS, IS, IS, NOT],
        out: false,
    },
];

pub(crate) fn decide_pre_commit(
    has_config: bool,
    bin_found: bool,
    nn_required: bool,
    rc: Option<i32>,
    strict_incomplete: bool,
) -> PreCommitOutcome {
    let raw_rc = rc.unwrap_or(-1);
    let facts = [
        has_config,
        bin_found,
        nn_required,
        raw_rc == 0,
        raw_rc == 1,
        raw_rc == 4,
        raw_rc == 2,
        strict_incomplete,
    ];
    let out = decide_flag_pla_n(
        PRECOMMIT_DECISIONS,
        facts,
        PreCommitOutcome {
            verdict: PreCommitVerdict::BlockUnexpected,
            exit_code: 1,
        },
    );
    PreCommitOutcome {
        verdict: out.verdict,
        exit_code: mux::mux2(
            out.verdict == PreCommitVerdict::BlockUnexpected,
            raw_rc,
            out.exit_code,
        ),
    }
}

pub(crate) fn decide_check_scope(omitted: bool, touches_chip: bool) -> &'static str {
    decide_flag_pla_n(CHECK_SCOPE_DECISIONS, [omitted, touches_chip], "check_chip")
}

pub(crate) fn decide_bug_red_green(
    wb_red: bool,
    bb_red: bool,
    wb_green: bool,
    bb_green: bool,
) -> bool {
    decide_flag_pla_n(
        BUG_RED_GREEN_DECISIONS,
        [wb_red, bb_red, wb_green, bb_green],
        false,
    )
}

pub(crate) fn is_valid_root_cause_layer(layer: &str) -> bool {
    ROOT_CAUSE_LAYERS.contains(&layer)
}

pub(crate) fn is_dual_red(wb_exit: i32, bb_exit: i32) -> bool {
    logic::and(wb_exit != 0, bb_exit != 0)
}

pub(crate) fn is_dual_green(wb_exit: i32, bb_exit: i32) -> bool {
    logic::and(wb_exit == 0, bb_exit == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precommit_policy_matches_exact_contract() {
        assert_eq!(
            decide_pre_commit(false, false, true, Some(1), true).verdict,
            PreCommitVerdict::AllowSkip
        );
        assert_eq!(
            decide_pre_commit(true, false, false, None, false).exit_code,
            0
        );
        assert_eq!(
            decide_pre_commit(true, false, true, None, false).exit_code,
            1
        );
        assert_eq!(
            decide_pre_commit(true, true, false, Some(0), false).exit_code,
            0
        );
        assert_eq!(
            decide_pre_commit(true, true, false, Some(1), false).exit_code,
            1
        );
        assert_eq!(
            decide_pre_commit(true, true, false, Some(4), false).exit_code,
            4
        );
        assert_eq!(
            decide_pre_commit(true, true, false, Some(2), false).exit_code,
            0
        );
        assert_eq!(
            decide_pre_commit(true, true, false, Some(2), true).exit_code,
            2
        );
        assert_eq!(
            decide_pre_commit(true, true, false, Some(9), false).exit_code,
            9
        );
    }

    #[test]
    fn bug_red_green_table_requires_all_four() {
        assert!(decide_bug_red_green(true, true, true, true));
        assert!(!decide_bug_red_green(false, true, true, true));
        assert!(!decide_bug_red_green(true, false, true, true));
        assert!(!decide_bug_red_green(true, true, false, true));
        assert!(!decide_bug_red_green(true, true, true, false));
    }
}
