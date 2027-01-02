//! Integration & live verification tests for `wt`, `ci`, `seal` (`wasmi`), and `install`.

#[allow(dead_code)]
#[path = "../src/config/ontology.rs"]
mod config_ontology;
mod config {
    pub(crate) use crate::config_ontology as ontology;

    #[allow(dead_code)]
    pub(crate) type Args = std::iter::Peekable<std::vec::IntoIter<String>>;
    pub(crate) const MULTICALL_ARGV0: &[(&str, &[&str])] = &[
        ("chip-netlist", &["netlist"]),
        ("chip-change-gate", &["gate"]),
        ("wt-new", &["wt", "new"]),
        ("wt-ship", &["wt", "ship"]),
        ("wt-clean", &["wt", "clean"]),
        ("project-memory", &["memory"]),
        ("table-tool", &["table"]),
    ];
}

#[path = "../src/skeleton/cargo_meta.rs"]
mod skeleton_cargo_meta;
#[path = "../src/skeleton/git.rs"]
mod skeleton_git;

mod skeleton {
    pub(crate) use crate::skeleton_cargo_meta as cargo_meta;
    pub(crate) use crate::skeleton_git as git;

    #[allow(dead_code)]
    pub(crate) fn fail(message: impl Into<String>) -> ! {
        panic!("{}", message.into());
    }

