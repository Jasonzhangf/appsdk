//! Entry, query, lookup, review, and promote CLI argument parsers for project-memory.

use super::cli::{parse_root, Action};
use super::fail;
use super::ops_query::{get, query};
use super::ops_verify::reentry;
use super::ops_write::{promote_with_approval, read_json_object, review, write_entry};
use serde_json::{json, Value};
use std::path::PathBuf;

fn require_flag_value(values: &[String], index: usize, next: &str) -> String {
    values
        .get(index + 1)
        .cloned()
        .unwrap_or_else(|| fail("MEMORY_USAGE", next))
}

fn insert_entry_flag(value: &mut serde_json::Map<String, Value>, option: &str, arg: String) {
    let key = option.trim_start_matches('-');
    match key {
        "tag" => {
            let arr = value
                .entry("tags")
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .unwrap_or_else(|| fail("MEMORY_ENTRY_INVALID", "tags must be a JSON array"));
            arr.push(Value::String(arg));
        }
        "text" | "content" => {
            value.insert("content".into(), Value::String(arg));
        }
        "importance" => {
            value.insert(
                key.into(),
                Value::Number(arg.parse::<i64>().unwrap_or(0).into()),
            );
        }
        _ => {
            value.insert(key.into(), Value::String(arg));
        }
    }
}

fn apply_entry_option(
    values: &[String],
    index: usize,
    global: &mut bool,
    input: &mut Option<String>,
    value: &mut serde_json::Map<String, Value>,
) -> usize {
    let option = values[index].as_str();
    match option {
        "--global" => {
            *global = true;
            1
        }
        "--input" => {
            *input = values.get(index + 1).cloned();
            2
        }
        "--id" | "--category" | "--title" | "--text" | "--content" | "--importance" | "--tag" => {
            let arg = require_flag_value(values, index, "provide a value after the entry option");
            insert_entry_flag(value, option, arg);
            2
        }
        _ => fail(
            "MEMORY_USAGE",
            "use --id --category --title --text --tag [--global] or --input <entry.json>",
        ),
    }
}

pub(super) fn parse_entry(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    let mut value = serde_json::Map::new();
    let (mut global, mut input, mut index) = (false, None, 0);
    while index < values.len() {
        index += apply_entry_option(&values, index, &mut global, &mut input, &mut value);
    }
    if input.is_some() && !value.is_empty() {
        fail(
            "MEMORY_USAGE",
            "use either entry flags or --input, not both",
        );
    }
    let entry = if let Some(input) = input {
        read_json_object(
            &input,
            "MEMORY_ENTRY_INVALID",
            "provide a structured JSON entry object",
        )
    } else {
        Value::Object(value)
    };
    Box::new(move || write_entry(&root, global, entry))
}

pub(super) fn parse_query(values: Vec<String>) -> Action {
    let mut text_parts = Vec::new();
    let mut wanted_tags = Vec::new();
    let mut query_root = None;
    let mut index = 0;
    while index < values.len() {
        if values[index] == "--tag" {
            wanted_tags.push(require_flag_value(
                &values,
                index,
                "provide a value after --tag",
            ));
            index += 2;
        } else if !values[index].starts_with('-') {
            if text_parts.is_empty() {
                text_parts.push(values[index].clone());
            } else if query_root.is_none() {
                query_root = Some(PathBuf::from(&values[index]));
            } else {
                fail("MEMORY_USAGE", "use query [text] [--tag <tag>] [project]");
            }
            index += 1;
        } else {
            fail("MEMORY_USAGE", "use query [text] [--tag <tag>] [project]");
        }
    }
    if (text_parts.is_empty() || text_parts[0].trim().is_empty()) && wanted_tags.is_empty() {
        fail("MEMORY_QUERY_EMPTY", "provide text or at least one --tag");
    }
    let text = text_parts.first().cloned().unwrap_or_default();
    let root = query_root.unwrap_or_else(|| PathBuf::from("."));
    crate::skeleton::command_invocation::project(&root);
    Box::new(move || query(&root, &text, &wanted_tags))
}

pub(super) fn parse_get(values: Vec<String>) -> Action {
    let id = values
        .first()
        .cloned()
        .unwrap_or_else(|| fail("MEMORY_USAGE", "provide a memory ID"));
    let query_root = values
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    if values.len() > 2 {
        fail(
            "MEMORY_USAGE",
            "use project-memory get <memory-id> [project]",
        );
    }
    crate::skeleton::command_invocation::project(&query_root);
    Box::new(move || get(&query_root, &id))
}

pub(super) fn parse_review(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    let mut run_id = None;
    let mut index = 0;
    while index < values.len() {
        if values[index] == "--run" {
            run_id = Some(require_flag_value(&values, index, "provide --run <run-id>"));
            index += 2;
        } else {
            fail("MEMORY_USAGE", "use --run <run-id>");
        }
    }
    let run_id = run_id.unwrap_or_else(|| fail("MEMORY_USAGE", "provide --run <run-id>"));
    Box::new(move || review(&root, &run_id))
}

pub(super) fn parse_promote(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    let mut id = None;
    let mut level = None;
    let mut evidence = Vec::new();
    let mut approval = None;
    let mut global = false;
    let mut index = 0;
    while index < values.len() {
        let opt = values[index].as_str();
        match opt {
            "--id" => id = Some(require_flag_value(&values, index, "provide a value after the promote option")),
            "--level" => {
                let arg = require_flag_value(&values, index, "provide a value after the promote option");
                level = Some(arg.parse::<i64>().unwrap_or(0));
            }
            "--evidence" => evidence.push(require_flag_value(&values, index, "provide a value after the promote option")),
            "--approval" => approval = Some(require_flag_value(&values, index, "provide a value after the promote option")),
            "--global" => {
                global = true;
                index += 1;
                continue;
            }
            _ => fail(
                "MEMORY_USAGE",
                "use promote --id <id> --level <1|2> --evidence <ref> [--approval <file>] [--global]",
            ),
        }
        index += 2;
    }
    let approval = approval.map(|p| {
        read_json_object(
            &p,
            "MEMORY_APPROVAL_INVALID",
            "provide a structured approval JSON object",
        )
    });
    let id = id.unwrap_or_else(|| fail("MEMORY_USAGE", "provide --id"));
    Box::new(move || {
        promote_with_approval(&root, global, &id, level.unwrap_or(0), evidence, approval)
    })
}

pub(super) fn parse_reentry(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    let mut run_id = None;
    let mut explicit_root = None;
    let mut index = 0;
    while index < values.len() {
        if values[index] == "--run" {
            run_id = Some(require_flag_value(&values, index, "provide --run <run-id>"));
            index += 2;
        } else if !values[index].starts_with('-') && explicit_root.is_none() {
            explicit_root = Some(PathBuf::from(&values[index]));
            index += 1;
        } else {
            fail("MEMORY_USAGE", "use reentry [project] --run <run-id>");
        }
    }
    let run_id = run_id.unwrap_or_else(|| fail("MEMORY_USAGE", "provide --run <run-id>"));
    let root = explicit_root.unwrap_or(root);
    crate::skeleton::command_invocation::project(&root);
    Box::new(move || reentry(&root, &run_id))
}
