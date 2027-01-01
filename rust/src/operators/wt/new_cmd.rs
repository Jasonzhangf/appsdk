//! `appsdk wt new` (and `wt-new` multicall) shell implementation.

use super::git::{
    acquire_repo_lock, default_owner_id, dir_is_writable, git_ok, git_stdout, list_worktrees,
    now_epoch, resolve_abs_dir, write_wt_meta, WtMeta,
};
use super::policy::{
    check_new_count, compute_target_path, compute_worktree_leaf, is_playground_root_valid,
    validate_date, validate_project_key, validate_slug, volume_name_from_playground,
    NewCountDecision, APPSDK_WORKTREE_MAX, DEFAULT_PLAYGROUND_ROOT,
};
use chrono::Local;
use std::fs;
use std::path::Path;

const USAGE: &str = "\
Usage: wt-new <slug> [options]

Create an exclusive task Git worktree under <playground>/<project>/<slug>-<yyyymmdd>.

Options:
  --repo <dir>         Target Git repository or worktree (default: .)
  --project <key>      Project directory name under playground (default: lowercase main worktree basename)
  --base <ref>         Base Git ref to branch from (default: origin/main)
  --branch <name>      Explicit new branch name (default: <prefix>/<slug>-<yyyymmdd>)
  --prefix <prefix>    Branch prefix when --branch is omitted (default: feat)
  --owner <id>         Owner identity written to wt-meta
  --playground <root>  Playground root directory (default: $APPSDK_PLAYGROUND_ROOT or /Volumes/extension/playground)
  --date <yyyymmdd>    Override YYYYMMDD suffix (default: today)
  --no-fetch           Skip fetching origin/<branch> before creating worktree
  -h, --help           Show this help message";

#[derive(Default)]
struct NewOpts {
    slug: String,
    repo: String,
    project: String,
    base: String,
    branch: String,
    prefix: String,
    owner: String,
    playground: String,
    date: String,
    date_explicit: bool,
    no_fetch: bool,
}

fn take_new_arg(args: &[String], idx: &mut usize, flag: &str) -> Result<String, String> {
    *idx += 1;
    let v = args
        .get(*idx)
        .ok_or_else(|| format!("{flag} requires a value"))?;
    if v.is_empty() && flag != "--owner" {
        return Err(format!("{flag} requires a value"));
    }
    Ok(v.clone())
}

fn apply_new_arg(opts: &mut NewOpts, args: &[String], i: &mut usize) -> Result<bool, String> {
    match args[*i].as_str() {
        "-h" | "--help" => {
            println!("{USAGE}");
            return Ok(true);
        }
        "--repo" => opts.repo = take_new_arg(args, i, "--repo")?,
        "--project" => opts.project = take_new_arg(args, i, "--project")?,
        "--base" => opts.base = take_new_arg(args, i, "--base")?,
        "--branch" => opts.branch = take_new_arg(args, i, "--branch")?,
        "--prefix" => opts.prefix = take_new_arg(args, i, "--prefix")?,
        "--owner" => opts.owner = take_new_arg(args, i, "--owner")?,
        "--playground" => opts.playground = take_new_arg(args, i, "--playground")?,
        "--date" => {
            opts.date = take_new_arg(args, i, "--date")?;
            opts.date_explicit = true;
        }
        "--no-fetch" => opts.no_fetch = true,
        other if other.starts_with('-') => return Err(format!("unknown option: {other}")),
        pos if opts.slug.is_empty() => opts.slug = pos.to_string(),
        pos => return Err(format!("unexpected positional argument: {pos}")),
    }
    Ok(false)
}

fn parse_args(args: &[String]) -> Result<Option<NewOpts>, String> {
    let mut opts = NewOpts {
        repo: ".".into(),
        base: "origin/main".into(),
        prefix: "feat".into(),
        playground: std::env::var("APPSDK_PLAYGROUND_ROOT")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_PLAYGROUND_ROOT.into()),
        ..Default::default()
    };
    let mut i = 0usize;
    while i < args.len() {
        if apply_new_arg(&mut opts, args, &mut i)? {
            return Ok(None);
        }
        i += 1;
    }
    if opts.slug.is_empty() {
        return Err(USAGE.into());
    }
    Ok(Some(opts))
}

fn resolve_new_main_and_project(opts: &NewOpts) -> Result<(std::path::PathBuf, String), String> {
    let repo_path = Path::new(&opts.repo);
    if !repo_path.is_dir() {
        return Err(format!("repo path is not a directory: {}", opts.repo));
    }
    if git_stdout(repo_path, &["rev-parse", "--is-inside-work-tree"]).unwrap_or_default() != "true"
    {
        return Err(format!("not a Git working tree: {}", opts.repo));
    }
    let initial = list_worktrees(repo_path)?;
    let main_raw = Path::new(&initial[0].path);
    if !main_raw.is_dir() {
        return Err(format!(
            "resolved main worktree does not exist: {}",
            main_raw.display()
        ));
    }
    let main_wt = fs::canonicalize(main_raw).unwrap_or_else(|_| main_raw.to_path_buf());
    let project_key = if opts.project.is_empty() {
        main_wt
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
    } else {
        opts.project.to_ascii_lowercase()
    };
    validate_project_key(&project_key)?;
    Ok((main_wt, project_key))
}

