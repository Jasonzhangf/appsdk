use crate::config::{
    PROJECT_AGENTS_TEMPLATE, TEMPLATE_CONFIG_README, TEMPLATE_OPERATORS_README,
    TEMPLATE_SKELETON_README,
};
use crate::skeleton::{fail, project};
use pipeline_runtime::ontology::{Chip, Effect, StaticChain};
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::ops::ControlFlow::{self, Break, Continue};
use std::path::{Path, PathBuf};

struct TestEntry {
    fact: &'static str,
    op: &'static str,
    available: Option<fn(&Path) -> bool>,
}

// @table:decisions object=ProjectTestEntry module=init
const TEST_ENTRIES: &[TestEntry] = &[
    TestEntry {
        fact: "Cargo.toml",
        op: "cargo test",
        available: None,
    },
    TestEntry {
        fact: "package.json",
        op: "npm test",
        available: Some(has_npm_test_script),
    },
];

#[allow(dead_code)]
struct InitPermissionRule {
    actor: &'static str,
    channel: &'static str,
    target: &'static str,
    effect: &'static str,
}

// @table:permissions module=init
#[allow(dead_code)]
const INIT_PERMISSIONS: &[InitPermissionRule] = &[InitPermissionRule {
    actor: "user",
    channel: "cli",
    target: "init",
    effect: "allow",
}];

fn has_npm_test_script(manifest: &Path) -> bool {
    let raw = fs::read_to_string(manifest).unwrap_or_else(|error| fail(error.to_string()));
    let package: Value = serde_json::from_str(&raw)
        .unwrap_or_else(|error| fail(format!("PROJECT_PACKAGE_PARSE_FAILED: {error}")));
    package["scripts"]["test"]
        .as_str()
        .is_some_and(|command| !command.trim().is_empty())
}

const LAYOUT: [(&str, &str); 3] = [
    ("src/skeleton", TEMPLATE_SKELETON_README),
    ("src/operators", TEMPLATE_OPERATORS_README),
    ("src/config", TEMPLATE_CONFIG_README),
];

fn default_config(root: &Path) -> Result<Value, String> {
    let command = match table_engine::decide(
        TEST_ENTRIES,
        table_engine::Mode::Ordered,
        |entry| {
            let manifest = root.join(entry.fact);
            manifest.is_file() && entry.available.is_none_or(|check| check(&manifest))
        },
        |entry| Ok(entry.op),
    ) {
        Ok(mut selected) => selected.pop(),
        Err("TABLE_NO_MATCH") => None,
        Err(error) => return Err(error.into()),
    };
    let mut config = json!({
        "project_id": root.file_name().and_then(|name| name.to_str()).filter(|name| !name.is_empty()).unwrap_or("app"),
        "blackbox_test_command": command,
    });
    for (key, (dir, _)) in project::DIRECTORY_KEYS.into_iter().zip(LAYOUT) {
        config[key] = json!(dir);
    }
    Ok(config)
}

struct Init<'a> {
    root: &'a Path,
    config: PathBuf,
}

