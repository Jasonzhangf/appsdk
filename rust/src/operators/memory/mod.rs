//! Independent, local project-memory index.
//!
//! Durable memory is human-readable JSONL under `memory/`. SQLite is a
//! rebuildable projection. The module intentionally has no knowledge of Guide
//! domains or AppSDK lifecycle state; `review` is the only run-note write-back
//! bridge, while `migrate` is the explicit source-preserving schema bridge.

mod migration;
use migration::{migration, read_migration_record};
mod details;
use details::*;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const CATEGORIES: [&str; 4] = ["plan", "path", "knowledge", "lesson"];
const MEMORY_SCHEMA_VERSION: i64 = 1;
const MIGRATION_RECORD: &str = "memory/migration.json";
const LEGACY_MEMORY_SOURCES: [&str; 2] = ["memory/entries.jsonl", "memory/memories.jsonl"];
const DETAIL_MARKER_PREFIX: &str = "<!-- project-memory:v1 ";
const DETAIL_END_MARKER: &str = "<!-- project-memory:end -->";
const SKILL_DESCRIPTION_BASE_SLOTS: usize = 8;
#[allow(dead_code)]
const INDEX_TEMPLATE: &str = include_str!(concat!(env!("OUT_DIR"), "/assets/memory/index.md"));

#[derive(Debug)]
pub(super) struct MemoryError {
    pub(super) code: String,
    pub(super) message: String,
    pub(super) next: String,
}

impl MemoryError {
    pub(super) fn new(
        code: impl Into<String>,
        message: impl Into<String>,
        next: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            next: next.into(),
        }
    }
}

#[allow(dead_code)]
pub fn initialize_project(root: &Path) -> Result<(), &'static str> {
    let directory = root.join("memory");
    if fs::symlink_metadata(&directory)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("MEMORY_DIR_SYMLINK");
    }
    if directory.exists() && !directory.is_dir() {
        return Err("MEMORY_DIR_INVALID");
    }
    fs::create_dir_all(&directory).map_err(|_| "MEMORY_INDEX_WRITE_FAILED")?;
    let path = directory.join("index.md");
    if fs::symlink_metadata(&path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("MEMORY_INDEX_SYMLINK");
    }
    if !path.exists() {
        fs::write(path, INDEX_TEMPLATE).map_err(|_| "MEMORY_INDEX_WRITE_FAILED")?;
    }
    Ok(())
}

pub(super) fn assert_memory_dir(root: &Path) {
    let directory = root.join("memory");
    if fs::symlink_metadata(&directory)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
    {
        fail(
            "MEMORY_DIR_SYMLINK",
            "replace the memory directory with a project-owned directory",
        );
    }
    if directory.exists() && !directory.is_dir() {
        fail(
            "MEMORY_DIR_INVALID",
            "replace memory with a project-owned directory",
        );
    }
}

pub(super) fn fail(code: &str, next: &str) -> ! {
    crate::skeleton::command_invocation::finish(Some(code));
    eprintln!(
        "{}",
        json!({"error": code, "retry_allowed": false, "next": next})
    );
    std::process::exit(1);
}

pub(super) fn output(value: &Value) {
    println!("{}", serde_json::to_string_pretty(value).unwrap());
}

pub(super) fn digest(value: &str) -> String {
    crate::skeleton::primitives::sha256_str(value)
}

pub(super) fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

pub(super) fn valid_id(value: &str) -> bool {
    crate::skeleton::primitives::is_valid_id(value, 160, true)
}

pub(super) fn assert_id(value: &str) {
    if !valid_id(value) {
        fail(
            "MEMORY_ID_INVALID",
            "use an alphanumeric, dash, underscore, dot, or slash ID",
        );
    }
}

pub(super) fn category(value: &str) -> &str {
    if CATEGORIES.contains(&value) {
        value
    } else {
        fail(
            "MEMORY_CATEGORY_INVALID",
            "use plan, path, knowledge, or lesson",
        );
    }
}

pub(super) fn memory_level(value: &Value) -> i64 {
    let candidate = value
        .get("memory_level")
        .or_else(|| value.get("level"))
        .or_else(|| value.get("layer"))
        .and_then(Value::as_i64)
        .filter(|level| (1..=3).contains(level))
        .unwrap_or(3);
    if review_status(value) == "reviewed" {
        candidate
    } else {
        3
    }
}

