mod ledger;
mod tables;
#[cfg(test)]
mod tests;

use crate::skeleton::{assert_project_root_safe, fail, project_root_or_cwd, resolve_input_path};
use ledger::{
    bind_project, cancel_request, decide_change, ledger_state, ledger_write, lock_ledger,
    read_ledger, validate_ledger, Change, LedgerState,
};
pub(super) use ledger::{graph, verified_version};
use serde_json::Value;
use std::fs::{self, File};
use std::ops::ControlFlow::{self, Break, Continue};
use std::path::Path;
use tables::{parse_request, Request};

/// Session-authorized user requirement lock.
///
/// Single owner for reading, validating and committing `.appsdk/requirements.json`.
/// The session authorization text is the normative basis; this module only checks
/// the current contract shape, versions, atomic commit and consumption binding.
const REQ_USAGE: &str = "USAGE: appsdk requirements <show|history|apply|verify> [project]";
const REQ_APPLY_USAGE: &str = "USAGE: appsdk requirements apply [project] --input <json>";

type ReqAction = fn(&Path, &mut crate::config::Args);

const REQ_ACTIONS: &[(&str, ReqAction)] = &[
    ("show", run_show_action),
    ("history", run_history_action),
    ("verify", run_verify_action),
    ("apply", run_apply_action),
];

fn ensure_no_extra_args(args: &mut crate::config::Args) {
    if args.next().is_some() {
        fail(REQ_USAGE)
    }
}

fn run_show_action(root: &Path, args: &mut crate::config::Args) {
    ensure_no_extra_args(args);
    requirements_show(root);
}

fn run_history_action(root: &Path, args: &mut crate::config::Args) {
    ensure_no_extra_args(args);
    requirements_history(root);
}

fn run_verify_action(root: &Path, args: &mut crate::config::Args) {
    ensure_no_extra_args(args);
    requirements_verify(root);
}

fn run_apply_action(root: &Path, args: &mut crate::config::Args) {
    if args.next().as_deref() != Some("--input") || args.len() != 1 {
        fail(REQ_APPLY_USAGE)
    }
    requirements_apply(root, &args.next().unwrap());
}

pub(crate) fn requirements_cli(args: &mut std::iter::Peekable<std::vec::IntoIter<String>>) {
    if args
        .peek()
        .is_some_and(|value| matches!(value.as_str(), "help" | "--help" | "-h"))
    {
        print_requirements_usage();
        return;
    }
    let key = args.next().unwrap_or_else(|| {
        print_requirements_usage();
        fail(REQ_USAGE)
    });
    let (_, run) = table_engine::find_rule(REQ_ACTIONS, |row| row.0 == key)
        .unwrap_or_else(|e| fail(e))
        .unwrap_or_else(|| {
            print_requirements_usage();
            fail(format!("UNKNOWN_REQUIREMENTS_COMMAND:{key}"))
        });
    let root = project_root_or_cwd(args);
    crate::skeleton::command_invocation::begin(format!("requirements.{key}"));
    crate::skeleton::command_invocation::project(&root);
    run(&root, args);
}

fn print_requirements_usage() {
    println!("Usage: appsdk requirements <show|history|apply|verify> [project]");
    println!("       appsdk requirements apply [project] --input <json>");
}

fn print_ledger_summary(root: &Path, include_requirements: bool) {
    let output = match ledger_state(root) {
        Some((ledger, state)) => {
            let mut obj = serde_json::json!({
                "status": "locked",
                "version": ledger.get("version").and_then(Value::as_u64).unwrap_or(0),
            });
            if include_requirements {
                obj["requirements"] = serde_json::json!(state.current());
            }
            obj
        }
        None => {
            let mut obj = serde_json::json!({
                "status": "not_established",
                "version": 0,
            });
            if include_requirements {
                obj["requirements"] = serde_json::json!([]);
            }
            obj
        }
    };
    print_requirements_value(&output);
}

fn requirements_show(root: &Path) {
    print_ledger_summary(root, true);
}

fn requirements_history(root: &Path) {
    let output = match ledger_state(root) {
        Some((ledger, _)) => ledger,
        None => serde_json::json!({
            "status": "not_established",
            "version": 0,
            "changes": [],
        }),
    };
    print_requirements_value(&output);
}

fn requirements_verify(root: &Path) {
    print_ledger_summary(root, false);
}

fn print_requirements_value(value: &Value) {
    println!(
        "{}",
        serde_json::to_string_pretty(value).unwrap_or_else(|_| fail("REQUIREMENTS_OUTPUT_FAILED"))
    );
}

