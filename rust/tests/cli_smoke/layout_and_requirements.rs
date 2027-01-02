use super::{run_appsdk, temp_dir, TempProject};
use serde_json::Value;
use std::fs;
use std::path::Path;

#[test]
fn verify_observation_role() {
    let project = TempProject(temp_dir("observation-role"));
    let root = project.0.to_str().unwrap();
    assert!(run_appsdk(&["init", root], None).status.success());
    let config_path = project.0.join(".appsdk/project.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
    fs::create_dir(project.0.join("src/adapters")).unwrap();
    let verify = |config: &Value, error: Option<&str>| {
        let bytes = serde_json::to_vec(config).unwrap();
        fs::write(&config_path, &bytes).unwrap();
        let result = run_appsdk(&["verify", "."], Some(&project.0));
        assert_eq!(result.status.success(), error.is_none(), "{result:?}");
        if let Some(error) = error {
            assert!(
                String::from_utf8_lossy(&result.stderr).contains(error),
                "{result:?}"
            );
        } else {
            let receipt: Value = serde_json::from_slice(&result.stdout).unwrap();
            assert_eq!(receipt["observation"], config["observation"]);
        }
        assert_eq!(fs::read(&config_path).unwrap(), bytes);
    };
    verify(&config, Some("FORBIDDEN_LAYER_DIR"));
    config["observation"] = "src/adapters".into();
    verify(&config, None);
    fs::create_dir(project.0.join("src/ports")).unwrap();
    verify(&config, Some("FORBIDDEN_LAYER_DIR"));
    config["observation"] = "src/ports".into();
    verify(&config, Some("FORBIDDEN_LAYER_DIR"));
    fs::remove_dir(project.0.join("src/ports")).unwrap();
    for path in [
        "../outside",
        "src/../src/adapters",
        "src/./adapters",
        "src/skeleton",
        "/external",
    ] {
        config["observation"] = path.into();
        verify(&config, Some("PROJECT_OBSERVATION_INVALID"));
    }
    fs::create_dir_all(project.0.join("src/ports/observation")).unwrap();
    config["observation"] = "src/ports/observation".into();
    verify(&config, Some("FORBIDDEN_LAYER_DIR"));
    fs::remove_dir_all(project.0.join("src/ports")).unwrap();
    config["observation"] = "missing".into();
    verify(&config, Some("PROJECT_TOPOLOGY_DIR_MISSING"));
    config["observation"] = Value::Bool(true);
    verify(&config, Some("PROJECT_OBSERVATION_INVALID"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("adapters", project.0.join("src/observation")).unwrap();
        config["observation"] = "src/observation".into();
        verify(&config, Some("PROJECT_OBSERVATION_INVALID"));
    }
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
    fs::write(&config_path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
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
    fs::write(&config_path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
    let nested = run_appsdk(&["verify", root], None);
    assert!(!nested.status.success(), "{nested:?}");
    assert!(String::from_utf8_lossy(&nested.stderr)
        .replace('\\', "/")
        .contains("src/ports"));
    let mut check_layout = |base: &Path, allowed: bool| {
        for key in ["skeleton", "operators", "config"] {
            config[key] = serde_json::json!(base.join(key));
        }
        fs::write(&config_path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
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
