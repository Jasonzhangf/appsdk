// @chip:circuit-pure
//! Pure policy circuit for worktree lifecycle governance (`wt-new`, `wt-ship`, `wt-clean`, `check-limit`).

use serde::Serialize;

pub(crate) const APPSDK_WORKTREE_MAX: usize = 20;
pub(crate) const APPSDK_WORKTREE_WARN_AT: usize = 15;
pub(crate) const APPSDK_WORKTREE_DEADLINE_EPOCH: u64 = 1_793_334_960;
pub(crate) const DEFAULT_PLAYGROUND_ROOT: &str = "/Volumes/extension/playground";
pub(crate) const DEFAULT_CLEAN_GRACE_SECS: u64 = 300;
pub(crate) const DEFAULT_LOCK_TIMEOUT_SECS: u64 = 30;

// @table:config id=wt.ship_modes hit=unique
pub(crate) const SHIP_MODES: &[(&str, ShipMode)] = &[("pr", ShipMode::Pr), ("ff", ShipMode::Ff)];

// @table:config id=wt.merge_methods hit=unique
pub(crate) const MERGE_METHODS: &[(&str, &str)] = &[
    ("merge", "merge"),
    ("squash", "squash"),
    ("rebase", "rebase"),
];

// @table:config id=wt.owner_env_vars hit=ordered
pub(crate) const OWNER_ENV_VARS: &[&str] = &[
    "WT_OWNER",
    "HA_TASK_ID",
    "HUMANAGENT_TASK_ID",
    "CODEX_THREAD_ID",
    "CLAUDE_SESSION_ID",
];