pub(super) fn review_status(value: &Value) -> &str {
    let has_evidence = value
        .get("review_evidence")
        .and_then(Value::as_array)
        .is_some_and(|evidence| {
            evidence
                .iter()
                .any(|item| item.as_str().is_some_and(|item| !item.is_empty()))
        });
    match value.get("review_status").and_then(Value::as_str) {
        Some("reviewed") if has_evidence => "reviewed",
        _ => "unreviewed",
    }
}

pub(super) fn home_dir() -> PathBuf {
    env::var_os("PROJECT_MEMORY_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share/project-memory"))
        })
        .unwrap_or_else(|| fail("MEMORY_HOME_UNAVAILABLE", "set PROJECT_MEMORY_HOME"))
}

/// Resolve the global Collab persistence root with the same precedence as the
/// Collab host endpoint: `COLLAB_STATE_DIR`, then `XDG_STATE_HOME/collab`,
/// then `~/.collab`. Run notes live under this root, not inside a project.
pub(super) fn collab_home_dir() -> PathBuf {
    if let Some(value) = nonempty_env("COLLAB_STATE_DIR") {
        return PathBuf::from(value);
    }
    if let Some(value) = nonempty_env("XDG_STATE_HOME") {
        return PathBuf::from(value).join("collab");
    }
    nonempty_env("HOME")
        .map(|home| PathBuf::from(home).join(".collab"))
        .unwrap_or_else(|| {
            fail(
                "MEMORY_HOME_UNAVAILABLE",
                "set COLLAB_STATE_DIR, XDG_STATE_HOME, or HOME",
            )
        })
}

pub(super) fn collab_home_display() -> String {
    if let Some(value) = nonempty_env("COLLAB_STATE_DIR") {
        return PathBuf::from(value).display().to_string();
    }
    if let Some(value) = nonempty_env("XDG_STATE_HOME") {
        return PathBuf::from(value).join("collab").display().to_string();
    }
    "~/.collab".to_string()
}

fn nonempty_env(name: &str) -> Option<std::ffi::OsString> {
    env::var_os(name).filter(|value| !value.is_empty())
}

fn project_id(root: &Path) -> String {
    let canonical = root
        .canonicalize()
        .unwrap_or_else(|_| fail("MEMORY_PROJECT_MISSING", "use an existing project root"));
    digest(&canonical.to_string_lossy())[7..23].to_string()
}

pub(super) fn db_path(root: &Path, global: bool) -> PathBuf {
    if global {
        home_dir().join("global/index.sqlite")
    } else {
        home_dir()
            .join("projects")
            .join(project_id(root))
            .join("index.sqlite")
    }
}

pub(super) fn memory_dir(root: &Path) -> PathBuf {
    root.join("memory")
}

pub(super) fn category_file(root: &Path, category: &str) -> PathBuf {
    memory_dir(root).join(format!("{}.jsonl", category))
}

pub(super) fn atomic_write(path: &Path, text: &str) {
    if let Err(error) = atomic_write_result(path, text) {
        fail(&error.code, &error.next);
    }
}

pub(super) fn atomic_write_result(path: &Path, text: &str) -> Result<(), MemoryError> {
    if let Some(parent) = path.parent() {
        if fs::symlink_metadata(parent)
            .map(|metadata| metadata.file_type().is_symlink())
            .unwrap_or(false)
        {
            return Err(MemoryError::new(
                "MEMORY_SOURCE_SYMLINK",
                "replace the memory source directory with a project-owned directory",
                "replace the memory source directory with a project-owned directory",
            ));
        }
        fs::create_dir_all(parent).map_err(|error| {
            MemoryError::new(
                "MEMORY_WRITE_FAILED",
                error.to_string(),
                "repair memory permissions",
            )
        })?;
    }
    if fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err(MemoryError::new(
            "MEMORY_SOURCE_SYMLINK",
            "replace the memory source with a project-owned regular file",
            "replace the memory source with a project-owned regular file",
        ));
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let staging = path.with_extension(format!("staging.{}.{}", std::process::id(), nonce));
    let result = fs::write(&staging, text).and_then(|()| fs::rename(&staging, path));
    if let Err(error) = result {
        let mut message = format!("writing {} failed ({error})", path.display());
        if let Err(cleanup_error) = fs::remove_file(&staging) {
            if cleanup_error.kind() != std::io::ErrorKind::NotFound {
                message.push_str(&format!(
                    ". Cleanup of {} failed ({cleanup_error})",
                    staging.display()
                ));
            }
        }
        return Err(MemoryError::new(
            "MEMORY_WRITE_FAILED",
            message,
            "repair memory permissions",
        ));
    }
    Ok(())
}

