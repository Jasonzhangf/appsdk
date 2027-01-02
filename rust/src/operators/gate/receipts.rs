use super::super::netlist::{build_netlist_dir, NetlistOptions};
use super::git_io::{
    emit_error, git_changed_files, load_receipt, normalize_rel, run_shell_cmd, save_receipt,
    utc_now,
};
use super::policy::{
    decide_bug_red_green, decide_check_scope, is_dual_green, is_dual_red,
    is_valid_root_cause_layer, RECEIPT_KIND_BUGFIX, RECEIPT_KIND_SPLIT, RECEIPT_SCHEMA,
};
use super::receipts_feature::try_check_feature;
pub(crate) use super::receipts_feature::{record_feature, verify_feature};
use super::receipts_split::{check_covered_files, check_split_receipt};
pub(crate) use super::receipts_split::{record_split, verify_split};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::Path;

pub(crate) fn is_valid_bug_id(bug_id: &str) -> bool {
    let Some(rest) = bug_id
        .strip_prefix("BUG-")
        .or_else(|| bug_id.strip_prefix("bug-"))
        .or_else(|| bug_id.strip_prefix("Bug-"))
    else {
        return false;
    };
    !rest.is_empty()
        && rest
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
}

pub(crate) fn record_repro(
    root: &Path,
    receipt: &Path,
    wb_cmd: &str,
    bb_cmd: &str,
    files: Option<&[String]>,
) -> i32 {
    let wb = run_shell_cmd(wb_cmd, root);
    let bb = run_shell_cmd(bb_cmd, root);
    let wb_rc = wb["exit_code"].as_i64().unwrap_or(0) as i32;
    let bb_rc = bb["exit_code"].as_i64().unwrap_or(0) as i32;
    if !is_dual_red(wb_rc, bb_rc) {
        return emit_error(
            json!({
                "error": "REPRO_MUST_FAIL_BOTH",
                "detail": "both whitebox and blackbox reproduction commands must exit non-zero (red)",
                "whitebox_exit": wb_rc,
                "blackbox_exit": bb_rc,
            }),
            2,
        );
    }
    let covered: Vec<String> = match files {
        Some(list) => list.iter().map(|f| normalize_rel(root, f)).collect(),
        None => git_changed_files(root, "staged", None).unwrap_or_default(),
    };
    let data = json!({
        "schema": RECEIPT_SCHEMA,
        "kind": RECEIPT_KIND_BUGFIX,
        "phase": "red_recorded",
        "recorded_at": utc_now(),
        "covered_files": covered,
        "whitebox_repro": wb,
        "blackbox_repro": bb,
    });
    if let Err(e) = save_receipt(receipt, &data) {
        return emit_error(json!({"error": "RECEIPT_WRITE_FAILED", "detail": e}), 2);
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&data).unwrap_or_default()
    );
    0
}

pub(crate) fn bind_bug(receipt: &Path, bug_id: &str, layer: &str) -> i32 {
    if !is_valid_bug_id(bug_id) || !is_valid_root_cause_layer(layer) {
        return emit_error(
            json!({
                "error": "INVALID_BUG_METADATA",
                "bug_id": bug_id,
                "root_cause_layer": layer,
            }),
            2,
        );
    }
    let mut data = match load_receipt(receipt) {
        Ok(v) => v,
        Err(e) => return emit_error(json!({"error": e}), 2),
    };
    if data["phase"].as_str() != Some("red_recorded") && data["phase"].as_str() != Some("bug_bound")
    {
        return emit_error(json!({"error": "INVALID_PHASE", "phase": data["phase"]}), 2);
    }
    data["bug_id"] = json!(bug_id);
    data["root_cause_layer"] = json!(layer);
    data["phase"] = json!("bug_bound");
    data["bound_at"] = json!(utc_now());
    if let Err(e) = save_receipt(receipt, &data) {
        return emit_error(json!({"error": "RECEIPT_WRITE_FAILED", "detail": e}), 2);
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&data).unwrap_or_default()
    );
    0
}

fn run_dual_green(root: &Path, wb_cmd: &str, bb_cmd: &str) -> Result<(Value, Value), i32> {
    let wb = run_shell_cmd(wb_cmd, root);
    let bb = run_shell_cmd(bb_cmd, root);
    let wb_rc = wb["exit_code"].as_i64().unwrap_or(1) as i32;
    let bb_rc = bb["exit_code"].as_i64().unwrap_or(1) as i32;
    if !is_dual_green(wb_rc, bb_rc) {
        return Err(emit_error(
            json!({
                "error": "FIX_VERIFICATION_FAILED",
                "detail": "both whitebox and blackbox commands must exit 0 (green)",
                "whitebox_exit": wb_rc,
                "blackbox_exit": bb_rc,
            }),
            2,
        ));
    }
    Ok((wb, bb))
}

