//! `appsdk wt clean` (and `wt-clean` multicall) shell implementation.

#[path = "clean_scan.rs"]
mod clean_scan;

use super::git::{
    acquire_repo_lock, active_cwds, canon_target_path, default_owner_id, git_ok,
    git_op_in_progress, git_stdout, list_worktrees, path_has_active_cwd,
};
use super::policy::{DEFAULT_CLEAN_GRACE_SECS, DEFAULT_PLAYGROUND_ROOT};
use clean_scan::{resolve_compare_ref, scan_worktrees, CleanOpts, CleanScan, Recyclable};
use std::fs;
use std::path::{Path, PathBuf};

const USAGE: &str = "\
Usage: wt-clean [options]

Classify linked Git worktrees and optionally clean safe RECYCLABLE_CLEAN / MISSING_DIR entries.

Options:
  --repo <dir>     Target Git repository or worktree (default: .)
  --base <branch>  Base branch name for merge ancestry checks (default: main)
  --path <dir>     Restrict classification and cleanup to specified worktree path(s) (repeatable)
  --owner <id>     Caller owner identity for ownership protection
  --all-owners     Allow global cleanup of merged worktrees owned by a different owner
  --min-age <secs> Minimum idle age in seconds before global recycling (default: 300; 0 with --path)
  --allow-fresh    Allow recycling a clean zero-commit worktree (HEAD == base_commit)
  --apply          Remove RECYCLABLE_CLEAN worktrees and prune verified MISSING_DIR entries
  --no-fetch       Skip fetching origin/<base> before classifying merge ancestry
  -h, --help       Show this help message";

use super::next_flag_val;

fn apply_clean_flag(opts: &mut CleanOpts, args: &[String], i: &mut usize) -> Result<bool, String> {
    match args[*i].as_str() {
        "-h" | "--help" => {
            println!("{USAGE}");
            return Ok(true);
        }
        "--repo" => opts.repo = next_flag_val(args, i, "--repo", true)?,
        "--base" => opts.base = next_flag_val(args, i, "--base", true)?,
        "--path" => opts
            .target_paths
            .push(canon_target_path(&next_flag_val(args, i, "--path", true)?)),
        "--owner" => opts.owner = next_flag_val(args, i, "--owner", false)?,
        "--all-owners" => opts.all_owners = true,
        "--min-age" => {
            let v = next_flag_val(args, i, "--min-age", false)?;
            let parsed = v
                .parse::<u64>()
                .map_err(|_| format!("--min-age requires a non-negative integer: {v}"))?;
            opts.min_age = Some(parsed);
        }
        "--allow-fresh" => opts.allow_fresh = true,
        "--apply" => opts.apply = true,
        "--no-fetch" => opts.no_fetch = true,
        other => return Err(format!("unknown option: {other}")),
    }
    Ok(false)
}

fn parse_args(args: &[String]) -> Result<Option<CleanOpts>, String> {
    let mut opts = CleanOpts {
        repo: ".".into(),
        base: "main".into(),
        target_paths: Vec::new(),
        owner: String::new(),
        all_owners: false,
        min_age: None,
        allow_fresh: false,
        apply: false,
        no_fetch: false,
    };
    let mut i = 0usize;
    while i < args.len() {
        if apply_clean_flag(&mut opts, args, &mut i)? {
            return Ok(None);
        }
        i += 1;
    }
    Ok(Some(opts))
}

fn check_recyclable_race(r: &Recyclable, pwd_canon: &Path) -> Option<&'static str> {
    if !r.path.is_dir() {
        return Some("path_disappeared");
    }
    let cwds = active_cwds();
    if path_has_active_cwd(&r.path, pwd_canon, &cwds) {
        return Some("active_cwd_or_process");
    }
    if git_op_in_progress(&r.git_dir) {
        return Some("git_operation_in_progress");
    }
    let dirty = !git_stdout(&r.path, &["status", "--porcelain"])
        .unwrap_or_default()
        .is_empty();
    dirty.then_some("dirty_worktree")
}

fn try_remove_recyclable(
    main_wt: &Path,
    base: &str,
    compare_ref: &str,
    r: &Recyclable,
    pwd_canon: &Path,
) -> bool {
    if let Some(reason) = check_recyclable_race(r, pwd_canon) {
        println!("SKIPPED_RACE\t{}\t{reason}", r.path.display());
        return false;
    }
    if git_stdout(main_wt, &["worktree", "remove", &r.path.to_string_lossy()]).is_err() {
        return false;
    }
    let can_force = !r.branch.is_empty()
        && r.branch != base
        && !git_ok(main_wt, &["branch", "-d", &r.branch])
        && git_ok(
            main_wt,
            &["merge-base", "--is-ancestor", &r.branch, compare_ref],
        );
    if can_force {
        let _ = git_ok(main_wt, &["branch", "-D", &r.branch]);
    }
    true
}

fn prune_missing(main_wt: &Path, scan: &CleanScan, targeted_mode: bool) -> usize {
    if scan.missing_count == 0 || !scan.all_missing_accessible {
        return 0;
    }
    if targeted_mode && scan.missing_count != scan.total_missing {
        println!(
            "SKIPPED_PRUNE_UNRELATED_MISSING\tcount={}\ttotal_missing={}",
            scan.missing_count, scan.total_missing
        );
        return 0;
    }
    let _ = git_ok(main_wt, &["worktree", "prune"]);
    scan.missing_count
}

