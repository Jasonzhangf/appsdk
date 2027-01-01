//! Native Rust governance table audit (`appsdk ci check-governance-tables`).

use super::policy::{
    is_forbidden_local_table_engine, is_pure_policy_call_present, REQUIRED_ENGINE_CALLS,
    VERIFY_PIPELINE_STEPS,
};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

const USAGE: &str = "USAGE: appsdk ci check-governance-tables [--root <dir>] [--json]";

fn walk_rs_files(dir: &Path, root: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name_s = name.to_string_lossy();
        if name_s == "target" || name_s == ".git" || name_s == "node_modules" {
            continue;
        }
        if path.is_dir() {
            walk_rs_files(&path, root, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, path));
        }
    }
}

fn parse_args(args: &[String]) -> Result<Option<(PathBuf, bool)>, String> {
    let mut root = PathBuf::from(".");
    let mut as_json = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(None);
            }
            "--root" => {
                i += 1;
                root = PathBuf::from(args.get(i).ok_or_else(|| USAGE.to_string())?);
            }
            "--json" => as_json = true,
            _ => return Err(USAGE.to_string()),
        }
        i += 1;
    }
    Ok(Some((root, as_json)))
}

fn check_local_engines(root: &Path, errors: &mut Vec<String>) {
    for consumer in ["rust", "dagpipe"] {
        let mut files = Vec::new();
        walk_rs_files(&root.join(consumer).join("src"), root, &mut files);
        for (rel, path) in files {
            let content = fs::read_to_string(&path).unwrap_or_default();
            if is_forbidden_local_table_engine(&rel, &content) {
                errors.push(format!(
                    "[local_engines] {rel}: local table_engine reference"
                ));
            }
        }
    }
}

fn check_engine_calls(root: &Path, errors: &mut Vec<String>) {
    for (rel, needle) in REQUIRED_ENGINE_CALLS {
        let full = root.join(rel);
        let content = fs::read_to_string(&full).unwrap_or_default();
        if !full.is_file() {
            errors.push(format!("[engine_calls] missing file: {rel}"));
        } else if !is_pure_policy_call_present(&content, needle) {
            errors.push(format!("[engine_calls] {rel}: missing {needle}"));
        }
    }
}

fn check_verify_steps(root: &Path, errors: &mut Vec<String>) {
    let verify_path = root.join("rust/src/operators/verify.rs");
    if verify_path.is_file() {
        let verify_src = fs::read_to_string(&verify_path).unwrap_or_default();
        for step in VERIFY_PIPELINE_STEPS {
            if !is_pure_policy_call_present(&verify_src, &format!("\"{step}\"")) {
                errors.push(format!("[verify_steps] verify.rs missing step \"{step}\""));
            }
        }
    }
    for policy_rel in [
        "rust/src/operators/verify/empirical_policy.rs",
        "rust/src/operators/verify/reuse_policy.rs",
        "rust/src/operators/verify/bloat_policy.rs",
    ] {
        let full = root.join(policy_rel);
        if full.is_file() {
            let src = fs::read_to_string(&full).unwrap_or_default();
            if !is_pure_policy_call_present(&src, "lut::pla_unique(") {
                errors.push(format!(
                    "[verify_steps] {policy_rel}: missing lut::pla_unique("
                ));
            }
        }
    }
}

fn emit_result(root: &Path, as_json: bool, errors: Vec<String>) -> Result<(), String> {
    let ok = errors.is_empty();
    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "ok": ok,
                "root": root,
                "errors": errors,
            }))
            .unwrap_or_default()
        );
    } else if ok {
        println!("Governance table checks passed.");
    } else {
        eprintln!(
            "Governance audit incomplete. Merge blocked.\n{}",
            errors.join("\n")
        );
    }
    if ok {
        Ok(())
    } else {
        Err(format!("{} governance error(s)", errors.len()))
    }
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let Some((root, as_json)) = parse_args(args)? else {
        return Ok(());
    };
    let mut errors = Vec::new();
    check_local_engines(&root, &mut errors);
    check_engine_calls(&root, &mut errors);
    check_verify_steps(&root, &mut errors);
    emit_result(&root, as_json, errors)
}
