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
        serde_json::from_str(include_str!("../../../contracts/project.schema.json")).unwrap();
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

#[test]
fn init_verify_declared_layout_and_test_configuration() {
    let project = TempProject(temp_dir("declared-layout"));
    let root = project.0.to_str().unwrap();
    assert!(run_appsdk(&["init", root], None).status.success());
    fs::rename(project.0.join("src"), project.0.join("lib")).unwrap();
    let config_path = project.0.join(".appsdk/project.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
    for key in ["skeleton", "operators", "config"] {
        config[key] = Value::String(format!("lib/{key}"));
    }
    config["blackbox_test_command"] = Value::String("cargo test".into());
    fs::write(&config_path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
    fs::create_dir(project.0.join("lib/ports")).unwrap();
    let before = fs::read(&config_path).unwrap();
    let rejected = run_appsdk(&["verify", root], None);
    assert!(!rejected.status.success(), "{rejected:?}");
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("FORBIDDEN_LAYER_DIR"));
    assert!(String::from_utf8_lossy(&rejected.stderr)
        .replace('\\', "/")
        .contains("lib/ports"));
    assert_eq!(fs::read(&config_path).unwrap(), before);
    fs::remove_dir(project.0.join("lib/ports")).unwrap();
    for (command, status) in [
        (Value::Null, "unconfigured"),
        (Value::String("true".into()), "placeholder"),
        (
            Value::String("touch should-not-execute".into()),
            "configured",
        ),
    ] {
        config["blackbox_test_command"] = command.clone();
        fs::write(&config_path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
        let before = fs::read(&config_path).unwrap();
        assert!(run_appsdk(&["init", root], None).status.success());
        assert_eq!(fs::read(&config_path).unwrap(), before);
        let output = run_appsdk(&["verify", root], None);
        assert!(output.status.success(), "{output:?}");
        let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(receipt["blackbox_test_command"], command);
        assert_eq!(receipt["blackbox_test_status"], status);
        assert_eq!(receipt["evidence_scope"], "project_layout");
        assert_eq!(fs::read(&config_path).unwrap(), before);
        assert!(!project.0.join("should-not-execute").exists());
    }
    for value in [Value::String(" ".into()), Value::Bool(true)] {
        config["blackbox_test_command"] = value;
        fs::write(&config_path, serde_json::to_vec(&config).unwrap()).unwrap();
        let before = fs::read(&config_path).unwrap();
        let rejected = run_appsdk(&["verify", root], None);
        assert!(!rejected.status.success(), "{rejected:?}");
        assert!(String::from_utf8_lossy(&rejected.stderr).contains("blackbox_test_command"));
        assert_eq!(fs::read(&config_path).unwrap(), before);
    }
    config["blackbox_test_command"] = Value::Null;
    fs::create_dir_all(project.0.join("engine/operators")).unwrap();
    config["operators"] = Value::String("engine/operators".into());
    fs::write(&config_path, serde_json::to_vec(&config).unwrap()).unwrap();
    assert!(run_appsdk(&["verify", root], None).status.success());
    fs::create_dir(project.0.join("engine/ports")).unwrap();
    let rejected = run_appsdk(&["verify", root], None);
    assert!(!rejected.status.success(), "{rejected:?}");
    assert!(String::from_utf8_lossy(&rejected.stderr)
        .replace('\\', "/")
        .contains("engine/ports"));
    for key in ["skeleton", "operators", "config"] {
        let path = format!("src/ports/{key}");
        fs::create_dir_all(project.0.join(&path)).unwrap();
        config[key] = path.into();
    }
    fs::write(&config_path, serde_json::to_vec(&config).unwrap()).unwrap();
    let nested = run_appsdk(&["verify", root], None);
    assert!(!nested.status.success(), "{nested:?}");
    assert!(String::from_utf8_lossy(&nested.stderr)
        .replace('\\', "/")
        .contains("src/ports"));
    let mut check_layout = |base: &Path, allowed: bool| {
        for key in ["skeleton", "operators", "config"] {
            config[key] = serde_json::json!(base.join(key));
        }
        fs::write(&config_path, serde_json::to_vec(&config).unwrap()).unwrap();
        for args in [vec!["verify"], vec!["verify", "."], vec!["verify", root]] {
            let result = run_appsdk(&args, Some(&project.0));
            assert_eq!(result.status.success(), allowed, "{args:?} {result:?}");
            if !allowed {
                assert!(String::from_utf8_lossy(&result.stderr).contains("FORBIDDEN_LAYER_DIR"));
            }
        }
    };
    check_layout(&project.0.join("lib"), true);
    check_layout(&project.0.join("src/ports"), false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink("src/ports", project.0.join("alias")).unwrap();
        symlink("lib", project.0.join("legal")).unwrap();
        check_layout(Path::new("legal"), true);
        check_layout(Path::new("alias"), false);
        fs::rename(project.0.join("src/ports"), project.0.join("saved")).unwrap();
        symlink("../lib", project.0.join("src/ports")).unwrap();
        check_layout(Path::new("src/ports"), false);
        check_layout(&project.0.join("src/ports"), false);
        let upper = project.0.join("src/PORTS");
        let aliases_ports = upper.is_dir();
        if !aliases_ports {
            symlink("../lib", &upper).unwrap();
        }
        check_layout(Path::new("src/PORTS"), !aliases_ports);
        check_layout(&upper, !aliases_ports);
        let long_s = project.0.join("src/portſ");
        if long_s.is_symlink() {
            use std::os::unix::fs::MetadataExt;
            let original = project.0.join("src/ports").symlink_metadata().unwrap();
            let alias = long_s.symlink_metadata().unwrap();
            assert_eq!((original.dev(), original.ino()), (alias.dev(), alias.ino()));
            check_layout(Path::new("src/portſ"), false);
            check_layout(&long_s, false);
        }
        symlink("../lib", project.0.join("src/independent")).unwrap();
        check_layout(Path::new("src/independent"), true);
        let distinct = project.0.join("src/distinct");
        match fs::hard_link(project.0.join("src/ports"), &distinct) {
            Ok(()) => {}
            // HFS+ supports symlinks but refuses hard links to them.
            Err(error) if error.raw_os_error() == Some(libc::ENOTSUP) => return,
            Err(error) => panic!("create independent hard link: {error}"),
        }
        assert!(distinct.is_symlink());
        check_layout(Path::new("src/distinct"), true);
        check_layout(&distinct, true);
        let skill = project.0.join("src/SKILL.md");
        fs::hard_link(project.0.join("src/ports"), &skill).unwrap();
        check_layout(&skill, true);
        for (alias, allowed) in [
            ("src/sKill.md", true),
            ("src/DISTINCT", true),
            ("src/diſtinct", true),
            ("src/PORTS", !aliases_ports),
            ("src/portſ", false),
            ("src/por\u{200c}ts", false),
        ] {
            if project.0.join(alias).is_symlink() {
                check_layout(Path::new(alias), allowed);
            }
        }
    }
}

#[test]
fn init_verify_preserves_detected_test_commands() {
    for (name, manifest, contents, expected) in [
        (
            "cargo",
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
            Some("cargo test"),
        ),
        (
            "npm",
            "package.json",
            r#"{"scripts":{"test":"node test.js"}}"#,
            Some("npm test"),
        ),
        ("npm-no-test", "package.json", r#"{"name":"demo"}"#, None),
    ] {
        let project = TempProject(temp_dir(name));
        fs::write(project.0.join(manifest), contents).unwrap();
        let root = project.0.to_str().unwrap();
        let initialized = run_appsdk(&["init", root], None);
        assert!(initialized.status.success(), "{initialized:?}");
        let config: Value =
            serde_json::from_slice(&fs::read(project.0.join(".appsdk/project.json")).unwrap())
                .unwrap();
        assert_eq!(config["blackbox_test_command"].as_str(), expected);
        let verified = run_appsdk(&["verify", root], None);
        assert!(verified.status.success(), "{verified:?}");
        let receipt: Value = serde_json::from_slice(&verified.stdout).unwrap();
        assert_eq!(
            receipt["blackbox_test_status"],
            if expected.is_some() {
                "configured"
            } else {
                "unconfigured"
            }
        );
    }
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
fn dagpipe_validate_rejects_notification_graph_without_required_source_chip() {
    let fixture = TempProject(temp_dir("notification-bypass"));
    let dir = fixture.0.join(".appsdk-control/communication");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("mailbox.jsonl"), "").unwrap();
    let mut graph: Value = serde_json::from_str(include_str!(
        "../../../contracts/dagpipe/notification.graph.json"
    ))
    .unwrap();
    graph["nodes"].as_array_mut().unwrap().remove(0);
    graph["edges"].as_array_mut().unwrap().remove(0);
    graph["nodes"][0]["inputs"][0] = serde_json::json!("notification_object");
    fs::write(fixture.0.join("graph.json"), graph.to_string()).unwrap();
    let result = run_appsdk(
        &[
            "dagpipe",
            "validate-notifications",
            fixture.0.to_str().unwrap(),
            "--graph",
            "graph.json",
        ],
        None,
    );
    assert!(!result.status.success(), "{result:?}");
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("required stage count"),
        "{result:?}"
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
    refusal(
        &without_authority,
        "REQUIREMENTS_INVALID: permission denied",
    );
    let mut missing_evidence = request("r2", "revoke", 1, None);
    missing_evidence["authorization"]["source"] = Value::Null;
    refusal(
        &missing_evidence,
        "REQUIREMENTS_INVALID: authorization evidence",
    );
    refusal(
        &request("r2", "update", 1, Some("Unknown operation")),
        "REQUIREMENTS_INVALID: unknown operation",
    );
    refusal(
        &request("r2", "replace", 1, None),
        "REQUIREMENTS_INVALID: text required",
    );
    refusal(
        &request("r2", "revoke", 1, Some("Unexpected")),
        "REQUIREMENTS_INVALID: text not allowed",
    );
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
mod reuse_catalog;
mod self_host;
