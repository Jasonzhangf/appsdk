use super::*;
use serde_json::Value;

pub(crate) fn run_eval(policy: Value, req: Value) -> DecodeOutcome {
    let mut out = vec![0u8; 32_768];
    let n = eval_bytes(
        policy.to_string().as_bytes(),
        req.to_string().as_bytes(),
        &mut out,
    );
    assert!(n > 0, "expected positive byte count, got {n}");
    serde_json::from_slice(&out[..n as usize]).unwrap()
}

#[test]
fn decodes_anthropic_stream_with_chunks_usage_and_timing() {
    let policy = serde_json::json!({
        "protocol": "anthropic",
        "preserve_chunk_boundaries": true
    });
    let req = serde_json::json!({
        "model": "claude-sonnet-4",
        "duration_ms": 1000,
        "first_token_ms": 200,
        "wire_to_internal_tools": { "fs__read": "fs.read" },
        "sse_data_lines": [
            r#"{"type":"message_start","message":{"usage":{"input_tokens":100,"cache_read_input_tokens":800,"cache_creation_input_tokens":100}}}"#,
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"plan"}}"#,
            r#"{"type":"content_block_stop","index":0}"#,
            r#"{"type":"content_block_start","index":1,"content_block":{"type":"text","text":"a"}}"#,
            r#"{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"b"}}"#,
            r#"{"type":"content_block_stop","index":1}"#,
            r#"{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"t1","name":"fs__read"}}"#,
            r#"{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"a\"}"}}"#,
            r#"{"type":"content_block_stop","index":2}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":40}}"#,
            r#"{"type":"message_stop"}"#
        ]
    });
    let DecodeOutcome::Ok(parsed) = run_eval(policy, req) else {
        panic!("expected DecodeOutcome::Ok");
    };
    assert_eq!(parsed.text, "ab");
    assert_eq!(parsed.text_chunks, Some(vec!["a".into(), "b".into()]));
    assert_eq!(parsed.reasoning, "plan");
    assert_eq!(parsed.reasoning_chunks, Some(vec!["plan".into()]));
    assert_eq!(parsed.tool_calls[0].name, "fs.read");
    let usage = parsed.usage.unwrap();
    assert_eq!(usage.input_tokens, Some(1000));
    assert_eq!(usage.cached_input_tokens, Some(800));
    assert_eq!(parsed.timing.cache_hit_rate, Some(80.0));
    assert_eq!(parsed.timing.tokens_per_sec, 50.0);
}

#[test]
fn decodes_responses_stream_and_preserves_chunk_boundaries() {
    let policy = serde_json::json!({
        "protocol": "responses",
        "preserve_chunk_boundaries": true
    });
    let req = serde_json::json!({
        "model": "gpt-test",
        "duration_ms": 500,
        "first_token_ms": 100,
        "sse_data_lines": [
            r#"{"type":"response.reasoning.delta","delta":"step1 "}"#,
            r#"{"type":"response.reasoning_text.delta","delta":"step2"}"#,
            r#"{"type":"response.output_text.delta","delta":"hello "}"#,
            r#"{"type":"response.output_text.delta","delta":"world"}"#,
            r#"{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":50,"output_tokens":20}}}"#
        ]
    });
    let DecodeOutcome::Ok(parsed) = run_eval(policy, req) else {
        panic!("expected DecodeOutcome::Ok");
    };
    assert_eq!(parsed.text, "hello world");
    assert_eq!(
        parsed.text_chunks,
        Some(vec!["hello ".into(), "world".into()])
    );
    assert_eq!(parsed.reasoning, "step1 step2");
    assert_eq!(
        parsed.reasoning_chunks,
        Some(vec!["step1 ".into(), "step2".into()])
    );
}

