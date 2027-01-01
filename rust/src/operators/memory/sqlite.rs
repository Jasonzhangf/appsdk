//! SQLite schema initialization and projection rebuild for project-memory.

use super::details::{detail_display_path, write_detail};
use super::index_md::write_memory_index;
use super::{
    assert_id, category, cli, db_path, edge_values, effective_entries_for_scope, entry_id,
    entry_text, fail, memory_level, project_id, refs, review_status, source_digest_result, tags,
    MemoryError, MEMORY_SCHEMA_VERSION,
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

pub(super) fn init_schema(connection: &Connection) {
    init_schema_result(connection).unwrap_or_else(|error| fail(&error.code, &error.next));
}

fn schema_err(e: rusqlite::Error) -> MemoryError {
    MemoryError::new(
        "MEMORY_INDEX_SCHEMA_FAILED",
        e.to_string(),
        "repair the local SQLite runtime",
    )
}

fn write_err(next: &'static str) -> impl Fn(rusqlite::Error) -> MemoryError {
    move |error| MemoryError::new("MEMORY_INDEX_WRITE_FAILED", error.to_string(), next)
}

const SCHEMA_SQL: &str = "PRAGMA foreign_keys=ON;
 CREATE TABLE IF NOT EXISTS memory_nodes (
   id TEXT PRIMARY KEY, category TEXT NOT NULL, title TEXT NOT NULL, content TEXT NOT NULL,
   tags_json TEXT NOT NULL, source_refs_json TEXT NOT NULL, importance INTEGER NOT NULL,
   layer INTEGER NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, project_id TEXT NOT NULL
 );
 CREATE TABLE IF NOT EXISTS memory_edges (
   from_id TEXT NOT NULL, to_id TEXT NOT NULL, relation TEXT NOT NULL, edge_type TEXT NOT NULL,
   source TEXT NOT NULL, score REAL, model_revision TEXT, PRIMARY KEY(from_id, to_id, relation, edge_type)
 );
 CREATE VIRTUAL TABLE IF NOT EXISTS fts_entries USING fts5(id UNINDEXED, category, title, content, tags);
 CREATE TABLE IF NOT EXISTS vec_entries (
   id TEXT PRIMARY KEY, model_revision TEXT NOT NULL, dimension INTEGER NOT NULL, vector BLOB, content_hash TEXT NOT NULL
 );
 CREATE TABLE IF NOT EXISTS index_profile (key TEXT PRIMARY KEY, value TEXT NOT NULL);";

fn ensure_memory_node_columns(connection: &Connection) -> Result<(), MemoryError> {
    let columns = connection
        .prepare("PRAGMA table_info(memory_nodes)")
        .map_err(schema_err)?
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(schema_err)?
        .filter_map(Result::ok)
        .collect::<BTreeSet<_>>();
    for (col, ddl) in [
        (
            "review_status",
            "ALTER TABLE memory_nodes ADD COLUMN review_status TEXT NOT NULL DEFAULT 'unreviewed'",
        ),
        (
            "detail_path",
            "ALTER TABLE memory_nodes ADD COLUMN detail_path TEXT NOT NULL DEFAULT ''",
        ),
    ] {
        if !columns.contains(col) {
            connection.execute(ddl, []).map_err(schema_err)?;
        }
    }
    Ok(())
}

pub(super) fn init_schema_result(connection: &Connection) -> Result<(), MemoryError> {
    connection.execute_batch(SCHEMA_SQL).map_err(schema_err)?;
    ensure_memory_node_columns(connection)
}

pub(super) fn sync_index(root: &Path, global: bool) -> Value {
    cli::import_new_l3(root, global);
    let entries = effective_entries_for_scope(root, global);
    sync_index_from_entries(root, global, &entries)
        .unwrap_or_else(|error| fail(&error.code, &error.next))
}

pub(super) fn sync_index_rebuild_only(root: &Path, global: bool) -> Result<Value, MemoryError> {
    let entries = effective_entries_for_scope(root, global);
    sync_index_from_entries(root, global, &entries)
}

fn open_and_clear_index(path: &Path) -> Result<Connection, MemoryError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            MemoryError::new(
                "MEMORY_INDEX_WRITE_FAILED",
                error.to_string(),
                "repair memory index permissions",
            )
        })?;
    }
    let connection = Connection::open(path).map_err(|error| {
        MemoryError::new(
            "MEMORY_INDEX_OPEN_FAILED",
            error.to_string(),
            "repair the local SQLite runtime",
        )
    })?;
    init_schema_result(&connection)?;
    for table in ["memory_nodes", "fts_entries", "memory_edges"] {
        connection
            .execute(&format!("DELETE FROM {table}"), [])
            .map_err(write_err("repair the local SQLite runtime"))?;
    }
    Ok(connection)
}

