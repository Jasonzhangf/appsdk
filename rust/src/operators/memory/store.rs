//! JSONL source reader, monotonic merge, and source-digest computation for project-memory.

use super::{
    assert_id, assert_memory_dir, category, category_file, digest, entry_id, fail, scope_dir,
    MemoryError, CATEGORIES,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub(super) fn read_entries(root: &Path, cat: &str) -> Vec<Value> {
    assert_memory_dir(root);
    let path = category_file(root, cat);
    if fs::symlink_metadata(&path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
    {
        fail(
            "MEMORY_SOURCE_SYMLINK",
            "replace the memory source with a project-owned regular file",
        );
    }
    if !path.is_file() {
        return Vec::new();
    }
    fs::read_to_string(path)
        .unwrap_or_else(|_| fail("MEMORY_SOURCE_INVALID", "repair the memory JSONL source"))
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str(line)
                .unwrap_or_else(|_| fail("MEMORY_SOURCE_INVALID", "repair the memory JSONL source"))
        })
        .collect()
}

pub(super) fn all_entries(root: &Path) -> Vec<Value> {
    CATEGORIES
        .iter()
        .flat_map(|cat| read_entries(root, cat))
        .collect()
}

pub(super) fn all_global_entries() -> Vec<Value> {
    let root = scope_dir(Path::new("."), true);
    CATEGORIES
        .iter()
        .flat_map(|cat| {
            let path = root.join(format!("{cat}.jsonl"));
            if !path.is_file() {
                return Vec::new();
            }
            fs::read_to_string(path)
                .unwrap_or_else(|_| {
                    fail(
                        "MEMORY_SOURCE_INVALID",
                        "repair the global memory JSONL source",
                    )
                })
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| {
                    serde_json::from_str(line).unwrap_or_else(|_| {
                        fail(
                            "MEMORY_SOURCE_INVALID",
                            "repair the global memory JSONL source",
                        )
                    })
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn union_array(previous: Option<&Value>, current: Option<&Value>) -> Option<Value> {
    let mut values = Vec::new();
    for source in [previous, current] {
        if let Some(array) = source.and_then(Value::as_array) {
            for value in array {
                if !values.iter().any(|existing| existing == value) {
                    values.push(value.clone());
                }
            }
        }
    }
    (!values.is_empty()).then_some(Value::Array(values))
}

fn check_or_insert_category(categories: &mut BTreeMap<String, String>, id: &str, value: &Value) {
    let current_category = category(
        value
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or("knowledge"),
    )
    .to_string();
    if let Some(previous_category) = categories.get(id) {
        if previous_category != &current_category {
            fail(
                "MEMORY_CATEGORY_CHANGE",
                "keep one category per memory ID or create a new ID",
            );
        }
    } else {
        categories.insert(id.to_string(), current_category);
    }
}

fn merge_entry_values(previous: &Value, value: Value) -> Value {
    let mut merged = value.clone();
    for field in [
        "tags",
        "source_refs",
        "related_ids",
        "relations",
        "semantic_relations",
    ] {
        if let Some(union) = union_array(previous.get(field), value.get(field)) {
            merged[field] = union;
        }
    }
    for field in [
        "title",
        "created_at",
        "updated_at",
        "memory_level",
        "review_status",
        "review_evidence",
        "detail_path",
    ] {
        if merged.get(field).is_none() {
            if let Some(prev_val) = previous.get(field) {
                merged[field] = prev_val.clone();
            }
        }
    }
    merged
}

fn effective_entries(entries: Vec<Value>) -> Vec<Value> {
    let mut effective = BTreeMap::<String, Value>::new();
    let mut categories = BTreeMap::<String, String>::new();
    for value in entries {
        let id = entry_id(&value);
        assert_id(&id);
        check_or_insert_category(&mut categories, &id, &value);
        let next = match effective.get(&id) {
            Some(previous) => merge_entry_values(previous, value),
            None => value,
        };
        effective.insert(id, next);
    }
    effective.into_values().collect()
}

pub(super) fn effective_entries_for_scope(root: &Path, global: bool) -> Vec<Value> {
    effective_entries(if global {
        all_global_entries()
    } else {
        all_entries(root)
    })
}

pub(super) fn source_digest(root: &Path, global: bool) -> String {
    source_digest_result(root, global).unwrap_or_else(|error| fail(&error.code, &error.next))
}

pub(super) fn source_digest_result(root: &Path, global: bool) -> Result<String, MemoryError> {
    let base = scope_dir(root, global);
    let mut source = String::new();
    for cat in CATEGORIES {
        let path = base.join(format!("{cat}.jsonl"));
        if fs::symlink_metadata(&path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            return Err(MemoryError::new(
                "MEMORY_SOURCE_SYMLINK",
                "replace the memory source with a project-owned regular file",
                "replace the memory source with a project-owned regular file",
            ));
        }
        if path.is_file() {
            source.push_str(cat);
            source.push('\0');
            source.push_str(&fs::read_to_string(path).map_err(|e| {
                MemoryError::new(
                    "MEMORY_SOURCE_INVALID",
                    e.to_string(),
                    "repair the memory JSONL source",
                )
            })?);
            source.push('\0');
        }
    }
    Ok(digest(&source))
}
