use super::GoalScope;
use crate::skeleton::platform;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) struct GoalLock {
    _file: fs::File,
    path: PathBuf,
}

impl GoalLock {
    pub(super) fn acquire(scope: &GoalScope) -> Result<Self, String> {
        let owner = &scope.owner;
        let control_dir = scope.control_dir();
        fs::create_dir_all(&control_dir)
            .map_err(|error| format!("GOAL_CONTROL_DIR_CREATE_FAILED:{}", error))?;
        let path = control_dir.join("long-task-goal.lock");
        for _ in 0..3 {
            let mut lock = match OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(lock) => {
                    if let Err(error) = goal_try_advisory_lock(&lock) {
                        return Err(error);
                    }
                    lock
                }
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                    let mut existing = OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&path)
                        .map_err(|open_error| format!("GOAL_LOCK_ACQUIRE_FAILED:{}", open_error))?;
                    if let Err(error) = goal_try_advisory_lock(&existing) {
                        if error == "GOAL_LOCK_BUSY" {
                            let detail = match goal_lock_metadata_from_file(&mut existing) {
                                Ok(metadata) if metadata.trim().is_empty() => {
                                    "metadata is empty".to_string()
                                }
                                Ok(metadata) => format!("metadata: {}", metadata.trim()),
                                Err(read_error) => format!("metadata unavailable: {read_error}"),
                            };
                            return Err(format!(
                                "GOAL_LOCK_BUSY: an active goal lifecycle operation holds the advisory lock; {detail}"
                            ));
                        }
                        return Err(error);
                    }
                    let original = goal_lock_metadata_from_file(&mut existing)?;
                    let recovery_reason = goal_lock_recovery_reason(&original);
                    let quarantined = control_dir.join(format!(
                        "long-task-goal.lock.recovered.{}.{}",
                        std::process::id(),
                        goal_now_ms()
                    ));
                    match fs::rename(&path, &quarantined) {
                        Ok(()) => {
                            if let Err(receipt_error) = goal_lock_recovery_receipt(
                                &control_dir,
                                &quarantined,
                                &original,
                                recovery_reason,
                            ) {
                                return Err(receipt_error);
                            }
                            continue;
                        }
                        Err(rename_error) if rename_error.kind() == ErrorKind::NotFound => {
                            continue;
                        }
                        Err(rename_error) => {
                            return Err(format!(
                                "GOAL_LOCK_STALE_RECOVERY_FAILED:{}",
                                rename_error
                            ));
                        }
                    }
                }
                Err(error) => return Err(format!("GOAL_LOCK_ACQUIRE_FAILED:{}", error)),
            };
            if let Err(error) = lock.set_len(0).and_then(|_| {
                writeln!(lock, "pid={} owner={}", std::process::id(), owner)?;
                lock.sync_all()
            }) {
                let _ = fs::remove_file(&path);
                return Err(format!("GOAL_LOCK_WRITE_FAILED:{}", error));
            }
            return Ok(Self { _file: lock, path });
        }
        Err("GOAL_LOCK_BUSY: stale lock changed during recovery".into())
    }
}

impl Drop for GoalLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
pub(super) fn goal_try_advisory_lock(file: &fs::File) -> Result<(), String> {
    match platform::try_lock_exclusive(file) {
        Ok(()) => Ok(()),
        Err(platform::LockAttemptError::WouldBlock) => Err("GOAL_LOCK_BUSY".into()),
        Err(platform::LockAttemptError::Io(error)) => {
            Err(format!("GOAL_LOCK_ADVISORY_FAILED:{error}"))
        }
    }
}

pub(super) fn goal_lock_metadata_from_file(file: &mut fs::File) -> Result<String, String> {
    file.seek(SeekFrom::Start(0))
        .map_err(|error| format!("GOAL_LOCK_METADATA_READ_FAILED:{}", error))?;
    let mut contents = String::new();
    file.read_to_string(&mut contents)
        .map_err(|error| format!("GOAL_LOCK_METADATA_READ_FAILED:{}", error))?;
    Ok(contents)
}

pub(super) fn goal_lock_metadata(contents: &str) -> Result<String, String> {
    let pid = contents
        .split_whitespace()
        .find_map(|field| field.strip_prefix("pid="))
        .ok_or_else(|| "GOAL_LOCK_METADATA_INVALID:pid missing".to_string())?;
    pid.parse::<u32>()
        .map_err(|error| format!("GOAL_LOCK_METADATA_INVALID:{}", error))?;
    let owner = contents
        .split_whitespace()
        .find_map(|field| field.strip_prefix("owner="))
        .filter(|owner| !owner.trim().is_empty())
        .ok_or_else(|| "GOAL_LOCK_METADATA_INVALID:owner missing".to_string())?;
    Ok(format!("pid={} owner={}", pid, owner))
}

pub(super) fn goal_lock_recovery_reason(original: &str) -> &'static str {
    if original.trim().is_empty() {
        "empty metadata"
    } else if goal_lock_metadata(original).is_ok() {
        "advisory lock released with stale metadata"
    } else {
        "invalid or truncated metadata"
    }
}

pub(super) fn goal_lock_recovery_receipt(
    control_dir: &Path,
    quarantined: &Path,
    original: &str,
    reason: &str,
) -> Result<(), String> {
    let receipt = control_dir.join(format!(
        "long-task-goal.lock.recovery.{}.{}.json",
        std::process::id(),
        goal_now_ms()
    ));
    let payload = serde_json::json!({
        "schema_version": 1,
        "status": "recovered",
        "reason": reason,
        "original_metadata": original,
        "quarantined_path": quarantined.to_string_lossy(),
        "recovered_by_pid": std::process::id(),
        "recovered_at": chrono::Utc::now().to_rfc3339(),
        "recovery": "The advisory lock was released by its prior process; the old path was quarantined atomically before reacquisition."
    });
    fs::write(
        &receipt,
        serde_json::to_string_pretty(&payload)
            .map_err(|error| format!("GOAL_LOCK_RECOVERY_RECEIPT_SERIALIZE_FAILED:{}", error))?
            + "\n",
    )
    .map_err(|error| format!("GOAL_LOCK_RECOVERY_RECEIPT_WRITE_FAILED:{}", error))
}

pub(super) fn goal_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}
