use super::*;
use std::collections::BTreeMap;

#[test]
fn pairing_repair_synthesizes_missing_and_drops_orphans() {
    let policy = serde_json::json!({
        "missing_tool_note_template": "missing:{name}"
    });
    let req = serde_json::json!({
        "op": "sanitize_pairing",
        "messages": [
            { "role": "tool", "toolCallId": "orphan", "content": "x" },
            { "role": "assistant", "content": "", "toolCalls": [{ "callId": "c1", "name": "fs.read" }] }
        ]
    });
    let mut out = vec![0u8; 8192];
    let n = eval_bytes(
        policy.to_string().as_bytes(),
        req.to_string().as_bytes(),
        &mut out,
    );
    assert!(n > 0);
    let parsed: SanitizePairingOutput = serde_json::from_slice(&out[..n as usize]).unwrap();
    assert_eq!(parsed.synthesized_pairs, 1);
    assert_eq!(parsed.dropped_orphans, 1);
    assert_eq!(parsed.messages[1].content, "missing:fs.read");
}

#[test]
fn reduce_tool_batch_prunes_head_tail_and_trips_spin_breaker() {
    let policy = serde_json::json!({
        "head_percent": 50,
        "max_tool_chars": 64,
        "omit_notice_template": "...({omitted}{spill})...",
        "spill_notice_template": "@{path}",
        "spin_failure_threshold": 2,
        "spin_reason_template": "spin:{tool}:{count}"
    });
    let long_out = "A".repeat(40) + &"B".repeat(40);
    let req = serde_json::json!({
        "op": "reduce_tool_batch",
        "prev_failed_tool": "shell.exec",
        "prev_consecutive_failures": 1,
        "items": [{
            "index": 0,
            "callId": "c1",
            "name": "shell.exec",
            "ok": false,
            "output": long_out,
            "durationMs": 12,
            "spillPath": "/tmp/s.log"
        }]
    });
    let mut out = vec![0u8; 8192];
    let n = eval_bytes(
        policy.to_string().as_bytes(),
        req.to_string().as_bytes(),
        &mut out,
    );
    assert!(n > 0);
    let parsed: ReduceToolBatchOutput = serde_json::from_slice(&out[..n as usize]).unwrap();
    assert_eq!(parsed.consecutive_failures, 2);
    assert_eq!(
        parsed.runaway_spin_reason.as_deref(),
        Some("spin:shell.exec:2")
    );
    assert!(parsed.paired_messages[0]
        .content
        .contains("...(16@/tmp/s.log)..."));
}

#[test]
fn trims_call_ids_drops_empty_invalid_assistant_and_avoids_prune_overflow() {
    let mut msgs = vec![
        HygieneMessage {
            role: HygieneRole::Assistant,
            content: " ".into(),
            tool_calls: vec![HygieneToolCall {
                call_id: "   ".into(),
                name: "bad".into(),
                arguments: BTreeMap::new(),
            }],
            tool_call_id: None,
        },
        HygieneMessage {
            role: HygieneRole::Assistant,
            content: "".into(),
            tool_calls: vec![HygieneToolCall {
                call_id: " c1 ".into(),
                name: "fs.read".into(),
                arguments: BTreeMap::new(),
            }],
            tool_call_id: None,
        },
        HygieneMessage {
            role: HygieneRole::Tool,
            content: "ok".into(),
            tool_calls: Vec::new(),
            tool_call_id: Some("c1 ".into()),
        },
    ];
    assert!(has_unpaired_tool_calls(&msgs));
    let (synth, dropped) = sanitize_tool_call_pairing(&mut msgs, "missing:{name}");
    assert_eq!((synth, dropped), (0, 0));
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0].tool_calls[0].call_id, "c1");
    assert_eq!(msgs[1].tool_call_id.as_deref(), Some("c1"));
    assert!(!has_unpaired_tool_calls(&msgs));

    let huge_policy = HygienePolicyTable {
        missing_tool_note_template: "missing:{name}".into(),
        head_percent: 50,
        max_tool_chars: usize::MAX,
        omit_notice_template: "...".into(),
        spill_notice_template: "".into(),
        spin_failure_threshold: 0,
        spin_reason_template: "".into(),
    };
    let out = prune_tool_result_head_tail(&huge_policy, "t", true, 1, "short", None);
    assert!(out.ends_with("\nshort"));
    assert_eq!(chip_eval(100, 16, 200, 16, 108, 8), ERR_INVALID_POINTER);
}
