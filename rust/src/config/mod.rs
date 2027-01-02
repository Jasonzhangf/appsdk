pub(crate) mod ontology;

pub(crate) const SDK_VERSION: &str = env!("APPSDK_VERSION");
pub(crate) const PROJECT_AGENTS_TEMPLATE: &str = include_str!(concat!(
    env!("OUT_DIR"),
    "/assets/templates/minimal/AGENTS.md"
));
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
const fn dist(relation: &'static str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(("Distribution", relation, "forward"))
}

// @table:protocols id=appsdk.multicall_argv0 module=appsdk_dispatch
pub(crate) const MULTICALL_ARGV0: &[(&str, &[&str])] = &[
    ("chip-netlist", &["netlist"]),
    ("chip-change-gate", &["gate"]),
    ("wt-new", &["wt", "new"]),
    ("wt-ship", &["wt", "ship"]),
    ("wt-clean", &["wt", "clean"]),
    ("project-memory", &["memory"]),
    ("table-tool", &["table"]),
];

// The selected row contains the executable. Aliases never re-enter dispatch.
pub(crate) const COMMANDS: &[Route] = checked(&[
    op!("version", &[], "Distribution", None, "version", |_| println!("appsdk {SDK_VERSION} (rust)")),
    op!("verify", &[], "Project", dist("verifies"), "verify [project]", |mut a| operators::verify::verify_cli(&mut a)),
    op!("requirements", &[], "Requirement", Some(("Project","owns","downward")),
        "requirements <show|history|verify> [project]\n       appsdk requirements apply [project] --input <json>",
        |mut a| operators::requirements::requirements_cli(&mut a)),
    op!("memory", &["project-memory"], "Memory", project("records"),
        "memory <entry|query|get|review|promote|index|export|compact|verify> [project]",
        |mut a| operators::memory::run(&mut a)),
    op!("init", &["new"], "Project", dist("bootstraps"), "init [workspace] [--project-root <relative-path>]", skeleton::init),
    op!("dagpipe", &[], "Graph", Some(("Distribution","exposes","forward")),
        "dagpipe <inspect|operators|validate>", |mut a| operators::dagpipe::run_cli(&mut a)),
    op!("catalog", &[], "Catalog", project("indexes"),
        "catalog search <query> [--project <dir>] [--json]\n       appsdk catalog baseline [project] [--write] [--json]\n       appsdk catalog chip [graph] [step]\n       appsdk catalog operator [category] [name] [--search <kw>]",
        |mut a| operators::catalog::catalog_cli(&mut a)),
    op!("netlist", &[], "Netlist", project("audits_netlist"),
        "netlist <build|audit|table|render> [options]",
        |mut a| match operators::netlist::netlist_cli(&mut a) {
            Ok(0) => {},
            Ok(code) => std::process::exit(code),
            Err(err) => skeleton::fail(err),
        }),
    op!("gate", &[], "Gate", project("enforces_gate"),
        "gate <check|verify|record-repro|bind-bug|verify-fix|record-split|verify-split|pre-commit|install-hook> [options]",
        |mut a| match operators::gate::gate_cli(&mut a) {
            Ok(0) => {},
            Ok(code) => std::process::exit(code),
            Err(err) => skeleton::fail(err),
        }),
    op!("table", &[], "Table", project("governs_tables"),
        "table <check-standard|extract|audit|status|context|query|dag|init|discover|stamp> [options]",
        |mut a| match operators::table::table_cli(&mut a) {
            Ok(0) => {},
            Ok(code) => std::process::exit(code),
            Err(err) => skeleton::fail(err),
        }),
    op!("wt", &[], "Worktree", project("isolates_worktree"),
        "wt <new|ship|clean|check-limit> [options]",
        |mut a| operators::wt::wt_cli(&mut a)),
    op!("ci", &[], "Ci", project("verifies_ci"),
        "ci <check-governance-tables|verify-scope|log-decision> [options]",
        |mut a| operators::ci::ci_cli(&mut a)),
    op!("seal", &[], "Seal", dist("seals"),
        "seal <verify|build> [options]",
        |mut a| operators::seal::seal_cli(&mut a)),
    op!("install-assets", &[], "Install", dist("installs"),
        "install-assets [--source <dir>] [--prefix <dir>] [--bin-dir <dir>] [--skills-dir <dir>] [--chips-dir <dir>]",
        |mut a| operators::install::install_cli(&mut a)),
]);
