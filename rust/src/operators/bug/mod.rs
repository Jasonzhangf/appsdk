mod intake;
mod tracker;

use crate::skeleton::fail;
use intake::bug_intake;
use pipeline_runtime::ontology::{Chip, Effect, FixedChips};
use serde_json::Value;
use std::env;
use std::fs;
use std::ops::ControlFlow::{self, Break, Continue};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::thread;
use std::time::Duration;
pub(crate) use tracker::locate_git_bug_binary;
use tracker::*;

type Args = std::iter::Peekable<std::vec::IntoIter<String>>;
type Action = fn(&Path, &Path, Args);
// "ls" is an alias only after an explicit project path.
const COMMANDS: &[(&str, bool, Action)] = &[
    ("intake", true, intake_command),
    ("new", true, new_bug),
    ("list", true, list),
    ("ls", false, list),
    ("show", true, show),
    ("comment", true, comment),
    ("close", true, close),
    ("webui", true, webui),
];
enum Bug {
    Args(Args),
    Parsed(PathBuf, String, Args),
    Bound(PathBuf, PathBuf, Action, Args),
}
type BugStep = Result<ControlFlow<(), Bug>, String>;
type BugActions = pipeline_runtime::ontology::Actions<&'static str, (bool, Action)>;
fn actions() -> Result<&'static BugActions, &'static str> {
    static ACTIONS: std::sync::OnceLock<Result<BugActions, &'static str>> =
        std::sync::OnceLock::new();
    ACTIONS
        .get_or_init(|| {
            let rows = COMMANDS
                .iter()
                .map(|&(key, implicit, handler)| (key, (implicit, handler)))
                .collect::<Vec<_>>();
            crate::config::ontology::model()?.actions("Bug", &rows)
        })
        .as_ref()
        .map_err(|e| *e)
}
fn parse(_: &(), state: Bug) -> BugStep {
    let Bug::Args(mut args) = state else {
        return Err("BUG_EXPECTED_ARGS".into());
    };
    let mut root = PathBuf::from(".");
    if let Some(first) = args.peek() {
        if !first.starts_with('-')
            && first != "help"
            && !actions()?
                .get(first.as_str())
                .is_some_and(|(implicit, _)| implicit)
        {
            root = PathBuf::from(args.next().unwrap());
        }
    }
    let sub = args
        .next()
        .ok_or("USAGE: appsdk bug <intake|new|list|show|comment|close|webui> [options]")?;
    Ok(Continue(Bug::Parsed(root, sub, args)))
}
fn bind(_: &(), state: Bug) -> BugStep {
    let Bug::Parsed(root, sub, args) = state else {
        return Err("BUG_EXPECTED_COMMAND".into());
    };
    crate::skeleton::command_invocation::project(&root);
    let binary = locate_git_bug_binary()?;
    let (_, action) = actions()?
        .get(sub.as_str())
        .ok_or_else(|| format!("UNKNOWN_BUG_SUBCOMMAND:{sub}"))?;
    Ok(Continue(Bug::Bound(root, binary, action, args)))
}
fn invoke(_: &(), state: Bug) -> BugStep {
    let Bug::Bound(root, binary, action, args) = state else {
        return Err("BUG_EXPECTED_BINDING".into());
    };
    action(&binary, &root, args);
    Ok(Break(()))
}
pub(crate) fn bug_cli(args: &mut Args) {
    pipeline()
        .run(&(), Bug::Args(args.clone()))
        .unwrap_or_else(|e| fail(e));
}
pub(super) fn graphs() -> [pipeline_runtime::ontology::Inspection; 2] {
    actions().unwrap_or_else(|e| fail(e));
    [pipeline().inspect(), setup_pipeline().inspect()]
}
fn pipeline() -> pipeline_runtime::ontology::CompiledChain<(), Bug, (), 3> {
    static PLAN: FixedChips<3> = FixedChips::new();
    PLAN.bind_chips(
        "bug",
        "args",
        "receipt",
        [
            Chip::new("parse", "args", "command", Effect::Pure, parse),
            Chip::new("bind", "command", "binding", Effect::Read, bind),
            Chip::new("invoke", "binding", "receipt", Effect::External, invoke),
        ],
    )
    .unwrap_or_else(|e| fail(e.to_string()))
}