enum State {
    Request,
    Prepared {
        config: Value,
        existing: bool,
    },
    Checked {
        files: Vec<(PathBuf, String)>,
        status: &'static str,
    },
    Written(&'static str),
}

type Outcome = Result<ControlFlow<Value, State>, String>;
const INVALID_ORDER: &str = "INIT_INVALID_STEP_ORDER";

pub(crate) fn init_project(root: &Path) {
    let receipt = run(root).unwrap_or_else(|error| fail(error));
    println!("{receipt}");
}

pub(super) fn graph() -> pipeline_runtime::ontology::Inspection {
    pipeline().inspect()
}
#[appsdk_chip_compiler::compile_chips]
fn pipeline<'a>() -> StaticChain<Init<'a>, State, Value, 4> {
    StaticChain::bind_chips(
        "init",
        "request",
        "receipt",
        [
            Chip::new("prepare", "request", "prepared", Effect::Read, prepare),
            Chip::new("validate", "prepared", "checked", Effect::Read, validate),
            Chip::new(
                "write_files",
                "checked",
                "written",
                Effect::Write,
                write_files,
            ),
            Chip::new(
                "produce_receipt",
                "written",
                "receipt",
                Effect::Pure,
                produce_receipt,
            ),
        ],
    )
}
fn run(root: &Path) -> Result<Value, String> {
    crate::config::ontology::bound_relation("Distribution", "bootstraps", "Project", "forward")
        .and_then(|rel| rel.check_count(1))
        .map_err(str::to_owned)?;
    let pipeline = pipeline();
    let context = Init {
        root,
        config: project::project_config_path(root),
    };
    pipeline.run(&context, State::Request)
}

fn check_ancestors_dir(path: &Path) -> Result<(), String> {
    // A dangling directory link also makes a child look absent.
    for parent in path.ancestors().skip(1) {
        match parent.symlink_metadata() {
            Ok(_) if parent.is_dir() => break,
            Ok(_) => return Err(format!("INIT_EXPECTED_DIRECTORY: {}", parent.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{}: {e}", parent.display())),
        }
    }
    Ok(())
}

fn missing(path: &Path) -> Result<bool, String> {
    match path.symlink_metadata() {
        Ok(_) if path.is_file() => Ok(false),
        Ok(_) => Err(format!("INIT_EXPECTED_FILE: {}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            check_ancestors_dir(path)?;
            Ok(true)
        }
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

fn prepare(ctx: &Init, state: State) -> Outcome {
    let State::Request = state else {
        return Err(INVALID_ORDER.into());
    };
    let existing = !missing(&ctx.config)?;
    let config = if existing {
        project::try_read_project_config(ctx.root)?
    } else {
        default_config(ctx.root)?
    };
    Ok(Continue(State::Prepared { config, existing }))
}

fn validate(ctx: &Init, state: State) -> Outcome {
    let State::Prepared { config, existing } = state else {
        return Err(INVALID_ORDER.into());
    };
    let status = project::blackbox_test_status(&config)?;
    let mut files = Vec::new();
    if !existing {
        let body = serde_json::to_string_pretty(&config).map_err(|error| error.to_string())?;
        files.push((ctx.config.clone(), format!("{body}\n")));
    }
    let templates = std::iter::once((ctx.root.join("AGENTS.md"), PROJECT_AGENTS_TEMPLATE))
        .chain(LAYOUT.map(|(dir, body)| (ctx.root.join(dir).join("README.md"), body)));
    for (path, body) in templates {
        if missing(&path)? {
            files.push((path, body.to_owned()));
        }
    }
    Ok(Continue(State::Checked { files, status }))
}

fn write_files(_: &Init, state: State) -> Outcome {
    let State::Checked { files, status } = state else {
        return Err(INVALID_ORDER.into());
    };
    for (path, body) in files {
        fs::create_dir_all(path.parent().expect("project file has a parent"))
            .and_then(|_| fs::File::create_new(&path))
            .and_then(|mut file| file.write_all(body.as_bytes()))
            .map_err(|error| format!("{}: {error}", path.display()))?;
    }
    Ok(Continue(State::Written(status)))
}

fn produce_receipt(ctx: &Init, state: State) -> Outcome {
    let State::Written(status) = state else {
        return Err(INVALID_ORDER.into());
    };
    Ok(Break(json!({
        "status": "initialized",
        "project_root": ctx.root,
        "config": ctx.config,
        "blackbox_test_status": status,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_layout_conflict_leaves_project_untouched() {
        let root =
            std::env::temp_dir().join(format!("appsdk-init-conflict-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        struct Project(PathBuf);
        impl Drop for Project {
            fn drop(&mut self) {
                fs::remove_dir_all(&self.0).unwrap();
            }
        }
        let _cleanup = Project(root.clone());
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/config"), "keep").unwrap();
        let outcome = run(&root);
        assert!(outcome.is_err());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        assert_eq!(fs::read_dir(root.join("src")).unwrap().count(), 1);
        assert_eq!(fs::read_to_string(root.join("src/config")).unwrap(), "keep");
    }
}
