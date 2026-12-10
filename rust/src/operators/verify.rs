use crate::config::FORBIDDEN_LAYER_DIRS;
use crate::skeleton::{fail, project, project_root_or_cwd};
use crate::table_engine::{self, Step};
use serde_json::{json, Value};
use std::ops::ControlFlow::{self, Break, Continue};
use std::path::PathBuf;

pub(crate) fn verify_cli(args: &mut std::iter::Peekable<std::vec::IntoIter<String>>) {
    let root = project_root_or_cwd(args);
    if args.next().is_some() {
        fail("USAGE: appsdk verify [project]");
    }
    let outcome = table_engine::execute(VERIFY_STEPS, &root, VerifyState::Request);
    println!("{}", outcome.unwrap_or_else(|error| fail(error)));
}

enum VerifyState {
    Request,
    Loaded(Value),
    ContractChecked(Value),
    LayoutChecked(Value),
}

const VERIFY_STEPS: &[Step<PathBuf, VerifyState, Value>] =
    &[load_project, check_contract, check_layout, produce_receipt];

type VerifyResult = Result<ControlFlow<Value, VerifyState>, String>;
const INVALID_STEP_ORDER: &str = "VERIFY_INVALID_STEP_ORDER";

fn load_project(root: &PathBuf, state: VerifyState) -> VerifyResult {
    let VerifyState::Request = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    let config = project::try_read_project_config(root)?;
    Ok(Continue(VerifyState::Loaded(config)))
}

fn check_contract(root: &PathBuf, state: VerifyState) -> VerifyResult {
    let VerifyState::Loaded(config) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    project::validate_project_config(root, &config)?;
    Ok(Continue(VerifyState::ContractChecked(config)))
}

fn check_layout(root: &PathBuf, state: VerifyState) -> VerifyResult {
    let VerifyState::ContractChecked(config) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    let src_dir = root.join("src");
    let forbidden = FORBIDDEN_LAYER_DIRS
        .iter()
        .map(|name| src_dir.join(name))
        .find(|path| path.is_dir());
    if let Some(path) = forbidden {
        return Err(format!(
            "FORBIDDEN_LAYER_DIR: {} violates skeleton/operators/config layout",
            path.display()
        ));
    }
    Ok(Continue(VerifyState::LayoutChecked(config)))
}

fn produce_receipt(root: &PathBuf, state: VerifyState) -> VerifyResult {
    let VerifyState::LayoutChecked(config) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    Ok(Break(json!({
            "status": "ok",
            "project_root": root,
            "project_id": config["project_id"],
            "skeleton": config["skeleton"],
            "operators": config["operators"],
            "config": config["config"],
            "blackbox_test_command": config["blackbox_test_command"],
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operators::init;
    use std::fs;

    #[test]
    fn minimal_init_and_validate_project_config_roundtrip() {
        let root =
            std::env::temp_dir().join(format!("appsdk-minimal-verify-{}", std::process::id()));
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
