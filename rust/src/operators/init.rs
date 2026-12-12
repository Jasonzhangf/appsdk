use crate::config::{
    PROJECT_AGENTS_TEMPLATE, TEMPLATE_CONFIG_README, TEMPLATE_OPERATORS_README,
    TEMPLATE_SKELETON_README,
};
use crate::skeleton::{fail, project};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

struct TestEntry {
    fact: &'static str,
    op: &'static str,
    available: Option<fn(&Path) -> bool>,
}

// @table:decisions object=ProjectTestEntry module=init
const TEST_ENTRIES: &[TestEntry] = &[
    TestEntry {
        fact: "Cargo.toml",
        op: "cargo test",
        available: None,
    },
    TestEntry {
        fact: "package.json",
        op: "npm test",
        available: Some(has_npm_test_script),
    },
];

fn has_npm_test_script(manifest: &Path) -> bool {
    let raw = fs::read_to_string(manifest).unwrap_or_else(|error| fail(error.to_string()));
    let package: Value = serde_json::from_str(&raw)
        .unwrap_or_else(|error| fail(format!("PROJECT_PACKAGE_PARSE_FAILED: {error}")));
    package["scripts"]["test"]
        .as_str()
        .is_some_and(|command| !command.trim().is_empty())
}

pub(crate) fn init_project(root: &Path) {
    fs::create_dir_all(root).unwrap_or_else(|error| fail(error.to_string()));
    let project_id = root
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("app")
        .to_owned();

    let config_path = project::project_config_path(root);
    let existing = config_path
        .try_exists()
        .unwrap_or_else(|error| fail(error.to_string()));
    let config = if existing {
        project::read_project_config(root)
    } else {
        let blackbox_test_command = TEST_ENTRIES.iter().find_map(|entry| {
            let manifest = root.join(entry.fact);
            (manifest.is_file() && entry.available.is_none_or(|check| check(&manifest)))
                .then_some(entry.op)
        });
        json!({
            "project_id": project_id,
            "skeleton": "src/skeleton",
            "operators": "src/operators",
            "config": "src/config",
            "blackbox_test_command": blackbox_test_command,
        })
    };
    let blackbox_test_status =
        project::blackbox_test_status(&config).unwrap_or_else(|error| fail(error));
    if !existing {
        project::write_json(&config_path, &config);
    }

    let agents_path = root.join("AGENTS.md");
    if !agents_path.exists() {
        fs::write(&agents_path, PROJECT_AGENTS_TEMPLATE)
            .unwrap_or_else(|error| fail(error.to_string()));
    }

    for (dir, readme) in [
        ("src/skeleton", TEMPLATE_SKELETON_README),
        ("src/operators", TEMPLATE_OPERATORS_README),
        ("src/config", TEMPLATE_CONFIG_README),
    ] {
        let dir_path = root.join(dir);
        fs::create_dir_all(&dir_path).unwrap_or_else(|error| fail(error.to_string()));
        let readme_path = dir_path.join("README.md");
        if !readme_path.exists() {
            fs::write(&readme_path, readme).unwrap_or_else(|error| fail(error.to_string()));
        }
    }

    println!(
        "{}",
        json!({
            "status": "initialized",
            "project_root": root,
            "config": config_path,
            "blackbox_test_status": blackbox_test_status,
        })
    );
}
