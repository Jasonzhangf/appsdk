//! Directory-wide sealed chip verification and CLI entrypoint for `appsdk seal verify`.

use super::conformance::run_conformance;
use super::host::ChipHost;
use super::policy::{check_abi_version, check_purity, is_sealed_manifest_match};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

const USAGE: &str = "\
USAGE: appsdk seal verify <wasm-path> <conformance.json>
       appsdk seal verify [--sealed-root <dir>] [--chips-root <dir>] [--json]";

fn matched_conformance_spec(chips_root: &Path, chip_id: &str, version: &str) -> Option<PathBuf> {
    let spec_path = chips_root.join(chip_id).join("conformance.json");
    if !spec_path.is_file() {
        return None;
    }
    let spec_version = fs::read_to_string(&spec_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v["version"].as_str().map(String::from))
        .unwrap_or_default();
    is_sealed_manifest_match(&spec_version, version).then_some(spec_path)
}

fn verify_abi_and_purity(
    entry: &Value,
    wasm_path: &Path,
    chip_id: &str,
    version: &str,
) -> Result<Value, String> {
    let bytes =
        fs::read(wasm_path).map_err(|e| format!("failed to read {}: {e}", wasm_path.display()))?;
    let host = ChipHost::load(&bytes)?;
    check_purity(
        entry["pure_no_imports"].as_bool().unwrap_or(true),
        host.import_count(),
    )?;
    check_abi_version(
        host.abi_version(),
        entry["abi_version"].as_i64().unwrap_or(1) as i32,
    )?;
    Ok(json!({
        "chip_id": chip_id,
        "version": version,
        "abi_version": host.abi_version(),
        "wasm_bytes": bytes.len(),
        "host_imports": host.import_count(),
        "mode": "abi_and_purity",
        "status": "PASS",
    }))
}

fn verify_single_chip_entry(
    entry: &Value,
    sealed_root: &Path,
    chips_root: &Path,
) -> Result<(bool, Value), String> {
    let chip_id = entry["chip_id"].as_str().unwrap_or("");
    let version = entry["version"].as_str().unwrap_or("");
    let wasm_path = sealed_root.join(entry["wasm_path"].as_str().unwrap_or(""));
    if let Some(spec_path) = matched_conformance_spec(chips_root, chip_id, version) {
        return Ok((true, run_conformance(&wasm_path, &spec_path)?));
    }
    Ok((
        false,
        verify_abi_and_purity(entry, &wasm_path, chip_id, version)?,
    ))
}

pub(crate) fn verify_sealed_tree(sealed_root: &Path, chips_root: &Path) -> Result<Value, String> {
    let index_path = sealed_root.join("index.json");
    let raw = fs::read_to_string(&index_path)
        .map_err(|e| format!("failed to read {}: {e}", index_path.display()))?;
    let index: Value =
        serde_json::from_str(&raw).map_err(|e| format!("invalid {}: {e}", index_path.display()))?;
    let chips = index["chips"]
        .as_array()
        .ok_or_else(|| "sealed index.json missing chips array".to_string())?;
    let mut results = Vec::with_capacity(chips.len());
    let (mut full_conformance_count, mut abi_verified_count) = (0usize, 0usize);
    for entry in chips {
        let (is_full, report) = verify_single_chip_entry(entry, sealed_root, chips_root)?;
        if is_full {
            full_conformance_count += 1;
        } else {
            abi_verified_count += 1;
        }
        results.push(report);
    }
    Ok(json!({
        "status": "PASS",
        "sealed_root": sealed_root,
        "total_chips": results.len(),
        "full_conformance_count": full_conformance_count,
        "abi_verified_count": abi_verified_count,
        "results": results,
    }))
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    if args.len() == 1 && matches!(args[0].as_str(), "-h" | "--help") {
        println!("{USAGE}");
        return Ok(());
    }
    if args.len() == 2 && !args[0].starts_with('-') && !args[1].starts_with('-') {
        let report = run_conformance(Path::new(&args[0]), Path::new(&args[1]))?;
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
        return Ok(());
    }
    let mut sealed_root = PathBuf::from("chips/sealed");
    let mut chips_root = PathBuf::from("chips");
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--sealed-root" => {
                i += 1;
                sealed_root = PathBuf::from(args.get(i).ok_or_else(|| USAGE.to_string())?);
            }
            "--chips-root" => {
                i += 1;
                chips_root = PathBuf::from(args.get(i).ok_or_else(|| USAGE.to_string())?);
            }
            "--json" => {}
            _ => return Err(USAGE.to_string()),
        }
        i += 1;
    }
    let report = verify_sealed_tree(&sealed_root, &chips_root)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    Ok(())
}
