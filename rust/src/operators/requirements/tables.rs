// @chip:circuit-pure
use super::{
    admit_request, cancel_request, commit_change, decide_change, decide_request, load_request,
    lock_candidate, recheck_candidate, ApplyContext, ApplyState, Change, LedgerState,
};
use pipeline_runtime::operators::{cmp, logic, lut, mux};
use serde_json::Value;
use table_engine::TransitionRule;

use crate::config::ontology::model;
use pipeline_runtime::ontology::{Chip, Effect, Ownership, StaticChain, Transitions};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum State {
    Missing,
    Active,
    Revoked,
}

struct EntryStateRow {
    has_entry: bool,
    status: Option<&'static str>,
    state: State,
}

const ENTRY_STATES: &[EntryStateRow] = &[
    EntryStateRow {
        has_entry: false,
        status: None,
        state: State::Missing,
    },
    EntryStateRow {
        has_entry: true,
        status: Some("active"),
        state: State::Active,
    },
    EntryStateRow {
        has_entry: true,
        status: Some("revoked"),
        state: State::Revoked,
    },
];

impl State {
    fn from_entry(entry: Option<&Value>) -> Result<Self, &'static str> {
        let has_entry = cmp::is_some(&entry);
        let status = entry.and_then(|value| value["status"].as_str());
        lut::pla_unique(
            ENTRY_STATES,
            |row| {
                logic::and(
                    cmp::eq(row.has_entry, has_entry),
                    cmp::eq(row.status, status),
                )
            },
            |row| Ok(row.state),
        )
        .map_err(|_| "REQUIREMENTS_INVALID")
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Operation {
    Create,
    Replace,
    Revoke,
    Cancel,
}

struct Versions {
    current: Option<u64>,
    requested: u64,
}

fn base_matches(facts: &Versions) -> Result<(), &'static str> {
    mux::require(
        cmp::eq(facts.current, Some(facts.requested)),
        "REQUIREMENTS_BASE_VERSION_CONFLICT",
    )
}

// @table:transitions object=Requirement module=requirements initial=Missing
const TRANSITIONS: &[TransitionRule<State, Operation, Versions>] = &[
    TransitionRule {
        from: State::Missing,
        op: Operation::Create,
        to: State::Active,
        guard: base_matches,
    },
    TransitionRule {
        from: State::Active,
        op: Operation::Replace,
        to: State::Active,
        guard: base_matches,
    },
    TransitionRule {
        from: State::Active,
        op: Operation::Revoke,
        to: State::Revoked,
        guard: base_matches,
    },
    TransitionRule {
        from: State::Revoked,
        op: Operation::Replace,
        to: State::Active,
        guard: base_matches,
    },
];

struct PermissionRule {
    actor: &'static str,
    channel: &'static str,
    target: Operation,
    effect: &'static str,
    guard: fn(&Value) -> bool,
}

// @table:permissions module=requirements
const PERMISSIONS: &[PermissionRule] = &[
    PermissionRule {
        actor: "user",
        channel: "cli",
        target: Operation::Create,
        effect: "allow",
        guard: session_authorization_present,
    },
    PermissionRule {
        actor: "user",
        channel: "cli",
        target: Operation::Replace,
        effect: "allow",
        guard: session_authorization_present,
    },
    PermissionRule {
        actor: "user",
        channel: "cli",
        target: Operation::Revoke,
        effect: "allow",
        guard: session_authorization_present,
    },
    PermissionRule {
        actor: "user",
        channel: "cli",
        target: Operation::Cancel,
        effect: "allow",
        guard: session_authorization_present,
    },
];

