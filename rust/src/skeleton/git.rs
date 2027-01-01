//! Shared thin Git command shell.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Run `git -C <dir> <args...>` and return the raw command output.
pub(crate) fn run_git(dir: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|e| format!("failed to run git {}: {e}", args.join(" ")))
}

/// Run `git -C <dir> <args...>` and return trailing-whitespace-trimmed stdout.
pub(crate) fn git_stdout(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = run_git(dir, args)?;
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

/// Run `git -C <dir> <args...>` and return trimmed stdout on success, or `None`.
pub(crate) fn git_stdout_opt(dir: &Path, args: &[&str]) -> Option<String> {
    run_git(dir, args)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// Run `git -C <dir> <args...>` and return stdout lines on success, or an empty vector.
pub(crate) fn git_lines_opt(dir: &Path, args: &[&str]) -> Vec<String> {
    run_git(dir, args)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Run `git -C <dir> <args...>` and return whether it exited with status 0.
pub(crate) fn git_ok(dir: &Path, args: &[&str]) -> bool {
    run_git(dir, args)
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Resolve the Git repository root (`rev-parse --show-toplevel`) for `cwd`.
pub(crate) fn git_repo_root(cwd: &Path) -> Result<PathBuf, String> {
    let stdout = git_stdout(cwd, &["rev-parse", "--show-toplevel"])?;
    Ok(PathBuf::from(stdout.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_helpers_operate_on_current_repo() {
        let cwd = Path::new(".");
        let root = git_repo_root(cwd).expect("repo root");
        assert!(root.join(".git").exists());
        assert!(git_ok(&root, &["rev-parse", "--is-inside-work-tree"]));
        assert!(
            git_stdout_opt(&root, &["rev-parse", "--short", "HEAD"]).is_some_and(|s| !s.is_empty())
        );
        assert!(!git_lines_opt(&root, &["rev-parse", "HEAD"]).is_empty());
        assert!(git_stdout_opt(
            &root,
            &["rev-parse", "--verify", "refs/heads/no-such-ref-xyz"]
        )
        .is_none());
    }
}
