use super::policy::{
    DEFAULT_SHELL_MANIFEST, DEFAULT_SHELL_MAX_BRANCHES, DEFAULT_SHELL_MAX_LINES,
    FALLBACK_SHELL_ALLOWLIST,
};
use super::scanner::normalize_rel_path;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone)]
pub(crate) struct ProjectGovernance {
    pub zero_debt: bool,
    pub max_lines: usize,
    pub max_branches: usize,
    pub manifest_error: Option<String>,
    pub shell_files: Vec<String>,
    pub declared_dirs: Vec<String>,
}

struct ProjectJsonConfig {
    zero_debt: bool,
    max_lines: usize,
    max_branches: usize,
    manifest_rel: String,
    declared_dirs: BTreeSet<String>,
}

fn apply_bloat_budget(bb: &serde_json::Map<String, Value>, cfg: &mut ProjectJsonConfig) {
    if let Some(sm) = bb.get("shell_manifest").and_then(Value::as_str) {
        let norm = normalize_rel_path(sm);
        if !norm.is_empty() {
            cfg.manifest_rel = norm;
        }
    }
    let Some(Value::Object(lim)) = bb.get("shell_fn_limits") else {
        return;
    };
    if let Some(ml) = lim.get("max_lines").and_then(Value::as_u64) {
        if ml > 0 {
            cfg.max_lines = ml as usize;
        }
    }
    if let Some(mb) = lim.get("max_branches").and_then(Value::as_u64) {
        cfg.max_branches = mb as usize;
    }
}

fn load_project_json_config(root: &Path) -> ProjectJsonConfig {
    let mut cfg = ProjectJsonConfig {
        zero_debt: false,
        max_lines: DEFAULT_SHELL_MAX_LINES,
        max_branches: DEFAULT_SHELL_MAX_BRANCHES,
        manifest_rel: DEFAULT_SHELL_MANIFEST.to_string(),
        declared_dirs: BTreeSet::new(),
    };
    let proj_path = root.join(".appsdk").join("project.json");
    let Ok(raw) = fs::read_to_string(&proj_path) else {
        return cfg;
    };
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&raw) else {
        return cfg;
    };
    cfg.zero_debt = obj.get("zero_debt").and_then(Value::as_bool) == Some(true);
    for key in ["skeleton", "operators", "config"] {
        if let Some(s) = obj.get(key).and_then(Value::as_str) {
            let norm = normalize_rel_path(s).trim_end_matches('/').to_string();
            if !norm.is_empty() {
                cfg.declared_dirs.insert(norm);
            }
        }
    }
    if let Some(Value::Object(bb)) = obj.get("bloat_budget") {
        apply_bloat_budget(bb, &mut cfg);
    }
    cfg
}

fn resolve_manifest_target(
    root: &Path,
    manifest_rel: &str,
) -> (Option<std::path::PathBuf>, String) {
    let primary = root.join(manifest_rel);
    if primary.is_file() {
        return (Some(primary), manifest_rel.to_string());
    }
    let fallback = root.join(FALLBACK_SHELL_ALLOWLIST);
    if fallback.is_file() {
        return (Some(fallback), FALLBACK_SHELL_ALLOWLIST.to_string());
    }
    (None, String::new())
}

pub(crate) fn load_project_governance(root: &Path) -> ProjectGovernance {
    let cfg = load_project_json_config(root);
    let (target, source_label) = resolve_manifest_target(root, &cfg.manifest_rel);
    let (shell_files, manifest_error) = match target {
        Some(path) => parse_shell_manifest(&path, &source_label),
        None => (Vec::new(), None),
    };
    ProjectGovernance {
        zero_debt: cfg.zero_debt,
        max_lines: cfg.max_lines,
        max_branches: cfg.max_branches,
        manifest_error,
        shell_files,
        declared_dirs: cfg.declared_dirs.into_iter().collect(),
    }
}

fn extract_object_manifest_entries(
    map: serde_json::Map<String, Value>,
    label: &str,
) -> Result<Vec<Value>, String> {
    for key in ["files", "allowlist", "paths"] {
        if let Some(v) = map.get(key) {
            return v.as_array().cloned().ok_or_else(|| {
                format!("invalid shell manifest '{label}': key '{key}' must be a list")
            });
        }
    }
    Err(format!("invalid shell manifest '{label}': expected list or object with 'files', 'allowlist', or 'paths' array"))
}

fn extract_manifest_entries(val: Value, label: &str) -> Result<Vec<Value>, String> {
    match val {
        Value::Array(arr) => Ok(arr),
        Value::Object(map) => extract_object_manifest_entries(map, label),
        _ => Err(format!(
            "invalid shell manifest '{label}': top-level JSON value must be a list or object"
        )),
    }
}

fn extract_manifest_path(entry: &Value, idx: usize, label: &str) -> Result<String, String> {
    let p_str = match entry {
        Value::String(s) => s.as_str(),
        Value::Object(obj) => obj.get("path").and_then(Value::as_str).ok_or_else(|| {
            format!("invalid shell manifest '{label}': entry[{idx}] must be a path string or object with string 'path'")
        })?,
        _ => {
            return Err(format!("invalid shell manifest '{label}': entry[{idx}] must be a path string or object with string 'path'"));
        }
    };
    let norm = normalize_rel_path(p_str);
    if norm.is_empty() {
        return Err(format!(
            "invalid shell manifest '{label}': entry[{idx}] has empty path"
        ));
    }
    Ok(norm)
}

fn parse_shell_manifest(path: &Path, label: &str) -> (Vec<String>, Option<String>) {
    let raw = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            return (
                Vec::new(),
                Some(format!("failed to read shell manifest '{label}': {e}")),
            )
        }
    };
    let val: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => {
            return (
                Vec::new(),
                Some(format!("failed to parse shell manifest '{label}': {e}")),
            )
        }
    };
    let entries = match extract_manifest_entries(val, label) {
        Ok(arr) => arr,
        Err(msg) => return (Vec::new(), Some(msg)),
    };
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for (idx, entry) in entries.iter().enumerate() {
        let norm = match extract_manifest_path(entry, idx, label) {
            Ok(p) => p,
            Err(msg) => return (Vec::new(), Some(msg)),
        };
        if seen.insert(norm.clone()) {
            out.push(norm);
        }
    }
    (out, None)
}
