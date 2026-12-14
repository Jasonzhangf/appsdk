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
    ObjectRule::new("Task", "task_id", "collab", "task status", "collab", true),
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
    ObjectRule::new("Collab", "command", "collab", "-", "collab", false),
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
        from: "Collab",
        relation: "manages",
        to: "Task",
        cardinality: "0..*",
        direction: "forward",
    },
];

pub(crate) fn model() -> Result<&'static Ontology<'static>, &'static str> {
    static MODEL: OnceLock<Result<Ontology<'static>, &'static str>> = OnceLock::new();
    MODEL
        .get_or_init(|| Ontology::load(OBJECTS, RELATIONS))
        .as_ref()
        .map_err(|error| *error)
}