fn insert_entry_edges(connection: &Connection, id: &str, value: &Value) -> Result<(), MemoryError> {
    for (target, full_edge_type, score, model_revision) in edge_values(value) {
        let relation = full_edge_type
            .split(':')
            .next()
            .unwrap_or("declared")
            .to_string();
        let edge_type = full_edge_type
            .split_once(':')
            .map(|(_, t)| t)
            .unwrap_or("related_to");
        let source = if relation == "candidate_semantic" {
            "wemm-adapter"
        } else {
            "memory-entry"
        };
        connection
            .execute(
                "INSERT OR REPLACE INTO memory_edges (from_id,to_id,relation,edge_type,source,score,model_revision) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![id, target, relation, edge_type, source, score, model_revision],
            )
            .map_err(write_err("repair a memory relation"))?;
    }
    Ok(())
}

fn str_field<'a>(value: &'a Value, key: &str, default: &'a str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or(default)
}

fn insert_memory_node_and_fts(
    connection: &Connection,
    root: &Path,
    global: bool,
    id: &str,
    value: &Value,
) -> Result<(), MemoryError> {
    let cat = category(str_field(value, "category", "knowledge"));
    let (content, title) = (entry_text(value), str_field(value, "title", id));
    let (entry_tags, entry_refs) = (tags(value), refs(value));
    let importance = value
        .get("importance")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .clamp(0, 100);
    let (layer, status) = (memory_level(value), review_status(value));
    let detail = detail_display_path(global, id, layer);
    let created = str_field(value, "created_at", "");
    let updated = str_field(value, "updated_at", created);
    let pid = if global {
        "global".to_string()
    } else {
        project_id(root)
    };
    let tags_json = serde_json::to_string(&entry_tags).unwrap();
    let refs_json = serde_json::to_string(&entry_refs).unwrap();
    connection
        .execute(
            "INSERT OR REPLACE INTO memory_nodes (id,category,title,content,tags_json,source_refs_json,importance,layer,created_at,updated_at,project_id,review_status,detail_path) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![id, cat, title, content, tags_json, refs_json, importance, layer, created, updated, pid, status, detail],
        )
        .map_err(write_err("repair memory entry fields"))?;
    connection
        .execute(
            "INSERT INTO fts_entries (id,category,title,content,tags) VALUES (?1,?2,?3,?4,?5)",
            params![id, cat, title, content, entry_tags.join(" ")],
        )
        .map_err(write_err("repair the local SQLite runtime"))?;
    Ok(())
}

fn insert_entry_rows(
    connection: &Connection,
    root: &Path,
    global: bool,
    value: &Value,
) -> Result<(), MemoryError> {
    let id = entry_id(value);
    assert_id(&id);
    write_detail(root, global, value)?;
    insert_memory_node_and_fts(connection, root, global, &id, value)?;
    insert_entry_edges(connection, &id, value)
}

fn write_index_profile(connection: &Connection, source_digest: &str) -> Result<(), MemoryError> {
    connection
        .execute(
            "INSERT OR REPLACE INTO index_profile (key,value) VALUES ('schema_version',?1)",
            params![MEMORY_SCHEMA_VERSION],
        )
        .map_err(write_err("repair the local SQLite runtime"))?;
    for (key, value) in [
        ("semantic_backend", "wemm-adapter"),
        (
            "vector_backend",
            "sqlite-vec-compatible schema; extension optional",
        ),
        (
            "semantic_status",
            "candidate-only; inference-not-configured",
        ),
        (
            "query_order",
            "anchors,exact,category,declared,lesson,fts,semantic,importance,updated_at",
        ),
        ("source_digest", source_digest),
    ] {
        connection
            .execute(
                "INSERT OR REPLACE INTO index_profile (key,value) VALUES (?1,?2)",
                params![key, value],
            )
            .map_err(write_err("repair the local SQLite runtime"))?;
    }
    Ok(())
}

pub(super) fn sync_index_from_entries(
    root: &Path,
    global: bool,
    entries: &[Value],
) -> Result<Value, MemoryError> {
    let path = db_path(root, global);
    let connection = open_and_clear_index(&path)?;
    let source_digest = source_digest_result(root, global)?;
    for value in entries {
        insert_entry_rows(&connection, root, global, value)?;
    }
    let index_path = write_memory_index(root, global, entries)?;
    write_index_profile(&connection, &source_digest)?;
    Ok(json!({
        "database": path,
        "index": index_path,
        "scope": if global { "global" } else { "project" },
        "entries": entries.len(),
        "source_digest": source_digest,
        "semantic_backend": "wemm-adapter",
        "semantic_status": "candidate-only"
    }))
}
