use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempProject(PathBuf);

impl TempProject {
    fn new(label: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("appsdk-bloat-bb-{label}-{nonce}-{seq}"));
        fs::create_dir_all(&dir).unwrap();
        let root = dir.to_string_lossy().to_string();
        let out = run_appsdk(&["init", &root]);
        assert!(
            out.status.success(),
            "init failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.0.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(full, content).unwrap();
    }

    fn patch_project_json(&self, extra: Value) {
        let p = self.0.join(".appsdk/project.json");
        let mut cfg: Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
        for (k, v) in extra.as_object().unwrap() {
            cfg[k] = v.clone();
        }
        fs::write(p, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
    }

    fn verify(&self) -> Output {
        run_appsdk(&["verify", &self.0.to_string_lossy()])
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_appsdk(args: &[&str]) -> Output {
    let bin = env!("CARGO_BIN_EXE_appsdk");
    Command::new(bin).args(args).output().unwrap()
}

fn lines_of(n: usize, prefix: &str) -> String {
    (0..n).map(|i| format!("{prefix}{i}\n")).collect::<String>()
}

fn assert_blocked(out: &Output, expected_code: &str) {
    assert!(
        !out.status.success(),
        "expected failure with {expected_code}, got success: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(expected_code),
        "expected {expected_code} in stderr, got: {stderr}"
    );
}

#[test]
fn legacy_project_without_bloat_config_is_not_configured() {
    let p = TempProject::new("legacy-unconfigured");
    p.write("src/operators/big.rs", &lines_of(700, "pub const X"));
    let out = p.verify();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let receipt: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(receipt["bloat_status"], "not_configured");
    assert_eq!(receipt["bloat_findings_count"], 0);
    assert_eq!(receipt["bloat_warnings_count"], 0);
}

#[test]
fn zero_debt_clean_project_passes_with_metrics() {
    let p = TempProject::new("zero-debt-clean");
    p.write("src/operators/core.rs", &lines_of(100, "pub const C"));
    p.write("src/skeleton/io.rs", "pub fn read_it() {}\n");
    p.write(
        ".appsdk/shell-manifest.json",
        &serde_json::to_string_pretty(&json!({
            "files": [{
                "path": "src/skeleton/io.rs",
                "max_loc": 50,
                "allowed_effects": ["fs"],
                "reason": "Single fs adapter"
            }]
        }))
        .unwrap(),
    );
    p.patch_project_json(json!({ "zero_debt": true }));
    let out = p.verify();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let receipt: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(receipt["bloat_status"], "clean");
    assert_eq!(receipt["bloat_findings_count"], 0);
    assert_eq!(receipt["bloat_warnings_count"], 0);
    assert_eq!(receipt["bloat_metrics"]["shell_manifest_entries"], 1);
    assert_eq!(receipt["bloat_metrics"]["shell_prod_loc"], 1);
    assert!(receipt.get("bloat_findings").is_none());
}

#[test]
fn zero_debt_blocks_reuse_baseline_and_waivers_and_inline_tag() {
    let p1 = TempProject::new("zd-baseline");
    p1.patch_project_json(json!({ "zero_debt": true }));
    p1.write(
        ".appsdk/reuse-baseline.json",
        "{\"version\":1,\"findings\":[]}\n",
    );
    assert_blocked(&p1.verify(), "BLOAT_ZERO_DEBT_BASELINE_OR_WAIVER");

    let p2 = TempProject::new("zd-waivers");
    p2.patch_project_json(json!({ "zero_debt": true }));
    p2.write(".appsdk/reuse-waivers.json", "{\"waivers\":[]}\n");
    assert_blocked(&p2.verify(), "BLOAT_ZERO_DEBT_BASELINE_OR_WAIVER");

    let p3 = TempProject::new("zd-inline");
    p3.patch_project_json(json!({ "zero_debt": true }));
    let tag = concat!("@reuse:", "waiver");
    p3.write(
        "src/operators/a.rs",
        &format!("// {tag} reason=skip\npub fn f() {{}}\n"),
    );
    let out = p3.verify();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("WAIVER"), "got: {stderr}");
}

#[test]
fn tiered_file_limits_and_shell_manifest_max_loc_enforced() {
    // circuit_pure > 450
    let p = TempProject::new("limit-pure");
    p.patch_project_json(json!({ "zero_debt": true }));
    p.write("src/operators/big.rs", &lines_of(451, "pub const C"));
    assert_blocked(&p.verify(), "BLOAT_FILE_LIMIT_EXCEEDED");

    // table > 550 (<= 550 passes)
    let p_tbl = TempProject::new("limit-table");
    p_tbl.patch_project_json(json!({ "zero_debt": true }));
    p_tbl.write(
        "src/config/t.rs",
        &format!(
            "// @table:config module=t\n{}",
            lines_of(550, "pub const T")
        ),
    );
    assert_blocked(&p_tbl.verify(), "BLOAT_FILE_LIMIT_EXCEEDED");

    // shell manifest max_loc exceeded even when <= 400
    let p_sh = TempProject::new("limit-shell-manifest");
    p_sh.patch_project_json(json!({ "zero_debt": true }));
    p_sh.write("src/operators/core.rs", &lines_of(200, "pub const C"));
    p_sh.write("src/skeleton/io.rs", &lines_of(25, "pub fn f"));
    p_sh.write(
        ".appsdk/shell-manifest.json",
        &serde_json::to_string_pretty(&json!({
            "files": [{
                "path": "src/skeleton/io.rs",
                "max_loc": 20,
                "allowed_effects": ["fs"],
                "reason": "Tight cap"
            }]
        }))
        .unwrap(),
    );
    assert_blocked(&p_sh.verify(), "BLOAT_FILE_LIMIT_EXCEEDED");

    // shell manifest missing path fails closed
    let p_miss = TempProject::new("shell-manifest-missing-file");
    p_miss.patch_project_json(json!({ "zero_debt": true }));
    p_miss.write(
        ".appsdk/shell-manifest.json",
        &serde_json::to_string_pretty(&json!({
            "files": [{
                "path": "src/skeleton/ghost.rs",
                "max_loc": 50,
                "allowed_effects": ["fs"],
                "reason": "Does not exist"
            }]
        }))
        .unwrap(),
    );
    assert_blocked(&p_miss.verify(), "SHELL_MANIFEST_ENTRY_MISSING");

    // test_or_script > 600
    let p_test = TempProject::new("limit-test");
    p_test.patch_project_json(json!({
        "zero_debt": true,
        "bloat_budget": { "max_test_to_prod_ratio": 5.0 }
    }));
    p_test.write("src/operators/core.rs", &lines_of(200, "pub const C"));
    p_test.write("tests/huge_test.rs", &lines_of(601, "// t"));
    assert_blocked(&p_test.verify(), "BLOAT_FILE_LIMIT_EXCEEDED");
}

#[test]
fn prod_loc_and_crate_prod_loc_and_workspace_and_dep_caps_enforced() {
    let p = TempProject::new("budget-caps");
    p.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\n[workspace.dependencies]\nserde = \"1\"\n",
    );
    p.write("crates/alpha/Cargo.toml", "[package]\nname = \"alpha\"\n");
    p.write("crates/alpha/src/lib.rs", &lines_of(60, "pub const A"));
    p.write("crates/beta/Cargo.toml", "[package]\nname = \"beta\"\n");
    p.write("crates/beta/src/lib.rs", &lines_of(50, "pub const B"));
    p.write("package.json", "{\"dependencies\":{\"zod\":\"3\"}}\n");

    // max_prod_loc (110 > 100)
    p.patch_project_json(json!({ "bloat_budget": { "max_prod_loc": 100 } }));
    assert_blocked(&p.verify(), "BLOAT_BUDGET_CAP_EXCEEDED");

    // crate_prod_loc (alpha=60 > 55)
    p.patch_project_json(json!({ "bloat_budget": { "crate_prod_loc": { "alpha": 55 } } }));
    assert_blocked(&p.verify(), "BLOAT_BUDGET_CAP_EXCEEDED");

    // max_workspace_crates (2 > 1)
    p.patch_project_json(json!({ "bloat_budget": { "max_workspace_crates": 1 } }));
    assert_blocked(&p.verify(), "BLOAT_CRATE_OR_DEP_CAP_EXCEEDED");

    // max_direct_dependencies (serde + zod = 2 > 1)
    p.patch_project_json(json!({ "bloat_budget": { "max_direct_dependencies": 1 } }));
    assert_blocked(&p.verify(), "BLOAT_CRATE_OR_DEP_CAP_EXCEEDED");

    // Passes when caps are met
    p.patch_project_json(json!({
        "bloat_budget": {
            "max_prod_loc": 120,
            "crate_prod_loc": { "alpha": 60, "beta": 50 },
            "max_workspace_crates": 2,
            "max_direct_dependencies": 2
        }
    }));
    let ok = p.verify();
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
}

#[test]
fn shell_ratio_and_test_ratio_enforced() {
    let p_sr = TempProject::new("shell-ratio");
    p_sr.write("src/operators/core.rs", &lines_of(70, "pub const C"));
    p_sr.write("src/skeleton/io.rs", &lines_of(30, "pub fn s"));
    p_sr.write(
        ".appsdk/shell-manifest.json",
        &serde_json::to_string_pretty(&json!({
            "files": [{
                "path": "src/skeleton/io.rs",
                "max_loc": 100,
                "allowed_effects": ["fs"],
                "reason": "Too big shell ratio"
            }]
        }))
        .unwrap(),
    );
    p_sr.patch_project_json(json!({ "zero_debt": true }));
    assert_blocked(&p_sr.verify(), "BLOAT_SHELL_RATIO_EXCEEDED");

    let p_tr = TempProject::new("test-ratio");
    p_tr.write("src/operators/core.rs", &lines_of(100, "pub const C"));
    p_tr.write("tests/a_test.rs", &lines_of(81, "// test"));
    p_tr.patch_project_json(json!({ "zero_debt": true }));
    assert_blocked(&p_tr.verify(), "BLOAT_TEST_RATIO_EXCEEDED");
}

#[test]
fn forbidden_file_patterns_enforced() {
    for bad_name in ["mod_part2.rs", "net_helpers.ts", "core_utils.rs"] {
        let p = TempProject::new("forbidden-name");
        p.write(&format!("src/operators/{bad_name}"), "pub fn x() {}\n");
        p.patch_project_json(json!({ "zero_debt": true }));
        assert_blocked(&p.verify(), "BLOAT_FORBIDDEN_FILENAME_PATTERN");
    }
}

#[test]
fn non_goals_block_crates_paths_deps_but_allow_rejection_strings() {
    let p_ok = TempProject::new("non-goal-string-ok");
    p_ok.write(
        "src/operators/auth.rs",
        "pub fn reject() -> Result<(), &'static str> { Err(\"oauth is not supported\") }\n",
    );
    p_ok.patch_project_json(json!({
        "bloat_budget": {
            "non_goals": {
                "forbidden_crates_or_paths": ["oauth"],
                "forbidden_deps": ["oauth2"]
            }
        }
    }));
    let ok = p_ok.verify();
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );

