//! Native Rust worktree lifecycle operator (`wt`: `new`, `ship`, `clean`, `check-limit`).

pub(crate) mod clean_cmd;
pub(crate) mod git;
pub(crate) mod new_cmd;
pub(crate) mod policy;
pub(crate) mod ship_cmd;
mod ship_pr;

use crate::config::Args;
use crate::skeleton::{dispatch_domain_subcommand, fail};
use policy::{check_worktree_limit, LimitDecision, APPSDK_WORKTREE_MAX};
use std::path::Path;

const USAGE: &str = "\
USAGE: appsdk wt <new|ship|clean|check-limit> [options]";

type SubFn = fn(&[String]) -> Result<(), String>;

// @table:protocols id=wt.subcommands hit=unique
const ACTIONS: &[(&str, SubFn)] = &[
    ("new", new_cmd::run),
    ("ship", ship_cmd::run),
    ("clean", clean_cmd::run),
    ("check-limit", check_limit_cmd),
];

pub(crate) fn check_limit_cmd(args: &[String]) -> Result<(), String> {
    let bound = crate::config::ontology::bound_relation(
        "Project",
        "isolates_worktree",
        "Worktree",
        "forward",
    )
    .map_err(str::to_owned)?;
    let repo = args.first().map(String::as_str).unwrap_or(".");
    let now = git::now_epoch();
    (check_worktree_limit(0, now) == LimitDecision::GraceBypass)
        .then_some(Ok(()))
        .unwrap_or_else(|| {
            let count = git::list_worktrees(Path::new(repo))?.len();
            (bound.check_count(count).is_ok()
                && check_worktree_limit(count, now) != LimitDecision::Reject)
                .then_some(())
                .ok_or_else(|| {
                    format!(
                        "AppSDK commit blocked: {count} registered worktrees exceed the maximum of {APPSDK_WORKTREE_MAX}, including main. The limit applies from 2026-10-30 04:36 UTC."
                    )
                })
        })
}

pub(super) fn next_flag_val(
    args: &[String],
    i: &mut usize,
    flag: &str,
    non_empty: bool,
) -> Result<String, String> {
    *i += 1;
    let v = args
        .get(*i)
        .cloned()
        .ok_or_else(|| format!("{flag} requires a value"))?;
    (!(non_empty && v.is_empty()))
        .then_some(v)
        .ok_or_else(|| format!("{flag} requires a value"))
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    dispatch_domain_subcommand(
        ("Project", "isolates_worktree", "Worktree"),
        ACTIONS,
        USAGE,
        args,
    )
}

pub(crate) fn wt_cli(args: &mut Args) {
    let argv: Vec<String> = args.collect();
    run(&argv).unwrap_or_else(|err| fail(err));
}