// @table:decisions id=wt.clean_hold_rules hit=ordered
pub(crate) const CLEAN_HOLD_RULES: &[(&str, fn(&CleanFacts) -> bool)] = &[
    ("active_cwd_or_process", |f| f.active_cwd),
    ("git_operation_in_progress", |f| f.git_op_in_progress),
    ("dirty_worktree", |f| f.dirty),
    ("unmerged", |f| !f.merged_into_compare),
    ("fresh_zero_commit_worktree", |f| {
        !f.allow_fresh && f.is_zero_commit
    }),
    ("owned_by_other", |f| {
        !f.targeted_mode
            && !f.all_owners
            && !f.meta_owner.is_empty()
            && f.meta_owner != f.caller_owner
    }),
    ("recent_activity", |f| {
        f.effective_min_age > 0 && f.last_activity_ts > 0 && f.idle_age < f.effective_min_age
    }),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) enum ShipMode {
    Pr,
    Ff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LimitDecision {
    GraceBypass,
    Allow,
    Reject,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NewCountDecision {
    Allow,
    Warn,
    Reject,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CleanFacts {
    pub(crate) active_cwd: bool,
    pub(crate) git_op_in_progress: bool,
    pub(crate) dirty: bool,
    pub(crate) merged_into_compare: bool,
    pub(crate) compare_ref: String,
    pub(crate) allow_fresh: bool,
    pub(crate) is_zero_commit: bool,
    pub(crate) targeted_mode: bool,
    pub(crate) all_owners: bool,
    pub(crate) meta_owner: String,
    pub(crate) caller_owner: String,
    pub(crate) effective_min_age: u64,
    pub(crate) last_activity_ts: u64,
    pub(crate) idle_age: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CleanVerdict {
    RecyclableClean,
    ProtectedHold(Vec<String>),
}

fn is_lower_alnum(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit()
}

fn is_slug_char(b: u8) -> bool {
    is_lower_alnum(b) || b == b'_' || b == b'-'
}

fn is_project_char(b: u8) -> bool {
    is_lower_alnum(b) || b == b'.' || b == b'_' || b == b'-'
}

fn is_hex_lower(b: u8) -> bool {
    b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
}

fn has_valid_date_suffix(slug: &str) -> bool {
    let bytes = slug.as_bytes();
    bytes.len() >= 9
        && bytes[bytes.len() - 9] == b'-'
        && bytes[bytes.len() - 8] == b'2'
        && bytes[bytes.len() - 7] == b'0'
        && bytes[bytes.len() - 6..].iter().all(|b| b.is_ascii_digit())
}

pub(crate) fn validate_slug(slug: &str) -> Result<(), String> {
    let bytes = slug.as_bytes();
    let shape_ok = (2..=64).contains(&bytes.len())
        && bytes.first().is_some_and(|b| is_lower_alnum(*b))
        && bytes.iter().all(|b| is_slug_char(*b));
    let _ = shape_ok.then_some(()).ok_or_else(|| {
        format!("invalid slug '{slug}': expected 2-64 chars of [a-z0-9_-] starting with [a-z0-9]")
    })?;
    let all_digits = bytes.iter().all(|b| b.is_ascii_digit());
    let _ = (!all_digits)
        .then_some(())
        .ok_or_else(|| format!("invalid slug '{slug}': bare numeric slugs are forbidden"))?;
    let is_hex_hash = (7..=40).contains(&bytes.len()) && bytes.iter().all(|b| is_hex_lower(*b));
    let _ = (!is_hex_hash)
        .then_some(())
        .ok_or_else(|| format!("invalid slug '{slug}': bare hex hash slugs are forbidden"))?;
    Ok(())
}

pub(crate) fn validate_date(date: &str) -> Result<(), String> {
    let ok = date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit());
    ok.then_some(())
        .ok_or_else(|| format!("invalid --date '{date}': expected YYYYMMDD"))
}

pub(crate) fn validate_project_key(key: &str) -> Result<(), String> {
    let bytes = key.as_bytes();
    let ok = !bytes.is_empty()
        && bytes.first().is_some_and(|b| is_lower_alnum(*b))
        && bytes.iter().all(|b| is_project_char(*b));
    ok.then_some(())
        .ok_or_else(|| format!("invalid project key '{key}'"))
}

pub(crate) fn compute_worktree_leaf(slug: &str, date: &str, date_explicit: bool) -> String {
    let keep_slug =
        (!date_explicit && has_valid_date_suffix(slug)) || slug.ends_with(&format!("-{date}"));
    keep_slug
        .then(|| slug.to_string())
        .unwrap_or_else(|| format!("{slug}-{date}"))
}

pub(crate) fn compute_target_path(playground_root: &str, project_key: &str, leaf: &str) -> String {
    let root = playground_root.trim_end_matches('/');
    format!("{root}/{project_key}/{leaf}")
}

pub(crate) fn check_worktree_limit(count: usize, now_epoch: u64) -> LimitDecision {
    (now_epoch < APPSDK_WORKTREE_DEADLINE_EPOCH)
        .then_some(LimitDecision::GraceBypass)
        .or_else(|| (count > APPSDK_WORKTREE_MAX).then_some(LimitDecision::Reject))
        .unwrap_or(LimitDecision::Allow)
}

pub(crate) fn check_new_count(count: usize) -> NewCountDecision {
    (count >= APPSDK_WORKTREE_MAX)
        .then_some(NewCountDecision::Reject)
        .or_else(|| (count >= APPSDK_WORKTREE_WARN_AT).then_some(NewCountDecision::Warn))
        .unwrap_or(NewCountDecision::Allow)
}

pub(crate) fn parse_ship_mode(mode: &str) -> Result<ShipMode, String> {
    table_engine::find_rule(SHIP_MODES, |row| row.0 == mode)?
        .map(|row| row.1)
        .ok_or_else(|| format!("invalid --mode '{mode}' (expected pr or ff)"))
}

pub(crate) fn parse_merge_method(method: &str) -> Result<&'static str, String> {
    table_engine::find_rule(MERGE_METHODS, |row| row.0 == method)?
        .map(|row| row.1)
        .ok_or_else(|| {
            format!("invalid --merge-method '{method}' (expected merge, squash, or rebase)")
        })
}

pub(crate) fn resolve_owner(candidates: &[Option<&str>]) -> String {
    candidates
        .iter()
        .copied()
        .flatten()
        .find(|v| !v.is_empty())
        .unwrap_or("")
        .to_string()
}

pub(crate) fn classify_worktree(facts: &CleanFacts) -> CleanVerdict {
    let reasons: Vec<String> = CLEAN_HOLD_RULES
        .iter()
        .filter(|(_, pred)| pred(facts))
        .map(|(code, _)| format_hold_reason(code, facts))
        .collect();
    reasons
        .is_empty()
        .then_some(CleanVerdict::RecyclableClean)
        .unwrap_or(CleanVerdict::ProtectedHold(reasons))
}

fn format_hold_reason(code: &str, facts: &CleanFacts) -> String {
    let table: &[(&str, String)] = &[
        ("unmerged", format!("unmerged_into_{}", facts.compare_ref)),
        ("owned_by_other", format!("owned_by_{}", facts.meta_owner)),
        (
            "recent_activity",
            format!("recent_activity_within_{}s", facts.effective_min_age),
        ),
    ];
    table_engine::find_rule(table, |row| row.0 == code)
        .ok()
        .flatten()
        .map(|row| row.1.clone())
        .unwrap_or_else(|| code.to_string())
}

pub(crate) fn volume_name_from_playground(root: &str) -> Option<&str> {
    root.strip_prefix("/Volumes/")
        .map(|rest| rest.split('/').next().unwrap_or(""))
}

pub(crate) fn is_playground_root_valid(
    root: &str,
    root_exists: bool,
    volume_exists: bool,
    parent_writable: bool,
) -> Result<(), String> {
    let vol_ok = volume_name_from_playground(root)
        .map(|v| !v.is_empty() && volume_exists)
        .unwrap_or(true);
    let _ = vol_ok.then_some(()).ok_or_else(|| {
        let v = volume_name_from_playground(root).unwrap_or("");
        format!("playground volume is not mounted: /Volumes/{v}")
    })?;
    let parent_ok = root_exists || parent_writable;
    parent_ok
        .then_some(())
        .ok_or_else(|| format!("playground root parent is missing or not writable: {root}"))
}
