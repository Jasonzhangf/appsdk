use super::*;
use std::fs::OpenOptions;
use std::io::Write;

#[derive(Clone, Debug)]
pub(super) struct ReviewRequest {
    pub(super) status: String,
    pub(super) level: i64,
    pub(super) evidence: Vec<String>,
}

#[derive(Clone, Debug)]
pub(super) struct MemoryChange {
    pub(super) patch: Value,
    pub(super) review: Option<ReviewRequest>,
}

pub(super) fn emit_error(error: MemoryError) -> ! {
    fail(&error.code, &error.message)
}

pub(super) fn submit_change(
    root: &Path,
    global: bool,
    patch: Value,
    review: Option<ReviewRequest>,
    _allow_approval: bool,
    _force_rule_operation: bool,
) -> Result<Value, MemoryError> {
    let result = submit_batch(root, global, vec![MemoryChange { patch, review }])?;
    Ok(result
        .get("updates")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .cloned()
        .unwrap_or(result))
}

pub(super) fn submit_batch(
    root: &Path,
    global: bool,
    changes: Vec<MemoryChange>,
) -> Result<Value, MemoryError> {
    let base_dir = if global {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.to_path_buf())
            .join(".appsdk")
            .join("memory")
    } else {
        memory_dir(root)
    };
    fs::create_dir_all(&base_dir).map_err(|error| {
        MemoryError::new(
            "MEMORY_DIR_CREATE_FAILED",
            error.to_string(),
            "check permissions",
        )
    })?;
    let mut updates = Vec::new();
    for change in changes {
        let mut entry = change.patch;
        if let Some(review) = change.review {
            entry["review_status"] = json!(review.status);
            entry["review_level"] = json!(review.level);
            entry["review_evidence"] = json!(review.evidence);
        }
        let category = entry
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or("notes");
        let path = base_dir.join(format!("{category}.jsonl"));
        let existing = read_jsonl_source(&path);
        let id = entry_id(&entry);
        let deduplicated = existing.iter().any(|item| entry_id(item) == id);
        if !deduplicated {
            let line = serde_json::to_string(&entry).map_err(|error| {
                MemoryError::new("MEMORY_ENCODE_FAILED", error.to_string(), "fix entry json")
            })?;
            let mut file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .map_err(|error| {
                    MemoryError::new(
                        "MEMORY_WRITE_FAILED",
                        error.to_string(),
                        "check permissions",
                    )
                })?;
            writeln!(file, "{line}").map_err(|error| {
                MemoryError::new(
                    "MEMORY_WRITE_FAILED",
                    error.to_string(),
                    "check permissions",
                )
            })?;
        }
        updates.push(json!({
            "id": id,
            "deduplicated": deduplicated,
            "status": if deduplicated { "deduplicated" } else { "written" },
        }));
    }
    Ok(json!({ "status": "complete", "updates": updates }))
}
