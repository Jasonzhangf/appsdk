//! Shared thin `Cargo.toml` metadata reader.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

const ESCAPE_MAP: &[(u8, char)] = &[
    (b'n', '\n'),
    (b'r', '\r'),
    (b't', '\t'),
    (b'\\', '\\'),
    (b'"', '"'),
];

pub(crate) fn strip_comment(line: &str) -> &str {
    let (mut in_double, mut in_single, mut escaped) = (false, false, false);
    for (idx, b) in line.bytes().enumerate() {
        match (escaped, in_double, in_single, b) {
            (true, _, _, _) => escaped = false,
            (_, true, _, b'\\') => escaped = true,
            (_, true, _, b'"') => in_double = false,
            (_, _, true, b'\'') => in_single = false,
            (_, false, false, b'"') => in_double = true,
            (_, false, false, b'\'') => in_single = true,
            (_, false, false, b'#') => return &line[..idx],
            _ => {}
        }
    }
    line
}

pub(crate) fn parse_string_token(raw: &str) -> Option<(String, usize)> {
    let bytes = raw.as_bytes();
    let quote = *bytes.first()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let (mut out, mut i) = (String::new(), 1);
    while i < bytes.len() {
        let b = bytes[i];
        if quote == b'"' && b == b'\\' && i + 1 < bytes.len() {
            if let Some((_, ch)) = ESCAPE_MAP.iter().find(|(k, _)| *k == bytes[i + 1]) {
                out.push(*ch);
            } else {
                out.push('\\');
                out.push(bytes[i + 1] as char);
            }
            i += 2;
            continue;
        }
        if b == quote {
            return Some((out, i + 1));
        }
        let ch = raw[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }
    None
}

pub(crate) fn parse_string_array(raw: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut rest = raw.trim().strip_prefix('[').unwrap_or(raw.trim());
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        if rest.is_empty() || rest.starts_with(']') {
            break;
        }
        if let Some((val, used)) = parse_string_token(rest) {
            items.push(val);
            rest = &rest[used..];
        } else if let Some(pos) = rest.find([',', ']']) {
            rest = &rest[pos..];
            if rest.starts_with(']') {
                break;
            }
        } else {
            break;
        }
    }
    items
}

fn bracket_depth(s: &str) -> isize {
    let (mut in_d, mut in_s, mut esc, mut d) = (false, false, false, 0isize);
    for b in s.bytes() {
        match (esc, in_d, in_s, b) {
            (true, _, _, _) => esc = false,
            (_, true, _, b'\\') => esc = true,
            (_, true, _, b'"') => in_d = false,
            (_, _, true, b'\'') => in_s = false,
            (_, false, false, b'"') => in_d = true,
            (_, false, false, b'\'') => in_s = true,
            (_, false, false, b'[') => d += 1,
            (_, false, false, b']') => d -= 1,
            _ => {}
        }
    }
    d
}

pub(crate) fn collect_array_lines<S: AsRef<str>>(
    lines: &[S],
    idx: &mut usize,
    initial: &str,
) -> String {
    let mut buf = initial.to_string();
    let mut depth = bracket_depth(&buf);
    while depth > 0 && *idx + 1 < lines.len() {
        *idx += 1;
        let part = lines[*idx].as_ref().trim();
        depth += bracket_depth(part);
        buf.push(' ');
        buf.push_str(part);
    }
    buf
}

fn collect_assignments(text: &str) -> Vec<(String, String, String)> {
    let mut entries = Vec::new();
    let mut section = String::new();
    let lines: Vec<&str> = text.lines().map(strip_comment).collect();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed.to_string();
        } else if let Some((k, v_start)) = (!trimmed.is_empty())
            .then(|| trimmed.split_once('='))
            .flatten()
        {
            let initial = v_start.trim();
            let val = if initial.starts_with('[') {
                collect_array_lines(&lines, &mut i, initial)
            } else {
                initial.to_string()
            };
            entries.push((section.clone(), k.trim().to_string(), val));
        }
        i += 1;
    }
    entries
}

fn parse_dep_name(raw_key: &str) -> String {
    let trimmed = raw_key.trim();
    if let Some((quoted, _)) = parse_string_token(trimmed) {
        return quoted;
    }
    trimmed
        .split('.')
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_string()
}

fn expand_member_pattern(root: &Path, pat: &str, rels: &mut BTreeSet<String>) {
    let norm = pat.trim().replace('\\', "/");
    let norm = norm
        .strip_prefix("./")
        .unwrap_or(&norm)
        .trim_end_matches('/');
    if let Some(prefix) = norm.strip_suffix("/*") {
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
    } else if !norm.is_empty() {
        rels.insert(norm.to_string());
    }
}

/// Read `[package] name` from a `Cargo.toml` file, returning `None` if absent.
pub(crate) fn read_package_name(cargo_toml: &Path) -> Option<String> {
    let text = fs::read_to_string(cargo_toml).ok()?;
    for (sec, key, val) in collect_assignments(&text) {
        if sec == "[package]" && key == "name" {
            if let Some((name, _)) = parse_string_token(&val) {
                return Some(name);
            }
        }
    }
    None
}

