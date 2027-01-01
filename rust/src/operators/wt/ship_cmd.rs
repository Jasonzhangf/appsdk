//! `appsdk wt ship` (and `wt-ship` multicall) shell implementation.

use super::git::{acquire_repo_lock, git_ok, git_stdout, list_worktrees};
use super::policy::{parse_merge_method, parse_ship_mode, ShipMode};
use super::ship_pr::ship_pr;
use std::fs;
use std::path::Path;

const USAGE: &str = "\
Usage: wt-ship [options]

Ship a clean, committed linked task worktree to main and safely remove the temporary worktree.

Options:
  --mode <pr|ff>               Delivery mode (default: pr)
  --merge-method <m|s|r>       PR merge method: merge | squash | rebase (default: merge)
  --admin                      Pass --admin to gh pr merge (pr mode only)
  --base <branch>              Target base branch name (default: main)
  --title <text>               Override PR title (default: HEAD commit subject)
  --body <text>                Override PR body (default: HEAD commit body or commit list)
  --body-file <path>           Read PR body from file
  --keep-worktree              Keep linked worktree and local branch after shipping
  --no-pull-main               Skip git pull --ff-only on main worktree in pr mode
  --dry-run                    Validate preconditions and print planned steps without mutating
  -h, --help                   Show this help message";

pub(super) struct ShipOpts {
    pub(super) mode: String,
    pub(super) merge_method: String,
    pub(super) use_admin: bool,
    pub(super) base: String,
    pub(super) title: Option<String>,
    pub(super) body: Option<String>,
    pub(super) body_file: Option<String>,
    pub(super) keep_worktree: bool,
    pub(super) no_pull_main: bool,
    pub(super) dry_run: bool,
}

use super::next_flag_val as take_ship_opt;

fn apply_ship_opt(opts: &mut ShipOpts, args: &[String], i: &mut usize) -> Result<bool, String> {
    match args[*i].as_str() {
        "-h" | "--help" => {
            println!("{USAGE}");
            return Ok(true);
        }
        "--mode" => opts.mode = take_ship_opt(args, i, "--mode", false)?,
        "--merge-method" => opts.merge_method = take_ship_opt(args, i, "--merge-method", false)?,
        "--admin" => opts.use_admin = true,
        "--base" => opts.base = take_ship_opt(args, i, "--base", true)?,
        "--title" => opts.title = Some(take_ship_opt(args, i, "--title", true)?),
        "--body" => opts.body = Some(take_ship_opt(args, i, "--body", false)?),
        "--body-file" => {
            let p = take_ship_opt(args, i, "--body-file", false)?;
            if !Path::new(&p).is_file() {
                return Err(format!("--body-file not found: {p}"));
            }
            opts.body_file = Some(p);
        }
        "--keep-worktree" => opts.keep_worktree = true,
        "--no-pull-main" => opts.no_pull_main = true,
        "--dry-run" => opts.dry_run = true,
        other => return Err(format!("unknown argument: {other}")),
    }
    Ok(false)
}

fn parse_args(args: &[String]) -> Result<Option<ShipOpts>, String> {
    let mut opts = ShipOpts {
        mode: "pr".into(),
        merge_method: "merge".into(),
        use_admin: false,
        base: "main".into(),
        title: None,
        body: None,
        body_file: None,
        keep_worktree: false,
        no_pull_main: false,
        dry_run: false,
    };
    let mut i = 0usize;
    while i < args.len() {
        if apply_ship_opt(&mut opts, args, &mut i)? {
            return Ok(None);
        }
        i += 1;
    }
    if opts.body.is_some() && opts.body_file.is_some() {
        return Err("--body and --body-file cannot be used together".into());
    }
    Ok(Some(opts))
}

