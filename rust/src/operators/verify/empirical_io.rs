use super::empirical_policy::{
    evaluate_empirical, verdict_to_result, REQUIRED_FEATURE_HEADINGS, REQUIRED_SKILL_SECTIONS,
};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path};

pub(crate) struct EmpiricalReport {
    pub skill_path: Option<String>,
    pub status: &'static str,
    pub feature_count: usize,
}

fn validate_relative_path(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("PROJECT_CONFIG_EMPTY_FIELD: verification_skill".into());
    }
    let path = Path::new(trimmed);
    if path.is_absolute()
        || path.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(format!(
            "VERIFICATION_SKILL_PATH_INVALID: must be a relative path inside the project ({trimmed})"
        ));
    }
    Ok(trimmed.to_string())
}

fn discover_skill(root: &Path, config: &Value) -> Result<(bool, Option<String>), String> {
    match config.get("verification_skill") {
        Some(Value::String(raw)) => Ok((true, Some(validate_relative_path(raw)?))),
        Some(Value::Null) | None => {
            let skills_dir = root.join(".agents").join("skills");
            if !skills_dir.is_dir() {
                return Ok((false, None));
            }
            let mut found = Vec::new();
            let entries = fs::read_dir(&skills_dir).map_err(|error| {
                format!(
                    "VERIFICATION_SKILL_READ_FAILED: {}: {error}",
                    skills_dir.display()
                )
            })?;
            for entry in entries {
                let entry = entry.map_err(|error| error.to_string())?;
                let file_name = entry.file_name();
                let Some(name) = file_name.to_str() else {
                    continue;
                };
                if name.starts_with("verify-") && entry.path().is_dir() {
                    found.push(format!(".agents/skills/{name}"));
                }
            }
            found.sort();
            match found.len() {
                0 => Ok((false, None)),
                1 => Ok((false, found.into_iter().next())),
                _ => Err(format!(
                    "VERIFICATION_SKILL_AMBIGUOUS: multiple .agents/skills/verify-* directories found ({}); set verification_skill in .appsdk/project.json",
                    found.join(", ")
                )),
            }
        }
        Some(_) => {
            Err("PROJECT_CONFIG_INVALID_FIELD: verification_skill must be string or null".into())
        }
    }
}

fn has_valid_frontmatter(text: &str) -> bool {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return false;
    }
    let mut has_name = false;
    let mut has_desc = false;
    let mut closed = false;
    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" {
            closed = true;
            break;
        }
        if trimmed.starts_with("name:") && !trimmed["name:".len()..].trim().is_empty() {
            has_name = true;
        }
        if trimmed.starts_with("description:") && !trimmed["description:".len()..].trim().is_empty()
        {
            has_desc = true;
        }
    }
    closed && has_name && has_desc
}

fn missing_sections(text: &str) -> Vec<&'static str> {
    let lines: BTreeSet<&str> = text.lines().map(str::trim).collect();
    REQUIRED_SKILL_SECTIONS
        .iter()
        .copied()
        .filter(|section| !lines.contains(section))
        .collect()
}

fn extract_local_md_links(text: &str) -> Vec<String> {
    let mut links = Vec::new();
    let mut rest = text;
    while let Some(idx) = rest.find("](") {
        let after = &rest[idx + 2..];
        let Some(end) = after.find(')') else {
            break;
        };
        let target = after[..end].trim();
        rest = &after[end + 1..];
        if target.starts_with("http://")
            || target.starts_with("https://")
            || target.starts_with("mailto:")
            || target.starts_with('#')
        {
            continue;
        }
        let no_frag = target.split('#').next().unwrap_or("").trim();
        let cleaned = no_frag.strip_prefix("./").unwrap_or(no_frag);
        if cleaned.ends_with(".md") && !cleaned.is_empty() {
            links.push(cleaned.to_string());
        }
    }
    links
}

fn collect_feature_files(features_dir: &Path) -> Result<BTreeSet<String>, String> {
    let entries =
        fs::read_dir(features_dir).map_err(|_| format!("unreadable {}", features_dir.display()))?;
    let mut sibling_files = BTreeSet::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(name) = path
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|n| n.ends_with(".md") && *n != "README.md")
            {
                sibling_files.insert(name.to_string());
            }
        }
    }
    Ok(sibling_files)
}

fn check_feature_index(
    features_dir: &Path,
    readme_text: &str,
    sibling_files: &BTreeSet<String>,
) -> Vec<String> {
    let links: BTreeSet<String> = extract_local_md_links(readme_text).into_iter().collect();
    let mut drift = Vec::new();
    for file in sibling_files {
        if !links.contains(file) {
            drift.push(format!("unindexed feature {file}"));
        }
    }
    for link in &links {
        if !features_dir.join(link).is_file() {
            drift.push(format!("dead link {link} in features/README.md"));
        }
    }
    drift
}

