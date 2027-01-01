pub(crate) mod bloat_io;
mod bloat_policy;
mod empirical_io;
mod empirical_policy;
pub(crate) mod reuse_io;
mod reuse_policy;

use crate::config::FORBIDDEN_LAYER_DIRS;
use crate::skeleton::{fail, project};
use pipeline_runtime::ontology::{Chip, Effect, StaticChain};
use serde_json::{json, Value};
use std::ops::ControlFlow::{self, Break, Continue};
use std::path::PathBuf;

pub(crate) fn verify_cli(args: &mut std::iter::Peekable<std::vec::IntoIter<String>>) {
    let mut emit_shell_rules = false;
    let mut project_arg: Option<PathBuf> = None;
    for arg in args.by_ref() {
        if arg == "--emit-shell-rules" && !emit_shell_rules {
            emit_shell_rules = true;
        } else if !arg.starts_with('-') && project_arg.is_none() {
            project_arg = Some(PathBuf::from(arg));
        } else {
            fail("USAGE: appsdk verify [--emit-shell-rules] [project]");
        }
    }
    let root = project_arg.unwrap_or_else(|| PathBuf::from("."));
    crate::skeleton::command_invocation::project(&root);
    if emit_shell_rules {
        let toml = bloat_io::emit_shell_rules(&root).unwrap_or_else(|error| fail(error));
        print!("{toml}");
        return;
    }
    let pipeline = pipeline();
    let outcome = pipeline.run(&root, VerifyState::Request);
    println!("{}", outcome.unwrap_or_else(|error| fail(error)));
}

pub(super) fn graph() -> pipeline_runtime::ontology::Inspection {
    pipeline().inspect()
}

#[appsdk_chip_compiler::compile_chips]
fn pipeline() -> StaticChain<PathBuf, VerifyState, Value, 8> {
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
                "check_reuse",
                "verification_checked",
                "reuse_checked",
                Effect::Read,
                check_reuse,
            ),
            Chip::new(
                "check_bloat",
                "reuse_checked",
                "bloat_checked",
                Effect::Read,
                check_bloat,
            ),
            Chip::new(
                "produce_receipt",
                "bloat_checked",
                "receipt",
                Effect::Pure,
                produce_receipt,
            ),
        ],
    )
}

struct VerifyCtx {
    config: Value,
    blackbox_test_status: &'static str,
    version: Option<u64>,
    empirical: Option<empirical_io::EmpiricalReport>,
    reuse: Option<reuse_io::ReuseReport>,
    bloat: Option<bloat_io::BloatReport>,
}

enum VerifyState {
    Request,
    Loaded(Value),
    ContractChecked(VerifyCtx),
    LayoutChecked(VerifyCtx),
    LedgerChecked(VerifyCtx),
    VerificationChecked(VerifyCtx),
    ReuseChecked(VerifyCtx),
    BloatChecked(VerifyCtx),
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
    Ok(Continue(VerifyState::ContractChecked(VerifyCtx {
        config,
        blackbox_test_status: status,
        version: None,
        empirical: None,
        reuse: None,
        bloat: None,
    })))
}

