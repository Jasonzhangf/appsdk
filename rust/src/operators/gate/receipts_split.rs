//! Split recording, verification, and receipt checks for `appsdk gate`.

use super::git_io::{
    emit_error, git_changed_files, load_receipt, normalize_rel, run_shell_cmd, save_receipt,
    utc_now,
};
use super::policy::{
    RECEIPT_KIND_SPLIT, RECEIPT_SCHEMA, SPLIT_MIN_TARGETS, SPLIT_REASON_MIN_LEN,
    SPLIT_SIMILARITY_MIN_TOKENS, SPLIT_SIMILARITY_THRESHOLD,
};
use super::similarity::compute_split_similarity;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn validate_split_targets(target_chips: &[String]) -> Result<Vec<String>, i32> {
    let targets: Vec<String> = target_chips.iter().map(|t| t.trim().to_string()).collect();
    if targets.len() < SPLIT_MIN_TARGETS || targets.iter().any(String::is_empty) {
        return Err(emit_error(
            json!({
                "error": "SPLIT_INVALID_TARGETS",
                "detail": format!("split requires at least {SPLIT_MIN_TARGETS} distinct non-empty target chips"),
                "target_chips": targets,
            }),
            2,
        ));
    }
    let unique: BTreeSet<&String> = targets.iter().collect();
    if unique.len() != targets.len() {
        return Err(emit_error(
            json!({"error": "SPLIT_INVALID_TARGETS", "detail": "target_chips must be distinct", "target_chips": targets}),
            2,
        ));
    }
    Ok(targets)
}

fn validate_split_reason(reason: &str) -> Result<&str, i32> {
    let cleaned = reason.trim();
    if cleaned.chars().count() < SPLIT_REASON_MIN_LEN {
        return Err(emit_error(
            json!({
                "error": "SPLIT_INVALID_REASON",
                "detail": format!("split reason must be at least {SPLIT_REASON_MIN_LEN} characters"),
                "reason_length": cleaned.chars().count(),
            }),
            2,
        ));
    }
    Ok(cleaned)
}

pub(crate) fn record_split(
    root: &Path,
    receipt: &Path,
    source_chip: &str,
    target_chips: &[String],
    reason: &str,
    files: Option<&[String]>,
) -> i32 {
    let src = source_chip.trim();
    if src.is_empty() {
        return emit_error(
            json!({"error": "SPLIT_SOURCE_NOT_FOUND", "detail": "--source-chip must be non-empty"}),
            2,
        );
    }
    let targets = match validate_split_targets(target_chips) {
        Ok(t) => t,
        Err(rc) => return rc,
    };
    let cleaned_reason = match validate_split_reason(reason) {
        Ok(r) => r,
        Err(rc) => return rc,
    };
    let covered: Vec<String> = match files {
        Some(list) => list.iter().map(|f| normalize_rel(root, f)).collect(),
        None => git_changed_files(root, "staged", None).unwrap_or_default(),
    };
    let data = json!({
        "schema": RECEIPT_SCHEMA,
        "kind": RECEIPT_KIND_SPLIT,
        "phase": "split_recorded",
        "source_chip": src,
        "target_chips": targets,
        "reason": cleaned_reason,
        "covered_files": covered,
        "recorded_at": utc_now(),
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

pub(super) fn check_covered_files(receipt: &Value, touched: &[String]) -> Result<(), i32> {
    let covered: BTreeSet<&str> = receipt["covered_files"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let uncovered: Vec<&String> = touched
        .iter()
        .filter(|f| !covered.contains(f.as_str()))
        .collect();
    if !uncovered.is_empty() {
        return Err(emit_error(
            json!({"error": "UNCOVERED_CHIP_FILES", "uncovered": uncovered}),
            2,
        ));
    }
    Ok(())
}

pub(super) fn check_split_receipt(receipt: &Value, touched: &[String]) -> i32 {
    if receipt["phase"].as_str() != Some("split_verified") {
        return emit_error(
            json!({"error": "SPLIT_NOT_VERIFIED", "phase": receipt["phase"]}),
            2,
        );
    }
    if let Err(rc) = check_covered_files(receipt, touched) {
        return rc;
    }
    let max_sim = receipt
        .get("max_similarity")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let min_toks = receipt
        .get("min_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    if min_toks >= SPLIT_SIMILARITY_MIN_TOKENS && max_sim >= SPLIT_SIMILARITY_THRESHOLD {
        return emit_error(
            json!({"error": "SPLIT_TARGETS_TOO_SIMILAR", "similarity": max_sim}),
            2,
        );
    }
    println!("{}", serde_json::to_string_pretty(&json!({
        "ok": true, "gate": "pass_split_verified", "source_chip": receipt["source_chip"], "touched_chip_files": touched
    })).unwrap_or_default());
    0
}

fn check_pair_similarity(a: &Path, b: &Path, best: &mut (f64, usize)) -> Result<(), i32> {
    let Ok((la, lb, sim)) = compute_split_similarity(a, b) else {
        return Ok(());
    };
    let min_l = la.min(lb);
    if min_l >= SPLIT_SIMILARITY_MIN_TOKENS && sim >= SPLIT_SIMILARITY_THRESHOLD {
        return Err(emit_error(
            json!({"error": "SPLIT_TARGETS_TOO_SIMILAR", "similarity": sim}),
            2,
        ));
    }
    if sim > best.0 {
        *best = (sim, min_l);
    }
    Ok(())
}

fn max_target_similarity(target_files: &[PathBuf]) -> Result<(f64, usize), i32> {
    let mut best = (0.0f64, 0usize);
    for i in 0..target_files.len() {
        for j in (i + 1)..target_files.len() {
            check_pair_similarity(&target_files[i], &target_files[j], &mut best)?;
        }
    }
    Ok(best)
}

pub(crate) fn verify_split(
    root: &Path,
    receipt: &Path,
    parity_cmd: &str,
    divergence_cmd: &str,
    target_files: &[PathBuf],
) -> i32 {
    let mut data = match load_receipt(receipt) {
        Ok(v) => v,
        Err(e) => return emit_error(json!({"error": e}), 2),
    };
    let parity = run_shell_cmd(parity_cmd, root);
    let div = run_shell_cmd(divergence_cmd, root);
    if parity["exit_code"].as_i64() != Some(0) || div["exit_code"].as_i64() != Some(0) {
        return emit_error(
            json!({"error": "SPLIT_CMD_FAILED", "parity": parity, "divergence": div}),
            2,
        );
    }
    let (max_sim, max_min_tokens) = match max_target_similarity(target_files) {
        Ok(pair) => pair,
        Err(rc) => return rc,
    };
    data["phase"] = json!("split_verified");
    data["parity"] = parity;
    data["divergence"] = div;
    data["max_similarity"] = json!(max_sim);
    data["min_tokens"] = json!(max_min_tokens);
    data["verified_at"] = json!(utc_now());
    if let Err(e) = save_receipt(receipt, &data) {
        return emit_error(json!({"error": "RECEIPT_WRITE_FAILED", "detail": e}), 2);
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&data).unwrap_or_default()
    );
    0
}