#[test]
fn decodes_direct_non_stream_anthropic_json_and_errors() {
    let policy = serde_json::json!({
        "protocol": "anthropic",
        "allow_double_underscore_tool_fallback": true
    });
    let req = serde_json::json!({
        "model": "claude-sonnet-4",
        "duration_ms": 200,
        "json_response": {
            "stop_reason": "tool_use",
            "usage": { "input_tokens": 20, "cache_read_input_tokens": 80, "output_tokens": 10 },
            "content": [
                { "type": "thinking", "thinking": "check" },
                { "type": "text", "text": "ok" },
                { "type": "tool_use", "id": "tu1", "name": "fs__stat", "input": { "path": "." } }
            ]
        }
    });
    let DecodeOutcome::Ok(parsed) = run_eval(policy.clone(), req) else {
        panic!("expected DecodeOutcome::Ok");
    };
    assert_eq!(parsed.text, "ok");
    assert_eq!(parsed.reasoning, "check");
    assert_eq!(parsed.tool_calls[0].name, "fs.stat");
    assert_eq!(parsed.text_chunks, None);

    let max_tok = serde_json::json!({
        "model": "claude-sonnet-4",
        "json_response": {
            "stop_reason": "max_tokens",
            "content": [{ "type": "text", "text": "cut" }]
        }
    });
    let DecodeOutcome::Error(err) = run_eval(policy.clone(), max_tok) else {
        panic!("expected error");
    };
    assert_eq!(err.error_code, "provider.incomplete");
    assert!(err.retryable);

    let refused = serde_json::json!({
        "model": "claude-sonnet-4",
        "json_response": {
            "stop_reason": "refusal",
            "content": []
        }
    });
    let DecodeOutcome::Error(err) = run_eval(policy.clone(), refused) else {
        panic!("expected error");
    };
    assert_eq!(err.error_code, "provider.error");
    assert!(!err.retryable);

    let missing_content = serde_json::json!({
        "model": "claude-sonnet-4",
        "json_response": { "stop_reason": "end_turn" }
    });
    let DecodeOutcome::Error(err) = run_eval(policy, missing_content) else {
        panic!("expected error");
    };
    assert_eq!(err.error_code, "provider.parse");
    assert!(!err.retryable);
}

#[test]
fn decodes_direct_non_stream_responses_json_reconciles_output_text_and_errors() {
    let policy = serde_json::json!({
        "protocol": "responses",
        "transient_error_kinds": ["rate_limit_error"]
    });
    let multi_msg = serde_json::json!({
        "model": "gpt-test",
        "preserve_chunk_boundaries": true,
        "json_response": {
            "status": "completed",
            "output_text": "final answer",
            "output": [
                { "type": "message", "content": [{ "type": "output_text", "text": "preamble" }] },
                { "type": "message", "content": [{ "type": "output_text", "text": "final answer" }] }
            ],
            "usage": { "input_tokens": 100, "output_tokens": 10 }
        }
    });
    let DecodeOutcome::Ok(parsed) = run_eval(policy.clone(), multi_msg) else {
        panic!("expected ok");
    };
    assert_eq!(parsed.text, "final answer");
    assert_eq!(parsed.text_chunks, Some(vec!["final answer".into()]));

    let conflict = serde_json::json!({
        "model": "gpt-test",
        "json_response": {
            "status": "completed",
            "output_text": "different",
            "output": [
                { "type": "message", "content": [{ "type": "output_text", "text": "actual" }] }
            ]
        }
    });
    let DecodeOutcome::Error(err) = run_eval(policy.clone(), conflict) else {
        panic!("expected error");
    };
    assert_eq!(err.error_code, "provider.parse");
    assert!(!err.retryable);

    let missing_status = serde_json::json!({
        "model": "gpt-test",
        "json_response": { "output": [] }
    });
    let DecodeOutcome::Error(err) = run_eval(policy.clone(), missing_status) else {
        panic!("expected error");
    };
    assert_eq!(err.error_code, "provider.incomplete");
    assert!(err.retryable);

    let upstream_err = serde_json::json!({
        "model": "gpt-test",
        "json_response": {
            "error": { "type": "rate_limit_error", "message": "slow down" }
        }
    });
    let DecodeOutcome::Error(err) = run_eval(policy, upstream_err) else {
        panic!("expected error");
    };
    assert_eq!(err.error_code, "provider.error");
    assert!(err.retryable);
    assert_eq!(err.message, "slow down");
    assert_eq!(err.upstream_kind.as_deref(), Some("rate_limit_error"));
}