fn apply_cleanup(
    main_wt: &Path,
    base: &str,
    compare_ref: &str,
    scan: &CleanScan,
    targeted_mode: bool,
    pwd_canon: &Path,
) -> (usize, usize, usize) {
    let (mut removed, mut skipped_race) = (0usize, 0usize);
    for r in &scan.recyclables {
        if try_remove_recyclable(main_wt, base, compare_ref, r, pwd_canon) {
            removed += 1;
        } else {
            skipped_race += 1;
        }
    }
    (
        removed,
        prune_missing(main_wt, scan, targeted_mode),
        skipped_race,
    )
}

fn resolve_main_wt(repo: &str) -> Result<PathBuf, String> {
    let repo_path = Path::new(repo);
    if !repo_path.is_dir() {
        return Err(format!("repo path is not a directory: {repo}"));
    }
    if git_stdout(repo_path, &["rev-parse", "--is-inside-work-tree"]).unwrap_or_default() != "true"
    {
        return Err(format!("not a Git working tree: {repo}"));
    }
    let initial = list_worktrees(repo_path)?;
    let main_raw = Path::new(&initial[0].path);
    if !main_raw.is_dir() {
        return Err(format!("main worktree missing: {}", main_raw.display()));
    }
    Ok(fs::canonicalize(main_raw).unwrap_or_else(|_| main_raw.to_path_buf()))
}

fn effective_min_age(opts: &CleanOpts, targeted_mode: bool) -> u64 {
    opts.min_age.unwrap_or_else(|| {
        if targeted_mode {
            0
        } else {
            std::env::var("WT_CLEAN_GRACE_SECS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(DEFAULT_CLEAN_GRACE_SECS)
        }
    })
}

fn report_non_git_dirs(main_wt: &Path) {
    let pg = std::env::var("APPSDK_PLAYGROUND_ROOT")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_PLAYGROUND_ROOT.into());
    let key = main_wt
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let mut non_git = 0usize;
    if let Ok(rd) = fs::read_dir(Path::new(&pg).join(key)) {
        for p in rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir() && !p.join(".git").exists())
        {
            println!("NON_GIT_DIR\t{}\tmove_to_tmp_or_clean", p.display());
            non_git += 1;
        }
    }
    println!("non_git_dirs={non_git}");
}

fn print_clean_summary(
    apply: bool,
    main_wt: &Path,
    compare_ref: &str,
    counts: (usize, usize, usize, usize, usize),
    held_notes: &[String],
    targeted_mode: bool,
) {
    let (before, removed, pruned, skipped, remaining) = counts;
    let status = if apply {
        "WT_CLEAN_OK"
    } else {
        "WT_CLEAN_DRY_RUN"
    };
    println!(
        "{status}\nrepo={}\ncompare_ref={compare_ref}\nbefore_count={before}\nremoved_count={removed}\npruned_missing={pruned}\nskipped_race={skipped}\nremaining_count={remaining}",
        main_wt.display()
    );
    held_notes.iter().for_each(|note| println!("held={note}"));
    if !targeted_mode {
        report_non_git_dirs(main_wt);
    }
}

fn execute_clean(opts: &CleanOpts, main_wt: &Path, targeted_mode: bool) -> Result<(), String> {
    let owner = if opts.owner.is_empty() {
        default_owner_id()
    } else {
        opts.owner.clone()
    };
    let min_age = effective_min_age(opts, targeted_mode);
    let wts = list_worktrees(main_wt)?;
    let before = wts.len();
    let compare_ref = resolve_compare_ref(main_wt, &opts.base)?;
    let pwd_canon = std::env::current_dir()
        .and_then(fs::canonicalize)
        .unwrap_or_else(|_| PathBuf::from("."));
    let scan = scan_worktrees(
        &wts,
        main_wt,
        opts,
        &compare_ref,
        &owner,
        min_age,
        &pwd_canon,
    );
    let (removed, pruned, skipped) = opts
        .apply
        .then(|| {
            apply_cleanup(
                main_wt,
                &opts.base,
                &compare_ref,
                &scan,
                targeted_mode,
                &pwd_canon,
            )
        })
        .unwrap_or((0, 0, 0));
    let remaining = list_worktrees(main_wt)?.len();
    let counts = (before, removed, pruned, skipped, remaining);
    print_clean_summary(
        opts.apply,
        main_wt,
        &compare_ref,
        counts,
        &scan.held_notes,
        targeted_mode,
    );
    Ok(())
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let Some(opts) = parse_args(args)? else {
        return Ok(());
    };
    let main_wt = resolve_main_wt(&opts.repo)?;
    let _lock = opts
        .apply
        .then(|| acquire_repo_lock(&main_wt, "wt-clean"))
        .transpose()?;
    if !opts.no_fetch {
        let _ = git_ok(&main_wt, &["fetch", "origin", &opts.base]);
    }
    let targeted_mode = !opts.target_paths.is_empty();
    let res = execute_clean(&opts, &main_wt, targeted_mode);
    drop(_lock);
    res
}