    pub(crate) fn dispatch_domain_subcommand(
        (from, relation, object): (&'static str, &'static str, &'static str),
        actions: &[(&'static str, fn(&[String]) -> Result<(), String>)],
        usage: &str,
        args: &[String],
    ) -> Result<(), String> {
        let sub = args.first().ok_or_else(|| usage.to_string())?;
        let action = crate::config::ontology::resolve_domain_action(
            from,
            relation,
            object,
            actions,
            sub.as_str(),
        )
        .map_err(str::to_owned)?
        .ok_or_else(|| usage.to_string())?;
        action(&args[1..])
    }
}

#[allow(dead_code)]
#[path = "../src/operators/wt/mod.rs"]
mod wt;

#[allow(dead_code)]
#[path = "../src/operators/ci/mod.rs"]
mod ci;

#[allow(dead_code)]
#[path = "../src/operators/seal/mod.rs"]
mod seal;

#[allow(dead_code)]
#[path = "../src/operators/install/mod.rs"]
mod install;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(tag: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("appsdk-{tag}-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn git_cmd(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .status()
        .unwrap();
    assert!(st.success(), "git {:?} failed in {}", args, dir.display());
}

#[test]
fn wt_policy_enforces_slug_cap_and_clean_classification() {
    use wt::policy::*;

    assert!(validate_slug("feat-v020-check").is_ok());
    assert!(
        validate_slug("123456").is_err(),
        "bare numeric slug forbidden"
    );
    assert!(
        validate_slug("deadbeef12").is_err(),
        "bare hex slug forbidden"
    );
    assert!(validate_slug("A").is_err());

    assert!(validate_date("20270101").is_ok());
    assert!(validate_date("2027-01-01").is_err());

    assert_eq!(
        compute_worktree_leaf("fix-bug", "20270101", false),
        "fix-bug-20270101"
    );
    assert_eq!(
        compute_worktree_leaf("fix-bug-20270101", "20270101", false),
        "fix-bug-20270101"
    );
    assert_eq!(
        compute_target_path("/Volumes/extension/playground", "appsdk", "x-20270101"),
        "/Volumes/extension/playground/appsdk/x-20270101"
    );

    assert_eq!(
        check_worktree_limit(25, APPSDK_WORKTREE_DEADLINE_EPOCH - 1),
        LimitDecision::GraceBypass
    );
    assert_eq!(
        check_worktree_limit(20, APPSDK_WORKTREE_DEADLINE_EPOCH + 1),
        LimitDecision::Allow
    );
    assert_eq!(
        check_worktree_limit(21, APPSDK_WORKTREE_DEADLINE_EPOCH + 1),
        LimitDecision::Reject
    );

    assert_eq!(check_new_count(14), NewCountDecision::Allow);
    assert_eq!(check_new_count(15), NewCountDecision::Warn);
    assert_eq!(check_new_count(20), NewCountDecision::Reject);

    assert_eq!(parse_ship_mode("pr").unwrap(), ShipMode::Pr);
    assert_eq!(parse_ship_mode("ff").unwrap(), ShipMode::Ff);
    assert!(parse_ship_mode("yolo").is_err());
    assert_eq!(parse_merge_method("squash").unwrap(), "squash");
    assert!(parse_merge_method("octopus").is_err());

    let clean = CleanFacts {
        merged_into_compare: true,
        compare_ref: "origin/main".into(),
        ..Default::default()
    };
    assert_eq!(classify_worktree(&clean), CleanVerdict::RecyclableClean);

    let dirty_other = CleanFacts {
        dirty: true,
        merged_into_compare: false,
        compare_ref: "origin/main".into(),
        meta_owner: "alice".into(),
        caller_owner: "bob".into(),
        ..Default::default()
    };
    let CleanVerdict::ProtectedHold(reasons) = classify_worktree(&dirty_other) else {
        panic!("expected ProtectedHold");
    };
    assert!(reasons.contains(&"dirty_worktree".to_string()));
    assert!(reasons.contains(&"unmerged_into_origin/main".to_string()));
    assert!(reasons.contains(&"owned_by_alice".to_string()));

    assert!(is_playground_root_valid("/Volumes/missing_vol/pg", false, false, true).is_err());
    assert!(is_playground_root_valid("/tmp/pg", true, true, false).is_ok());
}

#[test]
fn wt_new_and_clean_lifecycle_on_temp_repo() {
    let base = temp_dir("wt-lifecycle");
    let repo = base.join("demo");
    let pg = base.join("playground");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&pg).unwrap();
    git_cmd(&repo, &["init", "-b", "main"]);
    git_cmd(&repo, &["config", "user.email", "test@appsdk.local"]);
    git_cmd(&repo, &["config", "user.name", "AppSDK Test"]);
    fs::write(repo.join("README.md"), "hello\n").unwrap();
    git_cmd(&repo, &["add", "README.md"]);
    git_cmd(&repo, &["commit", "-m", "init"]);

    let args = vec![
        "new".into(),
        "smoke-slice".into(),
        "--repo".into(),
        repo.to_string_lossy().to_string(),
        "--project".into(),
        "demo".into(),
        "--base".into(),
        "main".into(),
        "--playground".into(),
        pg.to_string_lossy().to_string(),
        "--date".into(),
        "20270101".into(),
        "--no-fetch".into(),
    ];
    wt::run(&args).expect("wt new should succeed");
    let created = pg.join("demo/smoke-slice-20270101");
    assert!(created.is_dir());

    // Without --allow-fresh, fresh zero-commit worktree stays protected.
    let dry = vec![
        "clean".into(),
        "--repo".into(),
        repo.to_string_lossy().to_string(),
        "--no-fetch".into(),
        "--apply".into(),
        "--path".into(),
        created.to_string_lossy().to_string(),
    ];
    wt::run(&dry).expect("wt clean dry-keep should succeed");
    assert!(created.is_dir(), "fresh zero-commit worktree must be held");

    // With --allow-fresh --apply, clean worktree is safely removed.
    let clean_args = vec![
        "clean".into(),
        "--repo".into(),
        repo.to_string_lossy().to_string(),
        "--no-fetch".into(),
        "--allow-fresh".into(),
        "--apply".into(),
        "--path".into(),
        created.to_string_lossy().to_string(),
    ];
    wt::run(&clean_args).expect("wt clean --allow-fresh --apply should succeed");
    assert!(!created.exists());

    wt::run(&["check-limit".into(), repo.to_string_lossy().to_string()])
        .expect("wt check-limit should pass");
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn ci_scope_log_decision_and_governance_tables() {
    use ci::policy::*;

    assert!(glob_match("rust/src/*", "rust/src/operators/mod.rs"));
    assert!(!glob_match("dagpipe/*", "rust/src/main.rs"));
    assert_eq!(sanitize_tsv_cell("=cmd\tline\n2"), "'=cmd line 2");
    assert_eq!(sanitize_tsv_cell("+1"), "'+1");
    assert_eq!(sanitize_tsv_cell("ok"), "ok");

    let out = ci::verify_scope::compute_scope_output(
        "pull_request",
        "branch",
        "feat/x",
        "main",
        "abc",
        "",
        "",
        Some(&["rust/src/operators/memory/mod.rs".to_string()]),
    );
    assert!(out.iter().any(|l| l == "rust_memory=true"));
    assert!(out.iter().any(|l| l == "dagpipe=false"));

    let dir = temp_dir("ci-log");
    let log_file = dir.join("decisions.tsv");
    ci::run(&[
        "log-decision".into(),
        log_file.to_string_lossy().to_string(),
        "wave2".into(),
        "=unsafe".into(),
        "a\tb".into(),
        "c\nd".into(),
        "ok".into(),
    ])
    .expect("log-decision should succeed");
    let content = fs::read_to_string(&log_file).unwrap();
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], "ts\tphase\tdecision\twhy\tevidence\tresult");
    assert!(lines[1].contains("'=unsafe\ta b\tc d\tok"));
    let _ = fs::remove_dir_all(&dir);

    // Live check-governance-tables against this worktree root.
    let root = repo_root();
    ci::run(&[
        "check-governance-tables".into(),
        "--root".into(),
        root.to_string_lossy().to_string(),
    ])
    .expect("check-governance-tables should pass on repo");
}

#[test]
fn seal_wasmi_verifies_all_real_sealed_chips_live() {
    let root = repo_root();
    let sealed_root = root.join("chips/sealed");
    let chips_root = root.join("chips");
    let report = seal::verify_cmd::verify_sealed_tree(&sealed_root, &chips_root)
        .expect("wasmi sealed tree conformance must PASS");
    assert_eq!(report["status"], "PASS");
    let total = report["total_chips"].as_u64().unwrap();
    let full = report["full_conformance_count"].as_u64().unwrap();
    assert_eq!(total, 12, "expected all 12 sealed WASM chips verified");
    assert!(
        full >= 4,
        "expected >=4 full 5-gate conformance runs, got {full}"
    );
    eprintln!(
        "LIVE wasmi sealed verification: total={total} full_5gate={full} abi_only={}",
        report["abi_verified_count"]
    );
}

#[test]
fn install_assets_stages_skills_chips_and_multicall_links_in_isolated_prefix() {
    let root = repo_root();
    let prefix = temp_dir("install-prefix");
    let fake_bin = prefix.join("bin/appsdk");
    fs::create_dir_all(fake_bin.parent().unwrap()).unwrap();
    fs::write(&fake_bin, "#!/bin/sh\necho fake\n").unwrap();

    install::run(&[
        "--source".into(),
        root.to_string_lossy().to_string(),
        "--prefix".into(),
        prefix.to_string_lossy().to_string(),
        "--target-bin".into(),
        fake_bin.to_string_lossy().to_string(),
    ])
    .expect("install-assets should succeed in isolated prefix");

    for skill in install::policy::SKILLS {
        assert!(
            prefix
                .join(".agents/skills")
                .join(skill)
                .join("SKILL.md")
                .is_file(),
            "missing installed skill {skill}"
        );
    }
    assert!(
        prefix
            .join(".local/share/appsdk/chips/sealed/index.json")
            .is_file(),
        "missing installed sealed chips index"
    );
    for (link, _) in install::policy::multicall_link_plan(true) {
        let p = prefix.join(".local/bin").join(link);
        assert!(
            fs::symlink_metadata(&p).is_ok(),
            "missing multicall symlink {link}"
        );
    }
    let _ = fs::remove_dir_all(&prefix);
}

#[test]
fn install_assets_enforces_ontology_non_empty_surface_cardinality() {
    let err = install::run(&[
        "--skip-links".into(),
        "--skip-skills".into(),
        "--skip-chips".into(),
    ])
    .expect_err("zero install surfaces must violate Distribution --installs(1..*)--> Install");
    assert_eq!(err, "ONTOLOGY_CARDINALITY_MISMATCH");
}
