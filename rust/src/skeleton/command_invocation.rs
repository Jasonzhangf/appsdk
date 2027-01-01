use serde_json::json;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

fn validate_log_root(root: &Path) -> Result<(), String> {
    match fs::metadata(root) {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Err("root:NotFound".to_owned())
        }
        Err(error) => Err(format!("root:{:?}", error.kind())),
        Ok(_) => Err("root:not_directory".to_owned()),
    }
}

fn validate_log_path(root: &Path, path: &Path) -> Result<(), String> {
    use crate::skeleton::platform::{validate_contained_path, PathBoundaryError};
    validate_contained_path(root, path).map_err(|error| match error {
        PathBoundaryError::BaseLink(_) | PathBoundaryError::BaseNotDirectory(_) => {
            "root:boundary".to_owned()
        }
        _ => "path:boundary".to_owned(),
    })?;
    fs::create_dir_all(root.join(".appsdk-control"))
        .map_err(|error| format!("mkdir:{:?}", error.kind()))?;
    validate_contained_path(root, path).map_err(|_| "path:boundary".to_owned())?;
    match fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.is_file() => Err("path:not_regular_file".to_owned()),
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("path:{:?}", error.kind()))
        }
        _ => Ok(()),
    }
}

fn serialize_invocation_line(
    command: &str,
    started_at: &str,
    elapsed_ms: Option<u128>,
    selection: Option<(&str, &str)>,
    outcome: &str,
    error_code: Option<&str>,
) -> Result<Vec<u8>, String> {
    let mut record = json!({
        "command": command,
        "started_at": started_at,
        "outcome": outcome,
    });
    if let Some(elapsed_ms) = elapsed_ms {
        record["elapsed_ms"] = json!(elapsed_ms);
    }
    if let Some((field, value)) = selection {
        record[field] = json!(value);
    }
    if let Some(error_code) = error_code {
        record["error_code"] = json!(error_code);
    }
    let mut line = serde_json::to_vec(&record).map_err(|_| "serialize:json".to_owned())?;
    line.push(b'\n');
    Ok(line)
}

pub(crate) fn append_command_invocation(
    root: &Path,
    command: &str,
    started_at: &str,
    elapsed_ms: Option<u128>,
    selection: Option<(&str, &str)>,
    outcome: &str,
    error_code: Option<&str>,
) -> Result<(), String> {
    let root = absolute_log_root(root)?;
    let path = root.join(".appsdk-control/command-invocations.jsonl");
    validate_log_root(&root)?;
    validate_log_path(&root, &path)?;
    let line = serialize_invocation_line(
        command, started_at, elapsed_ms, selection, outcome, error_code,
    )?;
    let mut file = fs::OpenOptions::new()
        .read(true)
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|error| format!("open:{:?}", error.kind()))?;
    crate::skeleton::platform::try_lock_exclusive(&file).map_err(|error| match error {
        crate::skeleton::platform::LockAttemptError::WouldBlock => "lock:would_block".to_owned(),
        crate::skeleton::platform::LockAttemptError::Io(error) => {
            format!("lock:{:?}", error.kind())
        }
    })?;
    file.write_all(&line)
        .map_err(|error| format!("append:{:?}", error.kind()))
}