fn remove_shipped_worktree(
    main_wt: &Path,
    wt_root: &Path,
    branch: &str,
    base: &str,
    merge_commit: &str,
) -> Result<(String, String), String> {
    if !git_stdout(wt_root, &["status", "--porcelain"])?.is_empty() {
        return Err(format!(
            "worktree became dirty during ship; keeping {}",
            wt_root.display()
        ));
    }
    let _ = std::env::set_current_dir(main_wt);
    git_stdout(main_wt, &["worktree", "remove", &wt_root.to_string_lossy()])?;
    if wt_root.exists() {
        return Err(format!(
            "worktree path still exists after remove: {}",
            wt_root.display()
        ));
    }
    let origin_base = format!("origin/{base}");
    let deleted = if git_ok(main_wt, &["branch", "-d", branch]) {
        branch.to_string()
    } else if git_ok(
        main_wt,
        &["merge-base", "--is-ancestor", branch, &origin_base],
    ) || (!merge_commit.is_empty()
        && git_ok(
            main_wt,
            &["merge-base", "--is-ancestor", merge_commit, &origin_base],
        ))
    {
        git_stdout(main_wt, &["branch", "-D", branch])?;
        branch.to_string()
    } else {
        return Err(format!(
            "refusing force delete for local branch '{branch}'; merge verification on '{origin_base}' not satisfied"
        ));
    };
    Ok((wt_root.to_string_lossy().to_string(), deleted))
}

fn resolve_ship_paths() -> Result<(std::path::PathBuf, std::path::PathBuf), String> {
    let cwd = Path::new(".");
    if git_stdout(cwd, &["rev-parse", "--is-inside-work-tree"]).unwrap_or_default() != "true" {
        return Err("must run inside a Git working tree".into());
    }
    let wt_top = git_stdout(cwd, &["rev-parse", "--show-toplevel"])?;
    let wt_root = fs::canonicalize(&wt_top).unwrap_or_else(|_| wt_top.into());
    let wts = list_worktrees(&wt_root)?;
    let main_raw = Path::new(&wts[0].path);
    if !main_raw.is_dir() {
        return Err(format!(
            "main worktree directory missing: {}",
            main_raw.display()
        ));
    }
    let main_wt = fs::canonicalize(main_raw).unwrap_or_else(|_| main_raw.to_path_buf());
    if wt_root == main_wt {
        return Err(format!(
            "refusing to run wt-ship from main worktree ({}); run from a linked task worktree",
            main_wt.display()
        ));
    }
    Ok((wt_root, main_wt))
}

fn validate_ship_branch(wt_root: &Path, base: &str) -> Result<String, String> {
    let branch =
        git_stdout(wt_root, &["symbolic-ref", "--quiet", "--short", "HEAD"]).unwrap_or_default();
    if branch.is_empty() {
        return Err("detached HEAD is not supported; checkout a task branch".into());
    }
    if branch == base {
        return Err(format!("task branch cannot be the base branch '{base}'"));
    }
    if !git_stdout(wt_root, &["status", "--porcelain"])?.is_empty() {
        return Err("worktree has uncommitted changes; commit or clean before wt-ship".into());
    }
    Ok(branch)
}

fn fetch_and_check_ahead(
    wt_root: &Path,
    main_wt: &Path,
    opts: &ShipOpts,
    mode: ShipMode,
    branch: &str,
) -> Result<String, String> {
    let origin_base = format!("origin/{}", opts.base);
    let commit_ref = format!("{origin_base}^{{commit}}");
    if mode == ShipMode::Ff
        || !opts.dry_run
        || !git_ok(wt_root, &["rev-parse", "--verify", "--quiet", &commit_ref])
    {
        let _lock = acquire_repo_lock(main_wt, "wt-ship")?;
        git_stdout(main_wt, &["fetch", "origin", &opts.base])?;
    }
    if !git_ok(wt_root, &["rev-parse", "--verify", "--quiet", &commit_ref]) {
        return Err(format!("base ref {origin_base} does not exist"));
    }
    let range = format!("{origin_base}..HEAD");
    let ahead: usize = git_stdout(wt_root, &["rev-list", "--count", &range])?
        .trim()
        .parse()
        .unwrap_or(0);
    if ahead == 0 {
        return Err(format!(
            "branch '{branch}' has 0 commits ahead of {origin_base}"
        ));
    }
    Ok(origin_base)
}