    let p_path = TempProject::new("non-goal-path");
    p_path.write("src/operators/oauth_client.rs", "pub fn login() {}\n");
    p_path.patch_project_json(json!({
        "bloat_budget": {
            "non_goals": { "forbidden_crates_or_paths": ["oauth"] }
        }
    }));
    assert_blocked(&p_path.verify(), "BLOAT_NON_GOAL_HIT");

    let p_dep = TempProject::new("non-goal-dep");
    p_dep.write("Cargo.toml", "[dependencies]\noauth2 = \"4\"\n");
    p_dep.patch_project_json(json!({
        "bloat_budget": {
            "non_goals": { "forbidden_deps": ["oauth2"] }
        }
    }));
    assert_blocked(&p_dep.verify(), "BLOAT_NON_GOAL_HIT");
}

#[test]
fn nncode_checks_allowed_scopes_cross_check_and_emit_shell_rules() {
    let p = TempProject::new("shell-emit-and-check");
    p.write("src/operators/core.rs", &lines_of(100, "pub const C"));
    p.write("src/skeleton/fs_io.rs", "pub fn save() {}\n");
    p.write("src/skeleton/http_io.rs", "pub fn fetch() {}\n");
    p.write(
        ".appsdk/shell-manifest.json",
        &serde_json::to_string_pretty(&json!({
            "files": [
                {
                    "path": "src/skeleton/fs_io.rs",
                    "max_loc": 50,
                    "allowed_effects": ["fs"],
                    "reason": "FS adapter"
                },
                {
                    "path": "src/skeleton/http_io.rs",
                    "max_loc": 50,
                    "allowed_effects": ["net"],
                    "reason": "HTTP adapter"
                }
            ]
        }))
        .unwrap(),
    );
    p.patch_project_json(json!({ "zero_debt": true }));

    // Emit shell rules and verify valid nn-code schema + all 4 rule IDs
    let emitted = run_appsdk(&["verify", "--emit-shell-rules", &p.path().to_string_lossy()]);
    assert!(
        emitted.status.success(),
        "{}",
        String::from_utf8_lossy(&emitted.stderr)
    );
    let toml_text = String::from_utf8(emitted.stdout).unwrap();
    assert!(toml_text.contains("use_defaults = true"), "{toml_text}");
    assert!(toml_text.contains("message = "), "{toml_text}");
    assert!(toml_text.contains("hint = "), "{toml_text}");
    assert!(toml_text.contains("exclude_tests = true"), "{toml_text}");
    assert!(
        toml_text.contains("{ lang = \"rust\", ast = "),
        "{toml_text}"
    );
    assert!(!toml_text.contains("description = "), "{toml_text}");
    for rule_id in [
        "no-raw-fs-io-outside-shell-manifest",
        "no-raw-http-client-outside-shell-manifest",
        "no-subprocess-outside-shell-manifest",
        "no-process-env-mutation-outside-shell-manifest",
    ] {
        assert!(
            toml_text.contains(rule_id),
            "missing {rule_id} in:\n{toml_text}"
        );
    }
    p.write(".nncode/checks.toml", &toml_text);
    let ok = p.verify();
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );

    // Validate emitted TOML directly with nn-code if installed
    if let Some(home) = std::env::var_os("HOME") {
        let nn_code = PathBuf::from(home).join(".local/bin/nn-code");
        if nn_code.is_file() {
            let db_path = p.path().join(".nncode-test.sqlite");
            let check = Command::new(&nn_code)
                .args([
                    "check",
                    "--db-path",
                    &db_path.to_string_lossy(),
                    "--repo",
                    &p.path().to_string_lossy(),
                    "--config",
                    ".nncode/checks.toml",
                    "--all-files",
                    "--compact",
                ])
                .output()
                .unwrap();
            assert!(
                check.status.success(),
                "nn-code check rejected emitted checks.toml (exit {:?}):\nstdout: {}\nstderr: {}",
                check.status.code(),
                String::from_utf8_lossy(&check.stdout),
                String::from_utf8_lossy(&check.stderr)
            );
        }
    }

    // Opaque rule ID with inline-table AST patterns containing `]` in string still triggers cross-check
    p.write(
        ".nncode/checks.toml",
        r#"
[[rules]]
id = "custom-boundary"
patterns = [
  { lang = "rust", ast = "arr[0]" },
  { lang = "rust", ast = "std::fs::read($$$ARGS)" },
]
allowed_scopes = ["src/operators/core.rs"]
"#,
    );
    assert_blocked(&p.verify(), "BLOAT_SHELL_CHECKS_SCOPE_ESCAPE");

    // Subdir-prefixed allowed_scopes covering the same manifest file still passes
    p.write(
        ".nncode/checks.toml",
        r#"
[[rules]]
id = "no-raw-fs-io-outside-shell-manifest"
patterns = ["std::fs::"]
allowed_scopes = ["app/src/skeleton/fs_io.rs/**"]
"#,
    );
    let ok_sub = p.verify();
    assert!(
        ok_sub.status.success(),
        "{}",
        String::from_utf8_lossy(&ok_sub.stderr)
    );

    // Escape: wrong effect (http_io.rs lacks "fs")
    p.write(
        ".nncode/checks.toml",
        r#"
[[rules]]
id = "no-raw-fs-io-outside-shell-manifest"
patterns = ["std::fs::"]
allowed_scopes = ["src/skeleton/http_io.rs"]
"#,
    );
    assert_blocked(&p.verify(), "BLOAT_SHELL_CHECKS_SCOPE_ESCAPE");

    // Escape: wildcard directory scope
    p.write(
        ".nncode/checks.toml",
        r#"
[[rules]]
id = "no-subprocess-outside-shell-manifest"
patterns = ["Command::new"]
allowed_scopes = ["src/**"]
"#,
    );
    assert_blocked(&p.verify(), "BLOAT_SHELL_CHECKS_SCOPE_ESCAPE");
}

