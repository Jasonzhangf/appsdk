use std::time::Duration;

pub(crate) const SDK_VERSION: &str = env!("APPSDK_VERSION");

pub(crate) const PROJECT_AGENTS_TEMPLATE: &str = include_str!("../../templates/minimal/AGENTS.md");
pub(crate) const TEMPLATE_SKELETON_README: &str =
    include_str!("../../templates/minimal/src/skeleton/README.md");
pub(crate) const TEMPLATE_OPERATORS_README: &str =
    include_str!("../../templates/minimal/src/operators/README.md");
pub(crate) const TEMPLATE_CONFIG_README: &str =
    include_str!("../../templates/minimal/src/config/README.md");

pub(crate) const FORBIDDEN_LAYER_DIRS: &[&str] =
    &["ports", "adapters", "composition", "facade", "dto"];

pub(crate) const GOAL_COLLAB_READ_TIMEOUT: Duration = Duration::from_secs(120);
pub(crate) const GOAL_COLLAB_WRITE_TIMEOUT: Duration = Duration::from_secs(120);
pub(crate) const GOAL_MIN_INTERVAL_MS: u64 = GOAL_COLLAB_WRITE_TIMEOUT.as_secs() * 1000;

pub(crate) const COLLAB_FORWARD_COMMANDS: &[&str] =
    &["subagent", "subworker", "config", "collab"];

pub(crate) const CLI_USAGE: &str = "Usage: appsdk <command> [project] [options]\n\nProject-scoped commands default to the current working directory. An explicit project path remains optional.\nLegacy managed-child compatibility only; do not use for new production work: appsdk subworker <start|list|status|snapshot|send|close> ...";

const CLI_HELP_TABLE: &[(&str, &str)] = &[
    ("verify", "Usage: appsdk verify [project]"),
    (
        "init",
        "Usage: appsdk init [workspace] [--project-root <relative-path>]",
    ),
    ("new", "Usage: appsdk new [project]"),
    (
        "requirements",
        "Usage: appsdk requirements <show|history|verify> [project]\n       appsdk requirements apply [project] --input <json>",
    ),
    (
        "memory",
        "Usage: appsdk memory <entry|query|get|review|promote|index|export|compact|verify> [project]",
    ),
    (
        "project-memory",
        "Usage: appsdk memory <entry|query|get|review|promote|index|export|compact|verify> [project]",
    ),
    (
        "bug",
        "Usage: appsdk bug <intake|new|list|show|comment|close|webui> [options]",
    ),
    (
        "goal",
        "Usage: appsdk goal <apply|subscribe|list|status|cancel|edit|update|prompt> [options]",
    ),
    (
        "task",
        "Usage: appsdk task <block|register|relocate|update|wait|deliver|close|status> [options]",
    ),
    ("dagpipe", "Usage: appsdk dagpipe <graph|run> [options]"),
];

pub(crate) fn cli_help_for(command: Option<&str>) -> &'static str {
    let Some(cmd) = command else {
        return CLI_USAGE;
    };
    CLI_HELP_TABLE
        .iter()
        .find(|(name, _)| *name == cmd)
        .map(|(_, usage)| *usage)
        .unwrap_or(CLI_USAGE)
}