type SetupAction = fn(PathBuf) -> Result<(), String>;
type Prepare = fn() -> Result<PathBuf, String>;
const SETUP: &[(bool, Prepare, SetupAction)] = &[
    (
        true,
        || locate_git_bug_binary().map_err(|e| format!("DEPENDENCY_CHECK_FAILED:{e}")),
        check_dependency,
    ),
    (
        false,
        || {
            env::var("HOME")
                .map(|h| PathBuf::from(h).join(".local/bin"))
                .map_err(|_| "HOME_NOT_SET".into())
        },
        install_dependency,
    ),
];
enum Setup {
    Request,
    Ready(PathBuf, SetupAction),
}
type SetupStep = Result<ControlFlow<(), Setup>, String>;
fn prepare(check: &bool, state: Setup) -> SetupStep {
    let Setup::Request = state else {
        return Err("SETUP_EXPECTED_REQUEST".into());
    };
    let (_, prepare, action) =
        table_engine::find_rule(SETUP, |r| r.0 == *check)?.ok_or("SETUP_UNKNOWN_MODE")?;
    Ok(Continue(Setup::Ready(prepare()?, *action)))
}
fn apply(_: &bool, state: Setup) -> SetupStep {
    let Setup::Ready(path, action) = state else {
        return Err("SETUP_EXPECTED_BINDING".into());
    };
    action(path)?;
    Ok(Break(()))
}
pub(crate) fn setup_deps(check_only: bool) {
    setup_pipeline()
        .run(&check_only, Setup::Request)
        .unwrap_or_else(|e| fail(e));
}
fn setup_pipeline() -> pipeline_runtime::ontology::CompiledChain<bool, Setup, (), 2> {
    static PLAN: FixedChips<2> = FixedChips::new();
    PLAN.bind_chips(
        "setup_deps",
        "request",
        "receipt",
        [
            Chip::new("prepare", "request", "ready", Effect::Read, prepare),
            Chip::new("apply", "ready", "receipt", Effect::External, apply),
        ],
    )
    .unwrap_or_else(|e| fail(e.to_string()))
}
fn check_dependency(p: PathBuf) -> Result<(), String> {
    let out = Command::new(&p).arg("version").output();
    let ver = out
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|_| "installed".into());
    println!(
        "{{\"git_bug\":{{\"status\":\"installed\",\"path\":\"{}\",\"version\":\"{}\"}}}}",
        p.display(),
        ver
    );
    Ok(())
}
fn install_dependency(install_dir: PathBuf) -> Result<(), String> {
    fs::create_dir_all(&install_dir).unwrap_or_else(|_| fail("INSTALL_DIR_CREATE_FAILED"));
    let git_bug_target = install_dir.join("git-bug");

    let os = table_engine::find_rule(&[("macos", "darwin"), ("linux", "linux")], |r| {
        r.0 == env::consts::OS
    })?
    .ok_or_else(|| format!("UNSUPPORTED_OS:{}", env::consts::OS))?
    .1;
    let arch = table_engine::find_rule(&[("x86_64", "amd64"), ("aarch64", "arm64")], |r| {
        r.0 == env::consts::ARCH
    })?
    .ok_or_else(|| format!("UNSUPPORTED_ARCH:{}", env::consts::ARCH))?
    .1;

    let version = "0.10.1";
    let binary_name = format!("git-bug_{}_{}", os, arch);
    let download_url = format!(
        "https://github.com/git-bug/git-bug/releases/download/v{}/{}",
        version, binary_name
    );

    println!("Downloading git-bug from {} ...", download_url);
    let curl_status = Command::new("curl")
        .args([
            "-fsSL",
            &download_url,
            "-o",
            git_bug_target.to_str().unwrap(),
        ])
        .status();

    let download_success = match curl_status {
        Ok(s) if s.success() => true,
        _ => {
            let wget_status = Command::new("wget")
                .args(["-qO", git_bug_target.to_str().unwrap(), &download_url])
                .status();
            wget_status.map(|s| s.success()).unwrap_or(false)
        }
    };

    if !download_success {
        fail(format!("DOWNLOAD_FAILED:{}", download_url));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(metadata) = fs::metadata(&git_bug_target) {
            let mut perms = metadata.permissions();
            perms.set_mode(0o755);
            let _ = fs::set_permissions(&git_bug_target, perms);
        }
    }

    println!(
        "{{\"ok\":true,\"installed_to\":\"{}\",\"version\":\"{}\"}}",
        git_bug_target.display(),
        version
    );
    Ok(())
}

