//! Filesystem, path discovery, copying, and manifest I/O helpers.

use crate::policy::{
    is_manifest_path, logical_path, manifest_lines, sdk_target_for, skill_target_for,
};
use crate::sha256::sha256_file;
use std::{
    env,
    ffi::OsString,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process,
};

pub fn user_home() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        if let Some(path) = env_path("USERPROFILE").or_else(|| env_path("HOME")) {
            return Ok(path);
        }
        if let (Some(mut drive), Some(home)) = (nonempty_env("HOMEDRIVE"), nonempty_env("HOMEPATH"))
        {
            drive.push(home);
            return Ok(PathBuf::from(drive));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(path) = env_path("HOME").or_else(|| env_path("USERPROFILE")) {
            return Ok(path);
        }
    }
    Err("cannot determine the user home directory".to_owned())
}

pub fn sdk_target() -> Result<PathBuf, String> {
    let home = user_home()?;
    let local_appdata = if cfg!(windows) {
        env_path("LOCALAPPDATA")
    } else {
        None
    };
    Ok(sdk_target_for(
        &home,
        local_appdata.as_deref(),
        cfg!(windows),
    ))
}

pub fn skill_target() -> Result<PathBuf, String> {
    Ok(skill_target_for(&user_home()?))
}

pub fn cargo_install_root() -> Result<PathBuf, String> {
    env_path("CARGO_INSTALL_ROOT")
        .or_else(|| env_path("CARGO_HOME"))
        .map_or_else(|| Ok(user_home()?.join(".cargo")), Ok)
}

fn nonempty_env(name: &str) -> Option<OsString> {
    env::var_os(name).filter(|value| !value.is_empty())
}

fn env_path(name: &str) -> Option<PathBuf> {
    nonempty_env(name).map(PathBuf::from)
}

fn require_path_kind(path: &Path, label: &str, expect_dir: bool) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("{label} is unavailable at `{}`: {error}", path.display()))?;
    let (ok, expected) = if expect_dir {
        (metadata.is_dir(), "a directory")
    } else {
        (metadata.is_file(), "a regular file")
    };
    if is_link_or_reparse(&metadata) || !ok {
        return Err(format!("{label} is not {expected} at `{}`", path.display()));
    }
    Ok(())
}

pub fn require_regular_file(path: &Path, label: &str) -> Result<(), String> {
    require_path_kind(path, label, false)
}

pub fn require_directory(path: &Path, label: &str) -> Result<(), String> {
    require_path_kind(path, label, true)
}

pub fn is_link_or_reparse(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        return metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn path_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("cannot inspect `{}`: {error}", path.display())),
    }
}

pub fn copy_regular_file(source: &Path, target: &Path) -> Result<(), String> {
    require_regular_file(source, "source file")?;
    fs::copy(source, target).map_err(|error| {
        format!(
            "cannot copy `{}` to `{}`: {error}",
            source.display(),
            target.display()
        )
    })?;
    Ok(())
}

pub fn copy_tree(source: &Path, target: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(source)
        .map_err(|error| format!("cannot inspect `{}`: {error}", source.display()))?;
    if is_link_or_reparse(&metadata) {
        return Err(format!(
            "source tree contains a symlink or reparse point at `{}`",
            source.display()
        ));
    }
    if metadata.is_file() {
        return copy_regular_file(source, target);
    }
    if !metadata.is_dir() {
        return Err(format!(
            "source tree contains a special entry at `{}`",
            source.display()
        ));
    }
    fs::create_dir_all(target)
        .map_err(|error| format!("cannot create directory `{}`: {error}", target.display()))?;
    let mut entries = fs::read_dir(source)
        .map_err(|error| format!("cannot read directory `{}`: {error}", source.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("cannot read directory `{}`: {error}", source.display()))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        copy_tree(&entry.path(), &target.join(entry.file_name()))?;
    }
    Ok(())
}

