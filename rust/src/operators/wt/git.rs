//! Shared Git, filesystem, metadata, and per-repo concurrency lock shell for `wt`.

use super::policy::{DEFAULT_LOCK_TIMEOUT_SECS, OWNER_ENV_VARS};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default)]
pub(crate) struct WorktreeEntry {
    pub(crate) path: String,
    pub(crate) branch: String,
    pub(crate) prunable: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct WtMeta {
    pub(crate) present: bool,
    pub(crate) base_commit: String,
    pub(crate) base_ref: String,
    pub(crate) branch: String,
    pub(crate) created_at: u64,
    pub(crate) owner: String,
}

pub(crate) struct RepoLock {
    lock_dir: PathBuf,
    pid: u32,
}

impl Drop for RepoLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.lock_dir.join(format!("owner.tmp.{}", self.pid)));
        let _ = fs::remove_file(self.lock_dir.join("owner"));
        if fs::remove_dir(&self.lock_dir).is_err() {
            let _ = fs::remove_dir_all(&self.lock_dir);
        }
    }
}

pub(crate) fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn default_owner_id() -> String {
    let vals: Vec<Option<String>> = OWNER_ENV_VARS
        .iter()
        .map(|k| std::env::var(k).ok())
        .collect();
    let refs: Vec<Option<&str>> = vals.iter().map(|v| v.as_deref()).collect();
    super::policy::resolve_owner(&refs)
}

pub(crate) fn git_raw(dir: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|e| format!("failed to run git {}: {e}", args.join(" ")))
}