pub(super) fn resolve_upstream_repo() -> Result<PathBuf, String> {
    let candidate = if let Some(value) = env::var_os("APPSDK_ROOT") {
        let value = value.to_string_lossy().trim().to_string();
        if value.is_empty() {
            return Err("APPSDK_UPSTREAM_REPO_NOT_FOUND: APPSDK_ROOT is empty".into());
        }
        PathBuf::from(value)
    } else {
        let home = env::var_os("HOME")
            .ok_or_else(|| "APPSDK_UPSTREAM_REPO_NOT_FOUND: set APPSDK_ROOT or HOME".to_string())?;
        PathBuf::from(home).join("Documents/github/appsdk")
    };

    if !candidate.exists() {
        return Err(format!(
            "APPSDK_UPSTREAM_REPO_NOT_FOUND: expected AppSDK repository at {} (set APPSDK_ROOT)",
            candidate.display()
        ));
    }

    let output = Command::new("git")
        .arg("-C")
        .arg(&candidate)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .map_err(|error| {
            format!(
                "APPSDK_UPSTREAM_REPO_INVALID:{}:{}",
                candidate.display(),
                error
            )
        })?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!(
            "APPSDK_UPSTREAM_REPO_INVALID:{}{}",
            candidate.display(),
            if detail.is_empty() {
                String::new()
            } else {
                format!(":{}", detail)
            }
        ));
    }

    let root = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if root.is_empty() {
        return Err(format!(
            "APPSDK_UPSTREAM_REPO_INVALID:{}:git returned no repository root",
            candidate.display()
        ));
    }
    fs::canonicalize(Path::new(&root)).map_err(|error| {
        format!(
            "APPSDK_UPSTREAM_REPO_INVALID:{}:{}",
            candidate.display(),
            error
        )
    })
}

pub(super) fn select_bug_store(root: &Path, explicit_upstream: bool) -> Result<PathBuf, String> {
    if explicit_upstream {
        resolve_upstream_repo()
    } else {
        Ok(root.to_path_buf())
    }
}