fn check_feature_headings(features_dir: &Path, sibling_files: &BTreeSet<String>) -> Vec<String> {
    let mut invalid = Vec::new();
    for file in sibling_files {
        if file == "multi-surface-journeys.md" {
            continue;
        }
        let Ok(text) = fs::read_to_string(features_dir.join(file)) else {
            invalid.push(format!("unreadable {file}"));
            continue;
        };
        let mut cursor = 0usize;
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        for heading in REQUIRED_FEATURE_HEADINGS {
            let found = lines[cursor..].iter().position(|line| {
                if heading.ends_with(' ') {
                    line.starts_with(heading)
                } else {
                    *line == *heading
                }
            });
            match found {
                Some(offset) => cursor += offset + 1,
                None => {
                    invalid.push(format!(
                        "{file} missing or out-of-order heading '{heading}'"
                    ));
                    break;
                }
            }
        }
    }
    invalid
}

fn inspect_features(skill_dir: &Path) -> (bool, bool, usize, String) {
    let features_dir = skill_dir.join("features");
    let readme_path = features_dir.join("README.md");
    if !features_dir.is_dir() || !readme_path.is_file() {
        return (
            false,
            false,
            0,
            format!("missing {}", readme_path.display()),
        );
    }
    let Ok(readme_text) = fs::read_to_string(&readme_path) else {
        return (
            false,
            false,
            0,
            format!("unreadable {}", readme_path.display()),
        );
    };
    let sibling_files = match collect_feature_files(&features_dir) {
        Ok(files) => files,
        Err(msg) => return (false, false, 0, msg),
    };
    if sibling_files.is_empty() {
        return (
            false,
            false,
            0,
            format!("{} contains no feature .md files", features_dir.display()),
        );
    }
    let drift_details = check_feature_index(&features_dir, &readme_text, &sibling_files);
    let invalid_details = check_feature_headings(&features_dir, &sibling_files);
    let (indexed, valid) = (drift_details.is_empty(), invalid_details.is_empty());
    let detail = if !indexed {
        drift_details.join("; ")
    } else if !valid {
        invalid_details.join("; ")
    } else {
        String::new()
    };
    (indexed, valid, sibling_files.len(), detail)
}

fn inspect_helpers_executable(skill_dir: &Path) -> (bool, String) {
    let scripts_dir = skill_dir.join("scripts");
    if !scripts_dir.is_dir() {
        return (true, String::new());
    }
    let Ok(entries) = fs::read_dir(&scripts_dir) else {
        return (false, format!("unreadable {}", scripts_dir.display()));
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut bad = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                if let Ok(meta) = fs::metadata(&path) {
                    if meta.permissions().mode() & 0o111 == 0 {
                        bad.push(path.display().to_string());
                    }
                }
            }
        }
        if bad.is_empty() {
            (true, String::new())
        } else {
            (
                false,
                format!("non-executable helper(s): {}", bad.join(", ")),
            )
        }
    }
    #[cfg(not(unix))]
    {
        let _ = entries;
        (true, String::new())
    }
}

type SkillInspectResult = (bool, bool, bool, bool, bool, usize, String);

fn format_skill_detail(
    skill_md: &Path,
    missing: &[&str],
    feat: (bool, bool, String),
    exec: (bool, String),
) -> String {
    if !missing.is_empty() {
        format!(
            "{} missing section(s): {}",
            skill_md.display(),
            missing.join(", ")
        )
    } else if !feat.0 || !feat.1 {
        feat.2
    } else if !exec.0 {
        exec.1
    } else {
        String::new()
    }
}

fn inspect_skill_dir(root: &Path, rel: &str) -> SkillInspectResult {
    let skill_dir = root.join(rel);
    let skill_md = skill_dir.join("SKILL.md");
    let Some(body) = fs::read_to_string(&skill_md).ok() else {
        let msg = format!("missing {}", skill_md.display());
        return (false, false, false, false, false, 0, msg);
    };
    if !has_valid_frontmatter(&body) {
        let msg = format!(
            "{} missing valid YAML frontmatter (name/description)",
            skill_md.display()
        );
        return (false, false, false, false, false, 0, msg);
    }
    let missing = missing_sections(&body);
    let sections_ok = missing.is_empty();
    let (indexed, valid, count, feat_detail) = inspect_features(&skill_dir);
    let (exec_ok, exec_detail) = inspect_helpers_executable(&skill_dir);
    let detail = format_skill_detail(
        &skill_md,
        &missing,
        (indexed, valid, feat_detail),
        (exec_ok, exec_detail),
    );
    (true, sections_ok, indexed, valid, exec_ok, count, detail)
}

pub(crate) fn inspect_and_decide(root: &Path, config: &Value) -> Result<EmpiricalReport, String> {
    let (declared, skill_rel) = discover_skill(root, config)?;
    let (
        skill_present,
        sections_complete,
        features_indexed,
        features_valid,
        helpers_executable,
        feature_count,
        detail,
    ) = match skill_rel.as_deref() {
        None => (false, false, false, false, false, 0, "not declared".into()),
        Some(rel) => inspect_skill_dir(root, rel),
    };
    let row = evaluate_empirical([
        declared,
        skill_present,
        sections_complete,
        features_indexed,
        features_valid,
        helpers_executable,
    ])?;
    let status = verdict_to_result(row, detail)?;
    let configured = status == "configured";
    Ok(EmpiricalReport {
        skill_path: configured.then_some(skill_rel).flatten(),
        status,
        feature_count: if configured { feature_count } else { 0 },
    })
}
