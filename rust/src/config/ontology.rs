//! AppSDK's own command domains. Store names describe authority, not copies.
use pipeline_runtime::ontology::{ObjectRule, Ontology, RelationRule};
use std::sync::OnceLock;

// @table:objects module=appsdk
pub(crate) const OBJECTS: &[ObjectRule] = &[
    ObjectRule::new(
        "Project",
        "project_id",
        ".appsdk/project.json",
        "verify",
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
    ObjectRule::new(
        "Distribution",
        "version",
        "rust/release-version",
        "version",
        "build",
        false,
    ),
    ObjectRule::new("Memory", "id", "memory/", "index", "project-memory", true),
    ObjectRule::new("Bug", "id", "git-bug", "bug list", "git-bug", true),
    ObjectRule::new(
        "Dependency",
        "name",
        "PATH",
        "setup-deps --check",
        "setup-deps",
        false,
    ),
    ObjectRule::new(
        "Goal",
        "goal_id",
        ".appsdk-control/goals",
        "goal status",
        "goal",
        true,
    ),
    ObjectRule::new(
        "LongHorizon",
        "goal_id",
        ".appsdk-control/goals",
        "longhorizon show",
        "longhorizon",
        true,
    ),
    ObjectRule::new(
        "Communication",
        "messageId",
        ".appsdk-control/communication/mailbox.jsonl",
        "communication",
        "communication",
        true,
    ),
    ObjectRule::new(
        "Graph",
        "id",
        "DAGPipe",
        "dagpipe inspect",
        "dagpipe",
        false,
    ),
    ObjectRule::new(
        "VerificationSkill",
        "skill_path",
        ".agents/skills/verify-*",
        "verify",
        "verify",
        false,
    ),
    ObjectRule::new(
        "ReuseGate",
        "fingerprint",
        ".appsdk/reuse-baseline.json",
        "verify",
        "verify",
        false,
    ),
    ObjectRule::new(
        "Catalog",
        "query",
        "live",
        "catalog search",
        "catalog",
        false,
    ),
];

// @table:relations module=appsdk
pub(crate) const RELATIONS: &[RelationRule] = &[
    RelationRule {
        from: "Project",
        relation: "owns",
        to: "Requirement",
        cardinality: "0..*",
        direction: "downward",
    },
    RelationRule {
        from: "Distribution",
        relation: "exposes",
        to: "Graph",
        cardinality: "1..*",
        direction: "forward",
    },
    RelationRule {
        from: "Project",
        relation: "records",
        to: "Memory",
        cardinality: "0..*",
        direction: "forward",
    },
    RelationRule {
        from: "Project",
        relation: "tracks",
        to: "Bug",
        cardinality: "0..*",
        direction: "forward",
    },
    RelationRule {
        from: "Project",
        relation: "tracks",
        to: "Goal",
        cardinality: "0..*",
        direction: "forward",
    },
    RelationRule {
        from: "Project",
        relation: "tracks",
        to: "LongHorizon",
        cardinality: "0..*",
        direction: "forward",
    },
    RelationRule {
        from: "Project",
        relation: "uses",
        to: "Dependency",
        cardinality: "0..*",
        direction: "forward",
    },
    RelationRule {
        from: "Project",
        relation: "records",
        to: "Communication",
        cardinality: "0..*",
        direction: "forward",
    },
    RelationRule {
        from: "Project",
        relation: "verifies_with",
        to: "VerificationSkill",
        cardinality: "0..1",
        direction: "forward",
    },
    RelationRule {
        from: "Project",
        relation: "guards_reuse",
        to: "ReuseGate",
        cardinality: "0..1",
        direction: "forward",
    },
    RelationRule {
        from: "Project",
        relation: "indexes",
        to: "Catalog",
        cardinality: "0..1",
        direction: "forward",
    },
];

#[allow(dead_code)]
pub(crate) struct ChipRule {
    pub chip_id: &'static str,
    pub tier: &'static str,
    pub cold_policy: &'static str,
    pub in_port: &'static str,
    pub out_port: &'static str,
    pub effect: &'static str,
    pub owner: &'static str,
    pub sealed_ref: &'static str,
}

// @table:chips module=appsdk
#[allow(dead_code)]
pub(crate) const CHIPS: &[ChipRule] = &[
    ChipRule {
        chip_id: "appsdk.dispatch",
        tier: "L2",
        cold_policy: "DispatchPolicy",
        in_port: "argv",
        out_port: "result",
        effect: "External",
        owner: "skeleton",
        sealed_ref: "",
    },
    ChipRule {
        chip_id: "init",
        tier: "L2",
        cold_policy: "Init",
        in_port: "request",
        out_port: "receipt",
        effect: "Write",
        owner: "init",
        sealed_ref: "",
    },
    ChipRule {
        chip_id: "verify",
        tier: "L2",
        cold_policy: "PathBuf",
        in_port: "request",
        out_port: "receipt",
        effect: "Read",
        owner: "verify",
        sealed_ref: "",
    },
    ChipRule {
        chip_id: "requirements.apply",
        tier: "L2",
        cold_policy: "ApplyContext",
        in_port: "input",
        out_port: "receipt",
        effect: "Write",
        owner: "requirements",
        sealed_ref: "",
    },
    ChipRule {
        chip_id: "bug",
        tier: "L2",
        cold_policy: "BugActions",
        in_port: "args",
        out_port: "receipt",
        effect: "External",
        owner: "bug",
        sealed_ref: "",
    },
    ChipRule {
        chip_id: "setup_deps",
        tier: "L2",
        cold_policy: "bool",
        in_port: "request",
        out_port: "receipt",
        effect: "External",
        owner: "bug",
        sealed_ref: "",
    },
    ChipRule {
        chip_id: "communication.dispatch",
        tier: "L2",
        cold_policy: "Operations",
        in_port: "input",
        out_port: "result",
        effect: "External",
        owner: "communication",
        sealed_ref: "",
    },
    ChipRule {
        chip_id: "appsdk.goal_commands",
        tier: "L2",
        cold_policy: "Context",
        in_port: "args",
        out_port: "result",
        effect: "External",
        owner: "goal",
        sealed_ref: "",
    },
    ChipRule {
        chip_id: "goal.store",
        tier: "L2",
        cold_policy: "GoalScope",
        in_port: "candidate",
        out_port: "receipt",
        effect: "Write",
        owner: "longhorizon",
        sealed_ref: "",
    },
    ChipRule {
        chip_id: "memory",
        tier: "L2",
        cold_policy: "Rules",
        in_port: "request",
        out_port: "receipt",
        effect: "External",
        owner: "memory",
        sealed_ref: "",
    },
];

pub(crate) fn model() -> Result<&'static Ontology<'static>, &'static str> {
    static MODEL: OnceLock<Result<Ontology<'static>, &'static str>> = OnceLock::new();
    MODEL
        .get_or_init(|| Ontology::load(OBJECTS, RELATIONS))
        .as_ref()
        .map_err(|error| *error)
}
