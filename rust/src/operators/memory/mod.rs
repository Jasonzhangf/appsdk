//! Independent, local project-memory index.
//!
//! Durable memory is human-readable JSONL under `memory/`. SQLite is a
//! rebuildable projection. Pure scoring/validation rules live in `policy.rs`.

pub(super) mod details;
mod details_parse;
mod entry_fields;
pub(super) mod index_md;
mod migration;
pub(super) mod ops_query;
pub(super) mod ops_verify;
pub(super) mod ops_write;
pub(crate) mod policy;
mod source_refs;
pub(super) mod sqlite;
pub(super) mod store;
use details::read_selected_details;
use entry_fields::{edge_values, entry_id, entry_text, refs, tags};
use migration::{migration, read_migration_record};
use policy::{
    is_valid_category, memory_level_of as memory_level, review_status_of as review_status,
    CATEGORIES, MEMORY_SCHEMA_VERSION, SKILL_DESCRIPTION_BASE_SLOTS, TEXT_FIELDS,
};
use sqlite::{init_schema, sync_index, sync_index_rebuild_only};
use store::{all_entries, effective_entries_for_scope, source_digest, source_digest_result};

use serde_json::Value;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MIGRATION_RECORD: &str = "memory/migration.json";
const LEGACY_MEMORY_SOURCES: [&str; 2] = ["memory/entries.jsonl", "memory/memories.jsonl"];
const DETAIL_MARKER_PREFIX: &str = "<!-- project-memory:v1 ";
const DETAIL_END_MARKER: &str = "<!-- project-memory:end -->";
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
    if is_symlink_path(&directory) {
        return Err("MEMORY_DIR_SYMLINK");
    }
    if directory.exists() && !directory.is_dir() {
        return Err("MEMORY_DIR_INVALID");
    }
    fs::create_dir_all(&directory).map_err(|_| "MEMORY_INDEX_WRITE_FAILED")?;
    let path = directory.join("index.md");
    if is_symlink_path(&path) {
        return Err("MEMORY_INDEX_SYMLINK");
    }
    if !path.exists() {
        fs::write(path, INDEX_TEMPLATE).map_err(|_| "MEMORY_INDEX_WRITE_FAILED")?;
    }
    Ok(())
}

pub(super) fn assert_memory_dir(root: &Path) {
    let directory = root.join("memory");
    if is_symlink_path(&directory) {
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
        serde_json::json!({"error": code, "retry_allowed": false, "next": next})
    );
    std::process::exit(1);
}

pub(super) fn output(value: &Value) {
    let text = serde_json::to_string_pretty(value)
        .unwrap_or_else(|_| fail("MEMORY_OUTPUT_INVALID", "report invalid JSON output"));
    println!("{text}");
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
    if is_valid_category(value) {
        value
    } else {
        fail(
            "MEMORY_CATEGORY_INVALID",
            "use plan, path, knowledge, or lesson",
        );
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

pub(super) fn project_id(root: &Path) -> String {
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

pub(super) fn run_notes_path(run_id: &str, next: &str) -> PathBuf {
    assert_id(run_id);
    let path = collab_home_dir()
        .join("runs")
        .join(run_id)
        .join("notes.jsonl");
    if !path.is_file() {
        fail("MEMORY_RUN_NOT_FOUND", next);
    }
    path
}

pub(super) fn is_symlink_path(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
}

fn ensure_write_parent(path: &Path) -> Result<(), MemoryError> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    if is_symlink_path(parent) {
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
    })
}

fn cleanup_failed_write(path: &Path, staging: &Path, error: std::io::Error) -> MemoryError {
    let mut message = format!("writing {} failed ({error})", path.display());
    if let Err(cleanup_error) = fs::remove_file(staging) {
        if cleanup_error.kind() != std::io::ErrorKind::NotFound {
            message.push_str(&format!(
                ". Cleanup of {} failed ({cleanup_error})",
                staging.display()
            ));
        }
    }
    MemoryError::new("MEMORY_WRITE_FAILED", message, "repair memory permissions")
}

pub(super) fn atomic_write_result(path: &Path, text: &str) -> Result<(), MemoryError> {
    ensure_write_parent(path)?;
    if is_symlink_path(path) {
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
    fs::write(&staging, text)
        .and_then(|()| fs::rename(&staging, path))
        .map_err(|error| cleanup_failed_write(path, &staging, error))
}

pub(super) fn scope_dir(root: &Path, global: bool) -> PathBuf {
    if global {
        home_dir().join("global")
    } else {
        memory_dir(root)
    }
}

pub(super) mod cli;
mod cli_parsers;
pub(super) mod governance;
mod governance_io;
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
