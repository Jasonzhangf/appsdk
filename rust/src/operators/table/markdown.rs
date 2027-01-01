use super::policy::confidence_for_status;
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) fn utc_now_iso() -> String {
    Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub(crate) fn git_head_short(root: &Path) -> String {
    Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .current_dir(root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

pub(crate) fn list_table_files(root: &Path) -> Vec<PathBuf> {
    let tables_dir = root.join(".tables");
    if !tables_dir.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    collect_md(&tables_dir, &mut out);
    out.sort();
    out
}

fn collect_md(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_md(&p, out);
        } else if p.extension().and_then(|s| s.to_str()) == Some("md") {
            out.push(p);
        }
    }
}

fn parse_frontmatter_line(
    raw: &str,
    in_paths: &mut bool,
    meta: &mut BTreeMap<String, String>,
    source_paths: &mut Vec<String>,
) {
    let s = raw.trim();
    if s.is_empty() || s.starts_with('#') {
        return;
    }
    if let Some(item) = s.strip_prefix("- ") {
        if *in_paths {
            source_paths.push(item.trim().trim_matches('"').trim_matches('\'').to_string());
        }
        return;
    }
    let Some((k, v)) = s.split_once(':') else {
        return;
    };
    let (key, val) = (k.trim(), v.trim());
    if key == "source_paths" && val.is_empty() {
        *in_paths = true;
    } else {
        *in_paths = false;
        meta.insert(
            key.to_string(),
            val.trim_matches('"').trim_matches('\'').to_string(),
        );
    }
}

pub(crate) fn parse_frontmatter(text: &str) -> (BTreeMap<String, String>, Vec<String>, String) {
    let lines: Vec<&str> = text.lines().collect();
    let mut meta = BTreeMap::new();
    let mut source_paths = Vec::new();
    if lines.first().copied().map(str::trim) != Some("---") {
        return (meta, source_paths, text.to_string());
    }
    let Some(end_idx) = lines
        .iter()
        .skip(1)
        .position(|l| l.trim() == "---")
        .map(|i| i + 1)
    else {
        return (meta, source_paths, text.to_string());
    };
    let mut in_paths = false;
    for raw in &lines[1..end_idx] {
        parse_frontmatter_line(raw, &mut in_paths, &mut meta, &mut source_paths);
    }
    (meta, source_paths, lines[end_idx + 1..].join("\n"))
}

pub(crate) fn render_frontmatter(
    meta: &BTreeMap<String, String>,
    source_paths: &[String],
) -> String {
    let mut out = vec!["---".to_string()];
    for (k, v) in meta {
        out.push(format!("{k}: \"{v}\""));
    }
    out.push("source_paths:".to_string());
    for sp in source_paths {
        out.push(format!("  - \"{sp}\""));
    }
    out.push("---".to_string());
    out.join("\n") + "\n"
}

pub(crate) fn compute_statuses(root: &Path) -> Vec<Value> {
    let files = list_table_files(root);
    let mut statuses = Vec::new();
    for fp in files {
        let rel = fp
            .strip_prefix(root)
            .unwrap_or(&fp)
            .to_string_lossy()
            .replace('\\', "/");
        let Ok(text) = fs::read_to_string(&fp) else {
            continue;
        };
        let (meta, source_paths, _) = parse_frontmatter(&text);
        let missing: Vec<String> = source_paths
            .iter()
            .filter(|p| !root.join(p).exists())
            .cloned()
            .collect();
        let updated_at = meta.get("updated_at").cloned().unwrap_or_default();
        let commit = meta.get("verified_commit").cloned().unwrap_or_default();
        let status = if !missing.is_empty() {
            "BROKEN_PATHS"
        } else if updated_at.is_empty() || commit.is_empty() || commit == "none" {
            "UNSTAMPED"
        } else {
            "FRESH"
        };
        statuses.push(json!({
            "file": rel,
            "module": meta.get("module").cloned().unwrap_or_default(),
            "status": status,
            "confidence": confidence_for_status(status),
            "updated_at": updated_at,
            "verified_commit": commit,
            "missing_paths": missing,
        }));
    }
    statuses
}