type ToolOperator = fn(&LedgerState, &Request<'_>) -> Result<Change, &'static str>;

struct ToolRule {
    wire: &'static str,
    canonical: &'static str,
    op: Operation,
    operator: ToolOperator,
    requires_text: bool,
    missing_transition: &'static str,
}

// @table:protocols protocol=cli direction=route module=requirements
const TOOLS: &[ToolRule] = &[
    ToolRule {
        wire: "create",
        canonical: "requirements.apply",
        op: Operation::Create,
        operator: decide_change,
        requires_text: true,
        missing_transition: "REQUIREMENTS_ALREADY_EXISTS",
    },
    ToolRule {
        wire: "replace",
        canonical: "requirements.apply",
        op: Operation::Replace,
        operator: decide_change,
        requires_text: true,
        missing_transition: "REQUIREMENTS_NOT_FOUND",
    },
    ToolRule {
        wire: "revoke",
        canonical: "requirements.apply",
        op: Operation::Revoke,
        operator: decide_change,
        requires_text: false,
        missing_transition: "REQUIREMENTS_NOT_FOUND",
    },
    ToolRule {
        wire: "cancel",
        canonical: "requirements.apply",
        op: Operation::Cancel,
        operator: cancel_request,
        requires_text: false,
        missing_transition: "REQUIREMENTS_INVALID",
    },
];

// Each operator receives the preceding step's typed outcome. Cancel, replay,
// and refusal reach the command's terminal result before the write steps.
impl<'a> ApplyContext<'a> {
    #[appsdk_chip_compiler::compile_chips]
    pub(super) fn pipeline() -> Result<StaticChain<Self, ApplyState<'a>, Value, 6>, String> {
        request_fields()?;
        Ok(StaticChain::bind_chips(
            "requirements.apply",
            "input",
            "receipt",
            [
                Chip::new(
                    "load_request",
                    "input",
                    "loaded",
                    Effect::Read,
                    load_request,
                ),
                Chip::new(
                    "admit_request",
                    "loaded",
                    "admitted",
                    Effect::Pure,
                    admit_request,
                ),
                Chip::new(
                    "decide_request",
                    "admitted",
                    "pending",
                    Effect::Pure,
                    decide_request,
                ),
                Chip::new(
                    "lock_candidate",
                    "pending",
                    "locked",
                    Effect::Write,
                    lock_candidate,
                ),
                Chip::new(
                    "recheck_candidate",
                    "locked",
                    "approved",
                    Effect::Read,
                    recheck_candidate,
                ),
                Chip::new(
                    "commit_change",
                    "approved",
                    "receipt",
                    Effect::Write,
                    commit_change,
                ),
            ],
        ))
    }
}

pub(super) struct Request<'a> {
    pub value: &'a Value,
    pub project_id: &'a str,
    pub id: &'a str,
    pub requirement_id: &'a str,
    pub base_version: u64,
    tool: &'static ToolRule,
}

struct RequirementChip {
    population: pipeline_runtime::ontology::BoundRelation<'static>,
    ownership: Ownership<'static>,
    transitions: Transitions<'static, State, Operation, Versions>,
}

fn requirement_chip() -> Result<&'static RequirementChip, &'static str> {
    static CHIP: OnceLock<Result<RequirementChip, &'static str>> = OnceLock::new();
    CHIP.get_or_init(|| {
        let model = model()?;
        let relation = model.relation("Project", "owns", "Requirement")?;
        Ok(RequirementChip {
            population: relation.bind("downward")?,
            ownership: Ownership::bind(relation.from, relation.rule, relation.to)?,
            transitions: model.transitions("Requirement", TRANSITIONS)?,
        })
    })
    .as_ref()
    .map_err(|e| *e)
}

pub(super) fn check_population(count: usize) -> Result<(), &'static str> {
    requirement_chip()?.population.check_count(count)
}
pub(super) fn request_fields() -> Result<&'static Ownership<'static>, &'static str> {
    Ok(&requirement_chip()?.ownership)
}

struct TextGateRule {
    requires_text: bool,
    has_text: bool,
    non_empty: bool,
    result: Result<(), &'static str>,
}

const TEXT_ADMISSION_RULES: &[TextGateRule] = &[
    TextGateRule {
        requires_text: true,
        has_text: true,
        non_empty: true,
        result: Ok(()),
    },
    TextGateRule {
        requires_text: true,
        has_text: true,
        non_empty: false,
        result: Err("REQUIREMENTS_INVALID: text required"),
    },
    TextGateRule {
        requires_text: true,
        has_text: false,
        non_empty: false,
        result: Err("REQUIREMENTS_INVALID: text required"),
    },
    TextGateRule {
        requires_text: false,
        has_text: true,
        non_empty: true,
        result: Err("REQUIREMENTS_INVALID: text not allowed"),
    },
    TextGateRule {
        requires_text: false,
        has_text: true,
        non_empty: false,
        result: Err("REQUIREMENTS_INVALID: text not allowed"),
    },
    TextGateRule {
        requires_text: false,
        has_text: false,
        non_empty: false,
        result: Ok(()),
    },
];

