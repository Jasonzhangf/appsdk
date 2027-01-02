use super::{assert_blocked, lines_of, run_appsdk, TempProject};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;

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

#[test]
fn forbidden_non_rust_business_files_is_opt_in_under_zero_debt() {
    // Default (false) stays backward compatible even under zero_debt: true
    let p_default = TempProject::new("non-rust-default");
    p_default.write("src/operators/core.rs", &lines_of(100, "pub const C"));
    p_default.write("scripts/helper.py", "print('ok')\n");
    p_default.write("src/ui.ts", "export const x = 1;\n");
    p_default.patch_project_json(json!({ "zero_debt": true }));
    let ok_default = p_default.verify();
    assert!(
        ok_default.status.success(),
        "{}",
        String::from_utf8_lossy(&ok_default.stderr)
    );

    // Enabled under zero_debt: true blocks non-Rust business files across all listed extensions
    for rel in [
        "src/tool.py",
        "scripts/run.sh",
        "scripts/run.ps1",
        "web/app.js",
        "web/app.mjs",
        "web/app.ts",
    ] {
        let p = TempProject::new("non-rust-block");
        p.write("src/operators/core.rs", &lines_of(100, "pub const C"));
        p.write(rel, "x = 1\n");
        p.patch_project_json(json!({
            "zero_debt": true,
            "bloat_budget": { "forbidden_non_rust_business_files": true }
        }));
        assert_blocked(&p.verify(), "BLOAT_FORBIDDEN_NON_RUST_FILE");
    }

    // Allows <= 30 LOC install.sh/install.ps1 and 1-line git hooks
    let p_exempt = TempProject::new("non-rust-exempt");
    p_exempt.write("src/operators/core.rs", &lines_of(100, "pub const C"));
    p_exempt.write("scripts/install.sh", &lines_of(30, "echo "));
    p_exempt.write("scripts/install.ps1", "Write-Host 'ok'\n");
    p_exempt.write(
        ".githooks/pre-commit.sh",
        "#!/bin/sh\nexec appsdk verify .\n",
    );
    p_exempt.patch_project_json(json!({
        "zero_debt": true,
        "bloat_budget": { "forbidden_non_rust_business_files": true }
    }));
    let ok_exempt = p_exempt.verify();
    assert!(
        ok_exempt.status.success(),
        "{}",
        String::from_utf8_lossy(&ok_exempt.stderr)
    );

    // Blocks > 30 LOC install.sh
    let p_big_install = TempProject::new("non-rust-big-install");
    p_big_install.write("src/operators/core.rs", &lines_of(100, "pub const C"));
    p_big_install.write("scripts/install.sh", &lines_of(31, "echo "));
    p_big_install.patch_project_json(json!({
        "zero_debt": true,
        "bloat_budget": { "forbidden_non_rust_business_files": true }
    }));
    assert_blocked(&p_big_install.verify(), "BLOAT_FORBIDDEN_NON_RUST_FILE");

    // Blocks multi-line git hook
    let p_big_hook = TempProject::new("non-rust-big-hook");
    p_big_hook.write("src/operators/core.rs", &lines_of(100, "pub const C"));
    p_big_hook.write(".githooks/pre-commit.sh", "#!/bin/sh\necho a\necho b\n");
    p_big_hook.patch_project_json(json!({
        "zero_debt": true,
        "bloat_budget": { "forbidden_non_rust_business_files": true }
    }));
    assert_blocked(&p_big_hook.verify(), "BLOAT_FORBIDDEN_NON_RUST_FILE");
}

