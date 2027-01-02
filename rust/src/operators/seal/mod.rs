//! Native Rust WASM chip sealer & `wasmi` conformance host (`seal`: `verify`, `build`).

pub(crate) mod build_cmd;
pub(crate) mod conformance;
pub(crate) mod host;
pub(crate) mod policy;
pub(crate) mod verify_cmd;

use crate::config::Args;
use crate::skeleton::{dispatch_domain_subcommand, fail};

const USAGE: &str = "USAGE: appsdk seal <verify|build> [options]";

type SubFn = fn(&[String]) -> Result<(), String>;

// @table:protocols id=seal.subcommands hit=unique
const ACTIONS: &[(&str, SubFn)] = &[("verify", verify_cmd::run), ("build", build_cmd::run)];

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    dispatch_domain_subcommand(("Distribution", "seals", "Seal"), ACTIONS, USAGE, args)
}

pub(crate) fn seal_cli(args: &mut Args) {
    let argv: Vec<String> = args.collect();
    if let Err(err) = run(&argv) {
        fail(err);
    }
}
