pub(crate) mod command_invocation;
pub(crate) mod global_registry;
pub(crate) mod platform;
pub(crate) mod primitives;
pub(crate) mod project;
pub(crate) mod registry;

use crate::config::{cli_help_for, CLI_USAGE, COLLAB_FORWARD_COMMANDS, SDK_VERSION};
use crate::operators;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) fn fail(message: impl AsRef<str>) -> ! {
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

fn print_cli_help(command: Option<&str>) {
    let usage = cli_help_for(command);
    println!("{usage}\n\nNo project-root environment variable is required.");
}

/// Single-point CLI boundary parser and dispatcher.
pub(crate) fn dispatch(argv: Vec<String>) {
    // Collab owns configuration interpretation, coordination, and subworker runtime truth.
    // Forward argv/environment unchanged; do not create an AppSDK registry.
    if argv
        .first()
        .is_some_and(|arg| COLLAB_FORWARD_COMMANDS.contains(&arg.as_str()))
    {
        let collab_args = if argv[0] == "collab" {
            argv[1..].to_vec()
        } else if argv[0] == "subworker" {
            let mut args = vec!["subagent".to_owned()];
            args.extend(argv[1..].iter().cloned());
            args
        } else {
            argv.clone()
        };
        let status = Command::new("collab")
            .args(&collab_args)
            .status()
            .unwrap_or_else(|error| fail(format!("COLLAB_UNAVAILABLE:{error}")));
        std::process::exit(status.code().unwrap_or(1));
    }

    if argv.is_empty() || is_help(&argv[0]) {
        print_cli_help(None);
        return;
    }
    if argv.len() == 2 && is_help(&argv[1]) {
        print_cli_help(Some(&argv[0]));
        return;
    }

    let mut args = argv.into_iter().peekable();
    match args.next().as_deref() {
        Some("version") => println!("appsdk {SDK_VERSION} (rust)"),
        Some("verify") => operators::verify::verify_cli(&mut args),
        Some("requirements") => operators::requirements::requirements_cli(&mut args),
        Some("memory") | Some("project-memory") => operators::memory::run(&mut args),
        Some("bug") => operators::bug::bug_cli(&mut args),
        Some("setup-deps") => {
            let check_only = args.peek().is_some_and(|a| a == "--check");
            operators::bug::setup_deps(check_only);
        }
        Some("goal") => {
            let mut root = PathBuf::from(".");
            if let Some(first) = args.peek() {
                if !matches!(
                    first.as_str(),
                    "subscribe"
                        | "register"
                        | "apply"
                        | "list"
                        | "status"
                        | "cancel"
                        | "edit"
                        | "update"
                        | "prompt"
                        | "help"
                        | "--help"
                        | "-h"
                ) && !first.starts_with('-')
                {
                    root = PathBuf::from(args.next().unwrap());
                }
            }
            operators::goal::handle_goal_command(&root, args);
        }
        Some("longhorizon") | Some("long-horizon") => {
            let mut root = PathBuf::from(".");
            if let Some(first) = args.peek() {
                if !first.starts_with('-') && Path::new(first).is_dir() {
                    root = PathBuf::from(args.next().unwrap());
                }
            }
            operators::goal::handle_longhorizon_command(&root, args);
        }
        Some("task") => {
            let mut root = PathBuf::from(".");
            if let Some(first) = args.peek() {
                if !matches!(
                    first.as_str(),
                    "block"
                        | "register"
                        | "relocate"
                        | "update"
                        | "wait"
                        | "deliver"
                        | "close"
                        | "status"
                        | "help"
                        | "--help"
                        | "-h"
                ) && !first.starts_with('-')
                {
                    root = PathBuf::from(args.next().unwrap());
                }
            }
            operators::goal::handle_task_command(&root, args);
        }
        Some("new") | Some("init") => {
            let workspace = project_root_or_cwd(&mut args);
            let mut project_root = None;
            while let Some(option) = args.next() {
                match option.as_str() {
                    "--project-root" => {
                        let value = args.next().unwrap_or_else(|| {
                            fail("USAGE: appsdk init [workspace] [--project-root <relative-path>]")
                        });
                        project_root = Some(value);
                    }
                    "--fresh" | "--discard-legacy" => {}
                    _ => fail("USAGE: appsdk init [workspace] [--project-root <relative-path>]"),
                }
            }
            let target = match project_root {
                Some(rel) => workspace.join(rel),
                None => workspace,
            };
            operators::init::init_project(&target);
        }
        Some("communication") | Some("comm") => {
            if let Err(error) = operators::communication::run_cli(args.collect()) {
                fail(error.to_string());
            }
        }
        Some("dagpipe") => {
            operators::dagpipe::run_cli(&mut args);
        }
        _ => fail(CLI_USAGE),
    }
}
