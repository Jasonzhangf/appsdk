use super::{
    all_entries, assert_id, assert_memory_dir, atomic_write, category, cli, digest,
    effective_entries_for_scope, entry_id, entry_text, fail, now, refs, sync_index, tags,
    LEGACY_MEMORY_SOURCES, MEMORY_SCHEMA_VERSION, MIGRATION_RECORD,
};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

fn migration_record_path(root: &Path) -> PathBuf {
    root.join(MIGRATION_RECORD)
}

pub(super) fn read_migration_record(root: &Path) -> Option<Value> {
    let path = migration_record_path(root);
    if fs::symlink_metadata(&path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
    {
        fail(
            "MEMORY_MIGRATION_RECORD_SYMLINK",
            "replace memory/migration.json with a project-owned regular file",
        );
    }
    if !path.is_file() {
        return None;
    }
    let text = fs::read_to_string(path).unwrap_or_else(|_| {
        fail(
            "MEMORY_MIGRATION_RECORD_INVALID",
            "repair memory/migration.json",
        )
    });
    Some(serde_json::from_str(&text).unwrap_or_else(|_| {
        fail(
            "MEMORY_MIGRATION_RECORD_INVALID",
            "repair memory/migration.json",
        )
    }))
}

fn write_migration_record(root: &Path, record: &Value) {
    atomic_write(
        &migration_record_path(root),
        &(serde_json::to_string_pretty(record).unwrap() + "\n"),
    );
}

fn legacy_source(root: &Path) -> Option<PathBuf> {
    for relative in LEGACY_MEMORY_SOURCES {
        let path = root.join(relative);
        if fs::symlink_metadata(&path)
            .map(|metadata| metadata.file_type().is_symlink())
            .unwrap_or(false)
        {
            fail(
                "MEMORY_MIGRATION_SOURCE_SYMLINK",
                "replace the legacy memory source with a project-owned regular file",
            );
        }
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

pub(super) fn read_jsonl_source(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_else(|_| {
            fail(
                "MEMORY_MIGRATION_SOURCE_INVALID",
                "repair the legacy memory JSONL source",
            )
        })
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| {
            serde_json::from_str(line).unwrap_or_else(|_| {
                fail(
                    "MEMORY_MIGRATION_SOURCE_INVALID",
                    &format!("repair legacy memory JSONL line {}", index + 1),
                )
            })
        })
        .collect()
}

fn normalized_migration_entry(value: &Value, source: &str, line: usize) -> Value {
    let id = entry_id(value);
    assert_id(&id);
    let cat = category(
        value
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or("knowledge"),
    )
    .to_string();
    let content = entry_text(value);
    let source_ref = format!("{}#{}", source, line + 1);
    let mut normalized = value.clone();
    normalized["id"] = Value::String(id);
    normalized["category"] = Value::String(cat);
    normalized["content"] = Value::String(content);
    normalized["tags"] = Value::Array(tags(value).into_iter().map(Value::String).collect());
    let mut source_refs = refs(value);
    if !source_refs.contains(&source_ref) {
        source_refs.push(source_ref);
    }
    source_refs.sort();
    source_refs.dedup();
    normalized["source_refs"] = Value::Array(source_refs.into_iter().map(Value::String).collect());
    normalized
}

pub(super) fn migration(root: &Path) -> Value {
    assert_memory_dir(root);
    let source = legacy_source(root);
    let source_path = source
        .as_ref()
        .map(|path| path.to_string_lossy().to_string());
    let source_digest = source.as_ref().map(|path| {
        let text = fs::read_to_string(path).unwrap_or_else(|_| {
            fail(
                "MEMORY_MIGRATION_SOURCE_INVALID",
                "repair the legacy memory JSONL source",
            )
        });
        digest(&text)
    });

    if let Some(previous) = read_migration_record(root) {
        if previous.get("target_schema").and_then(Value::as_i64) != Some(MEMORY_SCHEMA_VERSION) {
            fail(
                "MEMORY_MIGRATION_TARGET_UNSUPPORTED",
                "use a project-memory binary that supports this target schema",
            );
        }
        if previous.get("status").and_then(Value::as_str) == Some("complete") {
            if previous.get("source_digest").and_then(Value::as_str) != source_digest.as_deref() {
                fail(
                    "MEMORY_MIGRATION_SOURCE_CHANGED",
                    "preserve the old source and start an explicit migration for the new source",
                );
            }
            let index = sync_index(root, false);
            return json!({
                "status": "already_complete",
                "migration_id": previous.get("migration_id").cloned().unwrap_or_else(|| json!("project-memory-v0-to-v1")),
                "source": source_path,
                "source_digest": source_digest,
                "resumed": false,
                "raw_sources_retained": true,
                "index": index
            });
        }
        if matches!(
            previous.get("status").and_then(Value::as_str),
            Some("in_progress" | "failed")
        ) {
            if previous.get("source_digest").and_then(Value::as_str) != source_digest.as_deref() {
                fail(
                    "MEMORY_MIGRATION_SOURCE_CHANGED",
                    "preserve the old source and start an explicit migration for the new source",
                );
            }
        }
    }

    let Some(source) = source else {
        let record = json!({
            "schema_version": 1,
            "migration_id": "project-memory-v0-to-v1",
            "source_schema": "v1",
            "target_schema": MEMORY_SCHEMA_VERSION,
            "source": Value::Null,
            "source_digest": Value::Null,
            "status": "complete",
            "action": "noop",
            "raw_sources_retained": true,
            "updated_at": now()
        });
        write_migration_record(root, &record);
        let index = sync_index(root, false);
        return json!({"status":"not_needed","migration_id":"project-memory-v0-to-v1","source":null,"source_digest":null,"resumed":false,"raw_sources_retained":true,"index":index});
    };

    let source = source.to_string_lossy().to_string();
    let legacy = read_jsonl_source(Path::new(&source));
    let normalized = legacy
        .iter()
        .enumerate()
        .map(|(line, value)| normalized_migration_entry(value, &source, line))
        .collect::<Vec<_>>();
    let existing = effective_entries_for_scope(root, false);
    let conflicts = normalized
        .iter()
        .filter_map(|value| {
            let id = entry_id(value);
            existing
                .iter()
                .find(|entry| entry_id(entry) == id)
                .and_then(|entry| {
                    (entry.get("category") != value.get("category")
                        || entry.get("content") != value.get("content"))
                    .then_some(id)
                })
        })
        .collect::<Vec<_>>();
    if !conflicts.is_empty() {
        let record = json!({
            "schema_version": 1,
            "migration_id": "project-memory-v0-to-v1",
            "source_schema": "legacy-flat-v0",
            "target_schema": MEMORY_SCHEMA_VERSION,
            "source": source.clone(),
            "source_digest": source_digest.clone(),
            "status": "blocked",
            "conflicts": conflicts,
            "raw_sources_retained": true,
            "updated_at": now()
        });
        write_migration_record(root, &record);
        return json!({
            "status": "blocked",
            "migration_id": "project-memory-v0-to-v1",
            "source": source,
            "source_digest": source_digest,
            "resumed": false,
            "conflicts": record["conflicts"],
            "raw_sources_retained": true,
            "next": "resolve conflicts or choose a new memory ID"
        });
    }
    let resumed = read_migration_record(root)
        .as_ref()
        .is_some_and(|record| record.get("status").and_then(Value::as_str) == Some("in_progress"));
    let mut record = json!({
        "schema_version": 1,
        "migration_id": "project-memory-v0-to-v1",
        "source_schema": "legacy-flat-v0",
        "target_schema": MEMORY_SCHEMA_VERSION,
        "source": source.clone(),
        "source_digest": source_digest.clone(),
        "status": "in_progress",
        "processed_entries": 0,
        "total_entries": normalized.len(),
        "raw_sources_retained": true,
        "updated_at": now()
    });
    write_migration_record(root, &record);

    let mut migrated = 0usize;
    let mut skipped_existing = 0usize;
    for value in normalized {
        let id = entry_id(&value);
        let existing = all_entries(root)
            .into_iter()
            .find(|entry| entry_id(entry) == id);
        if let Some(existing) = existing {
            if existing.get("category") == value.get("category")
                && existing.get("content") == value.get("content")
            {
                let result = cli::write_entry(root, false, value);
                if result.get("deduplicated") == Some(&Value::Bool(true)) {
                    skipped_existing += 1;
                } else {
                    migrated += 1;
                }
            }
        } else {
            let _ = cli::write_entry(root, false, value);
            migrated += 1;
        }
        record["processed_entries"] = Value::Number((migrated + skipped_existing).into());
        record["updated_at"] = Value::String(now());
        write_migration_record(root, &record);
    }
    let compacted = cli::compact(root);
    record["status"] = Value::String("complete".into());
    record["migrated_entries"] = Value::Number(migrated.into());
    record["skipped_existing"] = Value::Number(skipped_existing.into());
    record["conflicts"] = Value::Array(Vec::new());
    record["completed_at"] = Value::String(now());
    record["updated_at"] = Value::String(now());
    write_migration_record(root, &record);
    json!({
        "status": "complete",
        "migration_id": "project-memory-v0-to-v1",
        "source": source,
        "source_digest": source_digest,
        "resumed": resumed,
        "migrated_entries": migrated,
        "skipped_existing": skipped_existing,
        "conflicts": [],
        "raw_sources_retained": true,
        "index": compacted["index"].clone()
    })
}