fn validate_playground(playground: &str) -> Result<(), String> {
    let pg_path = Path::new(playground);
    let volume_exists = volume_name_from_playground(playground)
        .map(|v| !v.is_empty() && Path::new(&format!("/Volumes/{v}")).is_dir())
        .unwrap_or(true);
    let parent_writable = pg_path
        .parent()
        .map(|p| p.is_dir() && dir_is_writable(p))
        .unwrap_or(false);
    is_playground_root_valid(playground, pg_path.is_dir(), volume_exists, parent_writable)
}

fn verify_new_target_preconditions(
    main_wt: &Path,
    target_path: &Path,
    branch_name: &str,
    opts: &NewOpts,
) -> Result<(), String> {
    let count = list_worktrees(main_wt)?.len();
    match check_new_count(count) {
        NewCountDecision::Reject => {
            return Err(format!(
                "registered worktree count ({count}) already reached limit ({APPSDK_WORKTREE_MAX}); close finished own worktrees with wt-ship or inspect with wt-clean"
            ));
        }
        NewCountDecision::Warn => eprintln!(
            "wt-new warning: registered worktree count ({count}) approaching limit ({APPSDK_WORKTREE_MAX}); close finished own worktrees with wt-ship or inspect with wt-clean"
        ),
        NewCountDecision::Allow => {}
    }
    if target_path.exists() || fs::symlink_metadata(target_path).is_ok() {
        return Err(format!(
            "target worktree path already exists: {}",
            target_path.display()
        ));
    }
    let branch_ref = format!("refs/heads/{branch_name}");
    if git_ok(main_wt, &["show-ref", "--verify", "--quiet", &branch_ref]) {
        return Err(format!("local branch already exists: {branch_name}"));
    }
    if let Some(remote_branch) = opts.base.strip_prefix("origin/").filter(|_| !opts.no_fetch) {
        git_stdout(main_wt, &["fetch", "origin", remote_branch])?;
    }
    let base_rev = format!("{}^{{commit}}", opts.base);
    if !git_ok(main_wt, &["rev-parse", "--verify", "--quiet", &base_rev]) {
        return Err(format!("base ref not found: {}", opts.base));
    }
    Ok(())
}

fn create_worktree_and_meta(
    main_wt: &Path,
    target_str: &str,
    branch_name: &str,
    opts: &NewOpts,
) -> Result<std::path::PathBuf, String> {
    let target_path = Path::new(target_str);
    let project_dir = target_path
        .parent()
        .ok_or_else(|| "invalid target path".to_string())?;
    fs::create_dir_all(project_dir).map_err(|e| {
        format!(
            "failed to create project dir {}: {e}",
            project_dir.display()
        )
    })?;
    git_stdout(
        main_wt,
        &["worktree", "add", "-b", branch_name, target_str, &opts.base],
    )?;
    let target_canon = fs::canonicalize(target_path).unwrap_or_else(|_| target_path.to_path_buf());
    let base_commit = git_stdout(&target_canon, &["rev-parse", "HEAD"])?;
    let raw_gd = git_stdout(&target_canon, &["rev-parse", "--git-dir"])?;
    let git_dir = resolve_abs_dir(&target_canon, &raw_gd);
    write_wt_meta(
        &git_dir,
        &WtMeta {
            present: true,
            base_commit,
            base_ref: opts.base.clone(),
            branch: branch_name.to_string(),
            created_at: now_epoch(),
            owner: opts.owner.clone(),
        },
    )?;
    Ok(target_canon)
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let Some(mut opts) = parse_args(args)? else {
        return Ok(());
    };
    validate_slug(&opts.slug)?;
    if opts.date.is_empty() {
        opts.date = Local::now().format("%Y%m%d").to_string();
    }
    validate_date(&opts.date)?;
    if opts.owner.is_empty() {
        opts.owner = default_owner_id();
    }
    let (main_wt, project_key) = resolve_new_main_and_project(&opts)?;
    validate_playground(&opts.playground)?;
    let leaf = compute_worktree_leaf(&opts.slug, &opts.date, opts.date_explicit);
    let target_str = compute_target_path(&opts.playground, &project_key, &leaf);
    let branch_name = if opts.branch.is_empty() {
        format!("{}/{leaf}", opts.prefix)
    } else {
        opts.branch.clone()
    };
    let branch_ref = format!("refs/heads/{branch_name}");
    if !git_ok(&main_wt, &["check-ref-format", &branch_ref]) {
        return Err(format!("invalid Git branch name: {branch_name}"));
    }
    let _lock = acquire_repo_lock(&main_wt, "wt-new")?;
    verify_new_target_preconditions(&main_wt, Path::new(&target_str), &branch_name, &opts)?;
    let target_canon = create_worktree_and_meta(&main_wt, &target_str, &branch_name, &opts)?;
    let count = list_worktrees(&main_wt)?.len();
    println!(
        "WT_NEW_OK\nrepo={}\nproject={project_key}\nbranch={branch_name}\nbase={}\nworktree={}\nowner={}\nworktree_count={count}",
        main_wt.display(),
        opts.base,
        target_canon.display(),
        opts.owner
    );
    Ok(())
}
