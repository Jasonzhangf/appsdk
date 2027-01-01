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
    let project = TempProject(temp_dir("init-verify"));
    let root = &project.0;
    let root_str = root.to_string_lossy().to_string();

    let init_out = run_appsdk(&["init", &root_str], None);
    assert!(
        init_out.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    assert!(root.join(".appsdk/project.json").is_file());
    let config_path = root.join(".appsdk/project.json");
    let config: Value = serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
    assert_eq!(config["blackbox_test_command"], Value::Null);
    let schema: Value =
        serde_json::from_str(include_str!("../../assets/contracts/project.schema.json")).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    validator.validate(&config).unwrap();
    let mut sample = config.clone();
    sample["blackbox_test_command"] = "cargo test".into();
    validator.validate(&sample).unwrap();
    for invalid in [Value::Bool(false), "".into(), "   ".into()] {
        sample["blackbox_test_command"] = invalid;
        assert!(!validator.is_valid(&sample));
    }
    sample
        .as_object_mut()
        .unwrap()
        .remove("blackbox_test_command");
    assert!(!validator.is_valid(&sample));
    assert_eq!(
        serde_json::from_slice::<Value>(&init_out.stdout).unwrap()["blackbox_test_status"],
        "unconfigured"
    );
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
    assert_eq!(parsed["evidence_scope"], "project_layout");
    assert_eq!(parsed["blackbox_test_status"], "unconfigured");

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
}