fn execute_ff_ship(
    wt_root: &Path,
    main_wt: &Path,
    branch: &str,
    opts: &ShipOpts,
    origin_base: &str,
) -> Result<Option<(String, String, String, String)>, String> {
    if !git_ok(
        wt_root,
        &["merge-base", "--is-ancestor", origin_base, "HEAD"],
    ) {
        return Err(format!(
            "branch '{branch}' is not fast-forwardable from {origin_base}; rebase onto {origin_base} first"
        ));
    }
    let mb =
        git_stdout(main_wt, &["symbolic-ref", "--quiet", "--short", "HEAD"]).unwrap_or_default();
    if mb != opts.base {
        return Err(format!(
            "main worktree must be on '{}' for --mode ff (found '{mb}')",
            opts.base
        ));
    }
    if !git_stdout(main_wt, &["status", "--porcelain"])?.is_empty() {
        return Err(format!(
            "main worktree ({}) has uncommitted changes; refusing ff merge",
            main_wt.display()
        ));
    }
    if opts.dry_run {
        println!("WT_SHIP_DRY_RUN\nmode=ff\nbranch={branch}\nbase={}\nplan=main_ff_merge -> main_push_once -> remove_worktree", opts.base);
        return Ok(None);
    }
    let _lock = acquire_repo_lock(main_wt, "wt-ship")?;
    git_stdout(main_wt, &["merge", "--ff-only", branch])?;
    git_stdout(main_wt, &["push", "origin", &opts.base])?;
    let (mh, oh) = (
        git_stdout(main_wt, &["rev-parse", "HEAD"])?,
        git_stdout(main_wt, &["rev-parse", origin_base])?,
    );
    if mh != oh {
        return Err(format!(
            "remote verification mismatch: main ({mh}) != {origin_base} ({oh})"
        ));
    }
    Ok(Some(("none".into(), mh.clone(), mh, "ff_pushed".into())))
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let Some(opts) = parse_args(args)? else {
        return Ok(());
    };
    let (mode, method) = (
        parse_ship_mode(&opts.mode)?,
        parse_merge_method(&opts.merge_method)?,
    );
    let (wt_root, main_wt) = resolve_ship_paths()?;
    let branch = validate_ship_branch(&wt_root, &opts.base)?;
    let origin_base = fetch_and_check_ahead(&wt_root, &main_wt, &opts, mode, &branch)?;
    let outcome = match mode {
        ShipMode::Pr => {
            let res = ship_pr(&wt_root, &main_wt, &branch, &opts, method)?;
            (!opts.dry_run).then_some(res)
        }
        ShipMode::Ff => execute_ff_ship(&wt_root, &main_wt, &branch, &opts, &origin_base)?,
    };
    let Some((pr_url, merge_commit, main_head, main_pull)) = outcome else {
        return Ok(());
    };
    let (removed_wt, deleted_br) = if opts.keep_worktree {
        ("kept".into(), "kept".into())
    } else {
        let _lock = acquire_repo_lock(&main_wt, "wt-ship")?;
        remove_shipped_worktree(&main_wt, &wt_root, &branch, &opts.base, &merge_commit)?
    };
    let remaining = list_worktrees(&main_wt)?.len();
    println!("WT_SHIP_OK\nmode={}\npr_url={pr_url}\nmerge_commit={merge_commit}\nmain_head={main_head}\nmain_pull={main_pull}\nremoved_worktree={removed_wt}\ndeleted_branch={deleted_br}\nremaining_worktrees={remaining}", opts.mode);
    Ok(())
}
