//! Skill and CLI binary target validation and atomic installation helpers.

use crate::backup::{replace_path, BackupKind};
use crate::fs_ops::{
    cargo_install_root, is_link_or_reparse, path_exists, paths_equivalent, skill_target,
    unique_nonexistent_path,
};
use std::{
    env,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

pub fn validate_skill_target(source: &Path, target: &Path) -> Result<(), String> {
    let source = fs::read(source)
        .map_err(|error| format!("cannot read source Skill `{}`: {error}", source.display()))?;
    validate_skill_contents(&source, target)
}

fn validate_skill_contents(source: &[u8], target: &Path) -> Result<(), String> {
    if let Ok(metadata) = fs::symlink_metadata(target) {
        if is_link_or_reparse(&metadata) {
            return Err(format!(
                "skill path is a symlink or reparse point at {}; refusing to follow it",
                target.display()
            ));
        }
        if !metadata.is_file() {
            return Err(format!(
                "skill path is not a file at {}; refusing to overwrite it",
                target.display()
            ));
        }
        let existing = fs::read(target).map_err(|error| {
            format!("cannot read existing skill `{}`: {error}", target.display())
        })?;
        if existing != source && !existing.starts_with(b"---\nname: dagpipe-runtime\n") {
            return Err(format!(
                "skill already exists with different contents at {}; refusing to overwrite it",
                target.display()
            ));
        }
    }
    Ok(())
}

pub fn install_skill(contents: &[u8]) -> Result<(), String> {
    install_skill_bytes(contents, &skill_target()?)
}

pub fn install_skill_from_source(source: &Path, target: &Path) -> Result<(), String> {
    let contents = fs::read(source)
        .map_err(|error| format!("cannot read source Skill `{}`: {error}", source.display()))?;
    install_skill_bytes(&contents, target)
}

fn install_skill_bytes(contents: &[u8], target: &Path) -> Result<(), String> {
    validate_skill_contents(contents, target)?;
    if path_exists(target)? {
        let existing = fs::read(target).map_err(|error| {
            format!("cannot read existing skill `{}`: {error}", target.display())
        })?;
        if existing == contents {
            println!("DAGpipe skill already installed at {}", target.display());
            return Ok(());
        }
        fs::write(target, contents).map_err(|error| {
            format!(
                "cannot update DAGpipe skill `{}`: {error}",
                target.display()
            )
        })?;
        println!("Updated DAGpipe skill at {}", target.display());
        return Ok(());
    }

    let parent = target
        .parent()
        .ok_or_else(|| "invalid skill installation path".to_owned())?;
    fs::create_dir_all(parent).map_err(|error| {
        format!(
            "cannot create skill directory `{}`: {error}",
            parent.display()
        )
    })?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(|error| format!("cannot create skill `{}`: {error}", target.display()))?;
    if let Err(error) = file.write_all(contents) {
        drop(file);
        let _ = fs::remove_file(target);
        return Err(format!(
            "cannot write skill `{}`: {error}",
            target.display()
        ));
    }
    println!("Installed DAGpipe skill at {}", target.display());
    Ok(())
}

pub fn binary_target() -> Result<PathBuf, String> {
    let install_root = cargo_install_root()?;
    Ok(install_root.join("bin").join(if cfg!(windows) {
        "dagpipe.exe"
    } else {
        "dagpipe"
    }))
}

pub fn install_binary(target: &Path) -> Result<(), String> {
    let source = env::current_exe()
        .map_err(|error| format!("cannot resolve the running dagpipe binary: {error}"))?;
    if paths_equivalent(&source, target) {
        println!("DAGpipe CLI already installed at {}", target.display());
        return Ok(());
    }
    validate_binary_target(target)?;
    let bin_dir = target
        .parent()
        .ok_or_else(|| format!("invalid dagpipe binary path {}", target.display()))?;
    let stage = stage_binary_copy(&source, bin_dir)?;
    if let Err(error) = replace_path(
        &stage,
        target,
        ".dagpipe-previous.",
        BackupKind::File,
        "DAGpipe CLI",
    ) {
        let _ = fs::remove_file(&stage);
        return Err(error);
    }
    println!("Installed DAGpipe CLI at {}", target.display());
    Ok(())
}

fn validate_binary_target(target: &Path) -> Result<(), String> {
    if let Ok(metadata) = fs::symlink_metadata(target) {
        if is_link_or_reparse(&metadata) {
            return Err(format!(
                "dagpipe binary path is a symlink or reparse point at {}; refusing to follow it",
                target.display()
            ));
        }
        if !metadata.is_file() {
            return Err(format!(
                "dagpipe binary path is not a file at {}; refusing to overwrite it",
                target.display()
            ));
        }
    }
    Ok(())
}

fn stage_binary_copy(source: &Path, bin_dir: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(bin_dir).map_err(|error| {
        format!(
            "cannot create Cargo binary directory `{}`: {error}",
            bin_dir.display()
        )
    })?;
    let stage = unique_nonexistent_path(bin_dir, ".dagpipe-stage.")?;
    drop(
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&stage)
            .map_err(|error| {
                format!("cannot stage dagpipe binary `{}`: {error}", stage.display())
            })?,
    );
    if let Err(error) = fs::copy(source, &stage) {
        let _ = fs::remove_file(&stage);
        return Err(format!(
            "cannot copy dagpipe binary from `{}` to `{}`: {error}",
            source.display(),
            stage.display()
        ));
    }
    copy_binary_permissions(source, &stage)?;
    Ok(stage)
}

fn copy_binary_permissions(source: &Path, stage: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        let permissions = match fs::metadata(source) {
            Ok(metadata) => metadata.permissions(),
            Err(error) => {
                let _ = fs::remove_file(stage);
                return Err(format!(
                    "cannot inspect dagpipe binary permissions: {error}"
                ));
            }
        };
        if let Err(error) = fs::set_permissions(stage, permissions) {
            let _ = fs::remove_file(stage);
            return Err(format!("cannot set dagpipe binary permissions: {error}"));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (source, stage);
    }
    Ok(())
}