#[test]
fn table_row_limits_warn_and_block() {
    let make_table = |rows: usize| {
        let mut s = String::from("// @table:config module=big\npub const ITEMS: &[u32] = &[\n");
        for i in 0..rows {
            s.push_str(&format!("    {i},\n"));
        }
        s.push_str("];\n");
        s
    };

    let p_warn = TempProject::new("table-row-warn");
    p_warn.patch_project_json(json!({ "zero_debt": true }));
    p_warn.write("src/config/items.rs", &make_table(85));
    let out = p_warn.verify();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let receipt: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(receipt["bloat_status"], "ok_with_warnings");
    assert_eq!(receipt["bloat_warnings_count"], 1);
    assert_eq!(receipt["bloat_findings_count"], 0);

    let p_blk = TempProject::new("table-row-block");
    p_blk.patch_project_json(json!({ "zero_debt": true }));
    p_blk.write("src/config/items.rs", &make_table(121));
    assert_blocked(&p_blk.verify(), "BLOAT_TABLE_ROW_LIMIT_EXCEEDED");
}

#[test]
fn legacy_ratchet_allows_within_cap_and_blocks_over_cap() {
    let p = TempProject::new("legacy-ratchet");
    p.write("src/operators/a.rs", &lines_of(120, "pub const A"));
    p.patch_project_json(json!({
        "zero_debt": false,
        "bloat_budget": {
            "baseline_prod_loc": 100,
            "max_net_prod_loc": 25
        }
    }));
    let ok = p.verify();
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );

    p.patch_project_json(json!({
        "zero_debt": false,
        "bloat_budget": {
            "baseline_prod_loc": 100,
            "max_net_prod_loc": 10
        }
    }));
    assert_blocked(&p.verify(), "BLOAT_LEGACY_RATCHET_EXCEEDED");
}
