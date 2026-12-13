use super::{
    admit_request, cancel_request, commit_change, decide_change, decide_request, load_request,
    lock_candidate, recheck_candidate, ApplyContext, ApplyState, Change, LedgerState,
};
use serde_json::Value;
use table_engine::TransitionRule;

// Ownership and cardinality fields are also consumed by the table audit.
#[allow(dead_code)]
struct ObjectRule {
    object: &'static str,
    id_field: &'static str,
    authority_store: &'static str,
    derived_views: &'static str,
    owner: &'static str,
    stateful: bool,
}

impl ObjectRule {
    const fn new(
        object: &'static str,
        id_field: &'static str,
        authority_store: &'static str,
        derived_views: &'static str,
        owner: &'static str,
        stateful: bool,
    ) -> Self {
        Self {
            object,
            id_field,
            authority_store,
            derived_views,
            owner,
            stateful,
        }
    }
}

// @table:objects module=requirements
const OBJECTS: &[ObjectRule] = &[
    ObjectRule::new(
        "Project",
        "project_id",
        ".appsdk/project.json",
        "-",
        "project",
        false,
    ),
    ObjectRule::new(
        "Requirement",
        "requirement_id",
        ".appsdk/requirements.json",
        "requirements show",
        "requirements",
        true,
    ),
];

#[allow(dead_code)]
struct RelationRule {
    from: &'static str,
    relation: &'static str,
    to: &'static str,
    cardinality: &'static str,
    direction: &'static str,
}

// @table:relations module=requirements
const RELATIONS: &[RelationRule] = &[RelationRule {
    from: "Project",
    relation: "owns",
    to: "Requirement",
    cardinality: "0..*",
    direction: "downward",
}];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Missing,
    Active,
    Revoked,
}

impl State {
    fn from_entry(entry: Option<&Value>) -> Result<Self, &'static str> {
        match entry.map(|value| value["status"].as_str()) {
            None => Ok(Self::Missing),
            Some(Some("active")) => Ok(Self::Active),
            Some(Some("revoked")) => Ok(Self::Revoked),
            Some(_) => Err("REQUIREMENTS_INVALID"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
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
    if facts.current == Some(facts.requested) {
        Ok(())
    } else {
        Err("REQUIREMENTS_BASE_VERSION_CONFLICT")
    }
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
    pub(super) const STEPS: [table_engine::Step<Self, ApplyState<'a>, Value>; 6] = [
        |context, state| load_request(context, state),
        |context, state| admit_request(context, state),
        |context, state| decide_request(context, state),
        |context, state| lock_candidate(context, state),
        |context, state| recheck_candidate(context, state),
        |context, state| commit_change(context, state),
    ];
}

pub(super) struct Request<'a> {
    pub value: &'a Value,
    pub project_id: &'a str,
    pub id: &'a str,
    pub requirement_id: &'a str,
    pub base_version: u64,
    tool: &'static ToolRule,
}

pub(super) struct RequestFields {
    pub project_id: &'static str,
    requirement_id: &'static str,
}

pub(super) fn request_fields() -> Result<RequestFields, &'static str> {
    let relation = ownership()?;
    Ok(RequestFields {
        project_id: object(relation.from)?.id_field,
        requirement_id: object(relation.to)?.id_field,
    })
}

pub(super) fn parse_request<'a>(
    value: &'a Value,
    fields: &RequestFields,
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
    if tool.requires_text {
        required_string(value, "text").map_err(|_| "REQUIREMENTS_INVALID: text required")?;
    } else if value.get("text").is_some() {
        return Err("REQUIREMENTS_INVALID: text not allowed");
    }
    Ok(Request {
        value,
        project_id: required_string(value, fields.project_id)
            .map_err(|_| "REQUIREMENTS_INVALID: project_id required")?,
        id: required_string(value, "request_id")
            .map_err(|_| "REQUIREMENTS_INVALID: request_id required")?,
        requirement_id: required_string(value, fields.requirement_id)
            .map_err(|_| "REQUIREMENTS_INVALID: requirement_id required")?,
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
        let next = table_engine::transition(TRANSITIONS, state, self.tool.op, &versions)?
            .ok_or(self.tool.missing_transition)?;
        let version = self
            .base_version
            .checked_add(1)
            .ok_or("REQUIREMENTS_INVALID")?;
        Ok((next, version))
    }
}

pub(super) fn requirement_store() -> Result<&'static str, &'static str> {
    Ok(object(ownership()?.to)?.authority_store)
}

pub(super) fn project_id_field() -> Result<&'static str, &'static str> {
    Ok(object(ownership()?.from)?.id_field)
}

fn ownership() -> Result<&'static RelationRule, &'static str> {
    table_engine::find_rule(RELATIONS, |row| {
        row.relation == "owns" && row.from == "Project"
    })?
    .ok_or("REQUIREMENTS_RELATION_MISSING")
}

fn object(name: &str) -> Result<&'static ObjectRule, &'static str> {
    table_engine::find_rule(OBJECTS, |object| object.object == name)?
        .ok_or("REQUIREMENTS_OBJECT_MISSING")
}

fn required_string<'a>(value: &'a Value, field: &str) -> Result<&'a str, &'static str> {
    value[field]
        .as_str()
        .filter(|text| !text.is_empty())
        .ok_or("REQUIREMENTS_INVALID")
}

fn session_authorization_present(authorization: &Value) -> bool {
    authorization.as_object().is_some_and(|fields| {
        fields.len() == 3
            && required_string(authorization, "source").is_ok()
            && required_string(authorization, "original_text").is_ok()
    })
}