pub(crate) fn run_git_bug_read<F>(mut run: F, expect_output: bool) -> std::io::Result<Output>
where
    F: FnMut() -> std::io::Result<Output>,
{
    const MAX_ATTEMPTS: usize = 5;
    for attempt in 0..MAX_ATTEMPTS {
        let output = run()?;
        if (output.status.success() && (!expect_output || !output.stdout.is_empty()))
            || attempt + 1 == MAX_ATTEMPTS
        {
            return Ok(output);
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        // git-bug 0.10.1 can expose an empty lock owner as this parse error
        // while another read is releasing the repository lock. Concurrent
        // readers rebuilding a missing cache can also race on index creation
        // and fail with "path already exists" until the winning rebuild ends.
        if !stderr.contains("already locked")
            && !stderr.contains("git-bug/lock")
            && !stderr.contains("strconv.Atoi: parsing \"\": invalid syntax")
            && !stderr.contains("cannot create new index, path already exists")
            && !(expect_output && output.status.success())
        {
            return Ok(output);
        }
        thread::sleep(Duration::from_millis(25 * (attempt as u64 + 1)));
    }
    unreachable!("read retry loop always returns an output")
}

fn ensure_identity(git_bug: &Path, target_dir: &Path) {
    let user_list = Command::new(&git_bug)
        .args(["user", "-f", "json"])
        .current_dir(target_dir)
        .output();
    if let Ok(out) = user_list {
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if stdout.is_empty() || stdout == "[]" || stdout == "null" {
            let name_out = Command::new("git")
                .args(["-C", target_dir.to_str().unwrap(), "config", "user.name"])
                .output();
            let email_out = Command::new("git")
                .args(["-C", target_dir.to_str().unwrap(), "config", "user.email"])
                .output();
            let name = name_out
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            let email = email_out
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            let user_name = if name.is_empty() {
                "AppSDK User".to_string()
            } else {
                name
            };
            let user_email = if email.is_empty() {
                "user@appsdk.local".to_string()
            } else {
                email
            };

            let _ = Command::new(&git_bug)
                .args([
                    "user",
                    "new",
                    "-n",
                    &user_name,
                    "-e",
                    &user_email,
                    "--non-interactive",
                ])
                .current_dir(target_dir)
                .output();
        }
    }
}
fn intake_command(git_bug: &Path, root: &Path, mut args: Args) {
    let mut input: Option<String> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--input" => {
                input = Some(args.next().unwrap_or_else(|| fail("MISSING_INPUT_ARG")));
            }
            _ => fail(format!("UNKNOWN_BUG_INTAKE_OPTION:{}", arg)),
        }
    }
    let input = input.unwrap_or_else(|| fail("USAGE: appsdk bug intake --input <json|json-file>"));
    bug_intake(git_bug, root, &input, &|dir| ensure_identity(git_bug, dir));
}
fn new_bug(git_bug: &Path, root: &Path, mut args: Args) {
    let mut title: Option<String> = None;
    let mut message: Option<String> = None;
    let mut labels: Vec<String> = Vec::new();
    let mut upstream = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-t" | "--title" => {
                title = Some(args.next().unwrap_or_else(|| fail("MISSING_TITLE_ARG")));
            }
            "-m" | "--message" => {
                message = Some(args.next().unwrap_or_else(|| fail("MISSING_MESSAGE_ARG")));
            }
            "-l" | "--label" => {
                let l = args.next().unwrap_or_else(|| fail("MISSING_LABEL_ARG"));
                for item in l.split(',') {
                    let trimmed = item.trim();
                    if !trimmed.is_empty() {
                        labels.push(trimmed.to_string());
                    }
                }
            }
            "--upstream" => {
                upstream = true;
            }
            _ => fail(format!("UNKNOWN_BUG_NEW_OPTION:{}", arg)),
        }
    }

    let title_str = title.unwrap_or_else(|| {
        fail("USAGE: appsdk bug new -t <title> -m <message> [--label <labels>] [--upstream]")
    });
    let message_str = message.unwrap_or_else(|| "".to_string());

    let work_dir = select_bug_store(root, upstream).unwrap_or_else(|e| fail(e));
    ensure_identity(git_bug, &work_dir);

    let mut cmd = Command::new(&git_bug);
    cmd.args([
        "bug",
        "new",
        "-t",
        &title_str,
        "-m",
        &message_str,
        "--non-interactive",
    ]);
    cmd.current_dir(&work_dir);

    let output = cmd
        .output()
        .unwrap_or_else(|_| fail("GIT_BUG_EXECUTION_FAILED"));
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        fail(format!("GIT_BUG_NEW_FAILED:{}", err.trim()));
    }
    let out_str = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let bug_id = out_str
        .lines()
        .next()
        .and_then(|line| {
            line.split_whitespace()
                .find(|part| part.chars().all(|c| c.is_ascii_hexdigit()) && part.len() >= 7)
        })
        .map(|s| s.to_string())
        .unwrap_or_else(|| out_str.clone());

    for l in &labels {
        let _ = Command::new(&git_bug)
            .args(["bug", "label", "new", &bug_id, l])
            .current_dir(&work_dir)
            .output();
    }

    println!(
        "{{\"ok\":true,\"id\":\"{}\",\"title\":\"{}\",\"labels\":{:?},\"upstream\":{}}}",
        bug_id, title_str, labels, upstream
    );
}
fn list(git_bug: &Path, root: &Path, mut args: Args) {
    let mut status: Option<String> = None;
    let mut labels: Vec<String> = Vec::new();
    let mut sort_by: Option<String> = None;
    let mut direction: Option<String> = None;
    let mut author: Option<String> = None;
    let mut participant: Option<String> = None;
    let mut query: Option<String> = None;
    let mut format_json = false;
    let mut upstream = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-s" | "--status" => {
                status = Some(args.next().unwrap_or_else(|| fail("MISSING_STATUS_ARG")));
            }
            "-l" | "--label" => {
                let l = args.next().unwrap_or_else(|| fail("MISSING_LABEL_ARG"));
                for item in l.split(',') {
                    let trimmed = item.trim();
                    if !trimmed.is_empty() {
                        labels.push(trimmed.to_string());
                    }
                }
            }
            "-b" | "--by" | "--sort" => {
                sort_by = Some(args.next().unwrap_or_else(|| fail("MISSING_SORT_ARG")));
            }
            "-d" | "--direction" => {
                direction = Some(args.next().unwrap_or_else(|| fail("MISSING_DIRECTION_ARG")));
            }
            "-a" | "--author" => {
                author = Some(args.next().unwrap_or_else(|| fail("MISSING_AUTHOR_ARG")));
            }
            "-p" | "--participant" => {
                participant = Some(
                    args.next()
                        .unwrap_or_else(|| fail("MISSING_PARTICIPANT_ARG")),
                );
            }
            "-q" | "--query" => {
                query = Some(args.next().unwrap_or_else(|| fail("MISSING_QUERY_ARG")));
            }
            "-f" => {
                let f = args.next().unwrap_or_else(|| fail("MISSING_FORMAT_ARG"));
                if f == "json" {
                    format_json = true;
                }
            }
            "--json" => {
                format_json = true;
            }
            "--upstream" => {
                upstream = true;
            }
            _ => fail(format!("UNKNOWN_BUG_LIST_OPTION:{}", arg)),
        }
    }

    let work_dir = select_bug_store(root, upstream).unwrap_or_else(|error| fail(error));

    let build_cmd = |dir: &Path| {
        let mut cmd = Command::new(&git_bug);
        cmd.arg("bug");
        if let Some(ref q) = query {
            cmd.arg(q);
        }
        if let Some(ref s) = status {
            cmd.args(["--status", s]);
        }
        for l in &labels {
            cmd.args(["--label", l]);
        }
        if let Some(ref b) = sort_by {
            cmd.args(["--by", b]);
        }
        if let Some(ref d) = direction {
            cmd.args(["--direction", d]);
        }
        if let Some(ref a) = author {
            cmd.args(["--author", a]);
        }
        if let Some(ref p) = participant {
            cmd.args(["--participant", p]);
        }
        if format_json {
            cmd.args(["-f", "json"]);
        }
        cmd.current_dir(dir);
        cmd
    };

    let output = run_git_bug_read(|| build_cmd(&work_dir).output(), format_json)
        .unwrap_or_else(|_| fail("GIT_BUG_EXECUTION_FAILED"));

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        fail(format!("GIT_BUG_LIST_FAILED:{}", err.trim()));
    }
    let out_str = String::from_utf8_lossy(&output.stdout);
    print!("{}", out_str);
}
fn show(git_bug: &Path, root: &Path, mut args: Args) {
    let bug_id = args
        .next()
        .unwrap_or_else(|| fail("USAGE: appsdk bug show <id> [--json] [--upstream]"));
    let mut format_json = false;
    let mut upstream = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-f" => {
                if args.next().as_deref() == Some("json") {
                    format_json = true;
                }
            }
            "--json" => format_json = true,
            "--upstream" => upstream = true,
            _ => {}
        }
    }
    let work_dir = select_bug_store(root, upstream).unwrap_or_else(|error| fail(error));

    let run_show = |dir: &Path| {
        let mut cmd = Command::new(&git_bug);
        cmd.args(["bug", "show", &bug_id]);
        if format_json {
            cmd.args(["-f", "json"]);
        }
        cmd.current_dir(dir);
        cmd.output()
    };

    let output = run_git_bug_read(|| run_show(&work_dir), format_json)
        .unwrap_or_else(|_| fail("GIT_BUG_EXECUTION_FAILED"));

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        fail(format!("GIT_BUG_SHOW_FAILED:{}", err.trim()));
    }
    if format_json {
        let mut record: Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|_| fail("GIT_BUG_SHOW_INVALID_JSON"));
        if let Some(close_event) = git_bug_close_event(&work_dir, &record) {
            record["close_event"] = close_event;
        }
        println!("{}", serde_json::to_string_pretty(&record).unwrap());
    } else {
        print!("{}", String::from_utf8_lossy(&output.stdout));
    }
}
fn comment(git_bug: &Path, root: &Path, mut args: Args) {
    let bug_id = args
        .next()
        .unwrap_or_else(|| fail("USAGE: appsdk bug comment <id> [-m] <message> [--upstream]"));
    let mut msg: Option<String> = None;
    let mut upstream = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-m" | "--message" => {
                msg = Some(
                    args.next()
                        .unwrap_or_else(|| fail("MISSING_COMMENT_MESSAGE")),
                );
            }
            "--upstream" => {
                upstream = true;
            }
            other => {
                if msg.is_none() {
                    msg = Some(other.to_string());
                }
            }
        }
    }
    let message =
        msg.unwrap_or_else(|| fail("USAGE: appsdk bug comment <id> [-m] <message> [--upstream]"));
    let work_dir = select_bug_store(root, upstream).unwrap_or_else(|error| fail(error));

    let run_comment = |dir: &Path| {
        ensure_identity(git_bug, dir);
        let mut cmd = Command::new(&git_bug);
        cmd.args(["bug", "comment", "new", &bug_id, "-m", &message]);
        cmd.current_dir(dir);
        cmd.output()
    };

    let output = run_comment(&work_dir).unwrap_or_else(|_| fail("GIT_BUG_EXECUTION_FAILED"));
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        fail(format!("GIT_BUG_COMMENT_FAILED:{}", err.trim()));
    }
    print!("{}", String::from_utf8_lossy(&output.stdout));
}
fn close(git_bug: &Path, root: &Path, mut args: Args) {
    let bug_id = args.next().unwrap_or_else(|| {
        fail("USAGE: appsdk bug close <id> [-m <solution>] [--receipt-id <id>] [--upstream]")
    });
    let mut receipt_id: Option<String> = None;
    let mut solution: Option<String> = None;
    let mut upstream = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--receipt-id" => {
                receipt_id = Some(
                    args.next()
                        .unwrap_or_else(|| fail("MISSING_RECEIPT_ID_ARG")),
                );
            }
            "-m" | "--message" | "--solution" => {
                solution = Some(args.next().unwrap_or_else(|| fail("MISSING_SOLUTION_ARG")));
            }
            "--upstream" => {
                upstream = true;
            }
            _ => fail(format!("UNKNOWN_BUG_CLOSE_OPTION:{}", arg)),
        }
    }
    let solution = solution.unwrap_or_else(|| {
        fail("USAGE: appsdk bug close <id> -m <solution> [--receipt-id <id>] [--upstream]")
    });
    let close_notes = {
        let mut notes = Vec::new();
        notes.push(format!("### Solution / Resolution\n{}", solution));
        if let Some(r_id) = receipt_id {
            notes.push(format!("### Mainline Receipt\n{}", r_id));
        }
        notes
    };

    let target_dir = select_bug_store(root, upstream).unwrap_or_else(|e| fail(e));

    let run_close = |dir: &Path| -> Result<(), String> {
        ensure_identity(git_bug, dir);
        if !close_notes.is_empty() {
            let msg = close_notes.join("\n\n");
            let mut cmd = Command::new(&git_bug);
            cmd.args(["bug", "comment", "new", &bug_id, "-m", &msg]);
            cmd.current_dir(dir);
            let output = cmd
                .output()
                .map_err(|_| "GIT_BUG_EXECUTION_FAILED".to_string())?;
            if !output.status.success() {
                let err = String::from_utf8_lossy(&output.stderr);
                return Err(format!("GIT_BUG_COMMENT_FAILED:{}", err.trim()));
            }
        }

        let mut cmd = Command::new(&git_bug);
        cmd.args(["bug", "status", "close", &bug_id]);
        cmd.current_dir(dir);

        let output = cmd
            .output()
            .map_err(|_| "GIT_BUG_EXECUTION_FAILED".to_string())?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(format!("GIT_BUG_CLOSE_FAILED:{}", err.trim()));
        }
        Ok(())
    };

    match run_close(&target_dir) {
        Ok(_) => {
            println!(
                "{{\"ok\":true,\"bug_id\":\"{}\",\"status\":\"closed\"}}",
                bug_id
            );
        }
        Err(e) => {
            fail(e);
        }
    }
}
fn webui(git_bug: &Path, root: &Path, mut args: Args) {
    let mut port: Option<String> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-p" | "--port" => {
                port = Some(args.next().unwrap_or_else(|| fail("MISSING_PORT_ARG")));
            }
            _ => fail(format!("UNKNOWN_WEBUI_OPTION:{}", arg)),
        }
    }
    let mut cmd = Command::new(&git_bug);
    cmd.arg("webui");
    if let Some(p) = port {
        cmd.args(["--port", &p]);
    }
    cmd.current_dir(root);
    println!("Launching git-bug webui for {} ...", root.display());
    let _ = cmd
        .status()
        .unwrap_or_else(|_| fail("GIT_BUG_WEBUI_FAILED"));
}
