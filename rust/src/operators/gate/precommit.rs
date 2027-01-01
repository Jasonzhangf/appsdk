use super::git_io::git_repo_root;
use super::policy::{decide_pre_commit, PreCommitVerdict, MANAGED_HOOK_CONTENT};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn explicit_nn_code_env() -> Option<PathBuf> {
    let explicit = env::var("NN_CODE_BIN").ok()?;
    let trimmed = explicit.trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

fn path_nn_code_bin() -> Option<PathBuf> {
    let path_var = env::var("PATH").ok()?;
    for dir in env::split_paths(&path_var) {
        let cand = dir.join("nn-code");
        if is_executable(&cand) {
            return Some(cand);
        }
    }
    None
}

fn home_nn_code_bin() -> Option<PathBuf> {
    let home = env::var("HOME").ok()?;
    let cand = PathBuf::from(home)
        .join(".local")
        .join("bin")
        .join("nn-code");
    is_executable(&cand).then_some(cand)
}

pub(crate) fn resolve_nn_code_bin() -> Option<PathBuf> {
    if let Some(explicit) = explicit_nn_code_env() {
        return is_executable(&explicit).then_some(explicit);
    }
    path_nn_code_bin().or_else(home_nn_code_bin)
}

fn is_executable(p: &Path) -> bool {
    let Ok(meta) = fs::metadata(p) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

fn resolve_repo_root(root_override: Option<&Path>) -> Result<PathBuf, String> {
    let cwd = match root_override {
        Some(p) => p.to_path_buf(),
        None => env::current_dir()
            .map_err(|e| format!("AppSDK nn-code gate error: failed to read cwd: {e}"))?,
    };
    git_repo_root(&cwd)
}

fn invoke_nn_code_check(nn_bin: &Path, repo_root: &Path) -> (i32, String) {
    // Invoke strictly without `--db-path`.
    let output = Command::new(nn_bin)
        .args([
            "check",
            "--repo",
            &repo_root.to_string_lossy(),
            "--staged",
            "--compact",
        ])
        .output();
    match output {
        Ok(out) => {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            )
            .trim()
            .to_string();
            (out.status.code().unwrap_or(1), text)
        }
        Err(e) => (1, format!("failed to execute nn-code: {e}")),
    }
}

fn report_precommit_outcome(verdict: PreCommitVerdict, rc: i32, combined: &str) {
    let print_combined = || {
        if !combined.is_empty() {
            eprintln!("{combined}");
        }
    };
    match verdict {
        PreCommitVerdict::Allow | PreCommitVerdict::AllowSkip => {}
        PreCommitVerdict::BlockRc1 | PreCommitVerdict::BlockRc4 => {
            print_combined();
            eprintln!("AppSDK nn-code gate blocked commit (exit {rc}). Fix reported violations or .nncode/checks.toml.");
        }
        PreCommitVerdict::WarnAllowRc2 | PreCommitVerdict::BlockRc2Strict => {
            eprintln!("[pre-commit] nn-code check incomplete (gaps)");
            print_combined();
        }
        PreCommitVerdict::BlockUnexpected => {
            print_combined();
            eprintln!("AppSDK nn-code gate failed unexpectedly (exit {rc}).");
        }
        PreCommitVerdict::WarnAllowMissingBin | PreCommitVerdict::BlockMissingBin => {}
    }
}

/// Runs the adaptive `nn-code` pre-commit gate. NEVER passes `--db-path`.
pub(crate) fn run_pre_commit(root_override: Option<&Path>) -> i32 {
    let repo_root = match resolve_repo_root(root_override) {
        Ok(r) => r,
        Err(msg) => {
            eprintln!("{msg}");
            return 1;
        }
    };
    if !repo_root.join(".nncode").join("checks.toml").is_file() {
        return decide_pre_commit(false, false, false, None, false).exit_code;
    }
    let nn_required = env::var("NN_CODE_REQUIRED").as_deref() == Ok("1");
    let strict_incomplete = env::var("NN_CODE_CHECK_STRICT_INCOMPLETE").as_deref() == Ok("1");
    let Some(nn_bin) = resolve_nn_code_bin() else {
        let outcome = decide_pre_commit(true, false, nn_required, None, strict_incomplete);
        let msg = if outcome.verdict == PreCommitVerdict::BlockMissingBin {
            "AppSDK nn-code gate blocked: nn-code is required (NN_CODE_REQUIRED=1) but not installed."
        } else {
            "[pre-commit] nn-code not installed, skipping local AST/flow check"
        };
        eprintln!("{msg}");
        return outcome.exit_code;
    };
    let (rc, combined) = invoke_nn_code_check(&nn_bin, &repo_root);
    let outcome = decide_pre_commit(true, true, nn_required, Some(rc), strict_incomplete);
    report_precommit_outcome(outcome.verdict, rc, &combined);
    outcome.exit_code
}

fn git_in(abs_target: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("git")
        .arg("-C")
        .arg(abs_target)
        .args(args)
        .output()
        .map_err(|e| e.to_string())
}

fn verify_git_worktree(abs_target: &Path) -> Result<(), String> {
    let is_wt = git_in(abs_target, &["rev-parse", "--is-inside-work-tree"])?;
    if !is_wt.status.success() || String::from_utf8_lossy(&is_wt.stdout).trim() != "true" {
        return Err(format!(
            "target is not a Git working tree: {}",
            abs_target.display()
        ));
    }
    Ok(())
}

fn check_no_custom_hooks_path(abs_target: &Path) -> Result<(), String> {
    let hooks_cfg = git_in(abs_target, &["config", "--get", "core.hooksPath"])?;
    match hooks_cfg.status.code() {
        Some(1) => Ok(()),
        Some(0) => {
            let val = String::from_utf8_lossy(&hooks_cfg.stdout)
                .trim()
                .to_string();
            Err(format!(
                "core.hooksPath is configured ('{val}'); refusing to install into non-default hooks directory."
            ))
        }
        other => Err(format!(
            "failed to query core.hooksPath (exit {other:?}); refusing to install."
        )),
    }
}

fn resolve_hooks_dir(abs_target: &Path) -> Result<PathBuf, String> {
    let common_out = git_in(abs_target, &["rev-parse", "--git-common-dir"])?;
    if !common_out.status.success() {
        return Err("failed to resolve the Git common directory.".to_string());
    }
    let common_raw = String::from_utf8_lossy(&common_out.stdout)
        .trim()
        .to_string();
    let p = PathBuf::from(&common_raw);
    let full = if p.is_absolute() {
        p
    } else {
        abs_target.join(p)
    };
    let hooks_dir = full
        .canonicalize()
        .map_err(|e| e.to_string())?
        .join("hooks");
    ensure_real_hooks_dir(&hooks_dir)?;
    Ok(hooks_dir)
}

fn ensure_real_hooks_dir(hooks_dir: &Path) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(hooks_dir) {
        if meta.file_type().is_symlink() {
            return Err(format!(
                "the hooks directory is a symlink ({}); refusing to install.",
                hooks_dir.display()
            ));
        }
        if !meta.is_dir() {
            return Err(format!(
                "the hooks path is not a directory: {}",
                hooks_dir.display()
            ));
        }
        return Ok(());
    }
    fs::create_dir_all(hooks_dir).map_err(|e| e.to_string())
}