fn check_strict_netlist(root: &Path) -> Result<(), i32> {
    let opts = NetlistOptions {
        root: root.to_path_buf(),
        strict: true,
        ..Default::default()
    };
    let (nl, nl_rc) = match build_netlist_dir(root, &opts) {
        Ok(res) => res,
        Err(e) => {
            return Err(emit_error(
                json!({"error": "NETLIST_GATE_FAILED", "detail": e}),
                2,
            ))
        }
    };
    if nl_rc != 0 {
        return Err(emit_error(
            json!({"error": "NETLIST_TOPOLOGY_ERROR", "topology_errors": nl["topology_errors"]}),
            2,
        ));
    }
    Ok(())
}

fn merge_covered_files(data: &mut Value, root: &Path, files: Option<&[String]>) {
    let Some(list) = files else {
        return;
    };
    let mut covered: BTreeSet<String> = data["covered_files"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    for f in list {
        covered.insert(normalize_rel(root, f));
    }
    data["covered_files"] = json!(covered.into_iter().collect::<Vec<_>>());
}

fn write_and_print(receipt: &Path, data: &Value) -> i32 {
    if let Err(e) = save_receipt(receipt, data) {
        return emit_error(json!({"error": "RECEIPT_WRITE_FAILED", "detail": e}), 2);
    }
    println!("{}", serde_json::to_string_pretty(data).unwrap_or_default());
    0
}

pub(crate) fn verify_fix(
    root: &Path,
    receipt: &Path,
    wb_cmd: &str,
    bb_cmd: &str,
    files: Option<&[String]>,
) -> i32 {
    let mut data = match load_receipt(receipt) {
        Ok(v) => v,
        Err(e) => return emit_error(json!({"error": e}), 2),
    };
    if data["bug_id"].as_str().unwrap_or("").is_empty() {
        return emit_error(json!({"error": "BUG_NOT_BOUND"}), 2);
    }
    let (wb, bb) = match run_dual_green(root, wb_cmd, bb_cmd) {
        Ok(pair) => pair,
        Err(rc) => return rc,
    };
    if let Err(rc) = check_strict_netlist(root) {
        return rc;
    }
    merge_covered_files(&mut data, root, files);
    data["whitebox_green"] = wb;
    data["blackbox_green"] = bb;
    data["phase"] = json!("verified_green");
    data["verified_at"] = json!(utc_now());
    write_and_print(receipt, &data)
}

fn resolve_changed_files(
    root: &Path,
    files: Option<&[String]>,
    staged: bool,
    range: Option<&str>,
) -> Vec<String> {
    if let Some(list) = files {
        return list.iter().map(|f| normalize_rel(root, f)).collect();
    }
    let mode = if staged || range.is_none() {
        "staged"
    } else {
        "range"
    };
    let arg = if mode == "range" { range } else { None };
    git_changed_files(root, mode, arg).unwrap_or_default()
}

fn evaluate_receipt_gate(
    receipt_path: Option<&Path>,
    touched: &[String],
    commit_msg: Option<&str>,
) -> i32 {
    let Some(rpath) = receipt_path.filter(|p| p.is_file()) else {
        return emit_error(
            json!({"error": "RECEIPT_REQUIRED", "touched_chip_files": touched}),
            2,
        );
    };
    let receipt = match load_receipt(rpath) {
        Ok(v) => v,
        Err(e) => return emit_error(json!({"error": e}), 2),
    };
    match receipt["kind"].as_str().unwrap_or(RECEIPT_KIND_BUGFIX) {
        RECEIPT_KIND_SPLIT => check_split_receipt(&receipt, touched),
        _ => check_bug_receipt(&receipt, touched, commit_msg),
    }
}

fn collect_omitted_staged(
    root: &Path,
    files: Option<&[String]>,
    touched: &[String],
    file_index: Option<&serde_json::Map<String, Value>>,
) -> Vec<String> {
    if files.is_none() {
        return Vec::new();
    }
    git_changed_files(root, "staged", None)
        .unwrap_or_default()
        .into_iter()
        .filter(|f| file_index.is_some_and(|m| m.contains_key(f)) && !touched.contains(f))
        .collect()
}

pub(crate) struct CheckGateOptions<'a> {
    pub root: &'a Path,
    pub receipt_path: Option<&'a Path>,
    pub base: Option<&'a str>,
    pub staged: bool,
    pub range: Option<&'a str>,
    pub files: Option<&'a [String]>,
    pub commit_msg: Option<&'a str>,
    pub run_live: bool,
    pub require_registry: bool,
    pub enforce_reuse: bool,
    pub enforce_zero_branch: bool,
}