fn check_layout(root: &PathBuf, state: VerifyState) -> VerifyResult {
    let VerifyState::ContractChecked(ctx) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    let config = &ctx.config;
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
    Ok(Continue(VerifyState::LayoutChecked(ctx)))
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

#[derive(PartialEq, Eq)]
enum VerifyStage {
    LayoutChecked,
    LedgerChecked,
    VerificationChecked,
    ReuseChecked,
}

impl VerifyState {
    fn take_for(self, expected: VerifyStage) -> Result<VerifyCtx, String> {
        let actual = match self {
            VerifyState::LayoutChecked(ctx) => (VerifyStage::LayoutChecked, ctx),
            VerifyState::LedgerChecked(ctx) => (VerifyStage::LedgerChecked, ctx),
            VerifyState::VerificationChecked(ctx) => (VerifyStage::VerificationChecked, ctx),
            VerifyState::ReuseChecked(ctx) => (VerifyStage::ReuseChecked, ctx),
            _ => return Err(INVALID_STEP_ORDER.into()),
        };
        if actual.0 == expected {
            Ok(actual.1)
        } else {
            Err(INVALID_STEP_ORDER.into())
        }
    }
}

fn check_ledger(root: &PathBuf, state: VerifyState) -> VerifyResult {
    let mut ctx = state.take_for(VerifyStage::LayoutChecked)?;
    ctx.version = super::requirements::verified_version(root, &ctx.config)?;
    Ok(Continue(VerifyState::LedgerChecked(ctx)))
}

impl VerifyCtx {
    fn load_empirical(&mut self, root: &std::path::Path) -> Result<(), String> {
        self.empirical = Some(empirical_io::inspect_and_decide(root, &self.config)?);
        Ok(())
    }

    fn load_reuse(&mut self, root: &std::path::Path) -> Result<(), String> {
        self.reuse = Some(reuse_io::inspect_and_decide(root)?);
        Ok(())
    }

    fn load_bloat(&mut self, root: &std::path::Path) -> Result<(), String> {
        self.bloat = Some(bloat_io::inspect_and_decide(root, &self.config)?);
        Ok(())
    }
}

fn check_verification(root: &PathBuf, state: VerifyState) -> VerifyResult {
    let mut ctx = state.take_for(VerifyStage::LedgerChecked)?;
    ctx.load_empirical(root)?;
    Ok(Continue(VerifyState::VerificationChecked(ctx)))
}

fn check_reuse(root: &PathBuf, state: VerifyState) -> VerifyResult {
    let mut ctx = state.take_for(VerifyStage::VerificationChecked)?;
    ctx.load_reuse(root)?;
    Ok(Continue(VerifyState::ReuseChecked(ctx)))
}

fn check_bloat(root: &PathBuf, state: VerifyState) -> VerifyResult {
    let mut ctx = state.take_for(VerifyStage::ReuseChecked)?;
    ctx.load_bloat(root)?;
    Ok(Continue(VerifyState::BloatChecked(ctx)))
}

fn produce_receipt(root: &PathBuf, state: VerifyState) -> VerifyResult {
    let VerifyState::BloatChecked(ctx) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    let empirical = ctx.empirical.ok_or(INVALID_STEP_ORDER)?;
    let reuse = ctx.reuse.ok_or(INVALID_STEP_ORDER)?;
    let bloat = ctx.bloat.ok_or(INVALID_STEP_ORDER)?;
    let mut receipt = json!({
            "status": "ok",
            "project_root": root,
            "project_id": ctx.config["project_id"],
            "requirements_version": ctx.version,
            "skeleton": ctx.config["skeleton"],
            "operators": ctx.config["operators"],
            "config": ctx.config["config"],
            "blackbox_test_command": ctx.config["blackbox_test_command"],
            "blackbox_test_status": ctx.blackbox_test_status,
            "verification_skill": empirical.skill_path,
            "verification_skill_status": empirical.status,
            "verification_feature_count": empirical.feature_count,
            "reuse_status": reuse.status,
            "reuse_findings_count": reuse.findings_count,
            "reuse_baseline_count": reuse.baseline_count,
            "reuse_waiver_count": reuse.waiver_count,
            "bloat_status": bloat.status,
            "bloat_findings_count": bloat.findings_count,
            "bloat_warnings_count": bloat.warnings_count,
            "bloat_metrics": bloat.metrics,
            "evidence_scope": "project_layout",
    });
    if !reuse.findings.is_empty() {
        receipt["reuse_findings"] =
            serde_json::to_value(&reuse.findings).map_err(|e| e.to_string())?;
    }
    if !bloat.findings.is_empty() {
        receipt["bloat_findings"] =
            serde_json::to_value(&bloat.findings).map_err(|e| e.to_string())?;
    }
    if !bloat.warnings.is_empty() {
        receipt["bloat_warnings"] =
            serde_json::to_value(&bloat.warnings).map_err(|e| e.to_string())?;
    }
    Ok(Break(receipt))
}
