use chrono::Utc;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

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
    crate::skeleton::git::git_repo_root(cwd).map_err(|err| {
        if err.starts_with("failed to run git") {
            format!("AppSDK nn-code gate error: {err}")
        } else {
            "AppSDK nn-code gate error: failed to resolve Git repository root.".to_string()
        }
    })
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
    let out =
        crate::skeleton::git::run_git(root, &args).map_err(|e| format!("GIT_DIFF_FAILED: {e}"))?;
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

pub(crate) fn git_run_checked(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = crate::skeleton::git::run_git(root, args).map_err(|e| format!("GIT_FAILED: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(out.stdout)
}

pub(crate) fn git_output_nul_set(root: &Path, args: &[&str]) -> Result<BTreeSet<String>, String> {
    let stdout = git_run_checked(root, args)?;
    Ok(stdout
        .split(|b| *b == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).to_string())
        .collect())
}

pub(crate) fn git_absolute_dir(root: &Path) -> Result<PathBuf, String> {
    let bytes = git_run_checked(root, &["rev-parse", "--absolute-git-dir"])?;
    Ok(PathBuf::from(String::from_utf8_lossy(&bytes).trim()))
}

pub(crate) fn read_bytes_opt(path: &Path) -> Option<Vec<u8>> {
    fs::read(path).ok()
}

pub(crate) fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("receipt");
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{name}.tmp.{}-{seq}", std::process::id()));
    if let Err(e) = fs::write(&tmp, bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

pub(crate) fn random_key_32() -> [u8; 32] {
    #[cfg(unix)]
    {
        use std::io::Read;
        let mut buf = [0u8; 32];
        if fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut buf))
            .is_ok()
        {
            return buf;
        }
    }
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    h.update(utc_now().as_bytes());
    h.update(std::process::id().to_le_bytes());
    h.update(seq.to_le_bytes());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    h.update(nanos.to_le_bytes());
    h.finalize().into()
}

pub(crate) fn run_shell_cmd(cmd: &str, root: &Path) -> Value {
    run_shell_cmd_with_env(cmd, root, None)
}

pub(crate) fn run_shell_cmd_with_env(
    cmd: &str,
    root: &Path,
    custom_env: Option<&[(String, String)]>,
) -> Value {
    let mut proc_cmd = Command::new("bash");
    proc_cmd.args(["-c", cmd]).current_dir(root);
    if let Some(vars) = custom_env {
        proc_cmd.env_clear();
        proc_cmd.envs(vars.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    }
    match proc_cmd.output() {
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

pub(crate) fn run_feature_projection_cmd(
    root: &Path,
    tree: &str,
    cmd: &str,
) -> Result<Value, String> {
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = std::env::temp_dir().join(format!("appsdk-feature-{}-{seq}", std::process::id()));
    let _guard = TempDirGuard(tmp.clone());
    let work = tmp.join("project");
    fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let idx = tmp.join("index");
    let prefix = format!("--prefix={}/", work.to_string_lossy().replace('\\', "/"));
    for args in [
        vec!["read-tree", tree],
        vec!["checkout-index", "--all", prefix.as_str()],
    ] {
        let out = Command::new("git")
            .args(&args)
            .current_dir(root)
            .env("GIT_INDEX_FILE", &idx)
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
    }
    let mut env: Vec<(String, String)> = std::env::vars()
        .filter(|(k, _)| {
            !k.starts_with("GIT_")
                && !matches!(
                    k.as_str(),
                    "OLDPWD" | "BASH_ENV" | "PYTHONPATH" | "NODE_PATH"
                )
        })
        .collect();
    env.push(("PWD".to_string(), work.to_string_lossy().to_string()));
    env.push((
        "GIT_CEILING_DIRECTORIES".to_string(),
        tmp.to_string_lossy().to_string(),
    ));
    Ok(run_shell_cmd_with_env(cmd, &work, Some(&env)))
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
    let payload = serde_json::to_string_pretty(data).map_err(|e| e.to_string())? + "\n";
    write_atomic_bytes(path, payload.as_bytes())
}

pub(crate) fn emit_error(payload: Value, exit_code: i32) -> i32 {
    let mut obj = payload;
    if let Some(m) = obj.as_object_mut() {
        m.entry("ok".to_string()).or_insert(json!(false));
    }
    eprintln!("{}", serde_json::to_string_pretty(&obj).unwrap_or_default());
    exit_code
}