fn requirements_apply(root: &Path, input_path: &str) {
    assert_project_root_safe(root);
    let input_file = resolve_input_path(root, input_path);
    let value: Value = serde_json::from_str(
        &fs::read_to_string(input_file).unwrap_or_else(|_| fail("PRODUCER_INPUT_READ_FAILED")),
    )
    .unwrap_or_else(|_| fail("INVALID_PRODUCER_INPUT"));
    if !value.is_object() {
        fail("INVALID_PRODUCER_INPUT");
    }
    let context = ApplyContext {
        root,
        value: &value,
    };
    let pipeline = ApplyContext::pipeline().unwrap_or_else(|error| fail(error));
    let outcome = pipeline.run(&context, ApplyState::Input);
    print_requirements_value(&outcome.unwrap_or_else(|error| fail(error)));
}

pub(super) struct ApplyContext<'a> {
    root: &'a Path,
    value: &'a Value,
}

enum ApplyState<'a> {
    Input,
    Loaded(Value, LedgerState),
    Admitted(Request<'a>, Value, LedgerState),
    Pending(Candidate<'a>),
    Locked(Candidate<'a>, File),
    Approved(CommitPermit),
}

struct Candidate<'a> {
    request: Request<'a>,
    ledger: Value,
    change: Value,
}

struct CommitPermit {
    ledger: Value,
    change: Value,
    _lock: File,
}

type ApplyResult<'a> = Result<ControlFlow<Value, ApplyState<'a>>, String>;
const INVALID_STEP_ORDER: &str = "REQUIREMENTS_INVALID_STEP_ORDER";

fn load_request<'a>(context: &ApplyContext<'a>, state: ApplyState<'a>) -> ApplyResult<'a> {
    let ApplyState::Input = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    let ledger = read_ledger(context.root)?;
    let state = ledger
        .as_ref()
        .map(validate_ledger)
        .transpose()?
        .unwrap_or_default();
    let ledger = bind_project(context.root, context.value, ledger)?;
    Ok(Continue(ApplyState::Loaded(ledger, state)))
}

fn admit_request<'a>(context: &ApplyContext<'a>, state: ApplyState<'a>) -> ApplyResult<'a> {
    let ApplyState::Loaded(ledger, state) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    let request = parse_request(context.value, tables::request_fields()?)?;
    Ok(Continue(ApplyState::Admitted(request, ledger, state)))
}

fn decide_request<'a>(_: &ApplyContext<'a>, state: ApplyState<'a>) -> ApplyResult<'a> {
    let ApplyState::Admitted(request, ledger, state) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    match request.decide(&state)? {
        Change::Receipt(receipt) => Ok(Break(receipt)),
        Change::Commit(change) => Ok(Continue(ApplyState::Pending(Candidate {
            request,
            ledger,
            change,
        }))),
    }
}

fn lock_candidate<'a>(context: &ApplyContext<'a>, state: ApplyState<'a>) -> ApplyResult<'a> {
    let ApplyState::Pending(candidate) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    Ok(Continue(ApplyState::Locked(
        candidate,
        lock_ledger(context.root)?,
    )))
}

fn recheck_candidate<'a>(context: &ApplyContext<'a>, state: ApplyState<'a>) -> ApplyResult<'a> {
    let ApplyState::Locked(candidate, lock) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    let (ledger, change) = check_current_snapshot(context.root, candidate)?;
    match change {
        Change::Receipt(receipt) => Ok(Break(receipt)),
        Change::Commit(change) => Ok(Continue(ApplyState::Approved(CommitPermit {
            ledger,
            change,
            _lock: lock,
        }))),
    }
}

fn check_current_snapshot(
    root: &Path,
    candidate: Candidate<'_>,
) -> Result<(Value, Change), String> {
    let current = read_ledger(root)?;
    if current.as_ref() == Some(&candidate.ledger) {
        let ledger = bind_project(root, candidate.request.value, current)?;
        return Ok((ledger, Change::Commit(candidate.change)));
    }
    let state = current
        .as_ref()
        .map(validate_ledger)
        .transpose()?
        .unwrap_or_default();
    let ledger = bind_project(root, candidate.request.value, current)?;
    let change = candidate.request.decide(&state)?;
    Ok((ledger, change))
}

fn commit_change<'a>(context: &ApplyContext<'a>, state: ApplyState<'a>) -> ApplyResult<'a> {
    let ApplyState::Approved(permit) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    Ok(Break(ledger_write(context.root, permit)?))
}
