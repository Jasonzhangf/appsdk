//! Worktree scan and classification helpers for `appsdk wt clean`.

use super::super::git::{
    active_cwds, canon_target_path, git_ok, git_op_in_progress, git_stdout, is_legacy_zero_commit,
    latest_activity_ts, now_epoch, parent_mount_accessible, path_has_active_cwd, read_wt_meta,
    resolve_abs_dir, WorktreeEntry,
};
use super::super::policy::{classify_worktree, CleanFacts, CleanVerdict};
use std::path::{Path, PathBuf};

pub(super) struct CleanOpts {
    pub(super) repo: String,
    pub(super) base: String,
    pub(super) target_paths: Vec<PathBuf>,
    pub(super) owner: String,
    pub(super) all_owners: bool,
    pub(super) min_age: Option<u64>,
    pub(super) allow_fresh: bool,
    pub(super) apply: bool,
    pub(super) no_fetch: bool,
}

pub(super) struct Recyclable {
    pub(super) path: PathBuf,
    pub(super) branch: String,
    pub(super) git_dir: PathBuf,
}

pub(super) struct CleanScan {
    pub(super) missing_count: usize,
    pub(super) total_missing: usize,
    pub(super) all_missing_accessible: bool,
    pub(super) held_notes: Vec<String>,
    pub(super) recyclables: Vec<Recyclable>,
}

pub(super) fn is_targeted(targets: &[PathBuf], canon: &Path, raw: &Path) -> bool {
    targets.is_empty() || targets.iter().any(|t| t == canon || t == raw)
}

pub(super) fn resolve_compare_ref(main_wt: &Path, base: &str) -> Result<String, String> {
    let origin_base = format!("origin/{base}");
    let found = [origin_base.as_str(), base]
        .into_iter()
        .find(|cand| {
            let rev = format!("{cand}^{{commit}}");
            git_ok(main_wt, &["rev-parse", "--verify", "--quiet", &rev])
        })
        .map(str::to_string);
    found.ok_or_else(|| {
        format!(
            "neither origin/{base} nor {base} resolves in {}",
            main_wt.display()
        )
    })
}

struct ScanEnv<'a> {
    main_wt: &'a Path,
    opts: &'a CleanOpts,
    compare_ref: &'a str,
    owner: &'a str,
    min_age: u64,
    pwd_canon: &'a Path,
    cwds: Vec<PathBuf>,
    now: u64,
}

fn build_clean_facts(wt_canon: &Path, git_dir: &Path, env: &ScanEnv<'_>) -> CleanFacts {
    let meta = read_wt_meta(&git_dir.join("wt-meta"));
    let head = git_stdout(wt_canon, &["rev-parse", "HEAD"]).unwrap_or_default();
    let is_zero = if meta.present && !meta.base_commit.is_empty() {
        !head.is_empty() && head == meta.base_commit
    } else {
        !head.is_empty() && is_legacy_zero_commit(&git_dir.join("logs/HEAD"), &head)
    };
    let last_ts = latest_activity_ts(git_dir, meta.created_at);
    CleanFacts {
        active_cwd: path_has_active_cwd(wt_canon, env.pwd_canon, &env.cwds),
        git_op_in_progress: git_op_in_progress(git_dir),
        dirty: !git_stdout(wt_canon, &["status", "--porcelain"])
            .unwrap_or_default()
            .is_empty(),
        merged_into_compare: git_ok(
            wt_canon,
            &["merge-base", "--is-ancestor", "HEAD", env.compare_ref],
        ),
        compare_ref: env.compare_ref.to_string(),
        allow_fresh: env.opts.allow_fresh,
        is_zero_commit: is_zero,
        targeted_mode: !env.opts.target_paths.is_empty(),
        all_owners: env.opts.all_owners,
        meta_owner: meta.owner,
        caller_owner: env.owner.to_string(),
        effective_min_age: env.min_age,
        last_activity_ts: last_ts,
        idle_age: env.now.saturating_sub(last_ts),
    }
}

fn record_missing_wt(raw_path: &Path, entry_path: &str, targets: &[PathBuf], scan: &mut CleanScan) {
    scan.total_missing += 1;
    let mc = canon_target_path(entry_path);
    if !is_targeted(targets, &mc, raw_path) {
        return;
    }
    scan.missing_count += 1;
    if parent_mount_accessible(raw_path) {
        println!("MISSING_DIR\t{entry_path}\tmount_accessible");
    } else {
        scan.all_missing_accessible = false;
        println!("PROTECTED_HOLD\t{entry_path}\tparent_mount_unaccessible");
        scan.held_notes
            .push(format!("{entry_path} (parent_mount_unaccessible)"));
    }
}

fn inspect_worktree_entry(entry: &WorktreeEntry, env: &ScanEnv<'_>, scan: &mut CleanScan) {
    let raw_path = Path::new(&entry.path);
    if !raw_path.is_dir() {
        record_missing_wt(raw_path, &entry.path, &env.opts.target_paths, scan);
        return;
    }
    let wt_canon = canon_target_path(&entry.path);
    if wt_canon == env.main_wt || !is_targeted(&env.opts.target_paths, &wt_canon, raw_path) {
        return;
    }
    let raw_gd = git_stdout(&wt_canon, &["rev-parse", "--git-dir"]).unwrap_or_default();
    let git_dir = resolve_abs_dir(&wt_canon, &raw_gd);
    let facts = build_clean_facts(&wt_canon, &git_dir, env);
    match classify_worktree(&facts) {
        CleanVerdict::RecyclableClean => {
            println!(
                "RECYCLABLE_CLEAN\t{}\tmerged_into_{}",
                wt_canon.display(),
                env.compare_ref
            );
            scan.recyclables.push(Recyclable {
                path: wt_canon,
                branch: entry.branch.clone(),
                git_dir,
            });
        }
        CleanVerdict::ProtectedHold(reasons) => {
            let joined = reasons.join(",");
            println!("PROTECTED_HOLD\t{}\t{joined}", wt_canon.display());
            scan.held_notes
                .push(format!("{} ({joined})", wt_canon.display()));
        }
    }
}

pub(super) fn scan_worktrees(
    wts: &[WorktreeEntry],
    main_wt: &Path,
    opts: &CleanOpts,
    compare_ref: &str,
    owner: &str,
    min_age: u64,
    pwd_canon: &Path,
) -> CleanScan {
    let env = ScanEnv {
        main_wt,
        opts,
        compare_ref,
        owner,
        min_age,
        pwd_canon,
        cwds: active_cwds(),
        now: now_epoch(),
    };
    let mut scan = CleanScan {
        missing_count: 0,
        total_missing: 0,
        all_missing_accessible: true,
        held_notes: Vec::new(),
        recyclables: Vec::new(),
    };
    wts.iter()
        .skip(1)
        .for_each(|entry| inspect_worktree_entry(entry, &env, &mut scan));
    scan
}
