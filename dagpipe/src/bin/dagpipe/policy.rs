// @chip:circuit-pure
//! Pure CLI command dispatch table, manifest parsing, and path policies.

use pipeline_runtime::{cmp, logic, mux};
use std::path::{Path, PathBuf};

pub const PACKAGED_SKILL: &str = include_str!("../../../.agents/skills/dagpipe-runtime/SKILL.md");
pub const INSTALLED_FILES: &str = ".installed-files";
pub const INSTALLED_TREE: &str = ".installed-tree";
pub const VENDOR_TABLE_ENGINE_REL: &str = "vendor/table-engine";

pub const MODULES_LIST: &str = "\
graph.inspect\tinspect DAG topology and operator bindings
graph.validate\tvalidate external DAG with one input and output (SESE)
skill.install\tinstall the packaged project-usage skill";

pub const HELP_TEXT: &str = "\
DAGpipe framework governance CLI

Usage:
  dagpipe modules list
  dagpipe graph validate <graph.json>
  dagpipe graph inspect <graph.json>
  dagpipe install --source <checkout>
  dagpipe sdk path
  dagpipe skill install
  dagpipe --version

The CLI validates one external object flow per SESE Graph and inspects
operator bindings. Validate each project source as a separate Graph.
Project module internals need not themselves be DAGs.
Projects compile and execute their registered Operators through the Rust SDK.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandId {
    Version,
    Help,
    ModulesList,
    GraphValidate,
    GraphInspect,
    InstallSource,
    SkillInstall,
    SdkPath,
}

#[derive(Debug, Clone, Copy)]
pub struct CommandSpec {
    pub id: CommandId,
    pub prefix: &'static [&'static str],
    pub arity: usize,
}

/// @table:commands
/// Static dispatch table mapping exact CLI prefix and argument arity to command identity.
pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: CommandId::Version,
        prefix: &["--version"],
        arity: 1,
    },
    CommandSpec {
        id: CommandId::Version,
        prefix: &["-V"],
        arity: 1,
    },
    CommandSpec {
        id: CommandId::Help,
        prefix: &["--help"],
        arity: 1,
    },
    CommandSpec {
        id: CommandId::Help,
        prefix: &["-h"],
        arity: 1,
    },
    CommandSpec {
        id: CommandId::ModulesList,
        prefix: &["modules", "list"],
        arity: 2,
    },
    CommandSpec {
        id: CommandId::GraphValidate,
        prefix: &["graph", "validate"],
        arity: 3,
    },
    CommandSpec {
        id: CommandId::GraphInspect,
        prefix: &["graph", "inspect"],
        arity: 3,
    },
    CommandSpec {
        id: CommandId::InstallSource,
        prefix: &["install", "--source"],
        arity: 3,
    },
    CommandSpec {
        id: CommandId::SkillInstall,
        prefix: &["skill", "install"],
        arity: 2,
    },
    CommandSpec {
        id: CommandId::SdkPath,
        prefix: &["sdk", "path"],
        arity: 2,
    },
];

/// @table:decisions
/// Allowed upstream repository URLs for owned DAGpipe manifests.
pub const OWNED_REPOS: &[&str] = &[
    "https://github.com/Jasonzhangf/DAGpipe",
    "https://github.com/Jasonzhangf/appsdk",
];

pub fn resolve_command(args: &[&str]) -> Option<CommandId> {
    table_engine::find_rule(COMMANDS, |spec| {
        logic::and(
            cmp::eq(args.len(), spec.arity),
            args.starts_with(spec.prefix),
        )
    })
    .ok()
    .flatten()
    .map(|spec| spec.id)
}

pub fn is_owned_repo(repo: Option<&str>) -> bool {
    repo.is_some_and(|url| OWNED_REPOS.contains(&url))
}

pub fn sdk_target_for(home: &Path, local_appdata: Option<&Path>, windows: bool) -> PathBuf {
    let win_root = local_appdata
        .map(Path::to_path_buf)
        .unwrap_or_else(|| home.join("AppData").join("Local"))
        .join("dagpipe")
        .join("sdk");
    let unix_root = home
        .join(".local")
        .join("share")
        .join("dagpipe")
        .join("sdk");
    mux::mux2_lazy(windows, (win_root, unix_root), |(w, _)| w, |(_, u)| u)
}

pub fn skill_target_for(home: &Path) -> PathBuf {
    home.join(".agents")
        .join("skills")
        .join("dagpipe-runtime")
        .join("SKILL.md")
}

pub fn render_cargo_path(path: &Path, windows: bool) -> String {
    let rendered = path.display().to_string();
    mux::mux2_lazy(windows, rendered, |s| s.replace('\\', "/"), |s| s)
}

pub fn package_field<'a>(manifest: &'a str, field: &str) -> Option<&'a str> {
    manifest
        .lines()
        .fold((false, None), |(in_package, found), raw_line| {
            let line = raw_line.trim();
            let is_header = line.starts_with('[');
            let next_in_pkg = mux::mux2(is_header, cmp::eq(line, "[package]"), in_package);
            let candidate = logic::and3(found.is_none(), logic::not(is_header), in_package)
                .then(|| {
                    let (key, value) = line.split_once('=')?;
                    cmp::eq(key.trim(), field).then(|| {
                        let stripped = value.split('#').next()?.trim();
                        stripped.strip_prefix('"')?.strip_suffix('"')
                    })?
                })
                .flatten();
            (next_in_pkg, found.or(candidate))
        })
        .1
}

/// Rewrite workspace-relative `path = "../table-engine"` dependency in the staged SDK manifest
/// so standalone Cargo consumers resolve the bundled `vendor/table-engine` copy.
pub fn rewrite_table_engine_manifest(manifest: &str) -> String {
    manifest.replace(
        "path = \"../table-engine\"",
        "path = \"vendor/table-engine\"",
    )
}

pub fn is_manifest_path(path: &Path) -> bool {
    logic::or(
        cmp::eq(path, Path::new(INSTALLED_FILES)),
        cmp::eq(path, Path::new(INSTALLED_TREE)),
    )
}

pub fn logical_path(path: &Path) -> String {
    mux::mux2_lazy(
        cmp::eq(path, Path::new(".")),
        path,
        |_| ".".to_owned(),
        |p| format!("./{}", p.to_string_lossy().replace('\\', "/")),
    )
}

pub fn manifest_lines(contents: &str) -> Vec<&str> {
    contents
        .lines()
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect()
}
