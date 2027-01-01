pub(crate) mod ontology;

pub(crate) const SDK_VERSION: &str = env!("APPSDK_VERSION");
pub(crate) const PROJECT_AGENTS_TEMPLATE: &str =
    include_str!(concat!(env!("OUT_DIR"), "/assets/templates/minimal/AGENTS.md"));
pub(crate) const TEMPLATE_SKELETON_README: &str = include_str!(concat!(
    env!("OUT_DIR"),
    "/assets/templates/minimal/src/skeleton/README.md"
));
pub(crate) const TEMPLATE_OPERATORS_README: &str = include_str!(concat!(
    env!("OUT_DIR"),
    "/assets/templates/minimal/src/operators/README.md"
));
pub(crate) const TEMPLATE_CONFIG_README: &str = include_str!(concat!(
    env!("OUT_DIR"),
    "/assets/templates/minimal/src/config/README.md"
));
pub(crate) const FORBIDDEN_LAYER_DIRS: &[&str] =
    &["ports", "adapters", "composition", "facade", "dto"];

pub(crate) const CLI_USAGE: &str = "Usage: appsdk <command> [project] [options]\n\nProject-scoped commands default to the current working directory. An explicit project path remains optional.";

use crate::{operators, skeleton};
use pipeline_runtime::catalog::{checked, Operation};

pub(crate) type Args = std::iter::Peekable<std::vec::IntoIter<String>>;
pub(crate) type Route = Operation<Args, ()>;

macro_rules! op {
    ($name:literal, $aliases:expr, $object:literal, $via:expr, $usage:literal, $chip:expr) => {
        Operation::new(
            $name,
            $aliases,
            $object,
            $via,
            concat!("Usage: appsdk ", $usage),
            $chip,
        )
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
    op!("init", &["new"], "Project", None, "init [workspace] [--project-root <relative-path>]", skeleton::init),
    op!("dagpipe", &[], "Graph", Some(("Distribution","exposes","forward")),
        "dagpipe <inspect|operators|validate>", |mut a| operators::dagpipe::run_cli(&mut a)),
    op!("catalog", &[], "Catalog", project("indexes"),
        "catalog search <query> [--project <dir>] [--json]\n       appsdk catalog baseline [project] [--write] [--json]",
        |mut a| operators::catalog::catalog_cli(&mut a)),
]);
