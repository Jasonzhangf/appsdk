pub(crate) mod git_io;
pub(crate) mod policy;
pub(crate) mod precommit;
pub(crate) mod receipts;
mod receipts_split;
pub(crate) mod similarity;

use std::fs;
use std::iter::Peekable;
use std::path::PathBuf;
use std::vec::IntoIter;

fn run_pre_commit_cmd(args: &mut Peekable<IntoIter<String>>) -> Result<i32, String> {
    let mut root: Option<PathBuf> = None;
    while let Some(a) = args.next() {
        if a == "--root" {
            root = Some(PathBuf::from(args.next().ok_or("MISSING_ARG: --root")?));
        } else {
            return Err(format!("GATE_UNKNOWN_FLAG: {a}"));
        }
    }
    Ok(precommit::run_pre_commit(root.as_deref()))
}

fn run_bug_subcommand(sub: &str, args: &mut Peekable<IntoIter<String>>) -> Result<i32, String> {
    let o = parse_opts(args)?;
    let receipt = o.receipt.ok_or("MISSING_ARG: --receipt")?;
    match sub {
        "record-repro" => {
            let wb = o.whitebox_cmd.ok_or("MISSING_ARG: --whitebox-cmd")?;
            let bb = o.blackbox_cmd.ok_or("MISSING_ARG: --blackbox-cmd")?;
            Ok(receipts::record_repro(
                &o.root,
                &receipt,
                &wb,
                &bb,
                o.files.as_deref(),
            ))
        }
        "bind-bug" => {
            let bug_id = o.bug_id.ok_or("MISSING_ARG: --bug-id")?;
            let layer = o
                .root_cause_layer
                .ok_or("MISSING_ARG: --root-cause-layer")?;
            Ok(receipts::bind_bug(&receipt, &bug_id, &layer))
        }
        _ => {
            let wb = o.whitebox_cmd.ok_or("MISSING_ARG: --whitebox-cmd")?;
            let bb = o.blackbox_cmd.ok_or("MISSING_ARG: --blackbox-cmd")?;
            Ok(receipts::verify_fix(
                &o.root,
                &receipt,
                &wb,
                &bb,
                o.files.as_deref(),
            ))
        }
    }
}

fn run_split_subcommand(sub: &str, args: &mut Peekable<IntoIter<String>>) -> Result<i32, String> {
    let o = parse_opts(args)?;
    let receipt = o.receipt.ok_or("MISSING_ARG: --receipt")?;
    if sub == "record-split" {
        let src = o.source_chip.ok_or("MISSING_ARG: --source-chip")?;
        let reason = o.reason.ok_or("MISSING_ARG: --reason")?;
        return Ok(receipts::record_split(
            &o.root,
            &receipt,
            &src,
            &o.target_chips,
            &reason,
            o.files.as_deref(),
        ));
    }
    let parity = o.parity_cmd.ok_or("MISSING_ARG: --parity-cmd")?;
    let div = o.divergence_cmd.ok_or("MISSING_ARG: --divergence-cmd")?;
    Ok(receipts::verify_split(
        &o.root,
        &receipt,
        &parity,
        &div,
        &o.target_files,
    ))
}

fn run_check_cmd(args: &mut Peekable<IntoIter<String>>) -> Result<i32, String> {
    let o = parse_opts(args)?;
    let msg = match o.commit_msg_file {
        Some(p) => Some(fs::read_to_string(p).map_err(|e| e.to_string())?),
        None => o.commit_msg,
    };
    Ok(receipts::check_gate(
        &o.root,
        o.receipt.as_deref(),
        o.staged,
        o.range.as_deref(),
        o.files.as_deref(),
        msg.as_deref(),
        o.require_registry,
        o.enforce_reuse,
        o.enforce_zero_branch,
    ))
}

/// Public CLI entry point for Wave 3 wiring (`appsdk gate <subcommand> ...`).
pub(crate) fn gate_cli(args: &mut Peekable<IntoIter<String>>) -> Result<i32, String> {
    let sub = args.next().unwrap_or_else(|| "check".to_string());
    if matches!(sub.as_str(), "--help" | "-h" | "help") {
        println!("USAGE: appsdk gate <check|verify|record-repro|bind-bug|verify-fix|record-split|verify-split|pre-commit|install-hook> [options]");
        return Ok(0);
    }
    match sub.as_str() {
        "pre-commit" => run_pre_commit_cmd(args),
        "install-hook" => {
            let target = args.next().unwrap_or_else(|| ".".to_string());
            let msg = precommit::install_hook(PathBuf::from(target).as_path())?;
            println!("{msg}");
            Ok(0)
        }
        "record-repro" | "bind-bug" | "verify-fix" => run_bug_subcommand(&sub, args),
        "record-split" | "verify-split" => run_split_subcommand(&sub, args),
        "check" | "verify" => run_check_cmd(args),
        other => Err(format!("GATE_UNKNOWN_SUBCOMMAND: {other}")),
    }
}