pub(super) fn read_entries(root: &Path, category: &str) -> Vec<Value> {
    assert_memory_dir(root);
    let path = category_file(root, category);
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
        .flat_map(|category| read_entries(root, category))
        .collect()
}

fn scope_dir(root: &Path, global: bool) -> PathBuf {
    if global {
        home_dir().join("global")
    } else {
        memory_dir(root)
    }
}
pub(super) fn all_global_entries() -> Vec<Value> {
    let root = scope_dir(Path::new("."), true);
    CATEGORIES
        .iter()
        .flat_map(|category| {
            let path = root.join(format!("{}.jsonl", category));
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

/// Return one effective version per ID without destroying the append-only
/// source history. The last event owns content and timestamps; tags, source
/// references, and declared/semantic relations are monotonic unions.
fn effective_entries(entries: Vec<Value>) -> Vec<Value> {
    let mut effective = BTreeMap::<String, Value>::new();
    let mut categories = BTreeMap::<String, String>::new();
    for value in entries {
        let id = entry_id(&value);
        assert_id(&id);
        let current_category = category(
            value
                .get("category")
                .and_then(Value::as_str)
                .unwrap_or("knowledge"),
        )
        .to_string();
        if let Some(previous_category) = categories.get(&id) {
            if previous_category != &current_category {
                fail(
                    "MEMORY_CATEGORY_CHANGE",
                    "keep one category per memory ID or create a new ID",
                );
            }
        } else {
            categories.insert(id.clone(), current_category);
        }
        if let Some(previous) = effective.get(&id) {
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
            if merged.get("title").and_then(Value::as_str).is_none() {
                if let Some(title) = previous.get("title") {
                    merged["title"] = title.clone();
                }
            }
            if merged.get("created_at").and_then(Value::as_str).is_none() {
                if let Some(created_at) = previous.get("created_at") {
                    merged["created_at"] = created_at.clone();
                }
            }
            if merged.get("updated_at").and_then(Value::as_str).is_none() {
                if let Some(updated_at) = previous.get("updated_at") {
                    merged["updated_at"] = updated_at.clone();
                }
            }
            for field in [
                "memory_level",
                "review_status",
                "review_evidence",
                "detail_path",
            ] {
                if merged.get(field).is_none() {
                    if let Some(previous_value) = previous.get(field) {
                        merged[field] = previous_value.clone();
                    }
                }
            }
            effective.insert(id, merged);
        } else {
            effective.insert(id, value);
        }
    }
    effective.into_values().collect()
}

pub(super) fn effective_entries_for_scope(root: &Path, global: bool) -> Vec<Value> {
    if global {
        effective_entries(all_global_entries())
    } else {
        effective_entries(all_entries(root))
    }
}

pub(super) fn source_digest(root: &Path, global: bool) -> String {
    source_digest_result(root, global).unwrap_or_else(|error| fail(&error.code, &error.next))
}

pub(super) fn source_digest_result(root: &Path, global: bool) -> Result<String, MemoryError> {
    let base = scope_dir(root, global);
    let mut source = String::new();
    for category in CATEGORIES {
        let path = base.join(format!("{}.jsonl", category));
        if fs::symlink_metadata(&path)
            .map(|metadata| metadata.file_type().is_symlink())
            .unwrap_or(false)
        {
            return Err(MemoryError::new(
                "MEMORY_SOURCE_SYMLINK",
                "replace the memory source with a project-owned regular file",
                "replace the memory source with a project-owned regular file",
            ));
        }
        if path.is_file() {
            source.push_str(category);
            source.push('\0');
            source.push_str(&fs::read_to_string(path).map_err(|error| {
                MemoryError::new(
                    "MEMORY_SOURCE_INVALID",
                    error.to_string(),
                    "repair the memory JSONL source",
                )
            })?);
            source.push('\0');
        }
    }
    Ok(digest(&source))
}

pub(super) fn tags(value: &Value) -> Vec<String> {
    let mut tags = value
        .get("tags")
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();
    tags.sort();
    tags.dedup();
    tags
}

pub(super) fn refs(value: &Value) -> Vec<String> {
    let mut refs = value
        .get("source_refs")
        .or_else(|| value.get("sources"))
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();
    refs.sort();
    refs.dedup();
    refs
}

pub(super) fn entry_id(value: &Value) -> String {
    value
        .get("id")
        .or_else(|| value.get("memory_id"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| fail("MEMORY_ENTRY_ID_REQUIRED", "declare id or memory_id"))
        .to_string()
}

pub(super) fn entry_text(value: &Value) -> String {
    for key in [
        "content",
        "text",
        "summary",
        "lesson",
        "decision",
        "observation",
    ] {
        if let Some(text) = value
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
        {
            return text.to_string();
        }
    }
    fail("MEMORY_ENTRY_CONTENT_REQUIRED", "declare content or text")
}

pub(super) fn edge_values(value: &Value) -> Vec<(String, String, Option<f64>, Option<String>)> {
    let mut edges = Vec::new();
    for (key, relation) in [
        ("related_ids", "declared"),
        ("relations", "declared"),
        ("semantic_relations", "candidate_semantic"),
    ] {
        let Some(values) = value.get(key).and_then(Value::as_array) else {
            continue;
        };
        for related in values {
            let (target, edge_type, score, model_revision) = if let Some(target) = related.as_str()
            {
                (target.to_string(), "related_to".to_string(), None, None)
            } else {
                let target = related
                    .get("to_id")
                    .or_else(|| related.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| fail("MEMORY_EDGE_INVALID", "declare a target memory ID"))
                    .to_string();
                (
                    target,
                    related
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("related_to")
                        .to_string(),
                    related.get("score").and_then(Value::as_f64),
                    related
                        .get("model_revision")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned),
                )
            };
            assert_id(&target);
            edges.push((
                target,
                format!("{}:{}", relation, edge_type),
                score,
                model_revision.or_else(|| {
                    (relation == "candidate_semantic").then(|| "unconfigured".to_string())
                }),
            ));
        }
    }
    edges
}

pub(super) fn init_schema(connection: &Connection) {
    init_schema_result(connection).unwrap_or_else(|error| fail(&error.code, &error.next));
}

pub(super) fn init_schema_result(connection: &Connection) -> Result<(), MemoryError> {
    connection
        .execute_batch(
            "PRAGMA foreign_keys=ON;
             CREATE TABLE IF NOT EXISTS memory_nodes (
               id TEXT PRIMARY KEY,
               category TEXT NOT NULL,
               title TEXT NOT NULL,
               content TEXT NOT NULL,
               tags_json TEXT NOT NULL,
               source_refs_json TEXT NOT NULL,
               importance INTEGER NOT NULL,
               layer INTEGER NOT NULL,
               created_at TEXT NOT NULL,
               updated_at TEXT NOT NULL,
               project_id TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS memory_edges (
               from_id TEXT NOT NULL,
               to_id TEXT NOT NULL,
               relation TEXT NOT NULL,
               edge_type TEXT NOT NULL,
               source TEXT NOT NULL,
               score REAL,
               model_revision TEXT,
               PRIMARY KEY(from_id, to_id, relation, edge_type)
             );
             CREATE VIRTUAL TABLE IF NOT EXISTS fts_entries USING fts5(
               id UNINDEXED, category, title, content, tags
             );
             CREATE TABLE IF NOT EXISTS vec_entries (
               id TEXT PRIMARY KEY,
               model_revision TEXT NOT NULL,
               dimension INTEGER NOT NULL,
               vector BLOB,
               content_hash TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS index_profile (
               key TEXT PRIMARY KEY,
               value TEXT NOT NULL
             );",
        )
        .map_err(|error| {
            MemoryError::new(
                "MEMORY_INDEX_SCHEMA_FAILED",
                error.to_string(),
                "repair the local SQLite runtime",
            )
        })?;
    let columns = connection
        .prepare("PRAGMA table_info(memory_nodes)")
        .map_err(|error| {
            MemoryError::new(
                "MEMORY_INDEX_SCHEMA_FAILED",
                error.to_string(),
                "repair the local SQLite runtime",
            )
        })?
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|error| {
            MemoryError::new(
                "MEMORY_INDEX_SCHEMA_FAILED",
                error.to_string(),
                "repair the local SQLite runtime",
            )
        })?
        .filter_map(Result::ok)
        .collect::<BTreeSet<_>>();
    if !columns.contains("review_status") {
        connection
            .execute(
                "ALTER TABLE memory_nodes ADD COLUMN review_status TEXT NOT NULL DEFAULT 'unreviewed'",
                [],
            )
            .map_err(|error| {
                MemoryError::new(
                    "MEMORY_INDEX_SCHEMA_FAILED",
                    error.to_string(),
                    "repair the local SQLite runtime",
                )
            })?;
    }
    if !columns.contains("detail_path") {
        connection
            .execute(
                "ALTER TABLE memory_nodes ADD COLUMN detail_path TEXT NOT NULL DEFAULT ''",
                [],
            )
            .map_err(|error| {
                MemoryError::new(
                    "MEMORY_INDEX_SCHEMA_FAILED",
                    error.to_string(),
                    "repair the local SQLite runtime",
                )
            })?;
    }
    Ok(())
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

pub(super) fn sync_index_from_entries(
    root: &Path,
    global: bool,
    entries: &[Value],
) -> Result<Value, MemoryError> {
    let path = db_path(root, global);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            MemoryError::new(
                "MEMORY_INDEX_WRITE_FAILED",
                error.to_string(),
                "repair memory index permissions",
            )
        })?;
    }
    let connection = Connection::open(&path).map_err(|error| {
        MemoryError::new(
            "MEMORY_INDEX_OPEN_FAILED",
            error.to_string(),
            "repair the local SQLite runtime",
        )
    })?;
    init_schema_result(&connection)?;
    connection
        .execute("DELETE FROM memory_nodes", [])
        .map_err(|error| {
            MemoryError::new(
                "MEMORY_INDEX_WRITE_FAILED",
                error.to_string(),
                "repair the local SQLite runtime",
            )
        })?;
    connection
        .execute("DELETE FROM fts_entries", [])
        .map_err(|error| {
            MemoryError::new(
                "MEMORY_INDEX_WRITE_FAILED",
                error.to_string(),
                "repair the local SQLite runtime",
            )
        })?;
    connection
        .execute("DELETE FROM memory_edges", [])
        .map_err(|error| {
            MemoryError::new(
                "MEMORY_INDEX_WRITE_FAILED",
                error.to_string(),
                "repair the local SQLite runtime",
            )
        })?;
    let source_digest = source_digest_result(root, global)?;
    for value in entries {
        let id = entry_id(value);
        assert_id(&id);
        write_detail(root, global, value)?;
        let cat = category(
            value
                .get("category")
                .and_then(Value::as_str)
                .unwrap_or("knowledge"),
        );
        let content = entry_text(value);
        let title = value.get("title").and_then(Value::as_str).unwrap_or(&id);
        let tags = tags(value);
        let refs = refs(value);
        let importance = value
            .get("importance")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .clamp(0, 100);
        let layer = memory_level(value);
        let status = review_status(value);
        let detail = detail_display_path(global, &id, layer);
        let created = value
            .get("created_at")
            .and_then(Value::as_str)
            .unwrap_or("");
        let updated = value
            .get("updated_at")
            .and_then(Value::as_str)
            .unwrap_or(created);
        connection.execute(
            "INSERT OR REPLACE INTO memory_nodes (id,category,title,content,tags_json,source_refs_json,importance,layer,created_at,updated_at,project_id,review_status,detail_path) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![id, cat, title, content, serde_json::to_string(&tags).unwrap(), serde_json::to_string(&refs).unwrap(), importance, layer, created, updated, if global { "global".to_string() } else { project_id(root) }, status, detail],
        ).map_err(|error| {
            MemoryError::new(
                "MEMORY_INDEX_WRITE_FAILED",
                error.to_string(),
                "repair memory entry fields",
            )
        })?;
        connection
            .execute(
                "INSERT INTO fts_entries (id,category,title,content,tags) VALUES (?1,?2,?3,?4,?5)",
                params![id, cat, title, content, tags.join(" ")],
            )
            .map_err(|error| {
                MemoryError::new(
                    "MEMORY_INDEX_WRITE_FAILED",
                    error.to_string(),
                    "repair the local SQLite runtime",
                )
            })?;
        for (target, edge_type, score, model_revision) in edge_values(value) {
            let relation = edge_type
                .split(':')
                .next()
                .unwrap_or("declared")
                .to_string();
            let edge_type = edge_type
                .split_once(':')
                .map(|(_, edge_type)| edge_type)
                .unwrap_or("related_to");
            connection
                .execute(
                    "INSERT OR REPLACE INTO memory_edges (from_id,to_id,relation,edge_type,source,score,model_revision) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                    params![id, target, relation, edge_type, if relation == "candidate_semantic" { "wemm-adapter" } else { "memory-entry" }, score, model_revision],
                )
                .map_err(|error| {
                    MemoryError::new(
                        "MEMORY_INDEX_WRITE_FAILED",
                        error.to_string(),
                        "repair a memory relation",
                    )
                })?;
        }
    }
    let index_path = write_memory_index(root, global, entries)?;
    connection
        .execute(
            "INSERT OR REPLACE INTO index_profile (key,value) VALUES ('schema_version',?1)",
            params![MEMORY_SCHEMA_VERSION],
        )
        .map_err(|error| {
            MemoryError::new(
                "MEMORY_INDEX_WRITE_FAILED",
                error.to_string(),
                "repair the local SQLite runtime",
            )
        })?;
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
    ] {
        connection
            .execute(
                "INSERT OR REPLACE INTO index_profile (key,value) VALUES (?1,?2)",
                params![key, value],
            )
            .map_err(|error| {
                MemoryError::new(
                    "MEMORY_INDEX_WRITE_FAILED",
                    error.to_string(),
                    "repair the local SQLite runtime",
                )
            })?;
    }
    connection
        .execute(
            "INSERT OR REPLACE INTO index_profile (key,value) VALUES ('source_digest',?1)",
            params![source_digest],
        )
        .map_err(|error| {
            MemoryError::new(
                "MEMORY_INDEX_WRITE_FAILED",
                error.to_string(),
                "repair the local SQLite runtime",
            )
        })?;
    Ok(
        json!({"database": path, "index": index_path, "scope": if global { "global" } else { "project" }, "entries": entries.len(), "source_digest": source_digest, "semantic_backend": "wemm-adapter", "semantic_status": "candidate-only"}),
    )
}

pub(super) mod cli;
pub(super) mod governance;
pub use cli::run;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_project_creates_index_and_rejects_non_dir_or_symlink() {
        let root = std::env::temp_dir().join(format!(
            "appsdk-memory-unit-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();

        assert!(initialize_project(&root).is_ok());
        assert!(root.join("memory/index.md").is_file());
        // Idempotent second call succeeds without failing.
        assert!(initialize_project(&root).is_ok());

        let bad_root = root.join("non-dir");
        fs::create_dir_all(&bad_root).unwrap();
        fs::write(bad_root.join("memory"), "not a directory").unwrap();
        assert_eq!(initialize_project(&bad_root), Err("MEMORY_DIR_INVALID"));

        #[cfg(unix)]
        {
            let sym_root = root.join("symlink-root");
            fs::create_dir_all(&sym_root).unwrap();
            std::os::unix::fs::symlink(&root, sym_root.join("memory")).unwrap();
            assert_eq!(initialize_project(&sym_root), Err("MEMORY_DIR_SYMLINK"));
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn memory_valid_id_and_digest_match_primitives() {
        assert!(valid_id("L3/appsdk-note_1.md"));
        assert!(!valid_id(""));
        assert!(!valid_id("bad id with space"));
        let h = digest("memory-body");
        assert!(h.starts_with("sha256:"));
        assert_eq!(h.len(), 71);
    }
}