pub(super) fn parse_request<'a>(
    value: &'a Value,
    fields: &Ownership<'_>,
) -> Result<Request<'a>, &'static str> {
    let operation = required_string(value, "operation")
        .map_err(|_| "REQUIREMENTS_INVALID: operation required")?;
    let tool = table_engine::find_rule(TOOLS, |tool| {
        tool.canonical == "requirements.apply" && operation == tool.wire
    })?
    .ok_or("REQUIREMENTS_INVALID: unknown operation")?;
    let authorization = &value["authorization"];
    let actor = required_string(authorization, "role")
        .map_err(|_| "REQUIREMENTS_INVALID: authorization.role required")?;
    table_engine::authorize(
        PERMISSIONS,
        |row| row.channel == "cli" && row.target == tool.op && actor == row.actor,
        |row| row.effect == "allow",
        "REQUIREMENTS_INVALID: permission denied",
        |row| {
            (row.guard)(authorization)
                .then_some(())
                .ok_or("REQUIREMENTS_INVALID: authorization evidence")
        },
    )?;
    let has_text = cmp::is_some(&value.get("text"));
    let non_empty = required_string(value, "text").is_ok();
    lut::pla_unique(
        TEXT_ADMISSION_RULES,
        |row| {
            logic::and3(
                cmp::eq(row.requires_text, tool.requires_text),
                cmp::eq(row.has_text, has_text),
                cmp::eq(row.non_empty, non_empty),
            )
        },
        |row| row.result,
    )?;
    let (project_id, requirement_id) = fields.keys(value).map_err(|field| {
        mux::mux2(
            cmp::eq(field, fields.parent().id_field),
            "REQUIREMENTS_INVALID: project_id required",
            "REQUIREMENTS_INVALID: requirement_id required",
        )
    })?;
    Ok(Request {
        value,
        project_id,
        id: required_string(value, "request_id")
            .map_err(|_| "REQUIREMENTS_INVALID: request_id required")?,
        requirement_id,
        base_version: value["base_version"]
            .as_u64()
            .ok_or("REQUIREMENTS_INVALID: base_version must be an unsigned integer")?,
        tool,
    })
}

impl Request<'_> {
    pub fn decide(&self, state: &LedgerState) -> Result<Change, &'static str> {
        (self.tool.operator)(state, self)
    }

    pub fn next_revision(&self, previous: Option<&Value>) -> Result<(State, u64), &'static str> {
        let state = State::from_entry(previous)?;
        let versions = Versions {
            current: previous.map_or(Some(0), |entry| entry["version"].as_u64()),
            requested: self.base_version,
        };
        let next = requirement_chip()?
            .transitions
            .transition(state, self.tool.op, &versions)
            .map_err(|error| {
                mux::mux2(
                    cmp::eq(error, "ONTOLOGY_TRANSITION_MISSING"),
                    self.tool.missing_transition,
                    error,
                )
            })?;
        let version = self
            .base_version
            .checked_add(1)
            .ok_or("REQUIREMENTS_INVALID")?;
        Ok((next, version))
    }
}

pub(super) fn requirement_store() -> Result<&'static str, &'static str> {
    Ok(request_fields()?.child().authority_store)
}

pub(super) fn project_id_field() -> Result<&'static str, &'static str> {
    Ok(request_fields()?.parent().id_field)
}

fn required_string<'a>(value: &'a Value, field: &str) -> Result<&'a str, &'static str> {
    value[field]
        .as_str()
        .filter(|text| !text.is_empty())
        .ok_or("REQUIREMENTS_INVALID")
}

fn session_authorization_present(authorization: &Value) -> bool {
    authorization.as_object().is_some_and(|fields| {
        logic::and3(
            cmp::eq(fields.len(), 3),
            required_string(authorization, "source").is_ok(),
            required_string(authorization, "original_text").is_ok(),
        )
    })
}
