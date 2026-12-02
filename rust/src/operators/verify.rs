use crate::config::FORBIDDEN_LAYER_DIRS;
use crate::skeleton::{fail, project, project_root_or_cwd};
use serde_json::json;
use std::path::Path;

pub(crate) fn verify_cli(args: &mut std::iter::Peekable<std::vec::IntoIter<String>>) {
    let root = project_root_or_cwd(args);
    if args.next().is_some() {
        fail("USAGE: appsdk verify [project]");
    }
    verify(&root);
}

pub(super) fn verify(root: &Path) {
    let config = project::read_project_config(root);
    if let Err(error) = project::validate_project_config(root, &config) {
        fail(error);
    }
    let src_dir = root.join("src");
    if src_dir.is_dir() {
        for forbidden in FORBIDDEN_LAYER_DIRS {
            if src_dir.join(forbidden).is_dir() {
                fail(format!(
                    "FORBIDDEN_LAYER_DIR: {} violates skeleton/operators/config layout",
                    src_dir.join(forbidden).display()
                ));
            }
        }
    }
    println!(
        "{}",
        json!({
            "status": "ok",
            "project_root": root,
            "project_id": config["project_id"],
            "skeleton": config["skeleton"],
            "operators": config["operators"],
            "config": config["config"],
            "blackbox_test_command": config["blackbox_test_command"],
        })
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operators::init;
    use std::fs;

    #[test]
    fn minimal_init_and_validate_project_config_roundtrip() {
        let root = std::env::temp_dir().join(format!(
            "appsdk-minimal-verify-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        init::init_project(&root);
        let cfg = project::read_project_config(&root);
        assert!(project::validate_project_config(&root, &cfg).is_ok());
        assert!(root.join("src/skeleton/README.md").is_file());
        assert!(root.join("src/operators/README.md").is_file());
        assert!(root.join("src/config/README.md").is_file());
        assert!(root.join("AGENTS.md").is_file());
        let _ = fs::remove_dir_all(&root);
    }
}
