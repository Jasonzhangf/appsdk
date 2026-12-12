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

pub(crate) const DIRECTORY_KEYS: [&str; 3] = ["skeleton", "operators", "config"];

pub(crate) fn validate_project_config(root: &Path, config: &Value) -> Result<&'static str, String> {
    let obj = config.as_object().ok_or_else(|| {
        "PROJECT_CONFIG_INVALID: .appsdk/project.json must be an object".to_string()
    })?;
    for key in std::iter::once("project_id").chain(DIRECTORY_KEYS) {
        let Some(val) = obj.get(key).and_then(Value::as_str) else {
            return Err(format!("PROJECT_CONFIG_MISSING_FIELD: {key}"));
        };
        if val.trim().is_empty() {
            return Err(format!("PROJECT_CONFIG_EMPTY_FIELD: {key}"));
        }
    }
    let status = blackbox_test_status(config)?;
    for dir_key in DIRECTORY_KEYS {
        let rel = obj[dir_key].as_str().expect("checked non-empty");
        let full = root.join(rel);
        if !full.is_dir() {
            return Err(format!(
                "PROJECT_TOPOLOGY_DIR_MISSING: {dir_key} directory does not exist at {}",
                full.display()
            ));
        }
    }
    Ok(status)
}

#[derive(Clone, Copy, PartialEq)]
enum TestCommandKind {
    Unconfigured,
    Placeholder,
    Configured,
}

struct TestCommandStatus {
    fact: TestCommandKind,
    op: &'static str,
}

// @table:decisions object=ProjectTestCommand module=project
const TEST_COMMAND_STATUSES: &[TestCommandStatus] = &[
    TestCommandStatus {
        fact: TestCommandKind::Unconfigured,
        op: "unconfigured",
    },
    TestCommandStatus {
        fact: TestCommandKind::Placeholder,
        op: "placeholder",
    },
    TestCommandStatus {
        fact: TestCommandKind::Configured,
        op: "configured",
    },
];

pub(crate) fn blackbox_test_status(config: &Value) -> Result<&'static str, String> {
    let fact = match config.get("blackbox_test_command") {
        Some(Value::Null) => TestCommandKind::Unconfigured,
        Some(Value::String(command)) if command.trim().is_empty() => {
            return Err("PROJECT_CONFIG_EMPTY_FIELD: blackbox_test_command".into());
        }
        Some(Value::String(command)) if command.trim() == "true" => TestCommandKind::Placeholder,
        Some(Value::String(_)) => TestCommandKind::Configured,
        _ => return Err("PROJECT_CONFIG_MISSING_FIELD: blackbox_test_command".into()),
    };
    TEST_COMMAND_STATUSES
        .iter()
        .find(|row| row.fact == fact)
        .map(|row| row.op)
        .ok_or_else(|| "PROJECT_TEST_COMMAND_STATUS_UNDEFINED".into())
}

pub(crate) fn write_json(path: &Path, value: &Value) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap_or_else(|error| fail(error.to_string()));
    }
    let body = serde_json::to_string_pretty(value).unwrap_or_else(|error| fail(error.to_string()));
    fs::write(path, format!("{body}\n")).unwrap_or_else(|error| fail(error.to_string()));
}
