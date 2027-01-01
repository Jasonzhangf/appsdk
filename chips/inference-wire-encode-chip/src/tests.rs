use super::*;
use serde_json::Value;

#[test]
fn encodes_anthropic_with_four_breakpoints_and_tool_wire_map() {
    let table = serde_json::json!({
        "protocol": "anthropic",
        "anthropic_version": "2023-06-01",
        "anthropic_thinking_budgets": [{ "effort": "high", "budget_tokens": 16384 }],
        "anthropic_thinking_model_patterns": [{ "contains_any": ["claude"], "enabled": true }]
    });
    let input = serde_json::json!({
        "base_url": "https://api.anthropic.com",
        "model": "claude-sonnet-4",
        "stream": true,
        "reasoning_effort": "high",
        "static_prefix": { "global_text": "Global rules", "scope_text": "Project rules" },
        "messages": [
            { "role": "user", "content": "first anchor" },
            { "role": "assistant", "content": "ok" },
            { "role": "user", "content": "latest question" }
        ],
        "tools": [{ "name": "fs.read", "description": "Read", "parameters": { "type": "object" } }]
    });
    let mut out = vec![0u8; 16384];
    let n = eval_bytes(
        table.to_string().as_bytes(),
        input.to_string().as_bytes(),
        &mut out,
    );
    assert!(n > 0);
    let parsed: Value = serde_json::from_slice(&out[..n as usize]).unwrap();
    assert_eq!(parsed["url"], "https://api.anthropic.com/v1/messages");
    assert_eq!(parsed["breakpoint_count"], 4);
    assert_eq!(parsed["system_block_count"], 2);
    assert_eq!(parsed["wire_to_internal_tools"]["fs__read"], "fs.read");
    assert_eq!(parsed["body"]["thinking"]["budget_tokens"], 16384);
    assert_eq!(parsed["body"]["max_tokens"], 20480);
}

