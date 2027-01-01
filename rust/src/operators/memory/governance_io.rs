//! File-locking preflight and SQLite index projection for memory governance commits.

use super::governance::{chip, invalid, prepare, Candidate, MemoryChange, Receipt};
use super::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs::OpenOptions;

pub(super) struct Pending {
    pub(super) lock: fs::File,
    pub(super) files: BTreeMap<PathBuf, String>,
    pub(super) updates: Vec<Value>,
}

fn io_err(e: std::io::Error) -> MemoryError {
    MemoryError::new("MEMORY_WRITE_FAILED", e.to_string(), "check memory storage")
}

fn open_preflight_lock(
    root: &Path,
    global: bool,
) -> Result<(PathBuf, PathBuf, fs::File, Value), MemoryError> {
    if !global {
        assert_memory_dir(root);
    }
    let base = std::path::absolute(scope_dir(root, global)).map_err(io_err)?;
    let lock_path = base.join(".write.lock");
    let anchor =
        std::path::absolute(if global { home_dir() } else { root.to_owned() }).map_err(io_err)?;
    crate::skeleton::platform::validate_contained_path(&anchor, &lock_path)
        .map_err(|_| invalid("MEMORY_SOURCE_SYMLINK"))?;
    fs::create_dir_all(&base).map_err(io_err)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path)
        .map_err(io_err)?;
    lock.lock().map_err(io_err)?;
    let canonical = anchor.canonicalize().map_err(io_err)?;
    let scope = if global {
        json!({"kind":"global","home":canonical})
    } else {
        json!({"kind":"project","root":canonical})
    };
    Ok((base, anchor, lock, scope))
}

fn stage_change_entry(
    base: &Path,
    anchor: &Path,
    files: &mut BTreeMap<PathBuf, String>,
    entry: &Value,
) -> Result<(), MemoryError> {
    let cat = entry["category"]
        .as_str()
        .ok_or_else(|| invalid("MEMORY_CATEGORY_INVALID"))?;
    let path = base.join(format!("{cat}.jsonl"));
    crate::skeleton::platform::validate_contained_path(anchor, &path)
        .map_err(|_| invalid("MEMORY_SOURCE_SYMLINK"))?;
    let text = match files.entry(path) {
        std::collections::btree_map::Entry::Occupied(file) => file.into_mut(),
        std::collections::btree_map::Entry::Vacant(file) => {
            let text = match fs::read_to_string(file.key()) {
                Ok(text) => text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(io_err(e)),
            };
            file.insert(text)
        }
    };
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&entry.to_string());
    text.push('\n');
    Ok(())
}

pub(super) fn preflight(
    root: &Path,
    global: bool,
    changes: Vec<MemoryChange>,
) -> Result<Pending, MemoryError> {
    let (base, anchor, lock, scope) = open_preflight_lock(root, global)?;
    let mut current: BTreeMap<_, _> = effective_entries_for_scope(root, global)
        .into_iter()
        .map(|v| (entry_id(&v), v))
        .collect();
    let mut files = BTreeMap::new();
    let mut updates = Vec::new();
    for change in changes {
        let id = entry_id(&change.patch);
        assert_id(&id);
        let previous = current.get(&id);
        let entry = prepare(&Candidate {
            previous,
            change,
            scope: &scope,
        })?;
        let deduplicated = previous == Some(&entry);
        if !deduplicated {
            stage_change_entry(&base, &anchor, &mut files, &entry)?;
        }
        updates.push(json!({"id":id,"deduplicated":deduplicated,"status":if deduplicated{"deduplicated"}else{"written"},
            "memory_level":memory_level(&entry),"review_status":review_status(&entry),
            "revision":entry["rule_control"]["revision"],"approval_applied":entry["rule_control"]["approval"]["state"]=="approved"}));
        current.insert(id, entry);
    }
    if !global {
        chip()
            .and_then(|c| c.project.check_count(current.len()))
            .map_err(invalid)?;
    }
    Ok(Pending {
        lock,
        files,
        updates,
    })
}

pub(super) fn project_index(
    root: &Path,
    global: bool,
    committed: bool,
    updates: Vec<Value>,
) -> Receipt {
    if committed {
        sync_index_rebuild_only(root, global).map_err(|e| {
            MemoryError::new(
                "MEMORY_COMMITTED_INDEX_FAILED",
                e.message,
                "run project-memory index --rebuild-only",
            )
        })?;
    }
    Ok(json!({"status":"complete","committed":committed,"updates":updates}))
}
