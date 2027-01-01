//! Atomic backup preservation, stale backup recovery, and fault-injection helpers.

use crate::fs_ops::{is_link_or_reparse, path_exists, unique_nonexistent_path};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
pub enum BackupKind {
    File,
    Directory,
}

impl BackupKind {
    fn matches(self, metadata: &fs::Metadata) -> bool {
        match self {
            Self::File => metadata.is_file(),
            Self::Directory => metadata.is_dir(),
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::File => "regular file",
            Self::Directory => "directory",
        }
    }

    fn failure_key(self) -> &'static str {
        match self {
            Self::File => "binary",
            Self::Directory => "sdk",
        }
    }

    fn remove(self, path: &Path) -> io::Result<()> {
        match self {
            Self::File => fs::remove_file(path),
            Self::Directory => fs::remove_dir_all(path),
        }
    }
}

pub fn recover_stale_backup(
    target: &Path,
    prefix: &str,
    kind: BackupKind,
    label: &str,
) -> Result<(), String> {
    let parent = target
        .parent()
        .ok_or_else(|| format!("invalid {label} installation path {}", target.display()))?;
    let backups = list_prefixed_backups(parent, prefix)?;
    if backups.is_empty() {
        return Ok(());
    }
    let rendered = backups
        .iter()
        .map(|path| format!("`{}`", path.display()))
        .collect::<Vec<_>>()
        .join(", ");
    if path_exists(target)? {
        return Err(format!(
            "stale {label} backup(s) found at {rendered} while target `{}` exists; refusing to overwrite either. Inspect both paths, keep the desired copy at the target, and remove or rename the backup(s) before retrying",
            target.display()
        ));
    }
    if backups.len() != 1 {
        return Err(format!(
            "multiple stale {label} backups found at {rendered} while target `{}` is missing; refusing automatic recovery. Inspect the backups, move the correct one to the target, and remove or rename the others before retrying",
            target.display()
        ));
    }
    restore_single_backup(&backups[0], target, kind, label)
}

fn list_prefixed_backups(parent: &Path, prefix: &str) -> Result<Vec<PathBuf>, String> {
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(format!(
                "cannot inspect backup directory `{}`: {error}",
                parent.display()
            ));
        }
    };
    let mut backups = entries
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
            format!(
                "cannot read backup directory `{}`: {error}",
                parent.display()
            )
        })?
        .into_iter()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().starts_with(prefix))
                .unwrap_or(false)
        })
        .collect::<Vec<_>>();
    backups.sort();
    Ok(backups)
}

fn restore_single_backup(
    backup: &Path,
    target: &Path,
    kind: BackupKind,
    label: &str,
) -> Result<(), String> {
    let metadata = fs::symlink_metadata(backup).map_err(|error| {
        format!(
            "cannot inspect stale {label} backup `{}`: {error}",
            backup.display()
        )
    })?;
    if is_link_or_reparse(&metadata) || !kind.matches(&metadata) {
        return Err(format!(
            "stale {label} backup `{}` is not a {}; refusing to restore it to `{}`. Inspect both paths and recover manually",
            backup.display(),
            kind.description(),
            target.display()
        ));
    }
    fs::rename(backup, target).map_err(|error| {
        format!(
            "cannot recover stale {label} backup `{}` to target `{}`: {error}. Inspect both paths and move the backup manually before retrying",
            backup.display(),
            target.display()
        )
    })?;
    println!(
        "Recovered {label} from stale backup {} to {}",
        backup.display(),
        target.display()
    );
    Ok(())
}

pub fn replace_path(
    stage: &Path,
    target: &Path,
    prefix: &str,
    kind: BackupKind,
    label: &str,
) -> Result<(), String> {
    let parent = target
        .parent()
        .ok_or_else(|| format!("invalid {label} installation path {}", target.display()))?;
    let backup = preserve_existing_backup(target, parent, prefix, label)?;
    let failure_key = kind.failure_key();
    let replacement = injected_failure("DAGPIPE_TEST_FAIL_REPLACEMENT", failure_key)
        .map_or_else(|| fs::rename(stage, target), Err);
    if let Err(error) = replacement {
        return Err(restore_backup_after_failure(
            backup.as_deref(),
            target,
            kind,
            label,
            error,
        ));
    }
    if let Some(backup) = backup {
        kind.remove(&backup).map_err(|error| {
            format!(
                "installed {label} at `{}` but cannot remove backup `{}`: {error}. Inspect both paths and remove or rename the backup before retrying",
                target.display(),
                backup.display()
            )
        })?;
    }
    Ok(())
}

fn preserve_existing_backup(
    target: &Path,
    parent: &Path,
    prefix: &str,
    label: &str,
) -> Result<Option<PathBuf>, String> {
    if !path_exists(target)? {
        return Ok(None);
    }
    let backup = unique_nonexistent_path(parent, prefix)?;
    fs::rename(target, &backup).map_err(|error| {
        format!(
            "cannot preserve existing {label} `{}` before replacement: {error}",
            target.display()
        )
    })?;
    Ok(Some(backup))
}

fn restore_backup_after_failure(
    backup: Option<&Path>,
    target: &Path,
    kind: BackupKind,
    label: &str,
    error: io::Error,
) -> String {
    let Some(backup) = backup else {
        return format!("cannot replace {label} at `{}`: {error}", target.display());
    };
    let recovery = injected_failure("DAGPIPE_TEST_FAIL_RECOVERY", kind.failure_key())
        .map_or_else(|| fs::rename(backup, target), Err);
    match recovery {
        Ok(()) => format!(
            "cannot replace {label} at `{}`: {error}; restored the previous {label} from backup `{}`",
            target.display(),
            backup.display()
        ),
        Err(recovery_error) => format!(
            "cannot replace {label} at `{}`: {error}; recovery failed while restoring backup `{}` to `{}`: {recovery_error}. Inspect both paths and restore the backup manually before retrying",
            target.display(),
            backup.display(),
            target.display()
        ),
    }
}

fn injected_failure(variable: &str, key: &str) -> Option<io::Error> {
    #[cfg(debug_assertions)]
    {
        if env::var(variable).ok().as_deref() == Some(key) {
            let action = if variable.ends_with("REPLACEMENT") {
                "replacement"
            } else {
                "recovery"
            };
            return Some(io::Error::other(format!("injected {key} {action} failure")));
        }
    }
    #[cfg(not(debug_assertions))]
    {
        let _ = (variable, key);
    }
    None
}
