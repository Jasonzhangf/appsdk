pub(crate) mod command_invocation;
pub(crate) mod global_registry;
pub(crate) mod platform;
pub(crate) mod primitives;
pub(crate) mod project;
pub(crate) mod registry;

use crate::config::CLI_USAGE;
use crate::operators;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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

pub(crate) fn assert_no_symlink_components(root: &Path, target: &Path, label: &str) {
    check_no_symlink_components(root, target, label).unwrap_or_else(|error| fail(error));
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

pub(crate) fn read_project(root: &Path) -> Value {
    project::read_project_config(root)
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
use pipeline_runtime::catalog::{BoundOperation, Catalog};
use pipeline_runtime::ontology::{gate, Chip, CompiledChain, Effect, FixedChips};
use std::ops::ControlFlow::{self, Break, Continue};

pub(crate) enum Invocation {
    Input(Vec<String>),
    Help(&'static str),
    Bound(BoundOperation<'static, Args, ()>, Args),
}
type Outcome = Result<ControlFlow<(), Invocation>, String>;

pub(crate) fn catalog() -> Result<&'static Catalog<'static, Args, ()>, &'static str> {
    static ROUTES: std::sync::OnceLock<Result<Catalog<'static, Args, ()>, &'static str>> =
        std::sync::OnceLock::new();
    ROUTES
        .get_or_init(|| Catalog::bind(COMMANDS, crate::config::ontology::model()?))
        .as_ref()
        .map_err(|e| *e)
}

fn resolve(_: &(), state: Invocation) -> Outcome {
    let Invocation::Input(argv) = state else {
        return Err("CLI_INPUT_REQUIRED".into());
    };
    let mut args = argv.into_iter().peekable();
    let key = args.next().unwrap_or_default();
    let row = catalog()?.resolve(&key);
    let help = key.is_empty()
        || is_help(&key)
        || (args.len() == 1
            && args.peek().is_some_and(|s| is_help(s))
            && !row.is_some_and(|r| r.delegates_help()));
    gate::select(
        help,
        row,
        |row| {
            Ok(Continue(Invocation::Help(
                row.map_or(CLI_USAGE, |r| r.usage()),
            )))
        },
        |row| Ok(Continue(Invocation::Bound(row.ok_or(CLI_USAGE)?, args))),
    )
}

fn invoke(_: &(), state: Invocation) -> Outcome {
    if let Invocation::Help(usage) = state {
        println!("{usage}\n\nNo project-root environment variable is required.");
        return Ok(Break(()));
    }
    let Invocation::Bound(row, args) = state else {
        return Err("CLI_BINDING_REQUIRED".into());
    };
    command_invocation::begin(row.command());
    row.invoke(args);
    command_invocation::finish(None);
    Ok(Break(()))
}

pub(crate) fn pipeline() -> CompiledChain<(), Invocation, (), 2> {
    static PLAN: FixedChips<2> = FixedChips::new();
    PLAN.bind_chips::<(), Invocation, ()>(
        "appsdk.dispatch",
        "argv",
        "result",
        [
            Chip::new("resolve", "argv", "bound", Effect::Pure, resolve),
            Chip::new("invoke", "bound", "result", Effect::External, invoke),
        ],
    )
    .unwrap_or_else(|e| fail(e.to_string()))
}

pub(crate) fn dispatch(argv: Vec<String>) {
    let pipeline = pipeline();
    let result = pipeline.run(&(), Invocation::Input(argv));
    result.unwrap_or_else(|e| fail(e))
}

pub(crate) fn forward(prefix: Option<&str>, args: Args) {
    let status = Command::new("collab")
        .args(prefix)
        .args(args)
        .status()
        .unwrap_or_else(|e| fail(format!("COLLAB_UNAVAILABLE:{e}")));
    std::process::exit(status.code().unwrap_or(1))
}

pub(crate) fn goal(mut args: Args) {
    let root = if args
        .peek()
        .is_some_and(|s| !s.starts_with('-') && !operators::goal::goal_key(s))
    {
        PathBuf::from(args.next().unwrap())
    } else {
        PathBuf::from(".")
    };
    command_invocation::project(&root);
    operators::goal::handle_goal_command(&root, args)
}
pub(crate) fn task(mut args: Args) {
    let root = if args.peek().is_some_and(|s| {
        !s.starts_with('-')
            && !matches!(
                s.as_str(),
                "block"
                    | "register"
                    | "relocate"
                    | "update"
                    | "wait"
                    | "deliver"
                    | "close"
                    | "status"
                    | "help"
            )
    }) {
        PathBuf::from(args.next().unwrap())
    } else {
        PathBuf::from(".")
    };
    command_invocation::project(&root);
    operators::goal::handle_task_command(&root, args)
}
pub(crate) fn longhorizon(mut args: Args) {
    let root = if args
        .peek()
        .is_some_and(|s| !s.starts_with('-') && Path::new(s).is_dir())
    {
        PathBuf::from(args.next().unwrap())
    } else {
        PathBuf::from(".")
    };
    command_invocation::project(&root);
    operators::goal::handle_longhorizon_command(&root, args)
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
