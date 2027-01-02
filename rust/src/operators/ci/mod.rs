//! Native Rust CI operator (`ci`: `check-governance-tables`, `verify-scope`, `log-decision`).

pub(crate) mod governance_tables;
pub(crate) mod log_decision;
pub(crate) mod policy;
pub(crate) mod verify_scope;

use crate::config::Args;
use crate::skeleton::{dispatch_domain_subcommand, fail};

const USAGE: &str =
    "USAGE: appsdk ci <check-governance-tables|verify-scope|log-decision> [options]";

type SubFn = fn(&[String]) -> Result<(), String>;

// @table:protocols id=ci.subcommands hit=unique
const ACTIONS: &[(&str, SubFn)] = &[
    ("check-governance-tables", governance_tables::run),
    ("verify-scope", verify_scope::run),
    ("log-decision", log_decision::run),
];

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    dispatch_domain_subcommand(("Project", "verifies_ci", "Ci"), ACTIONS, USAGE, args)
}

pub(crate) fn ci_cli(args: &mut Args) {
    let argv: Vec<String> = args.collect();
    if let Err(err) = run(&argv) {
        fail(err);
    }
}