#[derive(Default)]
struct GateArgs {
    root: PathBuf,
    receipt: Option<PathBuf>,
    whitebox_cmd: Option<String>,
    blackbox_cmd: Option<String>,
    bug_id: Option<String>,
    root_cause_layer: Option<String>,
    source_chip: Option<String>,
    target_chips: Vec<String>,
    reason: Option<String>,
    parity_cmd: Option<String>,
    divergence_cmd: Option<String>,
    target_files: Vec<PathBuf>,
    files: Option<Vec<String>>,
    staged: bool,
    range: Option<String>,
    commit_msg: Option<String>,
    commit_msg_file: Option<PathBuf>,
    require_registry: bool,
    enforce_reuse: bool,
    enforce_zero_branch: bool,
}

fn take_multi_args(args: &mut Peekable<IntoIter<String>>) -> Vec<String> {
    let mut list = Vec::new();
    while args.peek().is_some_and(|s| !s.starts_with('-')) {
        if let Some(item) = args.next() {
            list.push(item);
        }
    }
    list
}

fn apply_string_flag(
    o: &mut GateArgs,
    arg: &str,
    args: &mut Peekable<IntoIter<String>>,
) -> Result<bool, String> {
    let req = |a: &mut Peekable<IntoIter<String>>, flag: &str| {
        a.next().ok_or_else(|| format!("MISSING_ARG: {flag}"))
    };
    match arg {
        "--root" => o.root = PathBuf::from(req(args, arg)?),
        "--receipt" => o.receipt = Some(PathBuf::from(req(args, arg)?)),
        "--whitebox-cmd" => o.whitebox_cmd = Some(req(args, arg)?),
        "--blackbox-cmd" => o.blackbox_cmd = Some(req(args, arg)?),
        "--bug-id" => o.bug_id = Some(req(args, arg)?),
        "--root-cause-layer" => o.root_cause_layer = Some(req(args, arg)?),
        "--source-chip" => o.source_chip = Some(req(args, arg)?),
        "--reason" => o.reason = Some(req(args, arg)?),
        "--parity-cmd" => o.parity_cmd = Some(req(args, arg)?),
        "--divergence-cmd" => o.divergence_cmd = Some(req(args, arg)?),
        "--range" => o.range = Some(req(args, arg)?),
        "--commit-msg" => o.commit_msg = Some(req(args, arg)?),
        "--commit-msg-file" => o.commit_msg_file = Some(PathBuf::from(req(args, arg)?)),
        _ => return Ok(false),
    }
    Ok(true)
}

fn apply_other_flag(
    o: &mut GateArgs,
    arg: &str,
    args: &mut Peekable<IntoIter<String>>,
) -> Result<(), String> {
    match arg {
        "--staged" => o.staged = true,
        "--target-file" => {
            let raw = args.next().ok_or("MISSING_ARG: --target-file")?;
            let p = raw.split_once('=').map_or(raw.as_str(), |(_, rhs)| rhs);
            o.target_files.push(PathBuf::from(p));
        }
        "--target-chips" => o.target_chips.extend(take_multi_args(args)),
        "--files" => o.files = Some(take_multi_args(args)),
        "--require-registry" => o.require_registry = true,
        "--enforce-reuse" => o.enforce_reuse = true,
        "--enforce-zero-branch" => o.enforce_zero_branch = true,
        "--run-live" => {}
        other => return Err(format!("GATE_UNKNOWN_FLAG: {other}")),
    }
    Ok(())
}

fn parse_opts(args: &mut Peekable<IntoIter<String>>) -> Result<GateArgs, String> {
    let mut o = GateArgs {
        root: PathBuf::from("."),
        ..Default::default()
    };
    while let Some(arg) = args.next() {
        if !apply_string_flag(&mut o, &arg, args)? {
            apply_other_flag(&mut o, &arg, args)?;
        }
    }
    Ok(o)
}
