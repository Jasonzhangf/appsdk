use crate::gate::{gate_cli, precommit, receipts};
use crate::{init_git, write_exec, TempDir};
use std::fs;
use std::process::Command;

#[test]
fn gate_record_split_validation_and_verify() {
    let tmp = TempDir::new("gate-split");
    let r = tmp.path().join("split.json");
    let f1 = tmp.write("src/a.rs", "pub fn alpha() -> i32 { 1 }\n");
    let f2 = tmp.write("src/b.rs", "pub fn beta(x: i32) -> i32 { x + 2 }\n");

    // Reject <2 targets
    assert_eq!(
        receipts::record_split(
            tmp.path(),
            &r,
            "src.chip",
            &["a".into()],
            "valid decomposition reason",
            None
        ),
        2
    );
    // Reject short reason
    assert_eq!(
        receipts::record_split(
            tmp.path(),
            &r,
            "src.chip",
            &["a".into(), "b".into()],
            "short",
            None
        ),
        2
    );
    // Accept valid split
    let files = vec!["src/a.rs".into(), "src/b.rs".into()];
    assert_eq!(
        receipts::record_split(
            tmp.path(),
            &r,
            "src.chip",
            &["chip.a".into(), "chip.b".into()],
            "decompose monolith into two focused chips",
            Some(&files),
        ),
        0
    );
    assert_eq!(
        receipts::verify_split(tmp.path(), &r, "true", "true", &[f1, f2]),
        0
    );
}

#[test]
fn gate_bug_dual_path_red_green_lifecycle() {
    let tmp = TempDir::new("gate-bug");
    init_git(tmp.path());
    tmp.write(
        "src/pure.rs",
        "// @chip:circuit-pure\npub const V: i32 = 1;\n",
    );
    let r = tmp.path().join("bug.json");
    let files = vec!["src/pure.rs".into()];

    // Must fail both whitebox and blackbox
    assert_eq!(
        receipts::record_repro(tmp.path(), &r, "true", "false", Some(&files)),
        2
    );
    assert_eq!(
        receipts::record_repro(tmp.path(), &r, "false", "true", Some(&files)),
        2
    );
    assert_eq!(
        receipts::record_repro(tmp.path(), &r, "false", "false", Some(&files)),
        0
    );

    // Bind bug rejects invalid id/layer, accepts valid
    assert_eq!(receipts::bind_bug(&r, "NOTABUG", "ontology"), 2);
    assert_eq!(receipts::bind_bug(&r, "BUG-101", "invalid_layer"), 2);
    assert_eq!(receipts::bind_bug(&r, "BUG-101", "cold_table"), 0);

    // Verify fix requires both green
    assert_eq!(
        receipts::verify_fix(tmp.path(), &r, "true", "false", Some(&files)),
        2
    );
    assert_eq!(
        receipts::verify_fix(tmp.path(), &r, "true", "true", Some(&files)),
        0
    );

    // Check gate passes with matching commit msg, fails without BUG-101
    let bad_opts = receipts::CheckGateOptions {
        root: tmp.path(),
        receipt_path: Some(&r),
        base: None,
        staged: false,
        range: None,
        files: Some(&files),
        commit_msg: Some("fix: oops"),
        run_live: false,
        require_registry: false,
        enforce_reuse: false,
        enforce_zero_branch: false,
    };
    assert_eq!(receipts::check_gate(&bad_opts), 2);
    let ok_opts = receipts::CheckGateOptions {
        commit_msg: Some("fix: BUG-101"),
        ..bad_opts
    };
    assert_eq!(receipts::check_gate(&ok_opts), 0);
}

