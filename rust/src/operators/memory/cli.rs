//! CLI command router and argument parsers for `project-memory` / `appsdk memory`.

use super::cli_parsers::{
    parse_entry, parse_get, parse_promote, parse_query, parse_reentry, parse_review,
};
use super::details::import_details;
pub(super) use super::ops_verify::compact;
use super::ops_verify::verify;
pub(super) use super::ops_write::{import_new_l3, write_entries, write_entry};
use super::{fail, governance, migration, output, sync_index, sync_index_rebuild_only};
use pipeline_runtime::ontology::{Chip, Effect, StaticChain};
use serde_json::{json, Value};
use std::ops::ControlFlow::{self, Break, Continue};
use std::path::PathBuf;

pub(super) type Action = Box<dyn FnOnce() -> Value>;
type Parser = fn(Vec<String>) -> Action;
type Rule = (&'static str, Parser);
type Rules = &'static [Rule];

// @table:protocols id=memory.commands hit=unique
const COMMANDS: Rules = &[
    ("entry", parse_entry),
    ("query", parse_query),
    ("get", parse_get),
    ("review", parse_review),
    ("promote", parse_promote),
    ("migrate", parse_migrate),
    ("import", parse_import),
    ("reentry", parse_reentry),
    ("resume", parse_reentry),
    ("index", parse_index),
    ("export", parse_index),
    ("compact", parse_compact),
    ("verify", parse_verify),
    ("help", parse_help),
    ("--help", parse_help),
    ("-h", parse_help),
];
const USAGE: &str = "select entry, query, get, review, promote, migrate, import, reentry, index, export, compact, or verify";

enum State {
    Request(Vec<String>),
    Selected(Parser, Vec<String>),
    Prepared(Action),
}
type StepResult = Result<ControlFlow<Value, State>, String>;
const BAD_ORDER: &str = "MEMORY_INVALID_STEP_ORDER";

fn select(rules: &Rules, state: State) -> StepResult {
    let State::Request(mut args) = state else {
        return Err(BAD_ORDER.into());
    };
    let command = args.first().ok_or("MEMORY_USAGE")?;
    let (key, parser) = table_engine::find_rule(rules, |(key, _)| *key == command)?
        .ok_or("MEMORY_COMMAND_UNKNOWN")?;
    crate::skeleton::command_invocation::begin(format!("memory.{key}"));
    args.remove(0);
    Ok(Continue(State::Selected(*parser, args)))
}

fn prepare(_: &Rules, state: State) -> StepResult {
    let State::Selected(parser, args) = state else {
        return Err(BAD_ORDER.into());
    };
    Ok(Continue(State::Prepared(parser(args))))
}

fn execute(_: &Rules, state: State) -> StepResult {
    let State::Prepared(action) = state else {
        return Err(BAD_ORDER.into());
    };
    Ok(Break(action()))
}

#[appsdk_chip_compiler::compile_chips]
fn pipeline() -> StaticChain<Rules, State, Value, 3> {
    StaticChain::bind_chips(
        "memory",
        "request",
        "receipt",
        [
            Chip::new(
                "select_command",
                "request",
                "selected",
                Effect::Pure,
                select,
            ),
            Chip::new(
                "parse_arguments",
                "selected",
                "prepared",
                Effect::Read,
                prepare,
            ),
            Chip::new(
                "execute_command",
                "prepared",
                "receipt",
                Effect::External,
                execute,
            ),
        ],
    )
}

#[allow(dead_code)]
pub(crate) fn graph() -> pipeline_runtime::ontology::Inspection {
    pipeline().inspect()
}

pub fn run(args: &mut impl Iterator<Item = String>) {
    governance::bind().unwrap_or_else(|e| fail(e, "check the Memory binding"));
    let receipt = pipeline()
        .run(&COMMANDS, State::Request(args.collect()))
        .unwrap_or_else(|error| fail(&error, USAGE));
    output(&receipt);
}

pub(super) fn parse_root(args: &mut Vec<String>) -> PathBuf {
    let root = if args.first().is_some_and(|arg| !arg.starts_with('-')) {
        PathBuf::from(args.remove(0))
    } else {
        PathBuf::from(".")
    };
    crate::skeleton::command_invocation::project(&root);
    root
}

fn parse_migrate(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    if !values.is_empty() {
        fail("MEMORY_USAGE", "use project-memory migrate [project]");
    }
    Box::new(move || migration(&root))
}

fn parse_import(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    let mut global = false;
    for value in &values {
        if value == "--global" {
            global = true;
        } else {
            fail(
                "MEMORY_USAGE",
                "use project-memory import [project] [--global]",
            );
        }
    }
    Box::new(move || import_details(&root, global))
}

fn parse_index(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    let rebuild_only = values.iter().any(|v| v == "--rebuild-only");
    let global = values.iter().any(|v| v == "--global");
    if !values.is_empty()
        && !(rebuild_only
            && values
                .iter()
                .all(|v| v == "--rebuild-only" || v == "--global"))
    {
        fail(
            "MEMORY_USAGE",
            "use project-memory index|export [project] [--global] [--rebuild-only]",
        );
    }
    Box::new(move || {
        if rebuild_only {
            let value = sync_index_rebuild_only(&root, global)
                .unwrap_or_else(|e| governance::emit_error(e));
            let scope = if global { "global" } else { "project" };
            json!({(scope): value})
        } else {
            json!({"project": sync_index(&root, false), "global": sync_index(&root, true)})
        }
    })
}

fn parse_compact(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    if !values.is_empty() {
        fail("MEMORY_USAGE", "use project-memory compact [project]");
    }
    Box::new(move || compact(&root))
}

fn parse_verify(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    if !values.is_empty() {
        fail("MEMORY_USAGE", "use project-memory verify [project]");
    }
    Box::new(move || verify(&root))
}

fn parse_help(_: Vec<String>) -> Action {
    Box::new(
        || json!({"commands":["entry","query","get","review","promote","migrate","import","reentry","index","export","compact","verify"],"query_order":["level 1 titles","exact ID","category/tag","declared relations/graph","lesson references","FTS5/tag","RAG candidates","importance","updated_at"],"query_hint":"project-memory query --tag <tag> [text] [project]; open detail_path directly; use export to render legacy/raw entries as Markdown; use import after intentionally editing an exported detail"}),
    )
}

#[cfg(test)]
#[test]
fn memory_route_controls_execution_and_rejects_conflicts() {
    let request = || State::Request(vec!["entry".into()]);
    let rules: &[Rule] = &[("entry", parse_help)];
    assert!(pipeline().run(&rules, request()).unwrap()["commands"].is_array());
    let conflict: &[Rule] = &[("entry", parse_entry), ("entry", parse_help)];
    assert_eq!(
        pipeline().run(&conflict, request()).unwrap_err(),
        "TABLE_RULE_AMBIGUOUS"
    );
}
