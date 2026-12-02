use super::{
    assert_id, assert_memory_dir, atomic_write_result, category, cli, effective_entries_for_scope,
    entry_id, entry_text, fail, governance, home_dir, memory_dir, memory_level, refs,
    review_status, tags, MemoryError, CATEGORIES, DETAIL_END_MARKER, DETAIL_MARKER_PREFIX,
    SKILL_DESCRIPTION_BASE_SLOTS,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

fn detail_relative_path(id: &str, level: i64) -> String {
    format!("L{}/{}.md", level, detail_filename(id))
}

fn detail_filename(id: &str) -> String {
    // `%` is not allowed in memory IDs, so this encoding is injective for the
    // full accepted ID alphabet and cannot collide with a literal `--` ID.
    id.replace('/', "%2F")
}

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

fn markdown_heading(value: &str) -> String {
    value
        .replace('\n', " ")
        .replace('\r', " ")
        .replace('#', "\\#")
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

fn parse_code_values(value: &str) -> Vec<String> {
    value
        .split('`')
        .enumerate()
        .filter(|(index, _)| index % 2 == 1)
        .map(|(_, value)| value.to_string())
        .filter(|value| !value.is_empty())
        .collect()
}

fn parse_detail(path: &Path) -> Value {
    let text = fs::read_to_string(path)
        .unwrap_or_else(|_| fail("MEMORY_DETAIL_INVALID", "repair the Markdown detail file"));
    let mut metadata = None;
    if let Some(first) = text.lines().next() {
        if let Some(json_text) = first
            .strip_prefix(DETAIL_MARKER_PREFIX)
            .and_then(|value| value.strip_suffix(" -->"))
        {
            let value: Value = serde_json::from_str(json_text).unwrap_or_else(|_| {
                fail(
                    "MEMORY_DETAIL_INVALID",
                    "repair the project-memory metadata marker",
                )
            });
            if !value.is_object() {
                fail(
                    "MEMORY_DETAIL_INVALID",
                    "project-memory metadata must be a JSON object",
                );
            }
            metadata = Some(value);
        }
    }

    let mut heading = None;
    let mut body_start = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let line_text = line
            .strip_suffix('\n')
            .unwrap_or(line)
            .trim_end_matches('\r');
        if let Some(title) = line_text.strip_prefix("# ") {
            heading = Some(title.replace("\\#", "#"));
            body_start = Some(offset + line.len());
            break;
        }
        offset += line.len();
    }
    let Some(title) = heading else {
        fail(
            "MEMORY_DETAIL_INVALID",
            "add a Markdown level-one title to the detail file",
        )
    };
    let body_start = body_start.unwrap();
    let marked_end = text[body_start..]
        .split_inclusive('\n')
        .scan(body_start, |offset, line| {
            let line_start = *offset;
            *offset += line.len();
            Some((line_start, line))
        })
        .find_map(|(line_start, line)| {
            let line_text = line
                .strip_suffix('\n')
                .unwrap_or(line)
                .trim_end_matches('\r');
            (line_text == DETAIL_END_MARKER).then_some(line_start)
        });
    let (body_end, legacy_footer) = if let Some(end) = marked_end {
        (end, None)
    } else {
        let remainder = &text[body_start..];
        let separator = remainder.find("\n---\n").unwrap_or_else(|| {
            fail(
                "MEMORY_DETAIL_UNSUPPORTED",
                "use an exported project-memory detail or migrate the raw JSONL source",
            )
        });
        (
            body_start + separator,
            Some(&remainder[separator + "\n---\n".len()..]),
        )
    };
    let mut content = text[body_start..body_end].to_string();
    if content.starts_with('\n') {
        content.remove(0);
    }
    if legacy_footer.is_some() {
        content = content.trim_end_matches('\n').to_string();
    } else if content.ends_with('\n') {
        content.pop();
    }
    if content.is_empty() {
        fail(
            "MEMORY_ENTRY_CONTENT_REQUIRED",
            "add non-empty Markdown detail content",
        );
    }

    let mut value = metadata.unwrap_or_else(|| json!({}));
    if let Some(footer) = legacy_footer {
        for line in footer.lines() {
            if let Some(raw) = line.strip_prefix("- id: ") {
                if let Some(id) = parse_code_values(raw).first() {
                    value["id"] = Value::String(id.clone());
                }
            } else if let Some(raw) = line.strip_prefix("- tags: ") {
                value["tags"] = Value::Array(
                    parse_code_values(raw)
                        .into_iter()
                        .map(Value::String)
                        .collect(),
                );
            } else if let Some(raw) = line.strip_prefix("- source_refs: ") {
                value["source_refs"] = Value::Array(
                    parse_code_values(raw)
                        .into_iter()
                        .map(Value::String)
                        .collect(),
                );
            } else if let Some(raw) = line.strip_prefix("- memory_level: ") {
                if let Ok(level) = raw.trim().parse::<i64>() {
                    value["memory_level"] = Value::Number(level.into());
                }
            } else if let Some(raw) = line.strip_prefix("- review_status: ") {
                value["review_status"] = Value::String(raw.trim_matches('`').to_string());
            }
        }
    }
    if value.get("id").and_then(Value::as_str).is_none() {
        fail(
            "MEMORY_DETAIL_INVALID",
            "exported detail metadata must contain an id",
        );
    }
    value["title"] = Value::String(title);
    value["content"] = Value::String(content);
    value
}

fn read_detail_entries(root: &Path, global: bool) -> Vec<Value> {
    read_selected_details(root, global, false)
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
        if fs::symlink_metadata(&directory)
            .map(|metadata| metadata.file_type().is_symlink())
            .unwrap_or(false)
        {
            fail(
                "MEMORY_DETAILS_SYMLINK",
                "replace the detail directory with a project-owned directory",
            );
        }
        if !directory.is_dir() {
            continue;
        }
        let mut paths = fs::read_dir(&directory)
            .unwrap_or_else(|_| fail("MEMORY_DETAILS_READ_FAILED", "repair memory details"))
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("md"))
            .collect::<Vec<_>>();
        paths.sort();
        for path in paths {
            if fs::symlink_metadata(&path)
                .map(|metadata| metadata.file_type().is_symlink())
                .unwrap_or(false)
            {
                fail(
                    "MEMORY_DETAIL_SYMLINK",
                    "replace the detail file with a project-owned regular file",
                );
            }
            let value = parse_detail(&path);
            let id = entry_id(&value);
            if l3_only && expected_levels.contains_key(&id) {
                continue;
            }
            let filename_matches = path.file_stem().and_then(|name| name.to_str())
                == Some(detail_filename(&id).as_str());
            if l3_only && !expected_levels.contains_key(&id) && !filename_matches {
                fail(
                    "MEMORY_DETAIL_FILENAME_MISMATCH",
                    "name a new L3 detail <encoded-metadata-id>.md before importing it",
                );
            }
            if let Some(level) = level {
                if let Some((existing_level, _)) = canonical.get(&id) {
                    let expected = expected_levels.get(&id).copied();
                    let existing_is_expected = expected == Some(*existing_level);
                    let incoming_is_expected = expected == Some(level);
                    if existing_is_expected && !incoming_is_expected {
                        continue;
                    }
                    if incoming_is_expected && !existing_is_expected {
                        canonical.insert(id, (level, value));
                        continue;
                    }
                    fail(
                        "MEMORY_DETAIL_DUPLICATE_ID",
                        "keep one Markdown detail file per memory ID",
                    );
                }
                canonical.insert(id, (level, value));
            } else if legacy.insert(id, value).is_some() {
                fail(
                    "MEMORY_DETAIL_DUPLICATE_ID",
                    "keep one Markdown detail file per memory ID",
                );
            }
        }
    }
    for (id, (_, value)) in canonical {
        legacy.insert(id, value);
    }
    legacy.into_values().collect()
}

