use crate::config::{
    PROJECT_AGENTS_TEMPLATE, TEMPLATE_CONFIG_README, TEMPLATE_OPERATORS_README,
    TEMPLATE_SKELETON_README,
};
use crate::skeleton::{fail, project};
use serde_json::json;
use std::fs;
use std::path::Path;

pub(crate) fn init_project(root: &Path) {
    fs::create_dir_all(root).unwrap_or_else(|error| fail(error.to_string()));
    let project_id = root
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("app")
        .to_owned();

    let config_path = project::project_config_path(root);
    if !config_path.exists() {
        let blackbox_test_command = if root.join("Cargo.toml").is_file() {
            "cargo test"
        } else if root.join("package.json").is_file() {
            "npm test"
        } else {
            "true"
        };
        let config = json!({
            "project_id": project_id,
            "skeleton": "src/skeleton",
            "operators": "src/operators",
            "config": "src/config",
            "blackbox_test_command": blackbox_test_command,
        });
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
        })
    );
}
