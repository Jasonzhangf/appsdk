//! Markdown detail file read/write/parse/import helpers for project-memory.

use super::details_parse::parse_detail_text;
use super::policy::{detail_filename, detail_relative_path, markdown_heading};
use super::{
    assert_id, assert_memory_dir, atomic_write_result, category, cli, effective_entries_for_scope,
    entry_id, entry_text, fail, governance, home_dir, memory_dir, memory_level, refs,
    review_status, tags, MemoryError, DETAIL_END_MARKER, DETAIL_MARKER_PREFIX,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn detail_display_path(global: bool, id: &str, level: i64) -> String {
    if global {
        format!("global/{}", detail_relative_path(id, level))
    } else {
        format!("memory/{}", detail_relative_path(id, level))
    }
}

pub(super) fn detail_path(root: &Path, global: bool, id: &str, level: i64) -> PathBuf {
    if global {
        home_dir()
            .join("global")
            .join(detail_relative_path(id, level))
    } else {
        memory_dir(root).join(detail_relative_path(id, level))
    }
}

pub(super) fn write_detail(root: &Path, global: bool, value: &Value) -> Result<(), MemoryError> {
    let id = entry_id(value);
    let level = memory_level(value);
    let metadata = json!({
        "id": id,
        "category": value.get("category").and_then(Value::as_str).unwrap_or("knowledge"),
        "tags": tags(value),
        "source_refs": refs(value),
        "memory_level": memory_level(value),
        "review_status": review_status(value),
        "review_evidence": value.get("review_evidence").cloned().unwrap_or_else(|| json!([])),
        "entry_kind": value.get("entry_kind").cloned().unwrap_or(Value::Null),
        "rule_control": value.get("rule_control").cloned().unwrap_or(Value::Null),
        "importance": value.get("importance").and_then(Value::as_i64).unwrap_or(0),
        "created_at": value.get("created_at").and_then(Value::as_str).unwrap_or(""),
        "updated_at": value.get("updated_at").and_then(Value::as_str).unwrap_or(""),
    });
    let title = value.get("title").and_then(Value::as_str).unwrap_or(&id);
    let content = entry_text(value);
    let mut text = format!(
        "{}{} -->\n\n# {}\n\n",
        DETAIL_MARKER_PREFIX,
        serde_json::to_string(&metadata).unwrap(),
        markdown_heading(title)
    );
    text.push_str(&content);
    if !content.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(DETAIL_END_MARKER);
    text.push('\n');
    atomic_write_result(&detail_path(root, global, &id, level), &text)
        .map_err(|error| MemoryError::new("MEMORY_INDEX_WRITE_FAILED", error.message, error.next))
}

fn detail_directories(root: &Path, global: bool) -> Vec<(Option<i64>, PathBuf)> {
    let base = if global {
        home_dir().join("global")
    } else {
        memory_dir(root)
    };
    let mut directories = vec![(None, base.join("details"))];
    directories.extend((1..=3).map(|level| (Some(level), base.join(format!("L{level}")))));
    directories
}

fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
}

fn parse_detail(path: &Path) -> Value {
    let text = fs::read_to_string(path)
        .unwrap_or_else(|_| fail("MEMORY_DETAIL_INVALID", "repair the Markdown detail file"));
    parse_detail_text(&text)
}

fn insert_canonical_detail(
    canonical: &mut BTreeMap<String, (i64, Value)>,
    expected_levels: &BTreeMap<String, i64>,
    id: String,
    level: i64,
    value: Value,
) {
    if let Some((existing_level, _)) = canonical.get(&id) {
        let expected = expected_levels.get(&id).copied();
        let existing_is_expected = expected == Some(*existing_level);
        let incoming_is_expected = expected == Some(level);
        if existing_is_expected && !incoming_is_expected {
            return;
        }
        if incoming_is_expected && !existing_is_expected {
            canonical.insert(id, (level, value));
            return;
        }
        fail(
            "MEMORY_DETAIL_DUPLICATE_ID",
            "keep one Markdown detail file per memory ID",
        );
    }
    canonical.insert(id, (level, value));
}

fn sorted_markdown_paths(directory: &Path) -> Vec<PathBuf> {
    let mut paths = fs::read_dir(directory)
        .unwrap_or_else(|_| fail("MEMORY_DETAILS_READ_FAILED", "repair memory details"))
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("md"))
        .collect::<Vec<_>>();
    paths.sort();
    paths
}