#[test]
fn fail_closed_on_missing_model_url_or_small_buffer() {
    let mut out = [0xAAu8; 32];
    assert_eq!(
        eval_bytes(br#"{"protocol":"responses"}"#, br#"{"model":""}"#, &mut out),
        ERR_INVALID_INPUT
    );
    assert_eq!(
        eval_bytes(
            br#"{"protocol":"responses"}"#,
            br#"{"base_url":"","model":"gpt-x"}"#,
            &mut out
        ),
        ERR_RULE_REFUSED
    );
    assert_eq!(
        eval_bytes(
            br#"{"protocol":"responses"}"#,
            br#"{"base_url":"https://api.example.com","model":"gpt-x","messages":[]}"#,
            &mut out
        ),
        ERR_OUTPUT_TOO_SMALL
    );
    assert!(out.iter().all(|b| *b == 0xAA));
}

#[test]
fn encodes_openai_chat_with_tools_images_usage_and_url_variants() {
    let table = serde_json::json!({
        "protocol": "openai-chat",
        "session_header_names": ["x-session-id"],
        "responses_reasoning_rules": [
            { "effort": "high", "standard_wire": "high", "xhigh_wire": "high" }
        ],
        "responses_reasoning_model_patterns": [
            { "contains_any": ["gpt-", "qwen"], "enabled": true, "supports_xhigh": false }
        ]
    });
    let input = serde_json::json!({
        "base_url": "https://api.example.com/v1",
        "model": "qwen4-max",
        "stream": true,
        "max_tokens": 2048,
        "reasoning_effort": "high",
        "session_id": "sess-chat",
        "static_prefix": { "global_text": "Base", "scope_text": "Scope" },
        "messages": [
            {
                "role": "user",
                "content": "look",
                "images": [{ "mime_type": "image/png", "data_url": "data:image/png;base64,AAA" }]
            },
            {
                "role": "assistant",
                "content": "",
                "tool_calls": [{ "call_id": "c1", "name": "fs.read", "arguments": { "path": "x" } }]
            },
            { "role": "tool", "tool_call_id": "c1", "content": "file-body" }
        ],
        "tools": [{ "name": "fs.read", "description": "Read", "parameters": { "type": "object" } }]
    });
    let mut out = vec![0u8; 16384];
    let n = eval_bytes(
        table.to_string().as_bytes(),
        input.to_string().as_bytes(),
        &mut out,
    );
    assert!(n > 0);
    let parsed: Value = serde_json::from_slice(&out[..n as usize]).unwrap();
    assert_eq!(parsed["protocol"], "openai-chat");
    assert_eq!(parsed["url"], "https://api.example.com/v1/chat/completions");
    assert_eq!(parsed["body"]["stream_options"]["include_usage"], true);
    assert_eq!(parsed["body"]["max_tokens"], 2048);
    assert_eq!(parsed["body"]["reasoning_effort"], "high");
    assert_eq!(parsed["body"]["messages"][0]["role"], "system");
    assert_eq!(parsed["body"]["messages"][0]["content"], "Base\n\nScope");
    assert_eq!(
        parsed["body"]["messages"][1]["content"][1]["type"],
        "image_url"
    );
    assert!(parsed["body"]["messages"][2]["content"].is_null());
    assert_eq!(
        parsed["body"]["messages"][2]["tool_calls"][0]["function"]["name"],
        "fs__read"
    );
    assert_eq!(
        parsed["body"]["messages"][2]["tool_calls"][0]["function"]["arguments"],
        "{\"path\":\"x\"}"
    );
    assert_eq!(parsed["body"]["messages"][3]["role"], "tool");
    assert_eq!(parsed["body"]["tools"][0]["function"]["name"], "fs__read");
    assert_eq!(parsed["wire_to_internal_tools"]["fs__read"], "fs.read");
}

#[test]
fn ordered_model_patterns_zero_budget_empty_images_and_header_dedup() {
    let table = serde_json::json!({
        "protocol": "anthropic",
        "static_headers": [["X-Custom", "old"]],
        "anthropic_thinking_budgets": [
            { "effort": "low", "budget_tokens": 0 },
            { "effort": "high", "budget_tokens": 4096 }
        ],
        "anthropic_thinking_model_patterns": [
            { "contains_any": ["claude-sonnet-4"], "enabled": true },
            { "contains_any": ["claude"], "enabled": false }
        ]
    });
    let input = serde_json::json!({
        "base_url": "https://api.anthropic.com",
        "model": "claude-sonnet-4",
        "stream": true,
        "reasoning_effort": "high",
        "messages": [
            { "role": "user", "content": "plain text", "images": [{ "mime_type": "image/png", "data_url": "" }] }
        ],
        "extra_headers": { "x-custom": "new" }
    });
    let mut out = vec![0u8; 16384];
    let n = eval_bytes(
        table.to_string().as_bytes(),
        input.to_string().as_bytes(),
        &mut out,
    );
    assert!(n > 0);
    let parsed: Value = serde_json::from_slice(&out[..n as usize]).unwrap();
    assert_eq!(parsed["body"]["thinking"]["budget_tokens"], 4096);
    assert_eq!(parsed["body"]["messages"][0]["content"][0]["type"], "text");
    assert_eq!(
        parsed["body"]["messages"][0]["content"][0]["text"],
        "plain text"
    );
    let headers = parsed["headers"].as_array().unwrap();
    let custom_matches: Vec<_> = headers
        .iter()
        .filter(|h| {
            h[0].as_str()
                .is_some_and(|k| k.eq_ignore_ascii_case("x-custom"))
        })
        .collect();
    assert_eq!(custom_matches.len(), 1);
    assert_eq!(custom_matches[0][1], "new");

    let zero_input = serde_json::json!({
        "base_url": "https://api.anthropic.com",
        "model": "claude-sonnet-4",
        "reasoning_effort": "low",
        "messages": [{ "role": "user", "content": "hi" }]
    });
    let n2 = eval_bytes(
        table.to_string().as_bytes(),
        zero_input.to_string().as_bytes(),
        &mut out,
    );
    assert!(n2 > 0);
    let parsed2: Value = serde_json::from_slice(&out[..n2 as usize]).unwrap();
    assert!(parsed2["body"].get("thinking").is_none());

    assert_eq!(chip_eval(100, 16, 200, 16, 108, 8), ERR_INVALID_POINTER);
}
