use super::checks::extract_functions;
use super::policy::{is_allowed_reimpl_crate, is_allowed_reimpl_path, is_banned_reimpl_name};
use super::scanner::{is_test_path, mask_non_code_and_cfg_test, rel_posix, SourceScanner};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn scan_banned_reimpl(root: &Path, files: &[PathBuf]) -> Vec<Value> {
    let mut errors = Vec::new();
    let mut crate_cache: BTreeMap<PathBuf, String> = BTreeMap::new();
    for fpath in files {
        let rel = rel_posix(root, fpath);
        if is_test_path(&rel) {
            continue;
        }
        let rel_lower = rel.to_ascii_lowercase();
        if is_allowed_reimpl_path(&rel_lower) {
            continue;
        }
        let is_rust = fpath.extension().and_then(|s| s.to_str()) == Some("rs");
        if is_rust && is_allowed_reimpl_crate(&crate_name_for_file(root, fpath, &mut crate_cache)) {
            continue;
        }
        let Ok(text) = fs::read_to_string(fpath) else {
            continue;
        };
        let scanner = SourceScanner::new(&text, is_rust);
        let masked = mask_non_code_and_cfg_test(&text, is_rust);
        for f in extract_functions(&masked, &scanner) {
            if is_banned_reimpl_name(&f.name) {
                errors.push(json!({
                    "kind": "BANNED_LOCAL_OPERATOR_REIMPL",
                    "function": f.name,
                    "file": rel,
                    "line": f.start_line,
                    "detail": format!("banned local operator reimplementation '{}' at '{}:{}'", f.name, rel, f.start_line),
                }));
            }
        }
    }
    errors
}

fn read_cargo_package_name(manifest: &Path) -> String {
    let Ok(raw) = fs::read_to_string(manifest) else {
        return String::new();
    };
    let mut in_pkg = false;
    for line in raw.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_pkg = t == "[package]";
        } else if in_pkg && t.starts_with("name") {
            if let Some((_, val)) = t.split_once('=') {
                return val.trim().trim_matches('"').trim_matches('\'').to_string();
            }
        }
    }
    String::new()
}

fn crate_name_for_file(root: &Path, fpath: &Path, cache: &mut BTreeMap<PathBuf, String>) -> String {
    let mut cur = fpath.parent();
    while let Some(dir) = cur {
        if let Some(name) = cache.get(dir) {
            return name.clone();
        }
        let manifest = dir.join("Cargo.toml");
        if manifest.is_file() {
            let found = read_cargo_package_name(&manifest);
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
