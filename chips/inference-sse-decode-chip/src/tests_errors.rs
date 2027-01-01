use crate::tests::run_eval;
use crate::timing::CharCountingWriter;
use crate::*;
use std::io::Write;

#[test]
fn structured_sse_errors_include_tail_window_and_respect_refuse_code_mode() {
    let policy = serde_json::json!({
        "protocol": "responses",
        "transient_error_kinds": ["rate_limit_error"],
        "sse_tail_window": 2
    });
    let req = serde_json::json!({
        "model": "gpt-x",
        "sse_data_lines": [
            r#"{"type":"response.created"}"#,
            r#"{"type":"response.output_text.delta","delta":"hi"}"#,
            r#"{"type":"response.failed","response":{"error":{"type":"rate_limit_error","message":"quota exceeded"}}}"#
        ]
    });
    let DecodeOutcome::Error(err) = run_eval(policy.clone(), req) else {
        panic!("expected structured error");
    };
    assert_eq!(err.error_code, "provider.error");
    assert!(err.retryable);
    assert_eq!(err.message, "quota exceeded");
    assert_eq!(
        err.sse_tail,
        vec!["response.output_text.delta", "response.failed"]
    );

    let ant_policy = serde_json::json!({
        "protocol": "anthropic",
        "transient_error_kinds": ["overloaded_error"],
        "sse_tail_window": 2
    });
    let ant_err_req = serde_json::json!({
        "model": "claude-x",
        "sse_data_lines": [
            r#"{"type":"ping"}"#,
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":"h"}}"#,
            r#"{"type":"error","error":{"type":"overloaded_error","message":"busy"}}"#
        ]
    });
    let DecodeOutcome::Error(ant_err) = run_eval(ant_policy, ant_err_req) else {
        panic!("expected anthropic error");
    };
    assert_eq!(ant_err.error_code, "provider.error");
    assert!(ant_err.retryable);
    assert_eq!(ant_err.sse_tail, vec!["content_block_start", "error"]);

    let mut out = [0xAAu8; 64];
    assert_eq!(
        eval_bytes(
            br#"{"protocol":"responses","error_mode":"refuse_code"}"#,
            br#"{"model":"gpt-x","sse_data_lines":["{\"type\":\"response.output_text.delta\",\"delta\":\"hi\"}"]}"#,
            &mut out
        ),
        ERR_RULE_REFUSED
    );
    assert_eq!(
        eval_bytes(
            br#"{"protocol":"responses"}"#,
            br#"{"model":"gpt-x"}"#,
            &mut out
        ),
        ERR_INVALID_INPUT
    );
    assert_eq!(
        eval_bytes(
            br#"{"protocol":"responses"}"#,
            br#"{"model":"gpt-x","sse_data_lines":[],"json_response":{}}"#,
            &mut out
        ),
        ERR_INVALID_INPUT
    );
    assert!(out.iter().all(|b| *b == 0xAA));
}

