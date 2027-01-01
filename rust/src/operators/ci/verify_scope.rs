//! Native Rust CI scope selector (`appsdk ci verify-scope`).

use super::policy::{
    all_known_scope_flags, glob_match, initial_scope_flags, is_release_event,
    select_flags_for_path, LEGACY_DELETION_PATHS,
};
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::process::Command;

const USAGE: &str = "USAGE: appsdk ci verify-scope [--paths <p1,p2,...>]";

fn git_lines(args: &[&str]) -> Vec<String> {
    Command::new("git")
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(|s| s.to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn git_ok(args: &[&str]) -> bool {
    Command::new("git")
        .args(args)
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn is_deletion_only(diff_args: &[String], path: &str) -> bool {
    let mut name_args: Vec<&str> = vec!["diff", "--name-status", "--find-renames"];
    name_args.extend(diff_args.iter().map(String::as_str));
    name_args.extend(["--", path]);
    let status = git_lines(&name_args);
    let expected_m = format!("M\t{path}");
    let expected_d = format!("D\t{path}");
    if status.len() != 1 || (status[0] != expected_m && status[0] != expected_d) {
        return false;
    }
    let mut stat_args: Vec<&str> = vec!["diff", "--numstat", "--find-renames"];
    stat_args.extend(diff_args.iter().map(String::as_str));
    stat_args.extend(["--", path]);
    let stat = git_lines(&stat_args);
    if stat.len() != 1 {
        return false;
    }
    let fields: Vec<&str> = stat[0].split('\t').collect();
    fields.len() == 3
        && fields[2] == path
        && fields[0] == "0"
        && fields[1].parse::<u64>().map(|n| n > 0).unwrap_or(false)
}

fn resolve_diff_args(
    event: &str,
    ref_type: &str,
    branch: &str,
    default_branch: &str,
    head_sha: &str,
    pr_base: &str,
    push_before: &str,
) -> (bool, String, Vec<String>) {
    let release = is_release_event(event, ref_type);
    let remote = format!("refs/remotes/origin/{default_branch}");
    let raw_base = match event {
        "pull_request" => pr_base,
        "push" => push_before,
        _ => "",
    };
    let feature = !branch.is_empty() && !default_branch.is_empty() && branch != default_branch;
    let has_remote =
        !default_branch.is_empty() && git_ok(&["show-ref", "--verify", "--quiet", &remote]);
    let has_baseline = !raw_base.trim_matches('0').is_empty()
        && git_ok(&["cat-file", "-e", &format!("{raw_base}^{{commit}}")]);

    let (base_sha, diff_args) =
        if !release && event == "push" && ref_type == "branch" && feature && has_remote {
            (remote.clone(), vec![format!("{remote}...{head_sha}")])
        } else if has_baseline {
            (
                raw_base.to_string(),
                vec![raw_base.to_string(), head_sha.to_string()],
            )
        } else {
            (String::new(), Vec::new())
        };
    (release, base_sha, diff_args)
}

fn collect_paths(explicit_paths: Option<&[String]>, diff_args: &[String]) -> Vec<String> {
    match explicit_paths {
        Some(list) => list.to_vec(),
        None if !diff_args.is_empty() => {
            let mut args = vec!["diff", "--name-only"];
            args.extend(diff_args.iter().map(String::as_str));
            git_lines(&args)
        }
        None => Vec::new(),
    }
}

fn select_scope_flags(
    release: bool,
    paths: &[String],
    explicit_none: bool,
    diff_args: &[String],
) -> BTreeSet<String> {
    let mut selected: BTreeSet<String> = initial_scope_flags(release, paths.is_empty())
        .split_whitespace()
        .map(String::from)
        .collect();
    for path in paths {
        let is_legacy = LEGACY_DELETION_PATHS
            .split_whitespace()
            .any(|pat| glob_match(pat, path));
        let del_only = is_legacy && explicit_none && is_deletion_only(diff_args, path);
        let flags = select_flags_for_path(
            |patterns| patterns.split_whitespace().any(|p| glob_match(p, path)),
            del_only,
        );
        for flag in flags.split_whitespace() {
            selected.insert(flag.to_string());
        }
    }
    selected
}

pub(crate) fn compute_scope_output(
    event: &str,
    ref_type: &str,
    branch: &str,
    default_branch: &str,
    head_sha: &str,
    pr_base: &str,
    push_before: &str,
    explicit_paths: Option<&[String]>,
) -> Vec<String> {
    let (release, base_sha, diff_args) = resolve_diff_args(
        event,
        ref_type,
        branch,
        default_branch,
        head_sha,
        pr_base,
        push_before,
    );
    let paths = collect_paths(explicit_paths, &diff_args);
    let selected = select_scope_flags(release, &paths, explicit_paths.is_none(), &diff_args);
    let mut out: Vec<String> = all_known_scope_flags()
        .into_iter()
        .map(|f| format!("{f}={}", selected.contains(f)))
        .collect();
    out.push(format!("release={release}"));
    out.push(format!("base_sha={base_sha}"));
    out.push(format!("head_sha={head_sha}"));
    out
}

fn parse_args(args: &[String]) -> Result<Option<Option<Vec<String>>>, String> {
    let mut explicit_paths: Option<Vec<String>> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(None);
            }
            "--paths" => {
                i += 1;
                let v = args.get(i).ok_or_else(|| USAGE.to_string())?;
                explicit_paths = Some(
                    v.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .collect(),
                );
            }
            _ => return Err(USAGE.to_string()),
        }
        i += 1;
    }
    Ok(Some(explicit_paths))
}

fn write_scope_output(gh_out: &str, text: &str) -> Result<(), String> {
    if gh_out.is_empty() {
        print!("{text}");
        return Ok(());
    }
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(gh_out)
        .map_err(|e| format!("failed to open GITHUB_OUTPUT {gh_out}: {e}"))?;
    f.write_all(text.as_bytes())
        .map_err(|e| format!("failed to write GITHUB_OUTPUT {gh_out}: {e}"))
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let Some(explicit_paths) = parse_args(args)? else {
        return Ok(());
    };
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let output = compute_scope_output(
        &env("EVENT_NAME"),
        &env("REF_TYPE"),
        &env("REF_NAME"),
        &env("DEFAULT_BRANCH"),
        &env("HEAD_SHA"),
        &env("PR_BASE"),
        &env("PUSH_BEFORE"),
        explicit_paths.as_deref(),
    );
    write_scope_output(&env("GITHUB_OUTPUT"), &(output.join("\n") + "\n"))?;
    let _ = fs::metadata(".");
    Ok(())
}