#[test]
fn gate_pre_commit_handles_all_nn_code_exit_codes() {
    let tmp = TempDir::new("gate-pc");
    init_git(tmp.path());
    let marker = tmp.path().join("args.log");
    // No .nncode/checks.toml -> fast skip
    let mock_fail = tmp.path().join("mock-fail");
    write_exec(
        &mock_fail,
        &format!(
            "#!/usr/bin/env bash\necho \"$*\" >> '{}'\nexit 1\n",
            marker.display()
        ),
    );
    std::env::set_var("NN_CODE_BIN", &mock_fail);
    assert_eq!(precommit::run_pre_commit(Some(tmp.path())), 0);
    assert!(
        !marker.exists(),
        "mock must not run without .nncode/checks.toml"
    );

    // Add config
    tmp.write(".nncode/checks.toml", "use_defaults = true\n");

    let run_mock = |rc: i32, strict: Option<&str>| -> i32 {
        let bin = tmp.path().join(format!("mock-{rc}"));
        write_exec(
            &bin,
            &format!(
                "#!/usr/bin/env bash\necho \"$*\" >> '{}'\nexit {rc}\n",
                marker.display()
            ),
        );
        std::env::set_var("NN_CODE_BIN", &bin);
        match strict {
            Some(v) => std::env::set_var("NN_CODE_CHECK_STRICT_INCOMPLETE", v),
            None => std::env::remove_var("NN_CODE_CHECK_STRICT_INCOMPLETE"),
        }
        std::env::remove_var("NN_CODE_REQUIRED");
        precommit::run_pre_commit(Some(tmp.path()))
    };

    assert_eq!(run_mock(0, None), 0);
    assert_eq!(run_mock(1, None), 1);
    assert_eq!(run_mock(4, None), 4);
    assert_eq!(run_mock(2, None), 0);
    assert_eq!(run_mock(2, Some("1")), 2);

    let logged = fs::read_to_string(&marker).expect("marker log");
    assert!(logged.contains("--staged --compact"), "logged={logged}");
    assert!(
        !logged.contains("--db-path"),
        "must never pass --db-path: {logged}"
    );

    // Missing bin
    std::env::set_var("NN_CODE_BIN", tmp.path().join("does-not-exist"));
    std::env::remove_var("NN_CODE_REQUIRED");
    assert_eq!(precommit::run_pre_commit(Some(tmp.path())), 0);
    std::env::set_var("NN_CODE_REQUIRED", "1");
    assert_eq!(precommit::run_pre_commit(Some(tmp.path())), 1);

    std::env::remove_var("NN_CODE_BIN");
    std::env::remove_var("NN_CODE_REQUIRED");
    std::env::remove_var("NN_CODE_CHECK_STRICT_INCOMPLETE");
}

#[test]
fn gate_install_hook_writes_one_line_and_refuses_hooks_path() {
    let tmp = TempDir::new("gate-hook");
    init_git(tmp.path());
    precommit::install_hook(tmp.path()).expect("install hook");
    let hook = tmp.path().join(".git/hooks/pre-commit");
    assert_eq!(
        fs::read_to_string(&hook).unwrap(),
        "#!/usr/bin/env bash\nexec appsdk gate pre-commit\n"
    );
    // Idempotent second call
    precommit::install_hook(tmp.path()).expect("re-install");

    // Refuse core.hooksPath
    let tmp2 = TempDir::new("gate-hook-custom");
    init_git(tmp2.path());
    Command::new("git")
        .args(["config", "core.hooksPath", ".githooks"])
        .current_dir(tmp2.path())
        .status()
        .unwrap();
    assert!(precommit::install_hook(tmp2.path()).is_err());

    let mut args = vec!["--help".to_string()].into_iter().peekable();
    assert_eq!(gate_cli(&mut args).unwrap(), 0);
}