#[test]
fn verify_enforces_empirical_verification_skill_contract() {
    let project = TempProject(temp_dir("empirical-verify-gate"));
    let root = project.0.to_str().unwrap();
    assert!(run_appsdk(&["init", root], None).status.success());

    // 1. Fresh project without verification_skill or .agents/skills/verify-* is unconfigured (passes).
    let unconfigured = run_appsdk(&["verify", root], None);
    assert!(
        unconfigured.status.success(),
        "unconfigured verify failed: {}",
        String::from_utf8_lossy(&unconfigured.stderr)
    );
    let receipt: Value = serde_json::from_slice(&unconfigured.stdout).unwrap();
    assert_eq!(receipt["verification_skill"], Value::Null);
    assert_eq!(receipt["verification_skill_status"], "unconfigured");
    assert_eq!(receipt["verification_feature_count"], 0);

    // 2. Declared verification_skill pointing to missing skill is rejected.
    let config_path = project.0.join(".appsdk/project.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
    config["verification_skill"] = Value::String(".agents/skills/verify-demo".into());
    fs::write(&config_path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
    let missing = run_appsdk(&["verify", root], None);
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("VERIFICATION_SKILL_MISSING"),
        "{}",
        String::from_utf8_lossy(&missing.stderr)
    );

    // 3. Complete valid verification skill passes as configured.
    let skill_dir = project.0.join(".agents/skills/verify-demo");
    let features_dir = skill_dir.join("features");
    let scripts_dir = skill_dir.join("scripts");
    fs::create_dir_all(&features_dir).unwrap();
    fs::create_dir_all(&scripts_dir).unwrap();
    let full_skill = "---\nname: verify-demo\ndescription: \"Demo verification skill\"\n---\n\n# Verify demo\n\n## Launch\nok\n\n## Doctor\nok\n\n## Drive\nok\n\n## Evidence\nok\n\n## Cleanup\nok\n";
    let valid_feature = "# Demo\n\nDemo flow.\n\n## Sub-features\n- `demo-1` ok\n\n## How to get to it (user POV)\n- Run demo\n\n## Driving it with verify-demo.sh\n- Drive\n\n## Gotchas\n- None\n";
    let valid_readme = "# Demo features\n\n- [Demo](./demo.md)\n";
    fs::write(skill_dir.join("SKILL.md"), full_skill).unwrap();
    fs::write(features_dir.join("README.md"), valid_readme).unwrap();
    fs::write(features_dir.join("demo.md"), valid_feature).unwrap();
    let helper = scripts_dir.join("verify-demo.sh");
    fs::write(&helper, "#!/usr/bin/env bash\necho ok\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let ok = run_appsdk(&["verify", root], None);
    assert!(
        ok.status.success(),
        "valid verification skill failed: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let receipt: Value = serde_json::from_slice(&ok.stdout).unwrap();
    assert_eq!(receipt["verification_skill"], ".agents/skills/verify-demo");
    assert_eq!(receipt["verification_skill_status"], "configured");
    assert_eq!(receipt["verification_feature_count"], 1);

    // 4. Missing required section (## Cleanup) is rejected.
    fs::write(
        skill_dir.join("SKILL.md"),
        full_skill.replace("## Cleanup\nok\n", ""),
    )
    .unwrap();
    let no_cleanup = run_appsdk(&["verify", root], None);
    assert!(!no_cleanup.status.success());
    assert!(
        String::from_utf8_lossy(&no_cleanup.stderr)
            .contains("VERIFICATION_SKILL_SECTIONS_INCOMPLETE"),
        "{}",
        String::from_utf8_lossy(&no_cleanup.stderr)
    );
    fs::write(skill_dir.join("SKILL.md"), full_skill).unwrap();

    // 5. Unindexed feature file and dead README link are rejected.
    fs::write(features_dir.join("extra.md"), valid_feature).unwrap();
    let unindexed = run_appsdk(&["verify", root], None);
    assert!(!unindexed.status.success());
    assert!(
        String::from_utf8_lossy(&unindexed.stderr).contains("VERIFICATION_FEATURE_INDEX_DRIFT"),
        "{}",
        String::from_utf8_lossy(&unindexed.stderr)
    );
    fs::remove_file(features_dir.join("extra.md")).unwrap();
    fs::write(
        features_dir.join("README.md"),
        "# Demo features\n\n- [Demo](./demo.md)\n- [Ghost](./ghost.md)\n",
    )
    .unwrap();
    let dead_link = run_appsdk(&["verify", root], None);
    assert!(!dead_link.status.success());
    assert!(
        String::from_utf8_lossy(&dead_link.stderr).contains("VERIFICATION_FEATURE_INDEX_DRIFT"),
        "{}",
        String::from_utf8_lossy(&dead_link.stderr)
    );
    fs::write(features_dir.join("README.md"), valid_readme).unwrap();

    // 6. Feature missing required ## Gotchas heading is rejected.
    fs::write(
        features_dir.join("demo.md"),
        valid_feature.replace("## Gotchas\n- None\n", ""),
    )
    .unwrap();
    let bad_feature = run_appsdk(&["verify", root], None);
    assert!(!bad_feature.status.success());
    assert!(
        String::from_utf8_lossy(&bad_feature.stderr)
            .contains("VERIFICATION_FEATURE_CONTRACT_INVALID"),
        "{}",
        String::from_utf8_lossy(&bad_feature.stderr)
    );
    fs::write(features_dir.join("demo.md"), valid_feature).unwrap();

    // 7. Non-executable helper script is rejected on Unix.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o644)).unwrap();
        let non_exec = run_appsdk(&["verify", root], None);
        assert!(!non_exec.status.success());
        assert!(
            String::from_utf8_lossy(&non_exec.stderr)
                .contains("VERIFICATION_HELPER_NOT_EXECUTABLE"),
            "{}",
            String::from_utf8_lossy(&non_exec.stderr)
        );
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o755)).unwrap();
    }

    // 8. Two .agents/skills/verify-* directories without verification_skill declared is ambiguous.
    config.as_object_mut().unwrap().remove("verification_skill");
    fs::write(&config_path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
    fs::create_dir_all(project.0.join(".agents/skills/verify-other")).unwrap();
    let ambiguous = run_appsdk(&["verify", root], None);
    assert!(!ambiguous.status.success());
    assert!(
        String::from_utf8_lossy(&ambiguous.stderr).contains("VERIFICATION_SKILL_AMBIGUOUS"),
        "{}",
        String::from_utf8_lossy(&ambiguous.stderr)
    );
}

#[test]
fn init_rejects_invalid_existing_config_before_creating_files() {
    let project = TempProject(temp_dir("invalid-init"));
    fs::create_dir(project.0.join(".appsdk")).unwrap();
    fs::write(project.0.join(".appsdk/project.json"), "{").unwrap();
    let output = run_appsdk(&["init"], Some(&project.0));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("PROJECT_CONFIG_PARSE_FAILED"));
    assert!(!project.0.join("AGENTS.md").exists());
    assert!(!project.0.join("src").exists());
}

mod layout_and_requirements;
mod reuse_catalog;
mod self_host;
