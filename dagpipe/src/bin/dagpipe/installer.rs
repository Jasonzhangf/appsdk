//! Atomic DAGpipe SDK staging, validation, and installation orchestration.

use crate::backup::{recover_stale_backup, replace_path, BackupKind};
use crate::fs_ops::{
    collect_tree_entries, copy_regular_file, copy_tree, create_temp_dir, file_manifest,
    is_link_or_reparse, path_exists, read_manifest, require_directory, require_regular_file,
    sdk_target, skill_target, tree_manifest, trees_equal, write_new_file, TempDir,
};
use crate::install_targets::{
    binary_target, install_binary, install_skill_from_source, validate_skill_target,
};
use crate::policy::{
    self, is_owned_repo, manifest_lines, package_field, INSTALLED_FILES, INSTALLED_TREE,
    VENDOR_TABLE_ENGINE_REL,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn install_from_source(source: &Path) -> Result<(), String> {
    let source = fs::canonicalize(source)
        .map_err(|error| format!("cannot resolve source `{}`: {error}", source.display()))?;
    let table_engine_src = validate_source(&source)?;

    let sdk_target = sdk_target()?;
    let skill_target = skill_target()?;
    let skill_source = source
        .join(".agents")
        .join("skills")
        .join("dagpipe-runtime")
        .join("SKILL.md");
    let binary_target = binary_target()?;
    recover_stale_backup(
        &binary_target,
        ".dagpipe-previous.",
        BackupKind::File,
        "DAGpipe CLI",
    )?;
    recover_stale_backup(
        &sdk_target,
        ".sdk-previous.",
        BackupKind::Directory,
        "DAGpipe SDK",
    )?;
    let stage = stage_sdk(&source, &table_engine_src, &sdk_target)?;

    validate_existing_sdk(&sdk_target, &stage.path)?;
    validate_skill_target(&skill_source, &skill_target)?;
    install_binary(&binary_target)?;
    install_skill_from_source(&skill_source, &skill_target)?;
    replace_path(
        &stage.path,
        &sdk_target,
        ".sdk-previous.",
        BackupKind::Directory,
        "DAGpipe SDK",
    )?;
    println!("Installed DAGpipe SDK at {}", sdk_target.display());
    Ok(())
}

fn resolve_table_engine_source(source: &Path) -> Result<PathBuf, String> {
    let vendored = source.join("vendor").join("table-engine");
    let candidate = if path_exists(&vendored)? {
        vendored
    } else if let Some(parent) = source.parent() {
        parent.join("table-engine")
    } else {
        return Err(format!(
            "cannot locate table-engine dependency for source `{}`",
            source.display()
        ));
    };
    let manifest = candidate.join("Cargo.toml");
    let src = candidate.join("src");
    require_regular_file(&manifest, "table-engine Cargo.toml")?;
    require_directory(&src, "table-engine src directory")?;
    let contents = fs::read_to_string(&manifest).map_err(|error| {
        format!(
            "cannot read table-engine manifest `{}`: {error}",
            manifest.display()
        )
    })?;
    if package_field(&contents, "name") != Some("appsdk-table-engine") {
        return Err(format!(
            "table-engine manifest is not appsdk-table-engine at {}",
            manifest.display()
        ));
    }
    Ok(candidate)
}

fn validate_pipeline_runtime_manifest(
    manifest: &Path,
    src: &Path,
    label: &str,
    refuse_hint: &str,
) -> Result<(), String> {
    require_regular_file(manifest, &format!("{label} Cargo.toml"))?;
    require_directory(src, &format!("{label} src directory"))?;
    let contents = fs::read_to_string(manifest).map_err(|error| {
        format!(
            "cannot read {label} manifest `{}`: {error}",
            manifest.display()
        )
    })?;
    if package_field(&contents, "name") != Some("pipeline_runtime")
        || !is_owned_repo(package_field(&contents, "repository"))
    {
        return Err(format!(
            "{label} manifest is not the owned pipeline_runtime repository at {}{refuse_hint}",
            manifest.display()
        ));
    }
    Ok(())
}

fn validate_source(source: &Path) -> Result<PathBuf, String> {
    let skill = source
        .join(".agents")
        .join("skills")
        .join("dagpipe-runtime")
        .join("SKILL.md");
    validate_pipeline_runtime_manifest(
        &source.join("Cargo.toml"),
        &source.join("src"),
        "source",
        "",
    )?;
    require_regular_file(&skill, "source DAGpipe Skill")?;
    resolve_table_engine_source(source)
}

fn stage_sdk(source: &Path, table_engine_src: &Path, sdk_target: &Path) -> Result<TempDir, String> {
    let sdk_parent = sdk_target
        .parent()
        .ok_or_else(|| format!("invalid SDK installation path {}", sdk_target.display()))?;
    fs::create_dir_all(sdk_parent).map_err(|error| {
        format!(
            "cannot create SDK parent directory `{}`: {error}",
            sdk_parent.display()
        )
    })?;
    let stage = TempDir::new(create_temp_dir(sdk_parent, ".sdk-stage.")?);
    let skill_target = stage
        .path
        .join(".agents")
        .join("skills")
        .join("dagpipe-runtime");
    fs::create_dir_all(&skill_target).map_err(|error| {
        format!(
            "cannot create staged Skill directory `{}`: {error}",
            skill_target.display()
        )
    })?;
    let raw_manifest = fs::read_to_string(source.join("Cargo.toml")).map_err(|error| {
        format!(
            "cannot read source manifest `{}`: {error}",
            source.join("Cargo.toml").display()
        )
    })?;
    let staged_manifest = policy::rewrite_table_engine_manifest(&raw_manifest);
    write_new_file(&stage.path.join("Cargo.toml"), staged_manifest.as_bytes())?;
    copy_tree(&source.join("src"), &stage.path.join("src"))?;
    stage_table_engine(table_engine_src, &stage.path)?;
    copy_regular_file(
        &source
            .join(".agents")
            .join("skills")
            .join("dagpipe-runtime")
            .join("SKILL.md"),
        &skill_target.join("SKILL.md"),
    )?;
    write_stage_manifests(&stage.path)?;
    Ok(stage)
}

fn stage_table_engine(table_engine_src: &Path, stage_root: &Path) -> Result<(), String> {
    let staged_te = stage_root.join(VENDOR_TABLE_ENGINE_REL);
    fs::create_dir_all(&staged_te).map_err(|error| {
        format!(
            "cannot create staged table-engine directory `{}`: {error}",
            staged_te.display()
        )
    })?;
    copy_regular_file(
        &table_engine_src.join("Cargo.toml"),
        &staged_te.join("Cargo.toml"),
    )?;
    copy_tree(&table_engine_src.join("src"), &staged_te.join("src"))
}

fn write_stage_manifests(stage_root: &Path) -> Result<(), String> {
    let files = file_manifest(stage_root)?;
    let tree = tree_manifest(stage_root)?;
    write_new_file(&stage_root.join(INSTALLED_FILES), files.as_bytes())?;
    write_new_file(&stage_root.join(INSTALLED_TREE), tree.as_bytes())
}

fn validate_existing_sdk(target: &Path, stage: &Path) -> Result<(), String> {
    if !check_existing_sdk_dir(target)? {
        return Ok(());
    }
    let src = validate_existing_sdk_manifest(target)?;
    verify_installed_sdk_tree(target, stage, &src)
}

fn check_existing_sdk_dir(target: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(target) {
        Ok(metadata) => {
            if is_link_or_reparse(&metadata) {
                return Err(format!(
                    "SDK path is a symlink or reparse point at {}; refusing to follow it",
                    target.display()
                ));
            }
            if !metadata.is_dir() {
                return Err(format!(
                    "existing SDK path is not a DAGpipe SDK directory at {}; refusing to overwrite it",
                    target.display()
                ));
            }
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!(
            "cannot inspect existing SDK path `{}`: {error}",
            target.display()
        )),
    }
}

fn validate_existing_sdk_manifest(target: &Path) -> Result<PathBuf, String> {
    let src = target.join("src");
    validate_pipeline_runtime_manifest(
        &target.join("Cargo.toml"),
        &src,
        "existing SDK",
        "; refusing to overwrite it",
    )?;
    Ok(src)
}

fn verify_installed_sdk_tree(target: &Path, stage: &Path, src: &Path) -> Result<(), String> {
    collect_tree_entries(target)?;
    let installed_files = target.join(INSTALLED_FILES);
    let actual_files = file_manifest(target)?;
    let actual_tree = tree_manifest(target)?;
    if path_exists(&installed_files)? {
        return verify_tracked_sdk_manifests(
            target,
            stage,
            &installed_files,
            &actual_files,
            &actual_tree,
        );
    }
    if manifest_lines(&actual_files) != manifest_lines(&file_manifest(stage)?)
        || manifest_lines(&actual_tree) != manifest_lines(&tree_manifest(stage)?)
        || !trees_equal(src, &stage.join("src"))?
    {
        return Err(format!(
            "legacy SDK contains extra or modified source; refusing to replace it at {}",
            target.display()
        ));
    }
    Ok(())
}

fn verify_tracked_sdk_manifests(
    target: &Path,
    stage: &Path,
    installed_files: &Path,
    actual_files: &str,
    actual_tree: &str,
) -> Result<(), String> {
    require_regular_file(installed_files, "existing SDK install manifest")?;
    let expected_files = read_manifest(installed_files)?;
    if manifest_lines(actual_files) != manifest_lines(&expected_files) {
        return Err(format!(
            "existing SDK differs from the last installed file manifest; refusing to replace it at {}",
            target.display()
        ));
    }
    let installed_tree = target.join(INSTALLED_TREE);
    let expected_tree = if path_exists(&installed_tree)? {
        require_regular_file(&installed_tree, "existing SDK tree manifest")?;
        read_manifest(&installed_tree)?
    } else {
        tree_manifest(stage)?
    };
    if manifest_lines(actual_tree) != manifest_lines(&expected_tree) {
        return Err(format!(
            "existing SDK tree differs from the last installed tree; refusing to replace it at {}",
            target.display()
        ));
    }
    Ok(())
}