/// Parse `[workspace] members` (expanding trailing `/*` dirs containing `Cargo.toml`) minus `exclude`.
pub(crate) fn parse_workspace_members(root: &Path) -> Vec<String> {
    let Ok(text) = fs::read_to_string(root.join("Cargo.toml")) else {
        return Vec::new();
    };
    let (mut patterns, mut excludes) = (Vec::new(), BTreeSet::new());
    for (sec, key, val) in collect_assignments(&text) {
        if sec == "[workspace]" && key == "members" {
            patterns.extend(parse_string_array(&val));
        } else if sec == "[workspace]" && key == "exclude" {
            excludes.extend(parse_string_array(&val).into_iter().map(|e| {
                e.trim()
                    .replace('\\', "/")
                    .trim_end_matches('/')
                    .to_string()
            }));
        }
    }
    let mut rels = BTreeSet::new();
    for pat in patterns {
        expand_member_pattern(root, &pat, &mut rels);
    }
    rels.into_iter().filter(|r| !excludes.contains(r)).collect()
}

/// Collect direct (`[dependencies]`, `[workspace.dependencies]`) and all
/// (including `[dev-dependencies]`, `[build-dependencies]`) dependency names from `cargo_toml`.
pub(crate) fn collect_cargo_direct_deps(
    cargo_toml: &Path,
    direct: &mut BTreeSet<String>,
    all: &mut BTreeSet<String>,
) {
    let Ok(text) = fs::read_to_string(cargo_toml) else {
        return;
    };
    for (sec, key, _) in collect_assignments(&text) {
        let name = parse_dep_name(&key);
        if name.is_empty() {
            continue;
        }
        if matches!(sec.as_str(), "[workspace.dependencies]" | "[dependencies]") {
            direct.insert(name.clone());
            all.insert(name);
        } else if matches!(sec.as_str(), "[dev-dependencies]" | "[build-dependencies]") {
            all.insert(name);
        }
    }
}

/// Collect `[dependencies]`, `[dev-dependencies]`, and `[build-dependencies]` across workspace members.
pub(crate) fn collect_workspace_member_deps(
    root: &Path,
    member_rels: &[String],
    all: &mut BTreeSet<String>,
) {
    let mut ignored = BTreeSet::new();
    for rel in member_rels {
        collect_cargo_direct_deps(&root.join(rel).join("Cargo.toml"), &mut ignored, all);
    }
}

/// Walk upward from `path.parent()` to `root` and return the nearest `Cargo.toml` package name.
pub(crate) fn crate_name_for_path(
    root: &Path,
    path: &Path,
    cache: &mut BTreeMap<PathBuf, String>,
) -> String {
    let mut cur = path.parent();
    while let Some(dir) = cur {
        if let Some(name) = cache.get(dir) {
            return name.clone();
        }
        let manifest = dir.join("Cargo.toml");
        if manifest.is_file() {
            let found = read_package_name(&manifest).unwrap_or_default();
            cache.insert(dir.to_path_buf(), found.clone());
            return found;
        }
        if dir == root {
            break;
        }
        cur = dir.parent();
    }
    String::new()
}

/// Canonicalize `dir` and verify `<dir>/Cargo.toml` exists, returning `(dir_abs, manifest_path)`.
pub(crate) fn resolve_crate_manifest(dir: &Path) -> Result<(PathBuf, PathBuf), String> {
    let dir_abs =
        fs::canonicalize(dir).map_err(|e| format!("invalid crate dir {}: {e}", dir.display()))?;
    let manifest = dir_abs.join("Cargo.toml");
    if !manifest.is_file() {
        return Err(format!("missing Cargo.toml in {}", dir_abs.display()));
    }
    Ok((dir_abs, manifest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_package_members_deps_and_manifest_resolution() {
        let dir = std::env::temp_dir().join(format!("appsdk-cargo-meta-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("crates/a")).unwrap();
        fs::create_dir_all(dir.join("crates/skip")).unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"crates/skip\"]\n[workspace.dependencies]\nserde = \"1\"\n",
        )
        .unwrap();
        fs::write(
            dir.join("crates/a/Cargo.toml"),
            "[package]\nname = \"crate-a\" # comment\n[dependencies]\n\"foo-bar\".workspace = true\n[dev-dependencies]\ninsta = \"1\"\n",
        )
        .unwrap();
        fs::write(
            dir.join("crates/skip/Cargo.toml"),
            "[package]\nname = \"skip\"\n",
        )
        .unwrap();
        let members = parse_workspace_members(&dir);
        assert_eq!(members, vec!["crates/a".to_string()]);
        assert_eq!(
            read_package_name(&dir.join("crates/a/Cargo.toml")).as_deref(),
            Some("crate-a")
        );
        let (mut direct, mut all) = (BTreeSet::new(), BTreeSet::new());
        collect_cargo_direct_deps(&dir.join("Cargo.toml"), &mut direct, &mut all);
        collect_workspace_member_deps(&dir, &members, &mut all);
        assert!(direct.contains("serde"));
        assert!(all.contains("foo-bar") && all.contains("insta"));
        let mut cache = BTreeMap::new();
        assert_eq!(
            crate_name_for_path(&dir, &dir.join("crates/a/src/lib.rs"), &mut cache),
            "crate-a"
        );
        assert!(resolve_crate_manifest(&dir.join("crates/a")).is_ok());
        let _ = fs::remove_dir_all(&dir);
    }
}
