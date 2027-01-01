use super::*;

fn mk_msg(role: &str, content: &str) -> BudgetMessage {
    BudgetMessage {
        role: role.to_string(),
        content: content.to_string(),
        image_count: 0,
        tool_calls: Vec::new(),
        tool_call_id: None,
    }
}

#[test]
fn incremental_cursor_matches_full_rescan() {
    let policy = BudgetPolicyTable {
        window_tokens: 100_000,
        threshold_percent: 90,
        output_reserve_tokens: 4096,
        thinking_reserve_tokens: 0,
        rotation_interval_steps: 25,
        keep_recent_steps: 10,
        per_message_overhead: 16,
        image_tokens: 2048,
        reject_code: "context.budget".into(),
        reject_prefix: None,
        fail_closed_on_reject: false,
    };
    let msgs = vec![
        mk_msg("system", "Static system instructions"),
        mk_msg("user", "First user question"),
        mk_msg("assistant", "Assistant response"),
        mk_msg("tool", "Tool output payload"),
    ];
    let step1 = evaluate_budget(
        &policy,
        &BudgetEvalInput {
            stage: BudgetStage::Live,
            cursor: TokenCursor::default(),
            force_rescan: false,
            frozen_len: 1,
            steps_since_checkpoint: 1,
            new_fold_boundary: 0,
            tools_tokens: None,
            tools: Vec::new(),
            messages: msgs[..2].to_vec(),
            transient_prompt: None,
        },
    )
    .unwrap();

    let step2 = evaluate_budget(
        &policy,
        &BudgetEvalInput {
            stage: BudgetStage::Live,
            cursor: step1.next_cursor,
            force_rescan: false,
            frozen_len: 1,
            steps_since_checkpoint: 2,
            new_fold_boundary: 0,
            tools_tokens: None,
            tools: Vec::new(),
            messages: msgs.clone(),
            transient_prompt: None,
        },
    )
    .unwrap();

    let full = evaluate_budget(
        &policy,
        &BudgetEvalInput {
            stage: BudgetStage::Live,
            cursor: TokenCursor::default(),
            force_rescan: true,
            frozen_len: 1,
            steps_since_checkpoint: 2,
            new_fold_boundary: 0,
            tools_tokens: None,
            tools: Vec::new(),
            messages: msgs,
            transient_prompt: None,
        },
    )
    .unwrap();

    assert_eq!(step2, full);
}

#[test]
fn fail_closed_errors_never_mutate_output_buffer() {
    let mut out = [0xAAu8; 32];
    assert_eq!(eval_bytes(b"{}", b"{}", &mut out), ERR_INVALID_TABLE);
    assert_eq!(
        eval_bytes(
            br#"{"window_tokens":0,"threshold_percent":90}"#,
            br#"{"stage":"live"}"#,
            &mut out
        ),
        ERR_INVALID_TABLE
    );
    assert_eq!(
        eval_bytes(
            br#"{"window_tokens":10000,"threshold_percent":90}"#,
            b"bad",
            &mut out
        ),
        ERR_INVALID_INPUT
    );
    assert_eq!(
        eval_bytes(
            br#"{"window_tokens":5000,"threshold_percent":80,"output_reserve_tokens":4000,"fail_closed_on_reject":true}"#,
            br#"{"stage":"final","messages":[{"role":"user","content":"hello world"}]}"#,
            &mut out
        ),
        ERR_OUTPUT_TOO_SMALL
    );
    assert!(out.iter().all(|b| *b == 0xAA));
}

#[test]
fn saturates_overflow_rescans_corrupt_cursor_and_rejects_overlap() {
    let policy = BudgetPolicyTable {
        window_tokens: 100_000,
        threshold_percent: 90,
        output_reserve_tokens: 4096,
        thinking_reserve_tokens: 0,
        rotation_interval_steps: 0,
        keep_recent_steps: 10,
        per_message_overhead: 16,
        image_tokens: usize::MAX,
        reject_code: "context.budget".into(),
        reject_prefix: None,
        fail_closed_on_reject: false,
    };
    let overflow_msg = BudgetMessage {
        role: "user".to_string(),
        content: "img".to_string(),
        image_count: 2,
        tool_calls: Vec::new(),
        tool_call_id: None,
    };
    let plan = evaluate_budget(
        &policy,
        &BudgetEvalInput {
            stage: BudgetStage::Live,
            cursor: TokenCursor::default(),
            force_rescan: false,
            frozen_len: 0,
            steps_since_checkpoint: 1,
            new_fold_boundary: 0,
            tools_tokens: Some(10),
            tools: Vec::new(),
            messages: vec![overflow_msg],
            transient_prompt: None,
        },
    )
    .unwrap();
    assert_eq!(plan.estimated_tokens, usize::MAX);

    let clean_policy = BudgetPolicyTable {
        image_tokens: 2048,
        ..policy
    };
    let rescanned = evaluate_budget(
        &clean_policy,
        &BudgetEvalInput {
            stage: BudgetStage::Live,
            cursor: TokenCursor {
                scanned_len: 0,
                running_tokens: 99_999,
                frozen_tokens: 0,
                frozen_scanned_len: 0,
            },
            force_rescan: false,
            frozen_len: 0,
            steps_since_checkpoint: 1,
            new_fold_boundary: 0,
            tools_tokens: Some(10),
            tools: Vec::new(),
            messages: vec![mk_msg("user", "hi")],
            transient_prompt: None,
        },
    )
    .unwrap();
    assert!(rescanned.estimated_tokens < 100);
    assert_eq!(rescanned.next_cursor.scanned_len, 1);

    assert!(ranges_overlap(100, 16, 110, 8));
    assert!(!ranges_overlap(100, 16, 116, 8));
    assert!(!ranges_overlap(100, 0, 100, 8));
    assert_eq!(chip_eval(100, 16, 200, 16, 108, 8), ERR_INVALID_POINTER);
    assert_eq!(chip_eval(100, 16, 200, 16, 204, 8), ERR_INVALID_POINTER);
}