pub(crate) fn check_gate(opts: &CheckGateOptions<'_>) -> i32 {
    let nl_opts = NetlistOptions {
        root: opts.root.to_path_buf(),
        require_registry: opts.require_registry,
        enforce_reuse: opts.enforce_reuse,
        enforce_zero_branch: opts.enforce_zero_branch,
        ..Default::default()
    };
    let (netlist, nl_rc) = match build_netlist_dir(opts.root, &nl_opts) {
        Ok(r) => r,
        Err(e) => return emit_error(json!({"error": "NETLIST_GATE_FAILED", "detail": e}), 2),
    };
    let file_index = netlist["file_index"].as_object();
    let changed = resolve_changed_files(opts.root, opts.files, opts.staged, opts.range);
    let touched: Vec<String> = changed
        .iter()
        .filter(|f| file_index.is_some_and(|m| m.contains_key(f.as_str())))
        .cloned()
        .collect();
    let omitted = collect_omitted_staged(opts.root, opts.files, &touched, file_index);
    if !omitted.is_empty() {
        return emit_error(json!({"error": "OMITTED_STAGED_CHIP", "files": omitted}), 2);
    }
    if let Some(rc) = try_check_feature(opts, &netlist, nl_rc, &touched) {
        return rc;
    }
    if nl_rc != 0 {
        return emit_error(
            json!({"error": "NETLIST_GATE_FAILED", "summary": netlist["summary"]}),
            2,
        );
    }
    if decide_check_scope(false, !touched.is_empty()) == "pass_non_chip" {
        println!("{}", serde_json::to_string_pretty(&json!({
            "ok": true, "gate": "pass_non_chip", "changed_files": changed, "touched_chip_files": []
        })).unwrap_or_default());
        return 0;
    }
    evaluate_receipt_gate(opts.receipt_path, &touched, opts.commit_msg)
}

fn is_red_green_ok(receipt: &Value) -> bool {
    let exit_of = |ptr: &str, default: i64| {
        receipt
            .pointer(ptr)
            .and_then(Value::as_i64)
            .unwrap_or(default)
    };
    decide_bug_red_green(
        exit_of("/whitebox_repro/exit_code", 0) != 0,
        exit_of("/blackbox_repro/exit_code", 0) != 0,
        exit_of("/whitebox_green/exit_code", 1) == 0,
        exit_of("/blackbox_green/exit_code", 1) == 0,
    )
}

fn check_commit_msg_bug_id(commit_msg: Option<&str>, bug_id: &str) -> Result<(), i32> {
    if commit_msg.is_some_and(|msg| !msg.contains(bug_id)) {
        return Err(emit_error(
            json!({"error": "COMMIT_MSG_MISSING_BUG_ID", "bug_id": bug_id}),
            2,
        ));
    }
    Ok(())
}

fn check_bug_receipt(receipt: &Value, touched: &[String], commit_msg: Option<&str>) -> i32 {
    if receipt["phase"].as_str() != Some("verified_green") {
        return emit_error(
            json!({"error": "RECEIPT_NOT_VERIFIED", "phase": receipt["phase"]}),
            2,
        );
    }
    let bug_id = receipt["bug_id"].as_str().unwrap_or("");
    let layer = receipt["root_cause_layer"].as_str().unwrap_or("");
    if !is_valid_bug_id(bug_id) || !is_valid_root_cause_layer(layer) {
        return emit_error(
            json!({"error": "INVALID_BUG_METADATA", "bug_id": bug_id, "root_cause_layer": layer}),
            2,
        );
    }
    if !is_red_green_ok(receipt) {
        return emit_error(json!({"error": "INCOMPLETE_REPRO_OR_VERIFICATION"}), 2);
    }
    if let Err(rc) = check_covered_files(receipt, touched) {
        return rc;
    }
    if let Err(rc) = check_commit_msg_bug_id(commit_msg, bug_id) {
        return rc;
    }
    println!("{}", serde_json::to_string_pretty(&json!({
        "ok": true, "gate": "pass_chip_verified", "bug_id": bug_id, "root_cause_layer": layer, "touched_chip_files": touched
    })).unwrap_or_default());
    0
}
