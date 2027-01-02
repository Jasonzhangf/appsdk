pub(crate) mod cargo_meta;
pub(crate) mod command_invocation;
pub(crate) mod git;
pub(crate) mod platform;
pub(crate) mod primitives;
pub(crate) mod project;

use crate::config::CLI_USAGE;
use crate::operators;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn fail(message: impl AsRef<str>) -> ! {
    command_invocation::finish(Some(message.as_ref()));
    eprintln!("{}", message.as_ref());
    std::process::exit(1);
}

pub(crate) fn assert_project_root_safe(root: &Path) {
    if !root.exists() {
        fail(format!("PROJECT_ROOT_MISSING:{}", root.display()));
    }
}

pub(crate) fn check_no_symlink_components(
    root: &Path,
    target: &Path,
    label: &str,
) -> Result<(), String> {
    if let Ok(rel) = target.strip_prefix(root) {
        let mut cur = root.to_path_buf();
        for comp in rel.components() {
            cur.push(comp);
            if let Ok(meta) = fs::symlink_metadata(&cur) {
                if meta.file_type().is_symlink() {
                    return Err(format!("SYMLINK_FORBIDDEN:{label}:{}", cur.display()));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn atomic_write_json(path: &Path, value: &Value, _err_code: &str) {
    project::write_json(path, value);
}

pub(crate) fn resolve_input_path(root: &Path, raw: &str) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        root.join(p)
    }
}

pub(crate) fn project_root_or_cwd<I>(args: &mut std::iter::Peekable<I>) -> PathBuf
where
    I: Iterator<Item = String>,
{
    if args.peek().is_some_and(|value| value.starts_with('-')) {
        PathBuf::from(".")
    } else {
        PathBuf::from(args.next().unwrap_or_else(|| ".".into()))
    }
}

fn is_help(value: &str) -> bool {
    matches!(value, "help" | "--help" | "-h")
}

use crate::config::{Args, COMMANDS};
use pipeline_runtime::catalog::{bind_command, BoundOperation, Catalog};
use pipeline_runtime::ontology::{gate, Chip, CompositeChip, Effect, StaticChain};

enum ResolvedCommand {
    Help(&'static str),
    Bound(BoundOperation<'static, Args, ()>, Args),
}

pub(crate) struct DispatchPolicy {
    routes: &'static Catalog<'static, Args, ()>,
    usage: &'static str,
}

#[allow(dead_code)]
struct DispatchPermissionRule {
    actor: &'static str,
    channel: &'static str,
    target: &'static str,
    effect: &'static str,
}

// @table:permissions module=appsdk_dispatch
#[allow(dead_code)]
const DISPATCH_PERMISSIONS: &[DispatchPermissionRule] = &[DispatchPermissionRule {
    actor: "user",
    channel: "cli",
    target: "appsdk.dispatch",
    effect: "allow",
}];

pub(crate) fn catalog() -> Result<&'static Catalog<'static, Args, ()>, &'static str> {
    static ROUTES: std::sync::OnceLock<Result<Catalog<'static, Args, ()>, &'static str>> =
        std::sync::OnceLock::new();
    ROUTES
        .get_or_init(|| Catalog::bind(COMMANDS, crate::config::ontology::model()?))
        .as_ref()
        .map_err(|e| *e)
}

fn resolve(policy: &DispatchPolicy, argv: Vec<String>) -> Result<ResolvedCommand, String> {
    let routes = policy.routes;
    let (key, row, mut args) = bind_command(argv.into_iter().peekable(), |key| routes.resolve(key));
    let help = key
        .as_deref()
        .is_none_or(|key| key.is_empty() || is_help(key))
        || (args.len() == 1
            && args.peek().is_some_and(|s| is_help(s))
            && !row.is_some_and(|r| r.delegates_help()));
    gate::select(
        help,
        row,
        |row| {
            Ok(ResolvedCommand::Help(
                row.map_or(policy.usage, |r| r.usage()),
            ))
        },
        |row| Ok(ResolvedCommand::Bound(row.ok_or(policy.usage)?, args)),
    )
}

fn invoke(_: &DispatchPolicy, command: ResolvedCommand) -> Result<(), String> {
    match command {
        ResolvedCommand::Help(usage) => {
            println!("{usage}\n\nNo project-root environment variable is required.")
        }
        ResolvedCommand::Bound(row, args) => {
            command_invocation::begin(row.command());
            row.invoke(args);
            command_invocation::finish(None);
        }
    }
    Ok(())
}

#[appsdk_chip_compiler::compile_chips(typed)]
pub(crate) fn pipeline() -> impl CompositeChip<DispatchPolicy, Vec<String>, ()> {
    StaticChain::bind_chips(
        "appsdk.dispatch",
        "argv",
        "result",
        [
            Chip::new("resolve", "argv", "bound", Effect::Pure, resolve),
            Chip::new("invoke", "bound", "result", Effect::External, invoke),
        ],
    )
}

fn dispatch_policy() -> Result<DispatchPolicy, &'static str> {
    let routes = catalog()?;
    Ok(DispatchPolicy {
        routes,
        usage: CLI_USAGE,
    })
}

pub(crate) fn resolve_multicall_argv(raw_args: Vec<String>) -> Vec<String> {
    let mut iter = raw_args.into_iter();
    let argv0 = iter.next().unwrap_or_default();
    let stem = Path::new(&argv0)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let prefix: &[&str] = table_engine::lookup_value_or(crate::config::MULTICALL_ARGV0, stem, &[]);
    prefix
        .iter()
        .copied()
        .map(str::to_owned)
        .chain(iter)
        .collect()
}

pub(crate) fn dispatch_domain_subcommand(
    (from, relation, object): (&'static str, &'static str, &'static str),
    actions: &[(&'static str, fn(&[String]) -> Result<(), String>)],
    usage: &str,
    args: &[String],
) -> Result<(), String> {
    let sub = args.first().ok_or_else(|| usage.to_string())?;
    let action = crate::config::ontology::resolve_domain_action(
        from,
        relation,
        object,
        actions,
        sub.as_str(),
    )
    .map_err(str::to_owned)?
    .ok_or_else(|| usage.to_string())?;
    action(&args[1..])
}

pub(crate) fn dispatch(argv: Vec<String>) {
    let policy = dispatch_policy().unwrap_or_else(|e| fail(e));
    let pipeline = pipeline();
    let result = pipeline.run(&policy, argv);
    result.unwrap_or_else(|e| fail(e))
}

pub(crate) fn init(mut args: Args) {
    let workspace = project_root_or_cwd(&mut args);
    let mut target = workspace.clone();
    while let Some(option) = args.next() {
        match option.as_str() {
            "--project-root" => {
                target = workspace.join(args.next().unwrap_or_else(|| {
                    fail("USAGE: appsdk init [workspace] [--project-root <relative-path>]")
                }))
            }
            "--fresh" | "--discard-legacy" => {}
            _ => fail("USAGE: appsdk init [workspace] [--project-root <relative-path>]"),
        }
    }
    command_invocation::project(&target);
    operators::init::init_project(&target);
}