fn setup_feature_repo(
    label: &str,
    src_path: &str,
    src_content: &str,
    acceptance: &str,
) -> (TempDir, String) {
    let tmp = TempDir::new(label);
    init_git(tmp.path());
    let pid = "project-feature-test";
    let fid = "FEAT-demo-1";
    let req_id = "req-demo";
    tmp.write(
        ".appsdk/project.json",
        &format!(r#"{{"project_id":"{pid}"}}"#),
    );
    let feat_line = format!(
        "appsdk-feature: {}",
        serde_json::json!({"feature_id": fid, "files": [src_path], "acceptance_cmd": acceptance})
    );
    let req_text = serde_json::json!({
        "schema_version": 1,
        "project_id": pid,
        "version": 1,
        "changes": [{
            "version": 1,
            "request": {"project_id": pid, "request_id": "r1"},
            "result": {"requirement_id": req_id, "status": "active", "text": feat_line}
        }]
    });
    tmp.write(".appsdk/requirements.json", &req_text.to_string());
    tmp.write(src_path, "initial\n");
    Command::new("git")
        .args(["add", "."])
        .current_dir(tmp.path())
        .status()
        .unwrap();
    Command::new("git")
        .args(["commit", "-qm", "base"])
        .current_dir(tmp.path())
        .status()
        .unwrap();
    let base = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(tmp.path())
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    Command::new("git")
        .args(["update-ref", "refs/remotes/origin/main", &base])
        .current_dir(tmp.path())
        .status()
        .unwrap();
    tmp.write(src_path, src_content);
    Command::new("git")
        .args(["add", "--", src_path])
        .current_dir(tmp.path())
        .status()
        .unwrap();
    (tmp, base)
}

#[test]
fn gate_feature_receipt_lifecycle_chip_and_non_chip() {
    let chip_src = "// @chip:circuit-pure\npub const V: i32 = 2;\n";
    let (tmp, base) = setup_feature_repo(
        "gate-feat",
        "src/pure.rs",
        chip_src,
        "grep -q 'V: i32 = 2' src/pure.rs",
    );
    let receipt = tmp.path().join(".git/feature-receipt.json");
    let files = vec!["src/pure.rs".to_string()];

    // record-feature rejects bad binding and mismatched files
    assert_eq!(
        receipts::record_feature(
            tmp.path(),
            &receipt,
            Some(&base),
            "FEAT-demo-1",
            "wrong",
            &files
        ),
        2
    );
    assert_eq!(
        receipts::record_feature(
            tmp.path(),
            &receipt,
            Some(&base),
            "FEAT-demo-1",
            "req-demo",
            &["other.rs".into()]
        ),
        2
    );
    assert_eq!(
        receipts::record_feature(
            tmp.path(),
            &receipt,
            Some(&base),
            "FEAT-demo-1",
            "req-demo",
            &files
        ),
        0
    );

    // verify-feature rejects wrong command, passes exact command
    assert_eq!(
        receipts::verify_feature(tmp.path(), &receipt, Some(&base), "FEAT-demo-1", "true"),
        2
    );
    assert_eq!(
        receipts::verify_feature(
            tmp.path(),
            &receipt,
            Some(&base),
            "FEAT-demo-1",
            "grep -q 'V: i32 = 2' src/pure.rs"
        ),
        0
    );

    // check_gate rejects missing FEAT id, passes with id, passes --run-live
    let check_with = |msg: &str, run_live: bool| {
        receipts::check_gate(&receipts::CheckGateOptions {
            root: tmp.path(),
            receipt_path: Some(&receipt),
            base: Some(&base),
            staged: true,
            range: None,
            files: None,
            commit_msg: Some(msg),
            run_live,
            require_registry: false,
            enforce_reuse: false,
            enforce_zero_branch: false,
        })
    };
    assert_eq!(check_with("feat: missing id", false), 2);
    assert_eq!(check_with("feat: FEAT-demo-1", false), 0);
    assert_eq!(check_with("feat: FEAT-demo-1", true), 0);

    // Tampered receipt rejected
    let tampered = fs::read_to_string(&receipt)
        .unwrap()
        .replace("FEAT-demo-1", "FEAT-tamper");
    fs::write(&receipt, tampered).unwrap();
    assert_eq!(check_with("feat: FEAT-demo-1", false), 2);

    // Re-record + verify, then stale tree rejected
    fs::remove_file(&receipt).unwrap();
    assert_eq!(
        receipts::record_feature(
            tmp.path(),
            &receipt,
            Some(&base),
            "FEAT-demo-1",
            "req-demo",
            &files
        ),
        0
    );
    assert_eq!(
        receipts::verify_feature(
            tmp.path(),
            &receipt,
            Some(&base),
            "FEAT-demo-1",
            "grep -q 'V: i32 = 2' src/pure.rs"
        ),
        0
    );
    tmp.write(
        "src/pure.rs",
        "// @chip:circuit-pure\npub const V: i32 = 3;\n",
    );
    Command::new("git")
        .args(["add", "--", "src/pure.rs"])
        .current_dir(tmp.path())
        .status()
        .unwrap();
    assert_eq!(check_with("feat: FEAT-demo-1", false), 2);
}

#[test]
fn gate_feature_receipt_non_chip_and_acceptance_failure() {
    let (tmp, base) = setup_feature_repo(
        "gate-feat-nc",
        "docs/note.md",
        "updated\n",
        "test -f docs/missing",
    );
    let receipt = tmp.path().join(".git/feature-receipt.json");
    let files = vec!["docs/note.md".to_string()];
    assert_eq!(
        receipts::record_feature(
            tmp.path(),
            &receipt,
            Some(&base),
            "FEAT-demo-1",
            "req-demo",
            &files
        ),
        0
    );
    assert_eq!(
        receipts::verify_feature(
            tmp.path(),
            &receipt,
            Some(&base),
            "FEAT-demo-1",
            "test -f docs/missing"
        ),
        2
    );
    // Check rejects unverified feature receipt even for non-chip files
    assert_eq!(
        receipts::check_gate(&receipts::CheckGateOptions {
            root: tmp.path(),
            receipt_path: Some(&receipt),
            base: Some(&base),
            staged: true,
            range: None,
            files: None,
            commit_msg: Some("feat: FEAT-demo-1"),
            run_live: false,
            require_registry: false,
            enforce_reuse: false,
            enforce_zero_branch: false,
        }),
        2
    );
}

#[test]
fn gate_feature_policy_tables_and_id_validation() {
    use crate::gate::policy::*;
    assert_eq!(decide_feature_base(true), "BASE_UNRESOLVED");
    assert_eq!(decide_feature_base(false), "BASE_REF_MISSING");
    assert_eq!(decide_feature_applicability(false, true), "ignore");
    assert_eq!(decide_feature_applicability(true, true), "require");
    assert_eq!(decide_feature_applicability(true, false), "register_only");
    assert_eq!(
        decide_feature_auth(false, true, true, true),
        "INVALID_FEATURE_PROOF"
    );
    assert_eq!(
        decide_feature_auth(true, false, true, true),
        "STALE_FEATURE"
    );
    assert_eq!(decide_feature_auth(true, true, false, true), "WRONG_KIND");
    assert_eq!(
        decide_feature_auth(true, true, true, false),
        "BASE_MISMATCH"
    );
    assert_eq!(decide_feature_auth(true, true, true, true), "pass");
    assert_eq!(
        decide_feature_check(false, true, true),
        "INCOMPLETE_FEATURES"
    );
    assert_eq!(
        decide_feature_check(true, false, true),
        "RECEIPT_NOT_VERIFIED"
    );
    assert_eq!(
        decide_feature_check(true, true, false),
        "COMMIT_MSG_MISSING_FEATURE_ID"
    );
    assert_eq!(decide_feature_check(true, true, true), "pass");
    assert!(is_valid_feature_id("FEAT-abc_1.2-z"));
    assert!(!is_valid_feature_id("FEAT-"));
    assert!(!is_valid_feature_id("FEAT-.bad"));
    assert!(!is_valid_feature_id("BUG-1"));
}
