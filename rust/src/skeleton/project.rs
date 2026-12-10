use super::fail;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn project_config_path(root: &Path) -> PathBuf {
    root.join(".appsdk").join("project.json")
}

pub(crate) fn read_project_config(root: &Path) -> Value {
    try_read_project_config(root).unwrap_or_else(|error| fail(error))
}

pub(crate) fn try_read_project_config(root: &Path) -> Result<Value, String> {
    let path = project_config_path(root);
    let raw = fs::read_to_string(&path)
        .map_err(|error| format!("PROJECT_CONFIG_READ_FAILED:{}:{error}", path.display()))?;
    serde_json::from_str(&raw)
        .map_err(|error| format!("PROJECT_CONFIG_PARSE_FAILED:{}:{error}", path.display()))
}

pub(crate) fn validate_project_config(root: &Path, config: &Value) -> Result<(), String> {
    let obj = config.as_object().ok_or_else(|| {
        "PROJECT_CONFIG_INVALID: .appsdk/project.json must be an object".to_string()
    })?;
    for key in [
        "project_id",
        "skeleton",
        "operators",
        "config",
        "blackbox_test_command",
    ] {
        let Some(val) = obj.get(key).and_then(Value::as_str) else {
            return Err(format!("PROJECT_CONFIG_MISSING_FIELD: {key}"));
        };
        if val.trim().is_empty() {
            return Err(format!("PROJECT_CONFIG_EMPTY_FIELD: {key}"));
        }
    }
    for dir_key in ["skeleton", "operators", "config"] {
        let rel = obj[dir_key].as_str().expect("checked non-empty");
        let full = root.join(rel);
        if !full.is_dir() {
            return Err(format!(
                "PROJECT_TOPOLOGY_DIR_MISSING: {dir_key} directory does not exist at {}",
                full.display()
            ));
        }
    }
    Ok(())
}

pub(crate) fn write_json(path: &Path, value: &Value) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap_or_else(|error| fail(error.to_string()));
    }
    let body = serde_json::to_string_pretty(value).unwrap_or_else(|error| fail(error.to_string()));
    fs::write(path, format!("{body}\n")).unwrap_or_else(|error| fail(error.to_string()));
}
