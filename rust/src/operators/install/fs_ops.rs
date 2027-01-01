//! Atomic filesystem staging & symlink shell for `appsdk install-assets`.

use super::policy::{
    is_symlink_target_self, is_valid_sealed_index, is_valid_skill_manifest, multicall_link_plan,
    SKILLS,
};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst)
        .map_err(|e| format!("failed to create directory {}: {e}", dst.display()))?;
    for entry in
        fs::read_dir(src).map_err(|e| format!("failed to read directory {}: {e}", src.display()))?
    {
        let entry = entry.map_err(|e| format!("failed to read entry in {}: {e}", src.display()))?;
        let sp = entry.path();
        let dp = dst.join(entry.file_name());
        let ft = entry
            .file_type()
            .map_err(|e| format!("stat failed for {}: {e}", sp.display()))?;
        if ft.is_dir() {
            copy_dir_recursive(&sp, &dp)?;
        } else if ft.is_file() {
            fs::copy(&sp, &dp)
                .map_err(|e| format!("copy {} -> {} failed: {e}", sp.display(), dp.display()))?;
        }
    }
    Ok(())
}

fn create_symlink(target: &Path, link_path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    let res = std::os::unix::fs::symlink(target, link_path);
    #[cfg(not(unix))]
    let res = fs::copy(target, link_path).map(|_| ());
    res.map_err(|e| {
        format!(
            "link {} -> {} failed: {e}",
            link_path.display(),
            target.display()
        )
    })
}

fn replace_dir_atomic(stage: &Path, target: &Path, prev: &Path) -> Result<(), String> {
    if target.exists() || fs::symlink_metadata(target).is_ok() {
        fs::rename(target, prev).map_err(|e| {
            format!(
                "backup {} -> {} failed: {e}",
                target.display(),
                prev.display()
            )
        })?;
    }
    if let Err(err) = fs::rename(stage, target) {
        if prev.exists() || fs::symlink_metadata(prev).is_ok() {
            let _ = fs::rename(prev, target);
        }
        return Err(format!(
            "commit {} -> {} failed: {e}",
            stage.display(),
            target.display(),
            e = err
        ));
    }
    let _ = fs::remove_dir_all(prev);
    Ok(())
}

pub(crate) struct InstallConfig {
    pub(crate) source_root: PathBuf,
    pub(crate) bin_dir: PathBuf,
    pub(crate) skills_dir: PathBuf,
    pub(crate) chips_dir: PathBuf,
    pub(crate) target_binary: PathBuf,
    pub(crate) skip_skills: bool,
    pub(crate) skip_chips: bool,
    pub(crate) skip_links: bool,
}

fn install_skills(cfg: &InstallConfig, nonce: u128) -> Result<Vec<String>, String> {
    if cfg.skip_skills {
        return Ok(Vec::new());
    }
    let skill_src_root = cfg.source_root.join("sdk-skill-sources");
    for skill in SKILLS {
        let skill_md = skill_src_root.join(skill).join("SKILL.md");
        let len = fs::metadata(&skill_md).map(|m| m.len()).unwrap_or(0);
        if !is_valid_skill_manifest(len) {
            return Err(format!(
                "AppSDK Skill source is missing or empty: {}",
                skill_md.display()
            ));
        }
    }
    fs::create_dir_all(&cfg.skills_dir).map_err(|e| {
        format!(
            "failed to create skills dir {}: {e}",
            cfg.skills_dir.display()
        )
    })?;
    let mut installed = Vec::new();
    for skill in SKILLS {
        let src = skill_src_root.join(skill);
        let dst = cfg.skills_dir.join(skill);
        let stage = cfg.skills_dir.join(format!(".stage-{skill}-{nonce}"));
        let prev = cfg.skills_dir.join(format!(".prev-{skill}-{nonce}"));
        copy_dir_recursive(&src, &stage)?;
        replace_dir_atomic(&stage, &dst, &prev)?;
        installed.push(dst.to_string_lossy().to_string());
    }
    Ok(installed)
}

fn install_sealed_chips(cfg: &InstallConfig, nonce: u128) -> Result<bool, String> {
    let chips_src = cfg.source_root.join("chips/sealed");
    if cfg.skip_chips || !chips_src.is_dir() {
        return Ok(false);
    }
    let index_len = fs::metadata(chips_src.join("index.json"))
        .map(|m| m.len())
        .unwrap_or(0);
    if !is_valid_sealed_index(index_len) {
        return Err(format!(
            "sealed chips index is missing or empty: {}",
            chips_src.join("index.json").display()
        ));
    }
    fs::create_dir_all(&cfg.chips_dir).map_err(|e| {
        format!(
            "failed to create chips dir {}: {e}",
            cfg.chips_dir.display()
        )
    })?;
    let dst = cfg.chips_dir.join("sealed");
    let stage = cfg.chips_dir.join(format!(".stage-sealed-{nonce}"));
    let prev = cfg.chips_dir.join(format!(".prev-sealed-{nonce}"));
    copy_dir_recursive(&chips_src, &stage)?;
    replace_dir_atomic(&stage, &dst, &prev)?;
    Ok(true)
}

fn install_multicall_links(cfg: &InstallConfig, nonce: u128) -> Result<Vec<String>, String> {
    let links = multicall_link_plan(!cfg.skip_links);
    if links.is_empty() {
        return Ok(Vec::new());
    }
    fs::create_dir_all(&cfg.bin_dir)
        .map_err(|e| format!("failed to create bin dir {}: {e}", cfg.bin_dir.display()))?;
    let bin_name = cfg
        .target_binary
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "appsdk".into());
    let mut installed = Vec::new();
    for (link_name, _) in links {
        if is_symlink_target_self(link_name, &bin_name) {
            continue;
        }
        let link_path = cfg.bin_dir.join(link_name);
        let stage_link = cfg.bin_dir.join(format!(".stage-link-{link_name}-{nonce}"));
        let _ = fs::remove_file(&stage_link);
        create_symlink(&cfg.target_binary, &stage_link)?;
        fs::rename(&stage_link, &link_path).map_err(|e| {
            let _ = fs::remove_file(&stage_link);
            format!("atomic symlink replace {} failed: {e}", link_path.display())
        })?;
        installed.push(link_path.to_string_lossy().to_string());
    }
    Ok(installed)
}

pub(crate) fn install_assets(cfg: &InstallConfig) -> Result<Value, String> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let installed_skills = install_skills(cfg, nonce)?;
    let installed_chips = install_sealed_chips(cfg, nonce)?;
    let installed_links = install_multicall_links(cfg, nonce)?;
    Ok(json!({
        "status": "OK",
        "source_root": cfg.source_root,
        "target_binary": cfg.target_binary,
        "skills_installed": installed_skills,
        "sealed_chips_installed": installed_chips,
        "chips_dir": cfg.chips_dir.join("sealed"),
        "multicall_links": installed_links,
    }))
}
