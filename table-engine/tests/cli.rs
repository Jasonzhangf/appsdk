use std::io::Write;
use std::process::{Command, Output, Stdio};

fn decide(input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_appsdk-table-engine"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let written = child.stdin.take().unwrap().write_all(input.as_bytes());
    let output = child.wait_with_output().unwrap();
    written.unwrap();
    output
}

#[test]
fn rejects_invalid_or_non_unique_requests_without_a_plan() {
    for (input, error) in [
        (
            r#"{"facts":{},"rules":[{"when":{},"plan":1},{"when":{},"plan":2}]}"#,
            "TABLE_RULE_AMBIGUOUS",
        ),
        (
            r#"{"facts":{},"rules":[{"when":{"x":null},"plan":1}]}"#,
            "TABLE_NO_MATCH",
        ),
        (
            r#"{"facts":{},"rules":[{"when":{},"plan":1}],"extra":true}"#,
            "TABLE_INVALID_REQUEST",
        ),
        (
            r#"{"facts":{},"rules":[{"when":{},"plan":1,"extra":true}]}"#,
            "TABLE_INVALID_REQUEST",
        ),
        ("{", "TABLE_INVALID_REQUEST"),
    ] {
        let output = decide(input);
        assert!(!output.status.success(), "{input}");
        assert!(output.stdout.is_empty(), "{input}");
        assert_eq!(String::from_utf8(output.stderr).unwrap().trim(), error);
    }
}

#[test]
fn changing_the_matching_row_changes_stdout_for_the_same_facts() {
    for action in ["read", "write"] {
        let request = serde_json::json!({
            "facts": {"role": "owner", "active": true},
            "rules": [
                {"when": {"role": "guest"}, "plan": "skip"},
                {"when": {"role": "owner"}, "plan": {"action": action}}
            ]
        });
        let output = decide(&request.to_string());
        assert!(output.status.success(), "{output:?}");
        assert!(output.stderr.is_empty());
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
            serde_json::json!({"action": action})
        );
    }
}

#[test]
fn numeric_identity_and_plan_are_lossless() {
    let input = r#"{"facts":{"id":18446744073709551616},"rules":[{"when":{},"require":{"id":18446744073709551617},"plan":18446744073709551617}]}"#;
    let denied = decide(input);
    assert!(!denied.status.success() && denied.stdout.is_empty());
    assert_eq!(denied.stderr, b"TABLE_GUARD_DENIED\n");
    let approved = decide(&input.replace("51616", "51617"));
    assert!(approved.status.success());
    assert_eq!(approved.stdout, b"18446744073709551617\n");
}
