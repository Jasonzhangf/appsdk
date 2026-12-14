pub(crate) mod ontology;
use std::time::Duration;

pub(crate) const SDK_VERSION: &str = env!("APPSDK_VERSION");
pub(crate) const PROJECT_AGENTS_TEMPLATE: &str =
    include_str!("../../../templates/minimal/AGENTS.md");
pub(crate) const TEMPLATE_SKELETON_README: &str =
    include_str!("../../../templates/minimal/src/skeleton/README.md");
pub(crate) const TEMPLATE_OPERATORS_README: &str =
    include_str!("../../../templates/minimal/src/operators/README.md");
pub(crate) const TEMPLATE_CONFIG_README: &str =
    include_str!("../../../templates/minimal/src/config/README.md");
pub(crate) const FORBIDDEN_LAYER_DIRS: &[&str] =
    &["ports", "adapters", "composition", "facade", "dto"];
pub(crate) const GOAL_COLLAB_READ_TIMEOUT: Duration = Duration::from_secs(120);
pub(crate) const GOAL_COLLAB_WRITE_TIMEOUT: Duration = Duration::from_secs(120);
pub(crate) const GOAL_MIN_INTERVAL_MS: u64 = GOAL_COLLAB_WRITE_TIMEOUT.as_secs() * 1000;

pub(crate) const CLI_USAGE: &str = "Usage: appsdk <command> [project] [options]\n\nProject-scoped commands default to the current working directory. An explicit project path remains optional.\nLegacy managed-child compatibility only; do not use for new production work: appsdk subworker <start|list|status|snapshot|send|close> ...";

use crate::{operators, skeleton};
use pipeline_runtime::catalog::{checked, Operation};

pub(crate) type Args = std::iter::Peekable<std::vec::IntoIter<String>>;
pub(crate) type Route = Operation<Args, ()>;

macro_rules! op {
    ($name:literal, $aliases:expr, $object:literal, $via:expr, $usage:literal, $chip:expr) => {
        Operation {
            command: $name,
            aliases: $aliases,
            object: $object,
            via: $via,
            delegate_help: false,
            usage: concat!("Usage: appsdk ", $usage),
            chip: $chip,
        }
    };
}
macro_rules! forwarded {
    ($name:literal, $aliases:expr, $prefix:expr) => {
        Operation {
            delegate_help: true,
            ..op!($name, $aliases, "Collab", None, $name, |args| {
                skeleton::forward($prefix, args)
            })
        }
    };
}

const fn project(relation: &'static str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(("Project", relation, "forward"))
}

// The selected row contains the executable. Aliases never re-enter dispatch.
pub(crate) const COMMANDS: &[Route] = checked(&[
    op!("version", &[], "Distribution", None, "version", |_| println!("appsdk {SDK_VERSION} (rust)")),
    op!("verify", &[], "Project", None, "verify [project]", |mut a| operators::verify::verify_cli(&mut a)),
    op!("requirements", &[], "Requirement", Some(("Project","owns","downward")),
        "requirements <show|history|verify> [project]\n       appsdk requirements apply [project] --input <json>",
        |mut a| operators::requirements::requirements_cli(&mut a)),
    op!("memory", &["project-memory"], "Memory", project("records"),
        "memory <entry|query|get|review|promote|index|export|compact|verify> [project]",
        |mut a| operators::memory::run(&mut a)),
    op!("bug", &[], "Bug", project("tracks"), "bug <intake|new|list|show|comment|close|webui> [options]",
        |mut a| operators::bug::bug_cli(&mut a)),
    op!("setup-deps", &[], "Dependency", project("uses"), "setup-deps [--check]",
        |mut a| operators::bug::setup_deps(a.peek().is_some_and(|s|s=="--check"))),
    op!("goal", &[], "Goal", project("tracks"), "goal <apply|subscribe|list|status|cancel|edit|update|prompt> [options]", skeleton::goal),
    op!("longhorizon", &["long-horizon"], "LongHorizon", project("tracks"), "longhorizon [project] [options]", skeleton::longhorizon),
    op!("task", &[], "Task", Some(("Collab","manages","forward")), "task <block|register|relocate|update|wait|deliver|close|status> [options]", skeleton::task),
    op!("init", &["new"], "Project", None, "init [workspace] [--project-root <relative-path>]", skeleton::init),
    op!("communication", &["comm"], "Communication", project("records"), "communication <command> [options]",
        |args| operators::communication::run_cli(args.collect()).unwrap_or_else(|err|skeleton::fail(err.to_string()))),
    op!("dagpipe", &[], "Graph", Some(("Distribution","exposes","forward")),
        "dagpipe <inspect|validate|validate-notifications>", |mut a| operators::dagpipe::run_cli(&mut a)),
    forwarded!("subagent", &["subworker"], Some("subagent")),
    forwarded!("config", &[], Some("config")),
    forwarded!("collab", &[], None),
]);
