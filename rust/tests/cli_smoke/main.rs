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
    assert!(root.join("AGENTS.md").is_file());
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
