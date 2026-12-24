mod empirical_io;
mod empirical_policy;

use crate::config::FORBIDDEN_LAYER_DIRS;
use crate::skeleton::{fail, project, project_root_or_cwd};
use pipeline_runtime::ontology::{Chip, Effect, StaticChain};
use serde_json::{json, Value};
use std::ops::ControlFlow::{self, Break, Continue};
use std::path::PathBuf;

pub(crate) fn verify_cli(args: &mut std::iter::Peekable<std::vec::IntoIter<String>>) {
    let root = project_root_or_cwd(args);
    crate::skeleton::command_invocation::project(&root);
    if args.next().is_some() {
        fail("USAGE: appsdk verify [project]");
    }
    let pipeline = pipeline();
    let outcome = pipeline.run(&root, VerifyState::Request);
    println!("{}", outcome.unwrap_or_else(|error| fail(error)));
}

pub(super) fn graph() -> pipeline_runtime::ontology::Inspection {
    pipeline().inspect()
}

#[appsdk_chip_compiler::compile_chips]
fn pipeline() -> StaticChain<PathBuf, VerifyState, Value, 6> {
    StaticChain::bind_chips(
        "verify",
        "request",
        "receipt",
        [
            Chip::new(
                "load_project",
                "request",
                "loaded",
                Effect::Read,
                load_project,
            ),
            Chip::new(
                "check_contract",
                "loaded",
                "contract_checked",
                Effect::Read,
                check_contract,
            ),
            Chip::new(
                "check_layout",
                "contract_checked",
                "layout_checked",
                Effect::Read,
                check_layout,
            ),
            Chip::new(
                "check_ledger",
                "layout_checked",
                "ledger_checked",
                Effect::Read,
                check_ledger,
            ),
            Chip::new(
                "check_verification",
                "ledger_checked",
                "verification_checked",
                Effect::Read,
                check_verification,
            ),
            Chip::new(
                "produce_receipt",
                "verification_checked",
                "receipt",
                Effect::Pure,
                produce_receipt,
            ),
        ],
    )
}

