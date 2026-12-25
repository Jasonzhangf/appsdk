use super::*;

fn init_temp_project(label: &str) -> TempProject {
    let project = TempProject(temp_dir(label));
    let root = project.0.to_string_lossy().to_string();
    let out = run_appsdk(&["init", &root], None);
    assert!(
        out.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    project
}

fn verify_project(project: &TempProject) -> Output {
    let root = project.0.to_string_lossy().to_string();
    run_appsdk(&["verify", &root], None)
}

#[test]
fn reuse_gate_passes_clean_project_with_receipt_fields() {
    let project = init_temp_project("reuse-clean");
    fs::write(
        project.0.join("src/operators/sample.rs"),
        "pub fn greet(name: &str) -> String { format!(\"hello {name}\") }\n",
    )
    .unwrap();
    let out = verify_project(&project);
    assert!(
        out.status.success(),
        "verify failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let receipt: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(receipt["reuse_status"], "clean");
    assert_eq!(receipt["reuse_findings_count"], 0);
    assert_eq!(receipt["reuse_baseline_count"], 0);
    assert_eq!(receipt["reuse_waiver_count"], 0);
    assert!(receipt.get("reuse_findings").is_none());
}

#[test]
fn reuse_gate_rejects_inline_waiver_comment() {
    let project = init_temp_project("reuse-inline-waiver");
    let tag = format!("@{}waiver", "reuse:");
    fs::write(
        project.0.join("src/operators/sample.rs"),
        format!("// {tag} reason=trying to bypass\npub fn f() {{}}\n"),
    )
    .unwrap();
    let out = verify_project(&project);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("REUSE_INLINE_WAIVER_FORBIDDEN"), "{stderr}");
    assert!(stderr.contains("reuse_status=blocked"), "{stderr}");
}

#[test]
fn reuse_gate_validates_centralized_waivers_and_honors_valid_entry() {
    let project = init_temp_project("reuse-waiver-json");
    let tag = concat!("@", "table:");
    fs::write(
        project.0.join("src/operators/dup_tables.rs"),
        format!(
            "// {tag}protocols id=map.one direction=internal\nconst MAP_ONE: &[(&str, &str)] = &[(\"a\", \"1\"), (\"b\", \"2\"), (\"c\", \"3\"), (\"d\", \"4\")];\n// {tag}protocols id=map.two direction=internal\nconst MAP_TWO: &[(&str, &str)] = &[(\"a\", \"1\"), (\"b\", \"2\"), (\"c\", \"3\")];\n"
        ),
    )
    .unwrap();

    // Missing owner / short reason -> blocked
    fs::write(
        project.0.join(".appsdk/reuse-waivers.json"),
        serde_json::to_string_pretty(&serde_json::json!({
            "waivers": [{ "fingerprint": "0000000000000000", "owner": "", "reason": "too short" }]
        }))
        .unwrap(),
    )
    .unwrap();
    let bad_out = verify_project(&project);
    assert!(!bad_out.status.success());
    let bad_err = String::from_utf8_lossy(&bad_out.stderr);
    assert!(bad_err.contains("REUSE_WAIVER_INVALID"), "{bad_err}");
    assert!(bad_err.contains("reuse_status=blocked"), "{bad_err}");

    // Discover real fingerprint from baseline CLI without writing baseline
    let root = project.0.to_string_lossy().to_string();
    fs::remove_file(project.0.join(".appsdk/reuse-waivers.json")).unwrap();
    let base_out = run_appsdk(&["catalog", "baseline", &root, "--json"], None);
    assert!(base_out.status.success());
    let base_json: Value = serde_json::from_slice(&base_out.stdout).unwrap();
    let fp = base_json["findings"][0]["fingerprint"]
        .as_str()
        .unwrap()
        .to_string();

    // Valid waiver clears finding
    fs::write(
        project.0.join(".appsdk/reuse-waivers.json"),
        serde_json::to_string_pretty(&serde_json::json!({
            "waivers": [{
                "fingerprint": fp,
                "owner": "platform-team",
                "reason": "Legacy compatibility split tracked for consolidation."
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let ok_out = verify_project(&project);
    assert!(
        ok_out.status.success(),
        "expected waived verify to succeed: {}",
        String::from_utf8_lossy(&ok_out.stderr)
    );
    let receipt: Value = serde_json::from_slice(&ok_out.stdout).unwrap();
    assert_eq!(receipt["reuse_status"], "clean");
    assert_eq!(receipt["reuse_findings_count"], 0);
    assert_eq!(receipt["reuse_waiver_count"], 1);
}

#[test]
fn reuse_gate_rejects_table_standard_violation() {
    let project = init_temp_project("reuse-table-std");
    let tag = concat!("@", "table:");
    fs::write(
        project.0.join("src/operators/bad_table.rs"),
        format!(
            "// {tag}decisions id=bad.list hit=unique\nconst ALLOWED: &[&str] = &[\"a\", \"b\"];\n"
        ),
    )
    .unwrap();
    let out = verify_project(&project);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("REUSE_TABLE_STANDARD_VIOLATION"),
        "{stderr}"
    );
    assert!(
        stderr.contains("TABLE_MISCLASSIFIED_CONSTANT_LIST"),
        "{stderr}"
    );
    assert!(stderr.contains("reuse_status=failed"), "{stderr}");
}

#[test]
fn reuse_gate_rejects_small_table_jaccard_and_subset_overlap() {
    // Jaccard >= 0.60
    let jaccard_proj = init_temp_project("reuse-overlap-jaccard");
    let tag = concat!("@", "table:");
    fs::write(
        jaccard_proj.0.join("src/operators/a.rs"),
        format!("// {tag}protocols id=j.one direction=internal\nconst J_ONE: &[(&str, &str)] = &[(\"k1\", \"v1\"), (\"k2\", \"v2\"), (\"k3\", \"v3\"), (\"k4\", \"v4\")];\n"),
    )
    .unwrap();
    fs::write(
        jaccard_proj.0.join("src/operators/b.rs"),
        format!("// {tag}protocols id=j.two direction=internal\nconst J_TWO: &[(&str, &str)] = &[(\"k1\", \"v1\"), (\"k2\", \"v2\"), (\"k3\", \"v3\"), (\"k9\", \"v9\")];\n"),
    )
    .unwrap();
    let out = verify_project(&jaccard_proj);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("REUSE_TABLE_OVERLAP"), "{stderr}");

    // Subset >= 3 entries and containment >= 0.85
    let subset_proj = init_temp_project("reuse-overlap-subset");
    fs::write(
        subset_proj.0.join("src/operators/a.rs"),
        format!("// {tag}protocols id=s.big direction=internal\nconst S_BIG: &[(&str, &str)] = &[\n    (\"a\", \"1\"), (\"b\", \"2\"), (\"c\", \"3\"), (\"d\", \"4\"), (\"e\", \"5\"), (\"f\", \"6\")\n];\n"),
    )
    .unwrap();
    fs::write(
        subset_proj.0.join("src/operators/b.rs"),
        format!("// {tag}protocols id=s.sub direction=internal\nconst S_SUB: &[(&str, &str)] = &[(\"a\", \"1\"), (\"b\", \"2\"), (\"c\", \"3\")];\n"),
    )
    .unwrap();
    let sub_out = verify_project(&subset_proj);
    assert!(!sub_out.status.success());
    let sub_err = String::from_utf8_lossy(&sub_out.stderr);
    assert!(sub_err.contains("REUSE_TABLE_OVERLAP"), "{sub_err}");
}

#[test]
fn reuse_gate_rejects_duplicate_rust_and_ts_functions() {
    let rs_proj = init_temp_project("reuse-dup-rust");
    fs::write(
        rs_proj.0.join("src/operators/first.rs"),
        r#"
pub fn compute_first(items: &[i64], scale: i64, offset: i64) -> i64 {
    let mut total = 0;
    let mut count = 0;
    for item in items {
        if *item > offset {
            let adjusted = (*item - offset) * scale;
            total += adjusted;
            count += 1;
        }
    }
    if count > 0 { total / count } else { 0 }
}
"#,
    )
    .unwrap();
    fs::write(
        rs_proj.0.join("src/operators/second.rs"),
        r#"
pub fn compute_second(values: &[i64], factor: i64, bias: i64) -> i64 {
    let mut acc = 0;
    let mut seen = 0;
    for v in values {
        if *v > bias {
            let shifted = (*v - bias) * factor;
            acc += shifted;
            seen += 1;
        }
    }
    if seen > 0 { acc / seen } else { 0 }
}
"#,
    )
    .unwrap();
    let rs_out = verify_project(&rs_proj);
    assert!(!rs_out.status.success());
    assert!(
        String::from_utf8_lossy(&rs_out.stderr).contains("REUSE_CODE_DUPLICATE"),
        "{}",
        String::from_utf8_lossy(&rs_out.stderr)
    );

    let ts_proj = init_temp_project("reuse-dup-ts");
    fs::write(
        ts_proj.0.join("src/operators/first.ts"),
        r#"
export function scoreItems(list: number[], weight: number, floor: number): number {
  let sum = 0;
  let hits = 0;
  for (const el of list) {
    if (el > floor) {
      const scaled = (el - floor) * weight;
      sum += scaled;
      hits += 1;
    }
  }
  if (hits > 0) {
    return sum / hits;
  }
  return 0;
}
"#,
    )
    .unwrap();
    fs::write(
        ts_proj.0.join("src/operators/second.ts"),
        r#"
export function rankEntries(rows: number[], mult: number, base: number): number {
  let total = 0;
  let cnt = 0;
  for (const r of rows) {
    if (r > base) {
      const norm = (r - base) * mult;
      total += norm;
      cnt += 1;
    }
  }
  if (cnt > 0) {
    return total / cnt;
  }
  return 0;
}
"#,
    )
    .unwrap();
    let ts_out = verify_project(&ts_proj);
    assert!(!ts_out.status.success());
    assert!(
        String::from_utf8_lossy(&ts_out.stderr).contains("REUSE_CODE_DUPLICATE"),
        "{}",
        String::from_utf8_lossy(&ts_out.stderr)
    );
}

#[test]
fn reuse_ratchet_baseline_passes_existing_and_fails_new_regression() {
    let project = init_temp_project("reuse-ratchet");
    let root = project.0.to_string_lossy().to_string();
    let tag = concat!("@", "table:");
    fs::write(
        project.0.join("src/operators/legacy.rs"),
        format!("// {tag}decisions id=legacy.list hit=unique\nconst LEGACY_KEYS: &[&str] = &[\"x\", \"y\"];\n"),
    )
    .unwrap();

    // Without baseline -> fails
    assert!(!verify_project(&project).status.success());

    // Write baseline -> passes
    let write_out = run_appsdk(&["catalog", "baseline", &root, "--write", "--json"], None);
    assert!(
        write_out.status.success(),
        "{}",
        String::from_utf8_lossy(&write_out.stderr)
    );
    assert!(project.0.join(".appsdk/reuse-baseline.json").is_file());

    let ok_out = verify_project(&project);
    assert!(
        ok_out.status.success(),
        "baselined project should pass: {}",
        String::from_utf8_lossy(&ok_out.stderr)
    );
    let receipt: Value = serde_json::from_slice(&ok_out.stdout).unwrap();
    assert_eq!(receipt["reuse_status"], "clean");
    assert_eq!(receipt["reuse_baseline_count"], 1);
    assert_eq!(receipt["reuse_findings_count"], 0);

    // Add one new violation -> fails regression
    fs::write(
        project.0.join("src/operators/new_bad.rs"),
        format!("// {tag}bogus id=new.bad\nconst NEW_BAD: &[(&str, &str)] = &[(\"a\", \"b\")];\n"),
    )
    .unwrap();
    let reg_out = verify_project(&project);
    assert!(!reg_out.status.success());
    let stderr = String::from_utf8_lossy(&reg_out.stderr);
    assert!(stderr.contains("TABLE_UNKNOWN_KIND"), "{stderr}");
}

#[test]
fn catalog_search_returns_builtin_and_project_matches_with_zero_disk_writes() {
    let project = init_temp_project("catalog-search");
    let root = project.0.to_string_lossy().to_string();
    let chip_tag = concat!("@", "chip:");
    let tbl_tag = concat!("@", "table:");
    fs::write(
        project.0.join("src/operators/widget.rs"),
        format!("// {chip_tag}circuit-pure\n// {tbl_tag}decisions id=widget.pla hit=unique\nconst WIDGET_RULES: &[(&str, bool)] = &[(\"a\", false)];\npub fn pla_widget_eval() -> bool {{ true }}\n"),
    )
    .unwrap();
    let before: Vec<_> = fs::read_dir(project.0.join(".appsdk"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    let out = run_appsdk(
        &["catalog", "search", "pla", "--project", &root, "--json"],
        None,
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let after: Vec<_> = fs::read_dir(project.0.join(".appsdk"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(before, after, "catalog search must not create files");

    let payload: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(payload["disk_writes"], false);
    let results = payload["results"].as_array().unwrap();
    assert!(results
        .iter()
        .any(|r| r["kind"] == "operator" && r["source"] == "pipeline_runtime::operators"));
    assert!(results
        .iter()
        .any(|r| r["kind"] == "table" && r["name"] == "widget.pla"));
    assert!(results
        .iter()
        .any(|r| r["kind"] == "function" && r["name"] == "pla_widget_eval"));
}
