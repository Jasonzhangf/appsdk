//! Blackbox CLI smoke tests for the live AppSDK public entry points.

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn appsdk_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_appsdk"))
}

fn temp_dir(name: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("appsdk-cli-smoke-{name}-{nonce}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

struct TempProject(PathBuf);
impl Drop for TempProject {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn run_appsdk(args: &[&str], cwd: Option<&Path>) -> Output {
    let mut cmd = Command::new(appsdk_bin());
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    cmd.output().expect("appsdk binary should execute")
}

#[test]
fn version_and_help_succeed() {
    let ver = run_appsdk(&["version"], None);
    assert!(ver.status.success());
    let stdout = String::from_utf8_lossy(&ver.stdout);
    assert!(stdout.contains("appsdk "));

    let help = run_appsdk(&["--help"], None);
    assert!(help.status.success());
}

#[test]
fn init_and_verify_roundtrip_and_reject_forbidden_layers() {
    let root = temp_dir("init-verify");
    let root_str = root.to_string_lossy().to_string();

    let init_out = run_appsdk(&["init", &root_str], None);
    assert!(
        init_out.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    assert!(root.join(".appsdk/project.json").is_file());
    let rules_path = root.join("AGENTS.md");
    let rules = fs::read_to_string(&rules_path).unwrap();
    for section in [
        "@table:objects",
        "@table:relations",
        "@table:transitions",
        "@table:permissions",
        "@table:protocols",
        "nn-code table query",
    ] {
        assert!(
            rules.contains(section),
            "Generated project rules lack {section}"
        );
    }
    let project_rules =
        format!("{rules}\n## Existing project rule\nUse the project test command.\n");
    fs::write(&rules_path, &project_rules).unwrap();
    assert!(run_appsdk(&["init", &root_str], None).status.success());
    assert_eq!(fs::read_to_string(&rules_path).unwrap(), project_rules);
    assert!(root.join("src/skeleton/README.md").is_file());
    assert!(root.join("src/operators/README.md").is_file());
    assert!(root.join("src/config/README.md").is_file());

    let verify_out = run_appsdk(&["verify", &root_str], None);
    assert!(
        verify_out.status.success(),
        "verify failed: {}",
        String::from_utf8_lossy(&verify_out.stderr)
    );
    let parsed: Value =
        serde_json::from_slice(&verify_out.stdout).expect("verify stdout must be JSON");
    assert_eq!(parsed["status"], "ok");
    assert_eq!(parsed["skeleton"], "src/skeleton");
    assert_eq!(parsed["operators"], "src/operators");
    assert_eq!(parsed["config"], "src/config");

    fs::create_dir_all(root.join("src/adapters")).unwrap();
    fs::rename(root.join("src/skeleton"), root.join("skeleton.saved")).unwrap();
    let missing_skeleton = run_appsdk(&["verify", &root_str], None);
    fs::rename(root.join("skeleton.saved"), root.join("src/skeleton")).unwrap();
    assert!(!missing_skeleton.status.success());
    assert!(String::from_utf8_lossy(&missing_skeleton.stderr)
        .starts_with("PROJECT_TOPOLOGY_DIR_MISSING"));

    let bad_verify = run_appsdk(&["verify", &root_str], None);
    assert!(!bad_verify.status.success());
    let stderr = String::from_utf8_lossy(&bad_verify.stderr);
    assert!(stderr.contains("FORBIDDEN_LAYER_DIR"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn dagpipe_validate_succeeds() {
    let out = run_appsdk(&["dagpipe", "validate"], None);
    assert!(
        out.status.success(),
        "dagpipe validate failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn dagpipe_validate_notifications_records_invocation_outcomes() {
    let fixture = TempProject(temp_dir("notification-invocations"));
    let control = fixture.0.join(".appsdk-control");
    fs::create_dir_all(control.join("communication")).unwrap();
    let mailbox = control.join("communication/mailbox.jsonl");
    let log = control.join("command-invocations.jsonl");
    let run = || {
        run_appsdk(
            &[
                "dagpipe",
                "validate-notifications",
                fixture.0.to_str().unwrap(),
            ],
            None,
        )
    };

    fs::write(&mailbox, "").unwrap();
    let success = run();
    assert!(success.status.success(), "{success:?}");
    let result: Value = serde_json::from_slice(&success.stdout).unwrap();
    assert_eq!(result["evidence_scope"], "sdk_default_contract");
    assert_eq!(result["objects"], serde_json::json!([]));

    fs::write(&mailbox, "invalid").unwrap();
    let failure = run();
    assert!(!failure.status.success(), "{failure:?}");
    assert!(failure.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&failure.stderr).contains("COMMUNICATION_MAILBOX_EVENT_INVALID")
    );
    let records: Vec<Value> = fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["command"], "dagpipe.validate-notifications");
    assert_eq!(records[0]["outcome"], "success");
    assert_eq!(records[1]["outcome"], "error");
    assert_eq!(
        records[1]["error_code"],
        "COMMUNICATION_MAILBOX_EVENT_INVALID"
    );

    fs::remove_file(&log).unwrap();
    fs::create_dir(&log).unwrap();
    fs::write(&mailbox, "").unwrap();
    let unavailable_log = run();
    assert!(unavailable_log.status.success(), "{unavailable_log:?}");
    assert!(String::from_utf8_lossy(&unavailable_log.stderr)
        .contains("COMMAND_INVOCATION_LOG_WRITE_FAILED"));
    assert_eq!(
        serde_json::from_slice::<Value>(&unavailable_log.stdout).unwrap(),
        result
    );
}

#[test]
fn communication_capabilities_succeeds() {
    let out = run_appsdk(&["communication", "capabilities"], None);
    assert!(
        out.status.success(),
        "communication capabilities failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&out.stdout).expect("capabilities JSON");
    assert!(parsed.is_object());
}

#[test]
fn requirements_apply_preserves_transitions_replay_and_refusals() {
    let project = TempProject(temp_dir("requirements-transitions"));
    let root = project.0.to_str().unwrap();
    assert!(run_appsdk(&["init", root], None).status.success());
    let project_config: Value =
        serde_json::from_slice(&fs::read(project.0.join(".appsdk/project.json")).unwrap()).unwrap();
    let ledger = project.0.join(".appsdk/requirements.json");
    let input = project.0.join("request.json");
    let request = |id: &str, operation: &str, base: u64, text: Option<&str>| {
        let mut value = serde_json::json!({
            "project_id": project_config["project_id"],
            "request_id": id,
            "requirement_id": "purpose",
            "operation": operation,
            "base_version": base,
            "authorization": {
                "role": "user",
                "source": "isolated CLI test",
                "original_text": "Apply the requirement change in the test project."
            }
        });
        if let Some(text) = text {
            value["text"] = Value::String(text.into());
        }
        value
    };
    let apply = |value: &Value| {
        fs::write(&input, serde_json::to_vec(value).unwrap()).unwrap();
        run_appsdk(
            &["requirements", "apply", root, "--input", "request.json"],
            None,
        )
    };
    let success = |value: &Value| {
        let output = apply(value);
        assert!(output.status.success(), "{:?}", output);
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let refusal = |value: &Value, error: &str| {
        let before = fs::read(&ledger).unwrap();
        let output = apply(value);
        assert!(!output.status.success(), "{:?}", output);
        assert_eq!(String::from_utf8_lossy(&output.stderr).trim(), error);
        assert_eq!(fs::read(&ledger).unwrap(), before);
    };

    let create = request("r1", "create", 0, Some("Initial requirement"));
    assert_eq!(success(&create)["status"], "active");
    let before_replay = fs::read(&ledger).unwrap();
    assert_eq!(success(&create)["reused"], true);
    assert_eq!(fs::read(&ledger).unwrap(), before_replay);
    refusal(
        &request("r1", "create", 0, Some("Different request")),
        "REQUIREMENTS_REQUEST_CONFLICT",
    );
    refusal(
        &request("r2", "replace", 0, Some("Stale edit")),
        "REQUIREMENTS_BASE_VERSION_CONFLICT",
    );
    let mut without_authority = request("r2", "revoke", 1, None);
    without_authority["authorization"]["role"] = Value::String("agent".into());
    refusal(&without_authority, "REQUIREMENTS_INVALID");
    let mut foreign_project = request("r2", "revoke", 1, None);
    foreign_project["project_id"] = Value::String("another_project".into());
    refusal(&foreign_project, "REQUIREMENTS_PROJECT_MISMATCH");

    // Hold the same project transaction lock from a separate process boundary.
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(project.0.join(".appsdk-control/requirements.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    refusal(&request("r2", "revoke", 1, None), "REQUIREMENTS_BUSY");
    drop(lock);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ledger, fs::Permissions::from_mode(0o444)).unwrap();
        if fs::OpenOptions::new().write(true).open(&ledger).is_err() {
            let before = fs::read(&ledger).unwrap();
            let result = apply(&request("r2", "revoke", 1, None));
            assert!(!result.status.success(), "{:?}", result);
            assert!(
                String::from_utf8_lossy(&result.stderr).starts_with("REQUIREMENTS_WRITE_FAILED:")
            );
            assert_eq!(fs::read(&ledger).unwrap(), before);
        }
        fs::set_permissions(&ledger, fs::Permissions::from_mode(0o600)).unwrap();
    }

    assert_eq!(
        success(&request("r2", "revoke", 1, None))["status"],
        "revoked"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&ledger).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    refusal(&request("r3", "revoke", 2, None), "REQUIREMENTS_NOT_FOUND");
    let before_cancel = fs::read(&ledger).unwrap();
    assert_eq!(
        success(&request("r3", "cancel", 2, None))["cancelled"],
        true
    );
    assert_eq!(fs::read(&ledger).unwrap(), before_cancel);

    let replacement = request("r3", "replace", 2, Some("Restored requirement"));
    assert_eq!(success(&replacement)["requirement_version"], 3);
    let revised = request("r4", "replace", 3, Some("Revised requirement"));
    assert_eq!(success(&revised)["requirement_version"], 4);
    let output = run_appsdk(&["requirements", "show", root], None);
    assert!(output.status.success(), "{:?}", output);
    let current: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(current["version"], 4);
    assert_eq!(current["requirements"][0]["text"], "Revised requirement");
}