fn collect_detail_from_path(
    path: &Path,
    level: Option<i64>,
    l3_only: bool,
    expected_levels: &BTreeMap<String, i64>,
    canonical: &mut BTreeMap<String, (i64, Value)>,
    legacy: &mut BTreeMap<String, Value>,
) {
    if is_symlink(path) {
        fail(
            "MEMORY_DETAIL_SYMLINK",
            "replace the detail file with a project-owned regular file",
        );
    }
    let value = parse_detail(path);
    let id = entry_id(&value);
    if l3_only && expected_levels.contains_key(&id) {
        return;
    }
    let filename_matches =
        path.file_stem().and_then(|name| name.to_str()) == Some(detail_filename(&id).as_str());
    if l3_only && !expected_levels.contains_key(&id) && !filename_matches {
        fail(
            "MEMORY_DETAIL_FILENAME_MISMATCH",
            "name a new L3 detail <encoded-metadata-id>.md before importing it",
        );
    }
    if let Some(level) = level {
        insert_canonical_detail(canonical, expected_levels, id, level, value);
    } else if legacy.insert(id, value).is_some() {
        fail(
            "MEMORY_DETAIL_DUPLICATE_ID",
            "keep one Markdown detail file per memory ID",
        );
    }
}

pub(super) fn read_selected_details(root: &Path, global: bool, l3_only: bool) -> Vec<Value> {
    let mut legacy = BTreeMap::new();
    let mut canonical = BTreeMap::new();
    let expected_levels = effective_entries_for_scope(root, global)
        .into_iter()
        .map(|entry| (entry_id(&entry), memory_level(&entry)))
        .collect::<BTreeMap<_, _>>();
    for (level, directory) in detail_directories(root, global) {
        if l3_only && level != Some(3) {
            continue;
        }
        if is_symlink(&directory) {
            fail(
                "MEMORY_DETAILS_SYMLINK",
                "replace the detail directory with a project-owned directory",
            );
        }
        if !directory.is_dir() {
            continue;
        }
        for path in sorted_markdown_paths(&directory) {
            collect_detail_from_path(
                &path,
                level,
                l3_only,
                &expected_levels,
                &mut canonical,
                &mut legacy,
            );
        }
    }
    for (id, (_, value)) in canonical {
        legacy.insert(id, value);
    }
    legacy.into_values().collect()
}

fn validate_imported_detail(entry: &mut Value, existing: &[Value], ids: &mut BTreeSet<String>) {
    let id = entry_id(entry);
    assert_id(&id);
    if !ids.insert(id.clone()) {
        fail(
            "MEMORY_DETAIL_DUPLICATE_ID",
            "keep one Markdown detail file per memory ID",
        );
    }
    let previous = existing.iter().find(|item| entry_id(item) == id);
    if entry.get("category").and_then(Value::as_str).is_none() {
        let inferred = previous
            .and_then(|item| item.get("category").and_then(Value::as_str))
            .unwrap_or("knowledge")
            .to_string();
        entry["category"] = Value::String(inferred);
    }
    let entry_category = entry
        .get("category")
        .and_then(Value::as_str)
        .unwrap_or_else(|| {
            fail(
                "MEMORY_DETAIL_INVALID",
                "detail metadata category must be a string",
            )
        });
    category(entry_category);
    if previous.is_some_and(|p| p.get("category").and_then(Value::as_str) != Some(entry_category)) {
        fail(
            "MEMORY_CATEGORY_CHANGE",
            "keep one category per memory ID or create a new ID",
        );
    }
}

fn count_import_updates(result: Value) -> (usize, usize) {
    let updates = result
        .get("updates")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| vec![result]);
    let mut imported = 0usize;
    let mut skipped = 0usize;
    for update in updates {
        let is_dedup = update.get("deduplicated") == Some(&Value::Bool(true))
            || update.get("status") == Some(&Value::String("deduplicated".into()));
        if is_dedup {
            skipped += 1;
        } else {
            imported += 1;
        }
    }
    (imported, skipped)
}

pub(super) fn import_details(root: &Path, global: bool) -> Value {
    assert_memory_dir(root);
    let mut entries = read_selected_details(root, global, false);
    let existing = effective_entries_for_scope(root, global);
    let mut ids = BTreeSet::new();
    for entry in &mut entries {
        validate_imported_detail(entry, &existing, &mut ids);
    }
    let result = match cli::write_entries(root, global, entries) {
        Ok(result) => result,
        Err(error) => governance::emit_error(error),
    };
    let (imported, skipped) = count_import_updates(result);
    json!({
        "status": if imported == 0 { "already_current" } else { "complete" },
        "scope": if global { "global" } else { "project" },
        "details_found": imported + skipped,
        "imported_entries": imported,
        "skipped_existing": skipped,
        "raw_sources_retained": true,
        "index_updated": true
    })
}