pub(crate) fn git_stdout(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = git_raw(dir, args)?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let msg = if err.is_empty() {
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        } else {
            err
        };
        return Err(format!("git {} failed: {msg}", args.join(" ")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

pub(crate) fn git_ok(dir: &Path, args: &[&str]) -> bool {
    git_raw(dir, args)
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub(crate) fn resolve_abs_dir(base: &Path, raw: &str) -> PathBuf {
    let candidate = if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        base.join(raw)
    };
    fs::canonicalize(&candidate).unwrap_or(candidate)
}

pub(crate) fn canon_target_path(raw: &str) -> PathBuf {
    let p = Path::new(raw);
    if p.is_dir() {
        return fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    }
    if let (Some(parent), Some(name)) = (p.parent(), p.file_name()) {
        if parent.is_dir() {
            if let Ok(cp) = fs::canonicalize(parent) {
                return cp.join(name);
            }
        }
    }
    p.to_path_buf()
}

pub(crate) fn file_mtime_epoch(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn is_pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        if pid == 0 {
            return false;
        }
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

fn try_create_lock(lock_dir: &Path, my_pid: u32, cmd_name: &str) -> Option<RepoLock> {
    if fs::create_dir(lock_dir).is_err() {
        return None;
    }
    let owner_tmp = lock_dir.join(format!("owner.tmp.{my_pid}"));
    let owner_body = format!("pid={my_pid}\ncmd={cmd_name}\nstarted_at={}\n", now_epoch());
    let _ = fs::write(&owner_tmp, owner_body);
    let _ = fs::rename(&owner_tmp, lock_dir.join("owner"));
    Some(RepoLock {
        lock_dir: lock_dir.to_path_buf(),
        pid: my_pid,
    })
}

fn check_stale_lock(lock_dir: &Path, now: u64) -> (Option<u32>, bool) {
    if !lock_dir.is_dir() {
        return (None, false);
    }
    let age = now.saturating_sub(file_mtime_epoch(lock_dir));
    let owner_path = lock_dir.join("owner");
    if !owner_path.is_file() {
        let removed = age >= 5 && fs::remove_dir_all(lock_dir).is_ok();
        return (None, removed);
    }
    let owner_pid = fs::read_to_string(&owner_path).ok().and_then(|content| {
        content
            .lines()
            .find_map(|l| l.strip_prefix("pid="))
            .and_then(|v| v.trim().parse::<u32>().ok())
    });
    let stale = owner_pid.is_some_and(|pid| !is_pid_alive(pid) && age >= 2);
    if stale {
        let _ = fs::remove_dir_all(lock_dir);
    }
    (owner_pid, stale)
}

pub(crate) fn acquire_repo_lock(repo_dir: &Path, cmd_name: &str) -> Result<RepoLock, String> {
    let raw_common = git_stdout(repo_dir, &["rev-parse", "--git-common-dir"])?;
    let lock_dir = resolve_abs_dir(repo_dir, &raw_common).join("wt-lifecycle.lock.d");
    let timeout_secs = std::env::var("WT_LOCK_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v >= 1)
        .unwrap_or(DEFAULT_LOCK_TIMEOUT_SECS);
    let (start, my_pid) = (now_epoch(), std::process::id());
    loop {
        if let Some(lock) = try_create_lock(&lock_dir, my_pid, cmd_name) {
            return Ok(lock);
        }
        let now = now_epoch();
        let (owner_pid, removed) = check_stale_lock(&lock_dir, now);
        if removed {
            continue;
        }
        if now.saturating_sub(start) >= timeout_secs {
            let pid_s = owner_pid
                .map(|p| p.to_string())
                .unwrap_or_else(|| "unknown".into());
            return Err(format!(
                "timed out after {timeout_secs}s waiting for repo lock {} (owner_pid={pid_s})",
                lock_dir.display()
            ));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn apply_worktree_field(
    current: &mut WorktreeEntry,
    entries: &mut Vec<WorktreeEntry>,
    field: &str,
) {
    if field.is_empty() {
        if !current.path.is_empty() {
            entries.push(std::mem::take(current));
        }
    } else if let Some(p) = field.strip_prefix("worktree ") {
        current.path = p.to_string();
    } else if let Some(b) = field
        .strip_prefix("branch refs/heads/")
        .or_else(|| field.strip_prefix("branch "))
    {
        current.branch = b.to_string();
    } else if field.starts_with("prunable") {
        current.prunable = true;
    }
}

pub(crate) fn list_worktrees(repo_dir: &Path) -> Result<Vec<WorktreeEntry>, String> {
    let out = git_raw(repo_dir, &["worktree", "list", "--porcelain", "-z"])?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("failed to list worktrees: {err}"));
    }
    let mut entries = Vec::new();
    let mut current = WorktreeEntry::default();
    for raw in out.stdout.split(|b| *b == 0) {
        apply_worktree_field(&mut current, &mut entries, &String::from_utf8_lossy(raw));
    }
    if !current.path.is_empty() {
        entries.push(current);
    }
    if entries.is_empty() {
        return Err("failed to resolve main worktree".into());
    }
    Ok(entries)
}

pub(crate) fn read_wt_meta(meta_path: &Path) -> WtMeta {
    let Ok(content) = fs::read_to_string(meta_path) else {
        return WtMeta::default();
    };
    let mut map = BTreeMap::new();
    for line in content.lines() {
        if let Some((k, v)) = line.split_once('=') {
            map.insert(k.trim().to_string(), v.trim_end_matches('\r').to_string());
        }
    }
    WtMeta {
        present: true,
        base_commit: map.remove("base_commit").unwrap_or_default(),
        base_ref: map.remove("base_ref").unwrap_or_default(),
        branch: map.remove("branch").unwrap_or_default(),
        created_at: map
            .remove("created_at")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0),
        owner: map.remove("owner").unwrap_or_default(),
    }
}

pub(crate) fn write_wt_meta(git_dir: &Path, meta: &WtMeta) -> Result<(), String> {
    let tmp = git_dir.join(format!("wt-meta.tmp.{}", std::process::id()));
    let body = format!(
        "version=1\nbase_commit={}\nbase_ref={}\nbranch={}\ncreated_at={}\nowner={}\n",
        meta.base_commit, meta.base_ref, meta.branch, meta.created_at, meta.owner
    );
    fs::write(&tmp, body).map_err(|e| format!("failed to write wt-meta: {e}"))?;
    fs::rename(&tmp, git_dir.join("wt-meta")).map_err(|e| format!("failed to commit wt-meta: {e}"))
}

pub(crate) fn is_legacy_zero_commit(head_log: &Path, wt_head: &str) -> bool {
    let Ok(content) = fs::read_to_string(head_log) else {
        return false;
    };
    let mut count = 0usize;
    for line in content.lines() {
        let mut parts = line.split(' ');
        let old = parts.next().unwrap_or("");
        let new_sha = parts.next().unwrap_or("");
        if old.is_empty() && new_sha.is_empty() {
            continue;
        }
        count += 1;
        if new_sha != wt_head {
            return false;
        }
    }
    count >= 1
}

pub(crate) fn git_op_in_progress(git_dir: &Path) -> bool {
    [
        "index.lock",
        "MERGE_HEAD",
        "REBASE_HEAD",
        "CHERRY_PICK_HEAD",
        "rebase-merge",
        "rebase-apply",
    ]
    .iter()
    .any(|name| git_dir.join(name).exists())
}

pub(crate) fn latest_activity_ts(git_dir: &Path, meta_created: u64) -> u64 {
    let mut max_ts = meta_created;
    for rel in ["HEAD", "index", "logs/HEAD", "wt-meta"] {
        let p = git_dir.join(rel);
        if p.exists() {
            max_ts = max_ts.max(file_mtime_epoch(&p));
        }
    }
    max_ts
}

pub(crate) fn parent_mount_accessible(p: &Path) -> bool {
    let s = p.to_string_lossy();
    if let Some(vol) = super::policy::volume_name_from_playground(&s) {
        return !vol.is_empty() && Path::new(&format!("/Volumes/{vol}")).is_dir();
    }
    p.parent().map(Path::is_dir).unwrap_or(false)
}

pub(crate) fn active_cwds() -> Vec<PathBuf> {
    let Ok(out) = Command::new("lsof").args(["-d", "cwd", "-Fn"]).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.strip_prefix('n'))
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect()
}

pub(crate) fn path_has_active_cwd(target: &Path, pwd_canon: &Path, cwds: &[PathBuf]) -> bool {
    if pwd_canon.starts_with(target) {
        return true;
    }
    cwds.iter().any(|c| c.starts_with(target))
}

#[cfg(unix)]
pub(crate) fn dir_is_writable(dir: &Path) -> bool {
    use std::ffi::CString;
    let Ok(c) = CString::new(dir.to_string_lossy().as_bytes()) else {
        return false;
    };
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(not(unix))]
pub(crate) fn dir_is_writable(dir: &Path) -> bool {
    dir.is_dir()
}
