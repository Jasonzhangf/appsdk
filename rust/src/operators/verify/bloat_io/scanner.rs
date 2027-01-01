use super::toml_scan::{
    collect_toml_assignments, parse_toml_string_array, parse_toml_string_token,
};
use super::{FileKind, WorkspaceMember};
use pipeline_runtime::operators::mux;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const SKIP_DIRS: &[&str] = &[
    "target",
    "node_modules",
    ".git",
    "dist",
    "build-control",
    ".appsdk-control",
    "build-contracts",
    "vendor",
    ".cargo",
    ".cache",
    "__pycache__",
    ".venv",
    "out",
    "coverage",
];
const SKIP_FILES: &[&str] = &["Cargo.lock", "package-lock.json", "pnpm-lock.yaml"];
const CODE_EXTS: &[&str] = &["rs", "ts", "tsx", "js", "mjs"];
const SCRIPT_EXTS: &[&str] = &["sh", "py"];
const TOOL_DIR_NAMES: &[&str] = &["tools", "xtask"];
const TEST_FILE_SUFFIXES: &[&str] = &[
    "_test.rs",
    "_tests.rs",
    ".test.ts",
    ".test.tsx",
    ".test.js",
    ".test.mjs",
    ".spec.ts",
    ".spec.tsx",
    ".spec.js",
    ".spec.mjs",
];

fn parse_cargo_package_name(cargo_toml: &Path) -> Option<String> {
    let text = fs::read_to_string(cargo_toml).ok()?;
    for (sec, key, val) in collect_toml_assignments(&text) {
        if sec == "[package]" && key == "name" {
            if let Some((name, _)) = parse_toml_string_token(&val) {
                return Some(name);
            }
        }
    }
    None
}

fn is_tool_member(rel_path: &str, pkg_name: Option<&str>) -> bool {
    let first = rel_path.split('/').next().unwrap_or("");
    if TOOL_DIR_NAMES.contains(&first) {
        return true;
    }
    let dir_name = rel_path.rsplit('/').next().unwrap_or(rel_path);
    let check_name = |name: &str| {
        let lower = name.to_ascii_lowercase();
        lower == "xtask" || lower.ends_with("-tool") || lower.ends_with("-tools")
    };
    check_name(dir_name) || pkg_name.is_some_and(check_name)
}

fn collect_workspace_lists(text: &str) -> (Vec<String>, BTreeSet<String>) {
    let (mut patterns, mut excludes) = (Vec::new(), BTreeSet::new());
    for (sec, key, val) in collect_toml_assignments(text) {
        if sec == "[workspace]" && key == "members" {
            patterns.extend(parse_toml_string_array(&val));
        } else if sec == "[workspace]" && key == "exclude" {
            excludes.extend(parse_toml_string_array(&val).into_iter().map(|e| {
                e.trim()
                    .replace('\\', "/")
                    .trim_end_matches('/')
                    .to_string()
            }));
        }
    }
    (patterns, excludes)
}