enum VerifyState {
    Request,
    Loaded(Value),
    ContractChecked(Value, &'static str),
    LayoutChecked(Value, &'static str),
    LedgerChecked(Value, &'static str, Option<u64>),
    VerificationChecked(
        Value,
        &'static str,
        Option<u64>,
        empirical_io::EmpiricalReport,
    ),
}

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
    let status = project::validate_project_config(root, &config)?;
    Ok(Continue(VerifyState::ContractChecked(config, status)))
}

fn check_layout(root: &PathBuf, state: VerifyState) -> VerifyResult {
    let VerifyState::ContractChecked(config, status) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    let resolve = |path: &std::path::Path| {
        path.canonicalize()
            .map_err(|error| format!("PROJECT_LAYOUT_RESOLVE_FAILED: {}: {error}", path.display()))
    };
    let project_root = resolve(root)?;
    let mut source_roots = std::collections::BTreeSet::new();
    for key in project::DIRECTORY_KEYS {
        let declared = root.join(config[key].as_str().expect("checked non-empty"));
        let resolved = resolve(&declared)?;
        // A project root can itself have several spellings, e.g. /var and /private/var.
        let declared_root = declared
            .ancestors()
            .filter(|p| !p.as_os_str().is_empty())
            .filter(|p| p.canonicalize().is_ok_and(|dir| dir == project_root))
            .last();
        for (path, boundary) in [
            (declared.as_path(), declared_root),
            (resolved.as_path(), Some(project_root.as_path())),
        ] {
            if let Some(parent) = path.parent() {
                source_roots.insert(parent.to_owned());
            }
            let Some(base) = boundary.filter(|base| path.starts_with(base)) else {
                continue;
            };
            for ancestor in path.ancestors().take_while(|p| *p != base) {
                if is_forbidden_component(ancestor)? {
                    return Err(forbidden_layer(ancestor));
                }
            }
        }
    }
    let forbidden = source_roots
        .iter()
        .flat_map(|source_root| {
            FORBIDDEN_LAYER_DIRS
                .iter()
                .map(move |name| source_root.join(name))
        })
        .find(|path| path.is_dir());
    if let Some(path) = forbidden {
        return Err(forbidden_layer(&path));
    }
    Ok(Continue(VerifyState::LayoutChecked(config, status)))
}

fn is_forbidden_component(path: &std::path::Path) -> Result<bool, String> {
    let Some(component) = path.file_name() else {
        return Ok(false);
    };
    for name in FORBIDDEN_LAYER_DIRS {
        if path.ends_with(name) {
            return Ok(true);
        }
        let candidate = path.with_file_name(name);
        if !candidate.is_dir() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirEntryExt, MetadataExt};
            let error = |e| format!("PROJECT_LAYOUT_RESOLVE_FAILED: {}: {e}", path.display());
            let actual = path.symlink_metadata().map_err(error)?;
            let banned = candidate.symlink_metadata().map_err(error)?;
            if (actual.dev(), actual.ino()) != (banned.dev(), banned.ino()) {
                continue;
            }
            // A hard-linked symlink can have multiple independent names in this directory.
            if actual.is_symlink() && actual.nlink() > 1 {
                let parent = path.parent().expect("component has a parent");
                let mut names = Vec::new();
                for entry in std::fs::read_dir(parent).map_err(error)? {
                    let entry = entry.map_err(error)?;
                    if entry.ino() == actual.ino() {
                        names.push(entry.file_name());
                    }
                }
                let spelling = |part: &std::ffi::OsStr| {
                    names.iter().position(|n| n == part).or_else(|| {
                        let query = part.to_str()?;
                        names.iter().position(|n| {
                            n.to_str()
                                .is_some_and(|s| caseless::canonical_caseless_match_str(s, query))
                        })
                    })
                };
                if matches!((spelling(component), spelling(std::ffi::OsStr::new(name))),
                            (Some(a), Some(b)) if a != b)
                {
                    continue;
                }
            }
            return Ok(true);
        }
        #[cfg(not(unix))]
        if component.eq_ignore_ascii_case(std::ffi::OsStr::new(name)) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn forbidden_layer(path: &std::path::Path) -> String {
    format!(
        "FORBIDDEN_LAYER_DIR: {} violates skeleton/operators/config layout",
        path.display()
    )
}

fn check_ledger(root: &PathBuf, state: VerifyState) -> VerifyResult {
    let VerifyState::LayoutChecked(config, blackbox_test_status) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    let version = super::requirements::verified_version(root, &config)?;
    Ok(Continue(VerifyState::LedgerChecked(
        config,
        blackbox_test_status,
        version,
    )))
}

fn check_verification(root: &PathBuf, state: VerifyState) -> VerifyResult {
    let VerifyState::LedgerChecked(config, blackbox_test_status, version) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    let report = empirical_io::inspect_and_decide(root, &config)?;
    Ok(Continue(VerifyState::VerificationChecked(
        config,
        blackbox_test_status,
        version,
        report,
    )))
}

fn produce_receipt(root: &PathBuf, state: VerifyState) -> VerifyResult {
    let VerifyState::VerificationChecked(config, blackbox_test_status, version, empirical) = state
    else {
        return Err(INVALID_STEP_ORDER.into());
    };
    Ok(Break(json!({
            "status": "ok",
            "project_root": root,
            "project_id": config["project_id"],
            "requirements_version": version,
            "skeleton": config["skeleton"],
            "operators": config["operators"],
            "config": config["config"],
            "blackbox_test_command": config["blackbox_test_command"],
            "blackbox_test_status": blackbox_test_status,
            "verification_skill": empirical.skill_path,
            "verification_skill_status": empirical.status,
            "verification_feature_count": empirical.feature_count,
            "evidence_scope": "project_layout",
    })))
}