pub(super) fn import_details(root: &Path, global: bool) -> Value {
    assert_memory_dir(root);
    let mut entries = read_detail_entries(root, global);
    let existing = effective_entries_for_scope(root, global);
    let mut ids = BTreeSet::new();
    for entry in &mut entries {
        let id = entry_id(entry);
        assert_id(&id);
        if !ids.insert(id.clone()) {
            fail(
                "MEMORY_DETAIL_DUPLICATE_ID",
                "keep one Markdown detail file per memory ID",
            );
        }
        if entry.get("category").and_then(Value::as_str).is_none() {
            let inferred = existing
                .iter()
                .find(|existing| entry_id(existing) == id)
                .and_then(|existing| {
                    existing
                        .get("category")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned)
                })
                .unwrap_or_else(|| "knowledge".to_string());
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
        if let Some(previous) = existing.iter().find(|previous| entry_id(previous) == id) {
            if previous.get("category").and_then(Value::as_str) != Some(entry_category) {
                fail(
                    "MEMORY_CATEGORY_CHANGE",
                    "keep one category per memory ID or create a new ID",
                );
            }
        }
    }
    let mut imported = 0usize;
    let mut skipped = 0usize;
    let result = match cli::write_entries(root, global, entries) {
        Ok(result) => result,
        Err(error) => governance::emit_error(error),
    };
    let updates = result
        .get("updates")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| vec![result]);
    for update in updates {
        if update.get("deduplicated") == Some(&Value::Bool(true))
            || update.get("status") == Some(&Value::String("deduplicated".into()))
        {
            skipped += 1;
        } else {
            imported += 1;
        }
    }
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

