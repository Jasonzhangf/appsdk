//! Pull-request shipping flow for `appsdk wt ship`.

use super::git::{acquire_repo_lock, git_stdout};
use super::ship_cmd::ShipOpts;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Command;

fn gh_stdout(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("gh")
        .current_dir(cwd)
        .args(args)
        .output()
        .map_err(|e| format!("gh CLI is required for --mode pr: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("gh {} failed: {err}", args.join(" ")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn first_open_pr(
    wt_root: &Path,
    branch: &str,
    base: &str,
) -> Result<Option<(String, String)>, String> {
    let json_text = gh_stdout(
        wt_root,
        &[
            "pr",
            "list",
            "--head",
            branch,
            "--base",
            base,
            "--state",
            "open",
            "--json",
            "number,url",
        ],
    )?;
    let rows: Vec<Value> = serde_json::from_str(&json_text).unwrap_or_default();
    Ok(rows.first().map(|r| {
        (
            r["number"]
                .as_u64()
                .map(|n| n.to_string())
                .unwrap_or_default(),
            r["url"].as_str().unwrap_or("").to_string(),
        )
    }))
}

fn resolve_pr_body(wt_root: &Path, opts: &ShipOpts) -> Result<String, String> {
    if let Some(p) = &opts.body_file {
        return fs::read_to_string(p).map_err(|e| format!("failed to read --body-file {p}: {e}"));
    }
    if let Some(b) = &opts.body {
        return Ok(b.clone());
    }
    let b = git_stdout(wt_root, &["log", "-1", "--format=%b", "HEAD"])?;
    if !b.trim().is_empty() {
        return Ok(b);
    }
    git_stdout(
        wt_root,
        &[
            "log",
            "--reverse",
            "--format=- %s",
            &format!("origin/{}..HEAD", opts.base),
        ],
    )
}

fn ensure_open_pr(
    wt_root: &Path,
    branch: &str,
    base: &str,
    title: &str,
    body: &str,
) -> Result<String, String> {
    let (pr_num, _) = match first_open_pr(wt_root, branch, base)? {
        Some(pair) if !pair.0.is_empty() => pair,
        _ => {
            let created = gh_stdout(
                wt_root,
                &[
                    "pr", "create", "--base", base, "--head", branch, "--title", title, "--body",
                    body,
                ],
            )?;
            match first_open_pr(wt_root, branch, base)? {
                Some(pair) if !pair.0.is_empty() => pair,
                _ => {
                    let last = created.lines().last().unwrap_or("").to_string();
                    (last.clone(), last)
                }
            }
        }
    };
    if pr_num.is_empty() {
        return Err("failed to resolve PR number after gh pr create".into());
    }
    Ok(pr_num)
}

fn merge_and_verify_pr(
    wt_root: &Path,
    pr_num: &str,
    method: &str,
    use_admin: bool,
) -> Result<(String, String), String> {
    let method_flag = format!("--{method}");
    let mut merge_args = vec!["pr", "merge", pr_num, &method_flag];
    if use_admin {
        merge_args.push("--admin");
    }
    gh_stdout(wt_root, &merge_args)?;
    let receipt_raw = gh_stdout(
        wt_root,
        &[
            "pr",
            "view",
            pr_num,
            "--json",
            "state,mergedAt,mergeCommit,url",
        ],
    )?;
    let receipt: Value = serde_json::from_str(&receipt_raw)
        .map_err(|e| format!("PR merge verification failed: {e}"))?;
    let state = receipt["state"].as_str().unwrap_or("");
    let merge_commit = receipt["mergeCommit"]["oid"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let pr_url = receipt["url"].as_str().unwrap_or("").to_string();
    if state != "MERGED" || merge_commit.is_empty() {
        return Err(format!("unexpected PR merge receipt: {receipt_raw}"));
    }
    Ok((pr_url, merge_commit))
}

fn cleanup_remote_and_pull_main(
    main_wt: &Path,
    branch: &str,
    base: &str,
    no_pull_main: bool,
) -> Result<(String, String), String> {
    let remote_head = git_stdout(main_wt, &["ls-remote", "--heads", "origin", branch])?;
    if !remote_head.is_empty() {
        git_stdout(main_wt, &["push", "origin", "--delete", branch])?;
    }
    let _lock = acquire_repo_lock(main_wt, "wt-ship")?;
    let _ = git_stdout(main_wt, &["fetch", "origin", base]);
    let main_pull = if no_pull_main {
        "disabled".to_string()
    } else {
        let mb = git_stdout(main_wt, &["symbolic-ref", "--quiet", "--short", "HEAD"])
            .unwrap_or_default();
        let md = git_stdout(main_wt, &["status", "--porcelain"]).unwrap_or_default();
        if mb == base && md.is_empty() {
            git_stdout(main_wt, &["pull", "--ff-only", "origin", base])?;
            "ff_updated".to_string()
        } else {
            "skipped_dirty_or_other_branch".to_string()
        }
    };
    let main_head = git_stdout(main_wt, &["rev-parse", "HEAD"])?;
    Ok((main_head, main_pull))
}

pub(super) fn ship_pr(
    wt_root: &Path,
    main_wt: &Path,
    branch: &str,
    opts: &ShipOpts,
    method: &str,
) -> Result<(String, String, String, String), String> {
    let title = match &opts.title {
        Some(t) => t.clone(),
        None => git_stdout(wt_root, &["log", "-1", "--format=%s", "HEAD"])?,
    };
    if title.is_empty() {
        return Err("PR title is empty".into());
    }
    if opts.dry_run {
        println!(
            "WT_SHIP_DRY_RUN\nmode=pr\nbranch={branch}\nbase={}\nmerge_method={method}\ntitle={title}",
            opts.base
        );
        println!("plan=push_once -> pr_create_or_reuse -> gh_pr_merge_no_delete_branch -> remote_delete -> ff_pull_main -> remove_worktree");
        return Ok((
            "dry_run".into(),
            String::new(),
            String::new(),
            "skipped".into(),
        ));
    }
    let body = resolve_pr_body(wt_root, opts)?;
    git_stdout(wt_root, &["push", "-u", "origin", branch])?;
    let pr_num = ensure_open_pr(wt_root, branch, &opts.base, &title, &body)?;
    let (pr_url, merge_commit) = merge_and_verify_pr(wt_root, &pr_num, method, opts.use_admin)?;
    let (main_head, main_pull) =
        cleanup_remote_and_pull_main(main_wt, branch, &opts.base, opts.no_pull_main)?;
    Ok((pr_url, merge_commit, main_head, main_pull))
}