#[test]
fn placeholder_and_mock_gate_dual_track_audit_and_emit_rules() {
    // zero_debt: true blocks todo!(), Mock*, ?? Mock*, and internal test mocks
    let p_block = TempProject::new("ph-block");
    p_block.write("src/operators/bad.rs", "pub fn run() { todo!(); }\n");
    p_block.write("src/operators/MockStore.ts", "export const x = 1;\n");
    p_block.write(
        "src/operators/wiring.ts",
        "export const s = input ?? MockStore;\n",
    );
    p_block.write(
        "src/operators/policy.test.ts",
        "vi.mock('../operators/policy', () => ({}));\n",
    );
    p_block.patch_project_json(json!({ "zero_debt": true }));
    assert_blocked(&p_block.verify(), "BLOAT_PLACEHOLDER_OR_MOCK");

    // zero_debt: false warns & exits 0; --audit-placeholders outputs structured JSON
    let p_warn = TempProject::new("ph-warn");
    p_warn.write("src/operators/core.rs", "pub fn ok() -> i32 { 1 }\n");
    p_warn.write(
        "src/operators/bad.rs",
        "pub fn run() { unimplemented!(); }\n",
    );
    p_warn.patch_project_json(json!({ "zero_debt": false }));
    let warn_out = p_warn.verify();
    assert!(
        warn_out.status.success(),
        "{}",
        String::from_utf8_lossy(&warn_out.stderr)
    );
    let warn_json: serde_json::Value = serde_json::from_slice(&warn_out.stdout).expect("json");
    assert_eq!(warn_json["bloat_status"], "clean");
    assert!(warn_json["bloat_warnings_count"].as_u64().unwrap_or(0) >= 1);
    assert!(warn_json["bloat_warnings"]
        .as_array()
        .is_some_and(|arr| arr.iter().any(|w| w["code"] == "BLOAT_PLACEHOLDER_OR_MOCK")));

    let audit_out = std::process::Command::new(env!("CARGO_BIN_EXE_appsdk"))
        .args(["verify", "--audit-placeholders"])
        .arg(p_warn.path())
        .output()
        .expect("run --audit-placeholders");
    assert!(
        audit_out.status.success(),
        "{}",
        String::from_utf8_lossy(&audit_out.stderr)
    );
    let audit_json: serde_json::Value = serde_json::from_slice(&audit_out.stdout).expect("json");
    assert_eq!(audit_json["status"], "findings");
    assert_eq!(audit_json["zero_debt"], false);
    assert!(audit_json["findings_count"].as_u64().unwrap_or(0) >= 1);
    assert!(
        audit_json["by_kind"]["PLACEHOLDER_UNIMPLEMENTED_STUB"]
            .as_u64()
            .unwrap_or(0)
            >= 1
    );

    // --emit-shell-rules includes no-placeholder-mock and no-internal-test-mock
    p_warn.write(".appsdk/shell-manifest.json", "{\"files\":[]}\n");
    let emit_out = std::process::Command::new(env!("CARGO_BIN_EXE_appsdk"))
        .args(["verify", "--emit-shell-rules"])
        .arg(p_warn.path())
        .output()
        .expect("run --emit-shell-rules");
    assert!(
        emit_out.status.success(),
        "{}",
        String::from_utf8_lossy(&emit_out.stderr)
    );
    let toml = String::from_utf8_lossy(&emit_out.stdout);
    assert!(toml.contains("id = \"no-placeholder-mock\""), "{toml}");
    assert!(toml.contains("id = \"no-internal-test-mock\""), "{toml}");
}

#[test]
fn zero_effect_shell_entries_cap_passes_within_blocks_excess_and_warns_legacy() {
    let p = TempProject::new("zero-eff-shell-cap");
    p.write("src/operators/core.rs", &lines_of(100, "pub const C"));
    p.write("src/skeleton/io.rs", "pub fn save() {}\n");
    p.write("src/operators/pure_a.rs", "pub fn a() -> i32 { 1 }\n");
    p.write("src/operators/pure_b.rs", "pub fn b() -> i32 { 2 }\n");
    p.write(
        ".appsdk/shell-manifest.json",
        &serde_json::to_string_pretty(&json!({
            "files": [
                {
                    "path": "src/skeleton/io.rs",
                    "max_loc": 50,
                    "allowed_effects": ["fs"],
                    "reason": "FS adapter"
                },
                {
                    "path": "src/operators/pure_a.rs",
                    "max_loc": 50,
                    "allowed_effects": [],
                    "reason": "Legacy zero-effect entry A"
                },
                {
                    "path": "src/operators/pure_b.rs",
                    "max_loc": 50,
                    "allowed_effects": [],
                    "reason": "Legacy zero-effect entry B"
                }
            ]
        }))
        .unwrap(),
    );

    // Within cap (2 <= 2): passes and reports zero_effect_shell_entries metric
    p.patch_project_json(json!({
        "zero_debt": true,
        "bloat_budget": { "max_zero_effect_shell_entries": 2 }
    }));
    let ok = p.verify();
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let receipt: Value = serde_json::from_slice(&ok.stdout).unwrap();
    assert_eq!(receipt["bloat_status"], "clean");
    assert_eq!(receipt["bloat_metrics"]["shell_manifest_entries"], 3);
    assert_eq!(receipt["bloat_metrics"]["zero_effect_shell_entries"], 2);

    // Excess under zero_debt: true (2 > 1): hard-blocks
    p.patch_project_json(json!({
        "zero_debt": true,
        "bloat_budget": { "max_zero_effect_shell_entries": 1 }
    }));
    assert_blocked(&p.verify(), "BLOAT_ZERO_EFFECT_SHELL_CAP_EXCEEDED");

    // Excess under zero_debt: false (2 > 1): warns with same code and exits 0
    p.patch_project_json(json!({
        "zero_debt": false,
        "bloat_budget": { "max_zero_effect_shell_entries": 1 }
    }));
    let warn_out = p.verify();
    assert!(
        warn_out.status.success(),
        "{}",
        String::from_utf8_lossy(&warn_out.stderr)
    );
    let warn_json: Value = serde_json::from_slice(&warn_out.stdout).unwrap();
    assert_eq!(warn_json["bloat_status"], "clean");
    assert_eq!(warn_json["bloat_findings_count"], 0);
    assert!(warn_json["bloat_warnings"].as_array().is_some_and(|arr| arr
        .iter()
        .any(|w| w["code"] == "BLOAT_ZERO_EFFECT_SHELL_CAP_EXCEEDED")));
}