pub fn create_temp_dir(parent: &Path, prefix: &str) -> Result<PathBuf, String> {
    for attempt in 0..1000 {
        let path = parent.join(format!("{prefix}{}-{attempt}", process::id()));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!(
                    "cannot create temporary directory `{}`: {error}",
                    path.display()
                ));
            }
        }
    }
    Err(format!(
        "cannot allocate a temporary directory in `{}`",
        parent.display()
    ))
}

pub fn unique_nonexistent_path(parent: &Path, prefix: &str) -> Result<PathBuf, String> {
    for attempt in 0..1000 {
        let path = parent.join(format!("{prefix}{}-{attempt}", process::id()));
        if !path_exists(&path)? {
            return Ok(path);
        }
    }
    Err(format!(
        "cannot allocate a temporary path in `{}`",
        parent.display()
    ))
}

pub fn write_new_file(path: &Path, contents: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| format!("cannot create `{}`: {error}", path.display()))?;
    file.write_all(contents)
        .map_err(|error| format!("cannot write `{}`: {error}", path.display()))
}

pub fn collect_tree_entries(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut entries = vec![PathBuf::from(".")];
    collect_tree_entries_inner(root, Path::new("."), &mut entries)?;
    entries.sort_by_key(|path| logical_path(path));
    Ok(entries)
}

fn collect_tree_entries_inner(
    root: &Path,
    relative: &Path,
    entries: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let absolute = if relative == Path::new(".") {
        root.to_path_buf()
    } else {
        root.join(relative)
    };
    let mut children = fs::read_dir(&absolute)
        .map_err(|error| format!("cannot read directory `{}`: {error}", absolute.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("cannot read directory `{}`: {error}", absolute.display()))?;
    children.sort_by_key(|entry| entry.file_name());
    for child in children {
        let child_relative = if relative == Path::new(".") {
            PathBuf::from(child.file_name())
        } else {
            relative.join(child.file_name())
        };
        let metadata = fs::symlink_metadata(child.path()).map_err(|error| {
            format!(
                "cannot inspect installed entry `{}`: {error}",
                child.path().display()
            )
        })?;
        if is_link_or_reparse(&metadata) {
            return Err(format!(
                "tree contains a symlink or reparse point at `{}`",
                child.path().display()
            ));
        }
        if metadata.is_dir() {
            entries.push(child_relative.clone());
            collect_tree_entries_inner(root, &child_relative, entries)?;
        } else if metadata.is_file() {
            entries.push(child_relative);
        } else {
            return Err(format!(
                "tree contains a special entry at `{}`",
                child.path().display()
            ));
        }
    }
    Ok(())
}

pub fn tree_manifest(root: &Path) -> Result<String, String> {
    let mut lines = String::new();
    for path in collect_tree_entries(root)? {
        if is_manifest_path(&path) {
            continue;
        }
        lines.push_str(&logical_path(&path));
        lines.push('\n');
    }
    Ok(lines)
}

pub fn file_manifest(root: &Path) -> Result<String, String> {
    let mut lines = Vec::new();
    for path in collect_tree_entries(root)? {
        if path == Path::new(".") || is_manifest_path(&path) {
            continue;
        }
        let absolute = root.join(&path);
        if !absolute.is_file() {
            continue;
        }
        lines.push(format!(
            "{}  {}",
            sha256_file(&absolute)?,
            logical_path(&path)
        ));
    }
    lines.sort();
    let mut manifest = String::new();
    for line in lines {
        manifest.push_str(&line);
        manifest.push('\n');
    }
    Ok(manifest)
}

pub fn read_manifest(path: &Path) -> Result<String, String> {
    fs::read_to_string(path)
        .map_err(|error| format!("cannot read install manifest `{}`: {error}", path.display()))
}

pub fn trees_equal(left: &Path, right: &Path) -> Result<bool, String> {
    Ok(
        manifest_lines(&tree_manifest(left)?) == manifest_lines(&tree_manifest(right)?)
            && manifest_lines(&file_manifest(left)?) == manifest_lines(&file_manifest(right)?),
    )
}

pub fn paths_equivalent(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

pub struct TempDir {
    pub path: PathBuf,
}

impl TempDir {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if self.path.exists() {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