#[test]
fn decodes_openai_chat_stream_json_and_errors() {
    let policy = serde_json::json!({
        "protocol": "openai-chat",
        "allow_double_underscore_tool_fallback": true,
        "preserve_chunk_boundaries": true,
        "transient_error_kinds": ["rate_limit_error"]
    });
    let req = serde_json::json!({
        "model": "qwen4-max",
        "duration_ms": 1000,
        "first_token_ms": 200,
        "wire_to_internal_tools": { "fs__read": "fs.read" },
        "sse_data_lines": [
            r#"{"object":"chat.completion.chunk","choices":[{"index":0,"delta":{"reasoning_content":"step 1"}}]}"#,
            r#"{"object":"chat.completion.chunk","choices":[{"index":0,"delta":{"content":"hello "}}]}"#,
            r#"{"object":"chat.completion.chunk","choices":[{"index":0,"delta":{"content":"world"}}]}"#,
            r#"{"object":"chat.completion.chunk","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"fs__read","arguments":"{\"path\":"}}]}}]}"#,
            r#"{"object":"chat.completion.chunk","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"a.rs\"}"}}]}}]}"#,
            r#"{"object":"chat.completion.chunk","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#,
            r#"{"object":"chat.completion.chunk","choices":[],"usage":{"prompt_tokens":100,"completion_tokens":20,"total_tokens":120,"prompt_tokens_details":{"cached_tokens":80}}}"#
        ]
    });
    let DecodeOutcome::Ok(parsed) = run_eval(policy.clone(), req) else {
        panic!("expected openai-chat ok");
    };
    assert_eq!(parsed.text, "hello world");
    assert_eq!(
        parsed.text_chunks,
        Some(vec!["hello ".into(), "world".into()])
    );
    assert_eq!(parsed.reasoning, "step 1");
    assert_eq!(parsed.reasoning_chunks, Some(vec!["step 1".into()]));
    assert_eq!(parsed.tool_calls[0].call_id, "call_1");
    assert_eq!(parsed.tool_calls[0].name, "fs.read");
    assert_eq!(parsed.tool_calls[0].arguments["path"], "a.rs");
    assert_eq!(parsed.usage.as_ref().unwrap().cached_input_tokens, Some(80));
    assert_eq!(parsed.timing.cache_hit_rate, Some(80.0));

    let json_req = serde_json::json!({
        "model": "qwen4-max",
        "duration_ms": 500,
        "json_response": {
            "choices": [{
                "finish_reason": "stop",
                "message": {
                    "role": "assistant",
                    "reasoning_content": "thought",
                    "content": "done"
                }
            }],
            "usage": { "prompt_tokens": 50, "completion_tokens": 10, "prompt_cache_hit_tokens": 25 }
        }
    });
    let DecodeOutcome::Ok(json_out) = run_eval(policy.clone(), json_req) else {
        panic!("expected openai-chat non-stream json ok");
    };
    assert_eq!(json_out.text, "done");
    assert_eq!(json_out.reasoning, "thought");
    assert_eq!(json_out.usage.unwrap().cached_input_tokens, Some(25));

    let length_req = serde_json::json!({
        "model": "qwen4-max",
        "sse_data_lines": [
            r#"{"choices":[{"index":0,"delta":{"content":"cut"},"finish_reason":"length"}]}"#
        ]
    });
    let DecodeOutcome::Error(err) = run_eval(policy.clone(), length_req) else {
        panic!("expected incomplete");
    };
    assert_eq!(err.error_code, "provider.incomplete");
    assert!(err.retryable);

    let eof_req = serde_json::json!({
        "model": "qwen4-max",
        "sse_data_lines": [
            r#"{"choices":[{"index":0,"delta":{"content":"partial"}}]}"#
        ]
    });
    let DecodeOutcome::Error(eof_err) = run_eval(policy, eof_req) else {
        panic!("expected eof incomplete");
    };
    assert_eq!(eof_err.error_code, "provider.incomplete");
    assert!(eof_err.retryable);
}

#[test]
fn responses_interleaved_calls_promote_late_call_id_and_reject_true_conflict() {
    let policy = serde_json::json!({
        "protocol": "responses",
        "preserve_chunks": false,
        "allow_double_underscore_tool_fallback": false,
        "strict_mode": true,
        "tool_name_map": {}
    });
    let req = serde_json::json!({
        "model": "auto",
        "sse_data_lines": [
            r#"{"type":"response.created","response":{"id":"resp_1"}}"#,
            r#"{"type":"response.output_item.added","item":{"type":"function_call","id":"fc_1","name":"fs_read"}}"#,
            r#"{"type":"response.function_call_arguments.delta","item_id":"fc_1","delta":"{\"path\":\"a.rs\"}"}"#,
            r#"{"type":"response.output_item.added","item":{"type":"function_call","id":"fc_2","name":"fs_read"}}"#,
            r#"{"type":"response.function_call_arguments.delta","item_id":"fc_2","delta":"{\"path\":\"b.rs\"}"}"#,
            r#"{"type":"response.output_item.added","item":{"type":"message","id":"msg_1"}}"#,
            r#"{"type":"response.content_part.added","item_id":"msg_1","part":{"type":"output_text","text":""}}"#,
            r#"{"type":"response.output_text.delta","item_id":"msg_1","delta":"checking"}"#,
            r#"{"type":"response.output_text.done","item_id":"msg_1","text":"checking"}"#,
            r#"{"type":"response.content_part.done","item_id":"msg_1","part":{"type":"output_text","text":"checking"}}"#,
            r#"{"type":"response.output_item.done","item":{"type":"message","id":"msg_1","status":"completed","content":[{"type":"output_text","text":"checking"}]}}"#,
            r#"{"type":"response.function_call_arguments.done","item_id":"fc_1","arguments":"{\"path\":\"a.rs\"}"}"#,
            r#"{"type":"response.output_item.done","item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"fs_read","status":"completed","arguments":"{\"path\":\"a.rs\"}"}}"#,
            r#"{"type":"response.function_call_arguments.done","item_id":"fc_2","arguments":"{\"path\":\"b.rs\"}"}"#,
            r#"{"type":"response.output_item.done","item":{"type":"function_call","id":"fc_2","call_id":"call_2","name":"fs_read","status":"completed","arguments":"{\"path\":\"b.rs\"}"}}"#,
            r#"{"type":"response.completed","response":{"status":"completed"}}"#
        ]
    });
    let DecodeOutcome::Ok(parsed) = run_eval(policy.clone(), req) else {
        panic!("expected late call_id promotion to decode cleanly");
    };
    assert_eq!(parsed.text, "checking");
    assert_eq!(parsed.tool_calls.len(), 2);
    assert_eq!(parsed.tool_calls[0].call_id, "call_1");
    assert_eq!(parsed.tool_calls[0].arguments["path"], "a.rs");
    assert_eq!(parsed.tool_calls[1].call_id, "call_2");
    assert_eq!(parsed.tool_calls[1].arguments["path"], "b.rs");

    let conflict_req = serde_json::json!({
        "model": "auto",
        "sse_data_lines": [
            r#"{"type":"response.created","response":{"id":"resp_2"}}"#,
            r#"{"type":"response.output_item.added","item":{"type":"function_call","id":"fc_9","call_id":"call_a","name":"fs_read"}}"#,
            r#"{"type":"response.output_item.done","item":{"type":"function_call","id":"fc_9","call_id":"call_b","name":"fs_read","status":"completed","arguments":"{}"}}"#,
            r#"{"type":"response.completed","response":{"status":"completed"}}"#
        ]
    });
    let DecodeOutcome::Error(err) = run_eval(policy, conflict_req) else {
        panic!("expected explicit call_id conflict error");
    };
    assert!(err
        .message
        .contains("function_call metadata conflicts with prior event"));
}

