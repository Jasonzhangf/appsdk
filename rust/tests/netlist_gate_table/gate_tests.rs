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
    assert_eq!(
        receipts::check_gate(
            tmp.path(),
            Some(&r),
            false,
            None,
            Some(&files),
            Some("fix: oops"),
            false,
            false,
            false
        ),
        2
    );
    assert_eq!(
        receipts::check_gate(
            tmp.path(),
            Some(&r),
            false,
            None,
            Some(&files),
            Some("fix: BUG-101"),
            false,
            false,
            false
        ),
        0
    );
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
