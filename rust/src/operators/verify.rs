pub(crate) mod bloat_io;
mod bloat_policy;
mod empirical_io;
mod empirical_policy;
pub(crate) mod layout;
pub(crate) mod reuse_io;
mod reuse_policy;

use crate::skeleton::{fail, project};
use pipeline_runtime::ontology::{Chip, Effect, StaticChain};
use serde_json::{json, Value};
use std::ops::ControlFlow::{self, Break, Continue};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
enum VerifyMode {
    Run,
    EmitShellRules,
    AuditPlaceholders,
}

fn parse_verify_args(
    args: &mut std::iter::Peekable<std::vec::IntoIter<String>>,
) -> (VerifyMode, PathBuf) {
    let usage = "USAGE: appsdk verify [--emit-shell-rules | --audit-placeholders] [project]";
    let mut mode = VerifyMode::Run;
    let mut project_arg: Option<PathBuf> = None;
    for arg in args.by_ref() {
        if arg == "--emit-shell-rules" && mode == VerifyMode::Run {
            mode = VerifyMode::EmitShellRules;
        } else if arg == "--audit-placeholders" && mode == VerifyMode::Run {
            mode = VerifyMode::AuditPlaceholders;
        } else if !arg.starts_with('-') && project_arg.is_none() {
            project_arg = Some(PathBuf::from(arg));
        } else {
            fail(usage);
        }
    }
    (mode, project_arg.unwrap_or_else(|| PathBuf::from(".")))
}

pub(crate) fn verify_cli(args: &mut std::iter::Peekable<std::vec::IntoIter<String>>) {
    let (mode, root) = parse_verify_args(args);
    crate::skeleton::command_invocation::project(&root);
    match mode {
        VerifyMode::EmitShellRules => {
            print!(
                "{}",
                bloat_io::emit_shell_rules(&root).unwrap_or_else(|e| fail(e))
            );
        }
        VerifyMode::AuditPlaceholders => {
            let report = bloat_io::audit_placeholders(&root).unwrap_or_else(|e| fail(e));
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_else(|e| fail(e.to_string()))
            );
        }
        VerifyMode::Run => {
            let outcome = pipeline().run(&root, VerifyState::Request);
            println!("{}", outcome.unwrap_or_else(|error| fail(error)));
        }
    }
}

pub(super) fn graph() -> pipeline_runtime::ontology::Inspection {
    pipeline().inspect()
}

// Keep each Chip::new binding compact to stay within the 50-line shell function limit.
#[rustfmt::skip]
#[appsdk_chip_compiler::compile_chips]
fn pipeline() -> StaticChain<PathBuf, VerifyState, Value, 8> {
    use Effect::{Pure, Read};
    StaticChain::bind_chips(
        "verify", "request", "receipt",
        [
            Chip::new("load_project", "request", "loaded", Read, load_project),
            Chip::new("check_contract", "loaded", "contract_checked", Read, check_contract),
            Chip::new("check_layout", "contract_checked", "layout_checked", Read, check_layout),
            Chip::new("check_ledger", "layout_checked", "ledger_checked", Read, check_ledger),
            Chip::new("check_verification", "ledger_checked", "verification_checked", Read, check_verification),
            Chip::new("check_reuse", "verification_checked", "reuse_checked", Read, check_reuse),
            Chip::new("check_bloat", "reuse_checked", "bloat_checked", Read, check_bloat),
            Chip::new("produce_receipt", "bloat_checked", "receipt", Pure, produce_receipt),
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
    ContractChecked {
        ctx: VerifyCtx,
        observation: Option<PathBuf>,
    },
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
    crate::config::ontology::bound_relation("Distribution", "verifies", "Project", "forward")
        .and_then(|rel| rel.check_count(1))
        .map_err(str::to_owned)?;
    let config = project::try_read_project_config(root)?;
    Ok(Continue(VerifyState::Loaded(config)))
}

fn check_contract(root: &PathBuf, state: VerifyState) -> VerifyResult {
    let VerifyState::Loaded(config) = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    let (status, observation) = project::validate_project_config(root, &config)?;
    Ok(Continue(VerifyState::ContractChecked {
        ctx: VerifyCtx {
            config,
            blackbox_test_status: status,
            version: None,
            empirical: None,
            reuse: None,
            bloat: None,
        },
        observation,
    }))
}

fn check_layout(root: &PathBuf, state: VerifyState) -> VerifyResult {
    let VerifyState::ContractChecked { ctx, observation } = state else {
        return Err(INVALID_STEP_ORDER.into());
    };
    layout::validate(root, &ctx.config, observation.as_deref())?;
    Ok(Continue(VerifyState::LayoutChecked(ctx)))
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
        let rep = empirical_io::inspect_and_decide(root, &self.config)?;
        let cnt = usize::from(rep.skill_path.is_some());
        crate::config::ontology::bound_relation("Project", "verifies_with", "VerificationSkill", "forward")
            .and_then(|rel| rel.check_count(cnt))
            .map_err(str::to_owned)?;
        self.empirical = Some(rep);
        Ok(())
    }

    fn load_reuse(&mut self, root: &std::path::Path) -> Result<(), String> {
        crate::config::ontology::bound_relation("Project", "guards_reuse", "ReuseGate", "forward")
            .and_then(|rel| rel.check_count(1))
            .map_err(str::to_owned)?;
        self.reuse = Some(reuse_io::inspect_and_decide(root)?);
        Ok(())
    }

    fn load_bloat(&mut self, root: &std::path::Path) -> Result<(), String> {
        crate::config::ontology::bound_relation("Project", "guards_bloat", "BloatGate", "forward")
            .and_then(|rel| rel.check_count(1))
            .map_err(str::to_owned)?;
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
            "observation": ctx.config["observation"],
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