#[test]
fn enforces_open_block_null_summary_tool_calls_duplicate_transient_and_split_utf8() {
    let ant_policy = serde_json::json!({ "protocol": "anthropic" });
    let orphan_delta = serde_json::json!({
        "model": "claude-x",
        "sse_data_lines": [
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"orphan"}}"#,
            r#"{"type":"message_stop"}"#
        ]
    });
    let DecodeOutcome::Error(err) = run_eval(ant_policy, orphan_delta) else {
        panic!("expected orphan content_block_delta error");
    };
    assert_eq!(err.error_code, "provider.parse");
    assert!(err.message.contains("without open content block"));

    let resp_policy = serde_json::json!({
        "protocol": "responses",
        "transient_error_kinds": ["rate_limit_error", "RATE_LIMIT_ERROR"]
    });
    let null_summary = serde_json::json!({
        "model": "gpt-x",
        "json_response": {
            "status": "completed",
            "output": [
                { "type": "reasoning", "summary": null },
                { "type": "message", "content": [{ "type": "output_text", "text": "ok" }] }
            ]
        }
    });
    let DecodeOutcome::Ok(parsed) = run_eval(resp_policy.clone(), null_summary) else {
        panic!("expected null summary to be accepted");
    };
    assert_eq!(parsed.text, "ok");

    let dup_transient = serde_json::json!({
        "model": "gpt-x",
        "json_response": {
            "error": { "type": "rate_limit_error", "message": "busy" }
        }
    });
    let DecodeOutcome::Error(terr) = run_eval(resp_policy, dup_transient) else {
        panic!("expected upstream error");
    };
    assert!(terr.retryable);

    let chat_policy = serde_json::json!({ "protocol": "openai-chat" });
    let chat_sse = serde_json::json!({
        "model": "gpt-x",
        "sse_data_lines": [
            r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#
        ]
    });
    let DecodeOutcome::Error(ce1) = run_eval(chat_policy.clone(), chat_sse) else {
        panic!("expected empty tool_calls SSE error");
    };
    assert_eq!(ce1.error_code, "provider.parse");
    let chat_json = serde_json::json!({
        "model": "gpt-x",
        "json_response": {
            "choices": [{
                "finish_reason": "tool_calls",
                "message": { "role": "assistant", "content": "" }
            }]
        }
    });
    let DecodeOutcome::Error(ce2) = run_eval(chat_policy, chat_json) else {
        panic!("expected empty tool_calls JSON error");
    };
    assert_eq!(ce2.error_code, "provider.parse");

    let mut cw = CharCountingWriter::default();
    let bytes = "中".as_bytes();
    cw.write_all(&bytes[..1]).unwrap();
    cw.write_all(&bytes[1..]).unwrap();
    assert_eq!(cw.finish(), 1);
    assert_eq!(chip_eval(100, 16, 200, 16, 108, 8), ERR_INVALID_POINTER);
}
