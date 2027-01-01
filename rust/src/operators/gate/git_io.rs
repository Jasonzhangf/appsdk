use chrono::Utc;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) fn utc_now() -> String {
    Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub(crate) fn normalize_rel(root: &Path, item: &str) -> String {
    let mut norm = item.replace('\\', "/");
    let p = Path::new(&norm);
    if p.is_absolute() {
        if let (Ok(rp), Ok(rr)) = (p.canonicalize(), root.canonicalize()) {
            if let Ok(rel) = rp.strip_prefix(&rr) {
                return rel.to_string_lossy().replace('\\', "/");
            }
        }
        return norm;
    }
    while let Some(stripped) = norm.strip_prefix("./") {
        norm = stripped.to_string();
    }
    norm
}

pub(crate) fn git_repo_root(cwd: &Path) -> Result<PathBuf, String> {
    let out = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(cwd)
        .output()
        .map_err(|e| format!("AppSDK nn-code gate error: failed to run git: {e}"))?;
    if !out.status.success() {
        return Err(
            "AppSDK nn-code gate error: failed to resolve Git repository root.".to_string(),
        );
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(PathBuf::from(s))
}

pub(crate) fn git_changed_files(
    root: &Path,
    mode: &str,
    rev_range: Option<&str>,
) -> Result<Vec<String>, String> {
    let args: Vec<&str> = match mode {
        "staged" => vec!["diff", "--cached", "--name-only", "--diff-filter=ACMR"],
        "range" => {
            let r = rev_range.ok_or("MISSING_ARG: --range")?;
            vec!["diff", "--name-only", "--diff-filter=ACMR", r]
        }
        other => return Err(format!("INVALID_DIFF_MODE: {other}")),
    };
    let out = Command::new("git")
        .args(&args)
        .current_dir(root)
        .output()
        .map_err(|e| format!("GIT_DIFF_FAILED: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "GIT_DIFF_FAILED: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut files: Vec<String> = stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| normalize_rel(root, l))
        .collect();
    files.sort();
    files.dedup();
    Ok(files)
}

pub(crate) fn run_shell_cmd(cmd: &str, root: &Path) -> Value {
    let output = Command::new("bash")
        .args(["-c", cmd])
        .current_dir(root)
        .output();
    match output {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            json!({
                "cmd": cmd,
                "exit_code": out.status.code().unwrap_or(1),
                "stdout_tail": tail_chars(&stdout, 1200),
                "stderr_tail": tail_chars(&stderr, 1200),
                "ran_at": utc_now(),
            })
        }
        Err(e) => json!({
            "cmd": cmd,
            "exit_code": 127,
            "stdout_tail": "",
            "stderr_tail": e.to_string(),
            "ran_at": utc_now(),
        }),
    }
}

fn tail_chars(s: &str, max: usize) -> String {
    let len = s.chars().count();
    if len <= max {
        s.to_string()
    } else {
        s.chars().skip(len - max).collect()
    }
}

pub(crate) fn load_receipt(path: &Path) -> Result<Value, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("RECEIPT_READ_FAILED: {e}"))?;
    serde_json::from_str(&raw).map_err(|e| format!("RECEIPT_INVALID_JSON: {e}"))
}

pub(crate) fn save_receipt(path: &Path, data: &Value) -> Result<(), String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let tmp = parent.join(format!(
        ".{}.tmp.{}",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("receipt"),
        std::process::id()
    ));
    let payload = serde_json::to_string_pretty(data).map_err(|e| e.to_string())? + "\n";
    fs::write(&tmp, payload).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

pub(crate) fn emit_error(payload: Value, exit_code: i32) -> i32 {
    let mut obj = payload;
    if let Some(m) = obj.as_object_mut() {
        m.entry("ok".to_string()).or_insert(json!(false));
    }
    eprintln!("{}", serde_json::to_string_pretty(&obj).unwrap_or_default());
    exit_code
}
