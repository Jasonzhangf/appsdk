//! Native Rust WASM chip builder & immutable sealer (`appsdk seal build`).

use super::conformance::run_conformance;
use super::policy::{build_manifest_json, validate_chip_meta};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const USAGE: &str = "USAGE: appsdk seal build <chip-dir> [--seal <sealed-root>]";

#[cfg(unix)]
fn set_readonly(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(path)
        .map_err(|e| format!("stat {} failed: {e}", path.display()))?
        .permissions();
    perms.set_mode(0o444);
    fs::set_permissions(path, perms).map_err(|e| format!("chmod {} failed: {e}", path.display()))
}

#[cfg(not(unix))]
fn set_readonly(path: &Path) -> Result<(), String> {
    let mut perms = fs::metadata(path)
        .map_err(|e| format!("stat {} failed: {e}", path.display()))?
        .permissions();
    perms.set_readonly(true);
    fs::set_permissions(path, perms)
        .map_err(|e| format!("set_readonly {} failed: {e}", path.display()))
}

fn find_wasm_artifact(release_dir: &Path) -> Option<PathBuf> {
    fs::read_dir(release_dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("wasm"))
}

fn parse_args(args: &[String]) -> Result<Option<(PathBuf, Option<PathBuf>)>, String> {
    if args.is_empty() || (args.len() == 1 && matches!(args[0].as_str(), "-h" | "--help")) {
        println!("{USAGE}");
        return if args.is_empty() {
            Err(USAGE.to_string())
        } else {
            Ok(None)
        };
    }
    let chip_dir = PathBuf::from(&args[0]);
    let mut seal_root: Option<PathBuf> = None;
    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--seal" => {
                i += 1;
                seal_root = Some(PathBuf::from(args.get(i).ok_or_else(|| USAGE.to_string())?));
            }
            _ => return Err(USAGE.to_string()),
        }
        i += 1;
    }
    Ok(Some((chip_dir, seal_root)))
}

fn run_cargo_step(
    target_dir: &Path,
    args: &[&str],
    err_prefix: &str,
    fail_msg: &str,
) -> Result<(), String> {
    let status = Command::new("cargo")
        .env("CARGO_TARGET_DIR", target_dir)
        .args(args)
        .status()
        .map_err(|e| format!("{err_prefix}: {e}"))?;
    if !status.success() {
        return Err(fail_msg.into());
    }
    Ok(())
}

fn seal_artifact(
    root: &Path,
    wasm_path: &Path,
    report: &serde_json::Value,
    nonce: u128,
) -> Result<(), String> {
    let chip_id = report["chip_id"].as_str().unwrap_or("");
    let version = report["version"].as_str().unwrap_or("");
    validate_chip_meta(chip_id, version)?;
    let dest = root.join(chip_id).join(version);
    if dest.exists() {
        return Err(format!(
            "SEALED_VERSION_ALREADY_EXISTS: {} is immutable; bump version and re-run conformance",
            dest.display()
        ));
    }
    let parent = root.join(chip_id);
    fs::create_dir_all(&parent)
        .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    let stage = parent.join(format!(".seal-stage-{nonce}"));
    fs::create_dir_all(&stage)
        .map_err(|e| format!("failed to create stage dir {}: {e}", stage.display()))?;
    let staged_wasm = stage.join(format!("{chip_id}.wasm"));
    fs::copy(wasm_path, &staged_wasm).map_err(|e| format!("failed to copy wasm artifact: {e}"))?;
    set_readonly(&staged_wasm)?;
    let staged_manifest = stage.join("manifest.json");
    let manifest_body =
        serde_json::to_string_pretty(&build_manifest_json(report)).unwrap_or_default() + "\n";
    fs::write(&staged_manifest, manifest_body)
        .map_err(|e| format!("failed to write manifest.json: {e}"))?;
    set_readonly(&staged_manifest)?;
    fs::rename(&stage, &dest)
        .map_err(|e| format!("failed to commit sealed dir {}: {e}", dest.display()))?;
    println!("SEALED: {}", dest.join(format!("{chip_id}.wasm")).display());
    Ok(())
}

fn resolve_chip_files(chip_dir: &Path) -> Result<(PathBuf, PathBuf), String> {
    let chip_abs = fs::canonicalize(chip_dir)
        .map_err(|e| format!("invalid chip dir {}: {e}", chip_dir.display()))?;
    let manifest = chip_abs.join("Cargo.toml");
    let spec = chip_abs.join("conformance.json");
    if !manifest.is_file() {
        return Err(format!("missing Cargo.toml in {}", chip_abs.display()));
    }
    if !spec.is_file() {
        return Err(format!(
            "missing conformance.json in {}",
            chip_abs.display()
        ));
    }
    Ok((manifest, spec))
}

fn build_and_verify_chip(
    target_dir: &Path,
    manifest: &Path,
    spec: &Path,
) -> Result<(PathBuf, serde_json::Value), String> {
    let manifest_s = manifest.to_string_lossy().to_string();
    run_cargo_step(
        target_dir,
        &["test", "--manifest-path", &manifest_s],
        "cargo test failed to launch",
        "native chip unit tests failed",
    )?;
    run_cargo_step(
        target_dir,
        &[
            "build",
            "--release",
            "--target",
            "wasm32-unknown-unknown",
            "--manifest-path",
            &manifest_s,
        ],
        "cargo build wasm32 failed to launch",
        "wasm32-unknown-unknown build failed",
    )?;
    let wasm_path = find_wasm_artifact(&target_dir.join("wasm32-unknown-unknown/release"))
        .ok_or_else(|| "no .wasm artifact produced".to_string())?;
    let report = run_conformance(&wasm_path, spec)?;
    Ok((wasm_path, report))
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let Some((chip_dir, seal_root)) = parse_args(args)? else {
        return Ok(());
    };
    let (manifest, spec) = resolve_chip_files(&chip_dir)?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let target_dir = std::env::temp_dir().join(format!("appsdk-wasm-chip-{nonce}"));
    struct TempGuard(PathBuf);
    impl Drop for TempGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _guard = TempGuard(target_dir.clone());
    let (wasm_path, report) = build_and_verify_chip(&target_dir, &manifest, &spec)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    if let Some(root) = seal_root {
        seal_artifact(&root, &wasm_path, &report, nonce)?;
    }
    Ok(())
}
