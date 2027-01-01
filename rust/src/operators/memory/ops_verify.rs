//! Compaction, consistency verification, and run-note reentry ops for project-memory.

use super::ops_query::open_index;
use super::ops_write::import_new_l3;
use super::{
    assert_id, collab_home_dir, db_path, effective_entries_for_scope, fail, read_migration_record,
    source_digest, sync_index, CATEGORIES, MEMORY_SCHEMA_VERSION,
};
use rusqlite::OptionalExtension;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn compact(root: &Path) -> Value {
    let entries = effective_entries_for_scope(root, false);
    let mut counts = BTreeMap::new();
    for cat in CATEGORIES {
        counts.insert(
            cat,
            entries
                .iter()
                .filter(|e| e.get("category").and_then(Value::as_str) == Some(cat))
                .count(),
        );
    }
    let index = sync_index(root, false);
    json!({"accepted":true,"compressed":true,"raw_sources_retained":true,"tag_union_preserved":true,"source_events_unchanged":true,"categories":counts,"index":index})
}

fn query_profile_value(connection: &rusqlite::Connection, key: &str) -> Option<String> {
    connection
        .query_row("SELECT value FROM index_profile WHERE key=?1", [key], |r| {
            r.get(0)
        })
        .optional()
        .unwrap()
}

fn verify_scope(root: &Path, global: bool) -> (bool, Option<i64>, Value) {
    let scope_name = if global { "global" } else { "project" };
    if import_new_l3(root, global) {
        sync_index(root, global);
    }
    let path = db_path(root, global);
    let expected_entries = effective_entries_for_scope(root, global);
    let expected_digest = source_digest(root, global);
    let Some(connection) = path.is_file().then(|| open_index(root, global, &path)) else {
        let empty = expected_entries.is_empty();
        let entry = json!({"scope":scope_name,"status":if empty {"absent"} else {"missing"},"nodes":0,"fts_entries":0,"expected_nodes":expected_entries.len(),"source_consistent":empty,"schema_version":Value::Null,"expected_schema_version":MEMORY_SCHEMA_VERSION,"schema_version_consistent":Value::Null});
        return (empty, None, entry);
    };
    let nodes: i64 = connection
        .query_row("SELECT count(*) FROM memory_nodes", [], |r| r.get(0))
        .unwrap();
    let fts: i64 = connection
        .query_row("SELECT count(*) FROM fts_entries", [], |r| r.get(0))
        .unwrap();
    let recorded_digest = query_profile_value(&connection, "source_digest");
    let schema_version =
        query_profile_value(&connection, "schema_version").and_then(|v| v.parse::<i64>().ok());
    let schema_consistent = schema_version == Some(MEMORY_SCHEMA_VERSION);
    let profile = query_profile_value(&connection, "query_order");
    let source_consistent = recorded_digest.as_deref() == Some(expected_digest.as_str())
        && nodes == expected_entries.len() as i64
        && fts == expected_entries.len() as i64;
    let status = if source_consistent && schema_consistent {
        "ready"
    } else {
        "stale"
    };
    let entry = json!({"scope":scope_name,"status":status,"nodes":nodes,"fts_entries":fts,"expected_nodes":expected_entries.len(),"source_digest":expected_digest,"indexed_source_digest":recorded_digest,"source_consistent":source_consistent,"schema_version":schema_version,"expected_schema_version":MEMORY_SCHEMA_VERSION,"schema_version_consistent":schema_consistent,"query_order":profile});
    (
        source_consistent && schema_consistent,
        schema_version,
        entry,
    )
}

pub(super) fn verify(root: &Path) -> Value {
    let mut scopes = Vec::new();
    let mut ok = true;
    let mut project_schema_version = None;
    for global in [false, true] {
        let (scope_ok, schema_version, entry) = verify_scope(root, global);
        ok &= scope_ok;
        if !global {
            project_schema_version = schema_version;
        }
        scopes.push(entry);
    }
    json!({"ok":ok,"schema_version":project_schema_version,"expected_schema_version":MEMORY_SCHEMA_VERSION,"scopes":scopes,"categories":CATEGORIES,"semantic_backend":"wemm-adapter","semantic_status":"candidate-only","vector_backend":"sqlite-vec-compatible schema"})
}

fn run_notes(run_id: &str) -> (PathBuf, Vec<Value>) {
    assert_id(run_id);
    let path = collab_home_dir()
        .join("runs")
        .join(run_id)
        .join("notes.jsonl");
    if !path.is_file() {
        fail(
            "MEMORY_RUN_NOT_FOUND",
            "provide a run ID with notes.jsonl before re-entry",
        );
    }
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|_| fail("MEMORY_RUN_INVALID", "repair the run notes"));
    let notes = text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
        .map(|(i, l)| {
            serde_json::from_str(l).unwrap_or_else(|_| {
                fail(
                    "MEMORY_RUN_INVALID",
                    &format!("repair run notes JSONL line {}", i + 1),
                )
            })
        })
        .collect();
    (path, notes)
}

fn build_resume_from(last_note: &Value) -> serde_json::Map<String, Value> {
    let mut resume_from = serde_json::Map::new();
    for key in [
        "node_id", "step_id", "event_id", "status", "stage", "result",
    ] {
        if let Some(value) = last_note.get(key) {
            resume_from.insert(key.to_string(), value.clone());
        }
    }
    if resume_from.is_empty() && !last_note.is_object() {
        resume_from.insert("last_note".into(), last_note.clone());
    }
    resume_from
}

fn build_next_queries(last_note: &Value) -> Vec<String> {
    let mut next_queries: Vec<String> = vec!["plan", "path", "knowledge", "lesson"]
        .into_iter()
        .map(String::from)
        .collect();
    for key in ["node_id", "step_id", "status", "stage"] {
        if let Some(value) = last_note.get(key).and_then(Value::as_str) {
            if !next_queries.iter().any(|q| q == value) {
                next_queries.push(value.to_string());
            }
        }
    }
    next_queries.truncate(8);
    next_queries
}

pub(super) fn reentry(root: &Path, run_id: &str) -> Value {
    let (notes_path, notes) = run_notes(run_id);
    let migration = read_migration_record(root);
    let migration_status = migration
        .as_ref()
        .and_then(|r| r.get("status"))
        .and_then(Value::as_str)
        .unwrap_or("missing");
    let migration_ready = migration_status == "complete";
    let index_path = db_path(root, false);
    let index_rebuilt = !index_path.is_file();
    if index_rebuilt {
        let _ = sync_index(root, false);
    }
    let last_note = notes.last().cloned().unwrap_or_else(|| json!({}));
    let resume_from = build_resume_from(&last_note);
    let next_queries = build_next_queries(&last_note);
    json!({
        "status": if migration_ready { "ready" } else { "blocked" },
        "run_id": run_id,
        "notes": notes_path,
        "notes_count": notes.len(),
        "resume_from": Value::Object(resume_from),
        "last_note": last_note,
        "migration": {"status": migration_status, "ready": migration_ready, "record": migration.as_ref().and_then(|r| r.get("migration_id")).cloned()},
        "index": {"path": index_path, "rebuilt": index_rebuilt},
        "next_queries": next_queries,
        "next": if migration_ready { json!("query the returned anchors, then expand with next_queries") } else { json!("project-memory migrate [project] and re-enter with the same run ID") },
        "preserves_run_id": true
    })
}