pub(super) fn write_memory_index(
    root: &Path,
    global: bool,
    entries: &[Value],
) -> Result<PathBuf, MemoryError> {
    let path = if global {
        home_dir().join("global/index.md")
    } else {
        memory_dir(root).join("index.md")
    };
    let mut text = String::from("# Memory Index\n\n");
    text.push_str(
        "Index stores short titles, tags, and detail paths. Open the linked Markdown detail for content.\n\n",
    );
    text.push_str("## Raw sources\n\n");
    for category in CATEGORIES {
        text.push_str(&format!(
            "- [{}]({}.jsonl)\n",
            category[..1].to_uppercase() + &category[1..],
            category
        ));
    }
    text.push('\n');
    for level in 1..=3 {
        let label = match level {
            1 => "reviewed critical",
            2 => "reviewed reusable",
            _ => "new or unreviewed",
        };
        text.push_str(&format!("## Level {} — {}\n\n", level, label));
        let mut count = 0;
        for entry in entries.iter().filter(|entry| memory_level(entry) == level) {
            let id = entry_id(entry);
            let title = entry.get("title").and_then(Value::as_str).unwrap_or(&id);
            let detail = detail_relative_path(&id, level);
            text.push_str(&format!(
                "### {}\n- tags: {}\n- details: [{}]({})\n\n",
                markdown_heading(title),
                if tags(entry).is_empty() {
                    "_none_".to_string()
                } else {
                    tags(entry)
                        .into_iter()
                        .map(|tag| format!("`{tag}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                },
                detail,
                detail
            ));
            count += 1;
        }
        if count == 0 {
            text.push_str("_Empty._\n\n");
        }
    }
    text.push_str("## Skill description candidates\n\n");
    text.push_str(
        "Base budget: 8 lines. Copy the compact lines into the project Skill `description` after manual architecture deduplication. Fill level 1 first; use level 2, then level 3, only for remaining slots.\n\n",
    );
    let mut candidate_count = 0;
    for level in 1..=3 {
        for entry in entries.iter().filter(|entry| memory_level(entry) == level) {
            if candidate_count >= SKILL_DESCRIPTION_BASE_SLOTS {
                break;
            }
            let id = entry_id(entry);
            let title = entry.get("title").and_then(Value::as_str).unwrap_or(&id);
            let kind = entry
                .get("category")
                .and_then(Value::as_str)
                .unwrap_or("knowledge");
            let tag_text = if tags(entry).is_empty() {
                "no-tag".to_string()
            } else {
                tags(entry).join(",")
            };
            text.push_str(&format!(
                "- L{}: {} ({}) [{}] -> {}\n",
                level,
                markdown_heading(title),
                kind,
                tag_text,
                detail_relative_path(&id, level)
            ));
            candidate_count += 1;
        }
        if candidate_count >= SKILL_DESCRIPTION_BASE_SLOTS {
            break;
        }
    }
    if candidate_count == 0 {
        text.push_str("- _No reviewed or searchable entries yet._\n");
    }
    text.push('\n');
    atomic_write_result(&path, &text)?;
    Ok(path)
}