fn absolute_log_root(root: &Path) -> Result<PathBuf, String> {
    if root.is_absolute() {
        return Ok(root.to_path_buf());
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(root))
        .map_err(|error| format!("root:{:?}", error.kind()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "appsdk-command-invocation-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ))
    }

    #[test]
    fn invoked_record_omits_elapsed_time() {
        let root = temp_root("invoked");
        fs::create_dir_all(&root).unwrap();
        append_command_invocation(
            &root,
            "verify",
            "2026-11-10T00:00:00Z",
            None,
            Some(("selection", "admission")),
            "invoked",
            None,
        )
        .unwrap();
        let raw =
            fs::read_to_string(root.join(".appsdk-control/command-invocations.jsonl")).unwrap();
        let record: serde_json::Value = serde_json::from_str(raw.trim()).unwrap();
        assert_eq!(record["command"], "verify");
        assert_eq!(record["outcome"], "invoked");
        assert_eq!(record["selection"], "admission");
        assert!(record.get("elapsed_ms").is_none());
        assert!(record.get("error_code").is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_root_is_not_created() {
        let root = temp_root("missing-root");
        let error = append_command_invocation(
            &root,
            "verify",
            "2026-11-10T00:00:00Z",
            None,
            Some(("selection", "default")),
            "invoked",
            None,
        )
        .unwrap_err();
        assert_eq!(error, "root:NotFound");
        assert!(!root.exists());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_root_is_not_written_through() {
        use std::os::unix::fs::symlink;

        let base = temp_root("symlink-root");
        let outside = base.join("outside");
        fs::create_dir_all(&outside).unwrap();
        let sentinel = outside.join("command-invocations.jsonl");
        fs::write(&sentinel, "keep this content\n").unwrap();
        let linked_root = base.join("linked-root");
        symlink(&outside, &linked_root).unwrap();
        let error = append_command_invocation(
            &linked_root,
            "verify",
            "2026-11-10T00:00:00Z",
            None,
            Some(("selection", "default")),
            "invoked",
            None,
        )
        .unwrap_err();
        assert_eq!(error, "root:boundary");
        assert_eq!(
            fs::read_to_string(&sentinel).unwrap(),
            "keep this content\n"
        );
        fs::remove_dir_all(base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_control_directory_is_not_written_through() {
        use std::os::unix::fs::symlink;

        let base = temp_root("symlink-control");
        let outside = base.join("outside");
        fs::create_dir_all(&outside).unwrap();
        let sentinel = outside.join("command-invocations.jsonl");
        fs::write(&sentinel, "keep this content\n").unwrap();
        let root = base.join("root");
        fs::create_dir_all(&root).unwrap();
        symlink(&outside, root.join(".appsdk-control")).unwrap();
        let error = append_command_invocation(
            &root,
            "verify",
            "2026-11-10T00:00:00Z",
            None,
            Some(("selection", "default")),
            "invoked",
            None,
        )
        .unwrap_err();
        assert_eq!(error, "path:boundary");
        assert_eq!(
            fs::read_to_string(&sentinel).unwrap(),
            "keep this content\n"
        );
        fs::remove_dir_all(base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_log_target_is_not_written_through() {
        use std::os::unix::fs::symlink;

        let base = temp_root("symlink-target");
        let outside = base.join("outside");
        fs::create_dir_all(&outside).unwrap();
        let sentinel = outside.join("command-invocations.jsonl");
        fs::write(&sentinel, "keep this content\n").unwrap();
        let root = base.join("root");
        fs::create_dir_all(root.join(".appsdk-control")).unwrap();
        symlink(
            &sentinel,
            root.join(".appsdk-control/command-invocations.jsonl"),
        )
        .unwrap();
        let error = append_command_invocation(
            &root,
            "verify",
            "2026-11-10T00:00:00Z",
            None,
            Some(("selection", "default")),
            "invoked",
            None,
        )
        .unwrap_err();
        assert_eq!(error, "path:boundary");
        assert_eq!(
            fs::read_to_string(&sentinel).unwrap(),
            "keep this content\n"
        );
        fs::remove_dir_all(base).unwrap();
    }
}

// One synchronous public invocation per CLI thread. Only registered names and
// the parsed project root reach the audit sink. Raw argv never does.
struct Invocation {
    name: String,
    root: Option<PathBuf>,
    started_at: String,
    start: std::time::Instant,
}
thread_local! {
    static ACTIVE: std::cell::RefCell<Option<Invocation>> = const {std::cell::RefCell::new(None)};
}
pub(crate) fn begin(name: impl Into<String>) {
    ACTIVE.with(|slot| {
        *slot.borrow_mut() = Some(Invocation {
            name: name.into(),
            root: None,
            started_at: chrono::Utc::now().to_rfc3339(),
            start: std::time::Instant::now(),
        })
    });
}
pub(crate) fn project(root: &Path) {
    ACTIVE.with(|slot| {
        if let Some(call) = slot.borrow_mut().as_mut() {
            call.root = Some(root.to_owned())
        }
    });
}
pub(crate) fn finish(error: Option<&str>) {
    let Some(call) = ACTIVE.with(|slot| slot.take()) else {
        return;
    };
    let Some(root) = call.root else { return };
    let code = error.map(|s| {
        s.split(':')
            .next()
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 80
                    && s.bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            })
            .unwrap_or("COMMAND_FAILED")
    });
    if let Err(e) = append_command_invocation(
        &root,
        &call.name,
        &call.started_at,
        Some(call.start.elapsed().as_millis()),
        None,
        if error.is_none() { "success" } else { "error" },
        code,
    ) {
        eprintln!("COMMAND_INVOCATION_LOG_WRITE_FAILED:{e}");
    }
}