fn collect_wildcard_members(root: &Path, prefix: &str, rels: &mut BTreeSet<String>) {
    let Ok(entries) = fs::read_dir(root.join(prefix)) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() && p.join("Cargo.toml").is_file() {
            if let Ok(rel) = p.strip_prefix(root) {
                rels.insert(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
}

fn expand_member_pattern(root: &Path, pat: &str, rels: &mut BTreeSet<String>) {
    let norm = pat.trim().replace('\\', "/");
    let norm = norm
        .strip_prefix("./")
        .unwrap_or(&norm)
        .trim_end_matches('/');
    if let Some(prefix) = norm.strip_suffix("/*") {
        collect_wildcard_members(root, prefix, rels);
    } else if !norm.is_empty() {
        rels.insert(norm.to_string());
    }
}

pub(super) fn parse_workspace_members(root: &Path) -> Vec<WorkspaceMember> {
    let Ok(text) = fs::read_to_string(root.join("Cargo.toml")) else {
        return Vec::new();
    };
    let (patterns, exclude_set) = collect_workspace_lists(&text);
    let mut rels = BTreeSet::new();
    for pat in patterns {
        expand_member_pattern(root, &pat, &mut rels);
    }
    rels.into_iter()
        .filter(|r| !exclude_set.contains(r))
        .map(|rel_path| {
            let dir_name = rel_path.rsplit('/').next().unwrap_or(&rel_path).to_string();
            let package_name = parse_cargo_package_name(&root.join(&rel_path).join("Cargo.toml"));
            let is_tool = is_tool_member(&rel_path, package_name.as_deref());
            WorkspaceMember {
                rel_path,
                dir_name,
                package_name,
                is_tool,
            }
        })
        .collect()
}

fn parse_dep_name(raw_key: &str) -> String {
    let trimmed = raw_key.trim();
    if let Some((quoted, _)) = parse_toml_string_token(trimmed) {
        return quoted;
    }
    trimmed
        .split('.')
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_string()
}

fn collect_cargo_direct_deps(
    root: &Path,
    direct: &mut BTreeSet<String>,
    all: &mut BTreeSet<String>,
) {
    let Ok(text) = fs::read_to_string(root.join("Cargo.toml")) else {
        return;
    };
    for (sec, key, _) in collect_toml_assignments(&text) {
        let name = parse_dep_name(&key);
        if name.is_empty() {
            continue;
        }
        if sec == "[workspace.dependencies]" || sec == "[dependencies]" {
            direct.insert(name.clone());
            all.insert(name);
        } else if sec == "[dev-dependencies]" || sec == "[build-dependencies]" {
            all.insert(name);
        }
    }
}

fn collect_npm_direct_deps(root: &Path, direct: &mut BTreeSet<String>, all: &mut BTreeSet<String>) {
    let Ok(text) = fs::read_to_string(root.join("package.json")) else {
        return;
    };
    let Ok(val) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    for (key, is_direct) in [("dependencies", true), ("devDependencies", false)] {
        if let Some(deps) = val.get(key).and_then(Value::as_object) {
            for k in deps.keys() {
                if is_direct {
                    direct.insert(k.clone());
                }
                all.insert(k.clone());
            }
        }
    }
}

pub(super) fn collect_direct_deps(root: &Path) -> (usize, BTreeSet<String>) {
    let (mut direct_cargo, mut direct_npm, mut all_deps) =
        (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    collect_cargo_direct_deps(root, &mut direct_cargo, &mut all_deps);
    collect_npm_direct_deps(root, &mut direct_npm, &mut all_deps);
    (direct_cargo.len() + direct_npm.len(), all_deps)
}

pub(super) fn collect_workspace_member_deps(
    root: &Path,
    members: &[WorkspaceMember],
    all_deps: &mut BTreeSet<String>,
) {
    for member in members {
        if let Ok(text) = fs::read_to_string(root.join(&member.rel_path).join("Cargo.toml")) {
            for (sec, key, _) in collect_toml_assignments(&text) {
                if matches!(
                    sec.as_str(),
                    "[dependencies]" | "[dev-dependencies]" | "[build-dependencies]"
                ) {
                    let name = parse_dep_name(&key);
                    if !name.is_empty() {
                        all_deps.insert(name);
                    }
                }
            }
        }
    }
}

fn is_verify_skill_script(rel: &str) -> bool {
    if let Some(rest) = rel.strip_prefix(".agents/skills/") {
        let mut parts = rest.splitn(3, '/');
        if let (Some(skill), Some("scripts"), Some(_)) = (parts.next(), parts.next(), parts.next())
        {
            return skill.starts_with("verify-");
        }
    }
    false
}

fn is_script_path(rel: &str) -> bool {
    rel.starts_with("scripts/") || rel.contains("/scripts/") || is_verify_skill_script(rel)
}

pub(super) fn is_test_or_script_path(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    lower.starts_with("tests/")
        || lower.contains("/tests/")
        || TEST_FILE_SUFFIXES.iter().any(|s| name.ends_with(s))
        || is_script_path(&lower)
}

pub(super) fn classify_file(is_shell: bool, rel: &str, text: &str) -> FileKind {
    mux::priority_mux(
        [
            (is_shell, FileKind::Shell),
            (is_test_or_script_path(rel), FileKind::TestOrScript),
            (text.contains("@table:"), FileKind::Table),
        ],
        FileKind::CircuitPure,
    )
}

fn should_scan_file(rel: &str, name: &str, scan_non_rust_business: bool) -> bool {
    if SKIP_FILES.contains(&name) {
        return false;
    }
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    CODE_EXTS.contains(&ext.as_str())
        || (SCRIPT_EXTS.contains(&ext.as_str()) && is_script_path(rel))
        || (scan_non_rust_business
            && crate::operators::verify::bloat_policy::is_non_rust_business_ext(rel))
}

pub(super) fn walk_bloat_files(
    root: &Path,
    dir: &Path,
    scan_non_rust_business: bool,
    out: &mut Vec<PathBuf>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if meta.is_dir() {
            if SKIP_DIRS.contains(&name) {
                continue;
            }
            walk_bloat_files(root, &path, scan_non_rust_business, out);
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if should_scan_file(&rel, name, scan_non_rust_business) {
                out.push(path);
            }
        }
    }
}

fn glob_match_rec(p: &[char], t: &[char], pi: usize, ti: usize) -> bool {
    if pi == p.len() {
        return ti == t.len();
    }
    let rec = glob_match_rec;
    match p[pi] {
        '*' => rec(p, t, pi + 1, ti) || (ti < t.len() && rec(p, t, pi, ti + 1)),
        '?' => ti < t.len() && rec(p, t, pi + 1, ti + 1),
        '[' if ti < t.len() => {
            let (mut j, mut matched) = (pi + 1, false);
            while j < p.len() && p[j] != ']' {
                if j + 2 < p.len() && p[j + 1] == '-' && p[j + 2] != ']' {
                    matched |= t[ti] >= p[j] && t[ti] <= p[j + 2];
                    j += 3;
                } else {
                    matched |= t[ti] == p[j];
                    j += 1;
                }
            }
            j < p.len() && matched && rec(p, t, j + 1, ti + 1)
        }
        '[' => false,
        ch => ti < t.len() && t[ti] == ch && rec(p, t, pi + 1, ti + 1),
    }
}

pub(super) fn glob_match(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    glob_match_rec(&p, &t, 0, 0)
}

pub(super) fn name_matches_non_goal(needle: &str, candidate: &str) -> bool {
    let n = needle.to_ascii_lowercase();
    let c = candidate.to_ascii_lowercase();
    let stem = c.split('.').next().unwrap_or(&c);
    c == n || stem == n || stem.split(['-', '_']).any(|tok| tok == n)
}

pub(super) fn path_matches_non_goal(term: &str, rel_path: &str) -> bool {
    let norm = term.trim().replace('\\', "/").to_ascii_lowercase();
    let norm = norm
        .strip_prefix("./")
        .unwrap_or(&norm)
        .trim_end_matches('/');
    let rel_lower = rel_path.to_ascii_lowercase();
    if norm.contains('/') {
        rel_lower == norm
            || rel_lower.starts_with(&format!("{norm}/"))
            || rel_lower.ends_with(&format!("/{norm}"))
            || rel_lower.contains(&format!("/{norm}/"))
    } else {
        rel_lower
            .split('/')
            .any(|seg| name_matches_non_goal(norm, seg))
    }
}