fn check_existing_hook(hook_path: &Path) -> Result<Option<String>, String> {
    let Ok(meta) = fs::symlink_metadata(hook_path) else {
        return Ok(None);
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!(
            "existing pre-commit hook at {} is not a regular file; refusing to replace.",
            hook_path.display()
        ));
    }
    let existing = fs::read_to_string(hook_path).unwrap_or_default();
    if existing == MANAGED_HOOK_CONTENT {
        return Ok(Some(format!(
            "AppSDK gate hook is already installed at {}",
            hook_path.display()
        )));
    }
    Err(format!(
        "existing pre-commit hook at {} is not managed by AppSDK; refusing to replace.",
        hook_path.display()
    ))
}

fn write_hook_atomic(hooks_dir: &Path, hook_path: &Path) -> Result<(), String> {
    let tmp = hooks_dir.join(format!(".pre-commit.tmp.{}", std::process::id()));
    fs::write(&tmp, MANAGED_HOOK_CONTENT).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&tmp).map_err(|e| e.to_string())?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&tmp, perms).map_err(|e| e.to_string())?;
    }
    fs::rename(&tmp, hook_path).map_err(|e| e.to_string())
}

/// Installs a 1-line `exec appsdk gate pre-commit` hook in the target repo's common hooks dir.
pub(crate) fn install_hook(target: &Path) -> Result<String, String> {
    if !target.is_dir() {
        return Err(format!("target is not a directory: {}", target.display()));
    }
    let abs_target = target.canonicalize().map_err(|e| e.to_string())?;
    verify_git_worktree(&abs_target)?;
    check_no_custom_hooks_path(&abs_target)?;
    let hooks_dir = resolve_hooks_dir(&abs_target)?;
    let hook_path = hooks_dir.join("pre-commit");
    if let Some(already) = check_existing_hook(&hook_path)? {
        return Ok(already);
    }
    write_hook_atomic(&hooks_dir, &hook_path)?;
    Ok(format!(
        "Installed AppSDK gate hook at {}",
        hook_path.display()
    ))
}
