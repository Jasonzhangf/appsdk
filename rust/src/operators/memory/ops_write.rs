//! Mutation, review, promotion, compaction, verification, and reentry ops for project-memory.

use super::details::detail_display_path;
use super::policy::is_rule_value;
use super::{
    assert_id, assert_memory_dir, category, collab_home_dir, collab_home_display, digest,
    effective_entries_for_scope, entry_id, entry_text, fail, governance, memory_level,
    read_selected_details, review_status, MemoryError,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use super::tags;

fn generated_id(value: &Value) -> String {
    let title = value.get("title").and_then(Value::as_str).unwrap_or("");
    let content = entry_text(value);
    let seed = format!("{title}\0{content}\0{}", tags(value).join("\0"));
    format!("memory-{}", &digest(&seed)[7..23])
}

fn ensure_entry_id(mut value: Value) -> Value {
    if value.get("id").and_then(Value::as_str).is_none() {
        value["id"] = Value::String(generated_id(&value));
    }
    value
}

fn with_entry_receipt(mut result: Value, value: &Value, global: bool) -> Value {
    let level = result
        .get("memory_level")
        .and_then(Value::as_i64)
        .unwrap_or_else(|| memory_level(value));
    result["write_mode"] = json!("one_shot");
    result["memory_level"] = json!(level);
    if result.get("review_status").is_none() {
        result["review_status"] = json!(review_status(value));
    }
    if result.get("detail_path").is_none() {
        result["detail_path"] = json!(detail_display_path(global, &entry_id(value), level));
    }
    result
}

fn write_entry_with_review(
    root: &Path,
    global: bool,
    value: Value,
    reviewed: Option<(i64, Vec<String>)>,
) -> Value {
    let review = reviewed.map(|(level, evidence)| governance::ReviewRequest {
        status: "reviewed".into(),
        level,
        evidence,
    });
    match governance::submit_change(root, global, ensure_entry_id(value), review, false, false) {
        Ok(result) => result,
        Err(error) => governance::emit_error(error),
    }
}

fn review_from_value(value: &Value) -> Option<governance::ReviewRequest> {
    let review = value.get("memory_review")?;
    let status = review.get("status").and_then(Value::as_str)?;
    let level = review.get("level").and_then(Value::as_i64)?;
    let evidence = review
        .get("evidence")
        .and_then(Value::as_array)
        .map(|vs| {
            vs.iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Some(governance::ReviewRequest {
        status: status.to_string(),
        level,
        evidence,
    })
}

pub(super) fn write_entry(root: &Path, global: bool, value: Value) -> Value {
    let review = review_from_value(&value);
    let value = ensure_entry_id(value);
    match governance::submit_change(root, global, value.clone(), review, true, false) {
        Ok(result) => with_entry_receipt(result, &value, global),
        Err(error) => governance::emit_error(error),
    }
}

pub(super) fn write_entries(
    root: &Path,
    global: bool,
    entries: Vec<Value>,
) -> Result<Value, MemoryError> {
    let changes = entries
        .into_iter()
        .map(|value| {
            let review = review_from_value(&value);
            governance::MemoryChange {
                allow_approval: true,
                force_rule: false,
                patch: ensure_entry_id(value),
                review,
            }
        })
        .collect();
    governance::submit_batch(root, global, changes)
}

fn validate_l3_entry(entry: &Value) {
    assert_id(&entry_id(entry));
    if entry.get("category").is_some_and(|v| !v.is_string()) {
        fail(
            "MEMORY_DETAIL_INVALID",
            "detail metadata category must be a string",
        );
    }
    category(
        entry
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or("knowledge"),
    );
}

fn to_l3_change(entry: Value) -> governance::MemoryChange {
    let mut entry = ensure_entry_id(entry);
    entry["memory_level"] = json!(3);
    entry["review_status"] = json!("unreviewed");
    entry["review_evidence"] = json!([]);
    entry.as_object_mut().unwrap().remove("memory_review");
    governance::MemoryChange {
        allow_approval: false,
        force_rule: false,
        patch: entry,
        review: None,
    }
}

pub(super) fn import_new_l3(root: &Path, global: bool) -> bool {
    assert_memory_dir(root);
    let existing: BTreeSet<_> = effective_entries_for_scope(root, global)
        .iter()
        .map(entry_id)
        .collect();
    let entries: Vec<_> = read_selected_details(root, global, true)
        .into_iter()
        .filter(|entry| !existing.contains(&entry_id(entry)))
        .collect();
    for entry in &entries {
        validate_l3_entry(entry);
    }
    if entries.is_empty() {
        return false;
    }
    let changes: Vec<_> = entries.into_iter().map(to_l3_change).collect();
    match governance::submit_batch(root, global, changes) {
        Ok(result) => result.get("committed") == Some(&Value::Bool(true)),
        Err(error) => governance::emit_error(error),
    }
}

fn changed_prefix(result: &Value) -> Vec<Value> {
    result
        .get("updates")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| vec![result.clone()])
}

fn review_changes(updates: Vec<Value>) -> Vec<governance::MemoryChange> {
    updates
        .into_iter()
        .map(|value| {
            let review = value.get("memory_review").and_then(|review| {
                let level = review.get("level").and_then(Value::as_i64)?;
                let evidence = review
                    .get("evidence")
                    .and_then(Value::as_array)?
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect::<Vec<_>>();
                Some(governance::ReviewRequest {
                    status: "reviewed".into(),
                    level,
                    evidence,
                })
            });
            governance::MemoryChange {
                allow_approval: false,
                force_rule: false,
                patch: value,
                review,
            }
        })
        .collect()
}

fn parse_note_review(note: &Value, memory: &Value) -> Option<Value> {
    let rv = note
        .get("memory_review")
        .or_else(|| memory.get("memory_review"))?;
    let status = rv.get("status").and_then(Value::as_str);
    let level = rv.get("level").and_then(Value::as_i64);
    let evidence: Vec<_> = rv
        .get("evidence")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(ToOwned::to_owned)
        .collect();
    (status == Some("reviewed") && matches!(level, Some(1 | 2)) && !evidence.is_empty())
        .then(|| json!({"status":"reviewed","level":level,"evidence":evidence}))
}

fn parse_review_note(run_id: &str, index: usize, line: &str) -> Option<Value> {
    let note: Value = serde_json::from_str(line)
        .unwrap_or_else(|_| fail("MEMORY_RUN_INVALID", "repair the run notes JSONL"));
    let memory = note.get("memory").or_else(|| note.get("memory_update"))?;
    let mut value = memory.clone();
    let cat = value
        .get("category")
        .and_then(Value::as_str)
        .or_else(|| note.get("category").and_then(Value::as_str))
        .unwrap_or("lesson");
    category(cat);
    value["category"] = Value::String(cat.to_string());
    if value.get("id").is_none() {
        value["id"] = Value::String(format!("{run_id}-{}", index + 1));
    }
    if value.get("source_refs").is_none() {
        value["source_refs"] = json!([format!(
            "{}/runs/{run_id}/notes.jsonl#{}",
            collab_home_display(),
            index + 1
        )]);
    }
    if let Some(rv) = parse_note_review(&note, memory) {
        value["memory_review"] = rv;
    }
    Some(value)
}

pub(super) fn review(root: &Path, run_id: &str) -> Value {
    assert_id(run_id);
    let path = collab_home_dir()
        .join("runs")
        .join(run_id)
        .join("notes.jsonl");
    if !path.is_file() {
        fail(
            "MEMORY_RUN_NOT_FOUND",
            "provide a completed run ID with notes.jsonl",
        );
    }
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|_| fail("MEMORY_RUN_INVALID", "repair the run notes"));
    let updates: Vec<_> = text
        .lines()
        .enumerate()
        .filter_map(|(i, line)| parse_review_note(run_id, i, line))
        .collect();
    if updates.is_empty() {
        return json!({"status":"no_update","run_id":run_id,"checked":true,"reason":"no explicit memory candidates in run notes","index_updated":false});
    }
    let result = match governance::submit_batch(root, false, review_changes(updates)) {
        Ok(r) => r,
        Err(e) => governance::emit_error(e),
    };
    json!({"status":"multiple_updates","run_id":run_id,"checked":true,"review_recorded":true,"promotion_applied":false,"reason":"user_approval_required","updates":changed_prefix(&result),"index_updated":true})
}

pub(super) fn read_json_object(path: &str, code: &str, next: &str) -> Value {
    let text = fs::read_to_string(path).unwrap_or_else(|_| fail(code, next));
    let value: Value = serde_json::from_str(&text).unwrap_or_else(|_| fail(code, next));
    if value.is_object() {
        value
    } else {
        fail(code, next)
    }
}

pub(super) fn promote_with_approval(
    root: &Path,
    global: bool,
    id: &str,
    level: i64,
    evidence: Vec<String>,
    approval: Option<Value>,
) -> Value {
    assert_id(id);
    if !matches!(level, 1 | 2) || evidence.is_empty() {
        fail(
            "MEMORY_REVIEW_INVALID",
            "use level 1 or 2 with at least one review evidence reference",
        );
    }
    let current = effective_entries_for_scope(root, global)
        .into_iter()
        .find(|entry| entry_id(entry) == id)
        .unwrap_or_else(|| {
            fail(
                "MEMORY_ENTRY_NOT_FOUND",
                "query or create the memory before promotion",
            )
        });
    if !is_rule_value(&current) {
        let next = json!({"id":id,"category":current.get("category").cloned().unwrap_or_else(|| json!("knowledge")),"memory_review":{"status":"reviewed","level":level,"evidence":evidence}});
        return json!({"status":"reviewed","id":id,"level":level,"result":write_entry_with_review(root, global, next, Some((level, evidence)))});
    }
    let mut patch =
        json!({"id":id,"memory_review":{"status":"reviewed","level":level,"evidence":evidence}});
    if let Some(a) = approval {
        patch["rule_control"] = json!({"approval": a});
    }
    let result = match governance::submit_change(
        root,
        global,
        patch,
        Some(governance::ReviewRequest {
            status: "reviewed".into(),
            level,
            evidence,
        }),
        true,
        true,
    ) {
        Ok(r) => r,
        Err(e) => governance::emit_error(e),
    };
    json!({"status":"reviewed","id":id,"level":level,"result":result})
}
