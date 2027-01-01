use super::checks::{count_branch_keywords, extract_functions, read_ident};
use super::checks_pure::{find_iter_search_hits, has_circuit_pure_marker};
use super::policy::{is_marker_required, is_pure_marker_ext, iter_search_enabled};
use super::scanner::{is_test_path, mask_non_code_and_cfg_test, rel_posix, SourceScanner};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn scan_file_shell_complexity(
    root: &Path,
    rel: &str,
    max_lines: usize,
    max_branches: usize,
    errors: &mut Vec<Value>,
) {
    let fpath = root.join(rel);
    let Ok(text) = fs::read_to_string(&fpath) else {
        return;
    };
    let is_rust = fpath.extension().and_then(|s| s.to_str()) == Some("rs");
    let scanner = SourceScanner::new(&text, is_rust);
    let masked = mask_non_code_and_cfg_test(&text, is_rust);
    for f in extract_functions(&masked, &scanner) {
        let lines = f.end_line.saturating_sub(f.start_line) + 1;
        let branches = count_branch_keywords(&f.body, is_rust);
        if lines > max_lines || branches > max_branches {
            errors.push(json!({
                "kind": "SHELL_FN_TOO_COMPLEX",
                "file": rel, "function": f.name, "line": f.start_line,
                "lines": lines, "max_lines": max_lines,
                "branches": branches, "max_branches": max_branches,
                "detail": format!("shell function '{}' at '{}:{}' exceeds limit (lines={}/{}, branches={}/{})", f.name, rel, f.start_line, lines, max_lines, branches, max_branches),
            }));
        }
    }
}

pub(crate) fn scan_shell_complexity(
    root: &Path,
    shell_files: &[String],
    max_lines: usize,
    max_branches: usize,
    manifest_error: Option<&str>,
) -> Vec<Value> {
    if let Some(err) = manifest_error {
        return vec![json!({ "kind": "SHELL_MANIFEST_INVALID", "detail": err })];
    }
    let mut errors = Vec::new();
    for rel in shell_files {
        scan_file_shell_complexity(root, rel, max_lines, max_branches, &mut errors);
    }
    errors
}

pub(crate) fn collect_circuit_pure_files(root: &Path, files: &[PathBuf]) -> Vec<String> {
    let mut pure_files = Vec::new();
    for fpath in files {
        let is_rust = fpath.extension().and_then(|s| s.to_str()) == Some("rs");
        if fs::read_to_string(fpath).is_ok_and(|t| has_circuit_pure_marker(&t, is_rust)) {
            pure_files.push(rel_posix(root, fpath));
        }
    }
    pure_files.sort();
    pure_files
}

fn is_non_exempt_marker_file(fname: &str, text: &str, is_rust: bool) -> bool {
    if fname == "build.rs" {
        return false;
    }
    if matches!(fname, "mod.rs" | "model.rs") {
        let scanner = SourceScanner::new(text, is_rust);
        let masked = mask_non_code_and_cfg_test(text, is_rust);
        return !extract_functions(&masked, &scanner).is_empty();
    }
    true
}

fn scan_pure_file_branches(
    rel: &str,
    text: &str,
    is_rust: bool,
    zero_debt: bool,
    errors: &mut Vec<Value>,
) {
    let scanner = SourceScanner::new(text, is_rust);
    let masked = mask_non_code_and_cfg_test(text, is_rust);
    let (bytes, mut pos) = (masked.as_bytes(), 0usize);
    while pos < bytes.len() {
        if !bytes[pos].is_ascii_alphabetic() && bytes[pos] != b'_' {
            pos += 1;
            continue;
        }
        let (tok, end) = read_ident(bytes, pos);
        if matches!(tok.as_str(), "if" | "match") && (pos == 0 || bytes[pos - 1] != b'.') {
            let line = scanner.line_of(pos);
            errors.push(json!({ "kind": "HANDWRITTEN_BRANCH_IN_CHIP", "file": rel, "line": line, "keyword": tok, "detail": format!("@chip:circuit-pure '{rel}:{line}' contains '{tok}'") }));
        }
        pos = end;
    }
    if iter_search_enabled(zero_debt) {
        for (line, snippet) in find_iter_search_hits(&masked, &scanner) {
            errors.push(json!({ "kind": "HANDWRITTEN_ITER_SEARCH_IN_CHIP", "file": rel, "line": line, "pattern": snippet, "detail": format!("@chip:circuit-pure '{rel}:{line}' contains '{snippet}'") }));
        }
    }
}

fn scan_single_zero_branch_file(
    root: &Path,
    fpath: &Path,
    zero_debt: bool,
    dir_prefixes: &[String],
    shell_files: &BTreeSet<String>,
    pure_files: &mut Vec<String>,
    errors: &mut Vec<Value>,
) {
    let rel = rel_posix(root, fpath);
    let Ok(text) = fs::read_to_string(fpath) else {
        return;
    };
    let ext = fpath.extension().and_then(|s| s.to_str()).unwrap_or("");
    let is_rust = ext == "rs";
    let has_marker = has_circuit_pure_marker(&text, is_rust);
    let fname = fpath.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let facts = [
        zero_debt,
        has_marker,
        dir_prefixes.iter().any(|p| rel.starts_with(p)),
        is_pure_marker_ext(ext),
        is_non_exempt_marker_file(fname, &text, is_rust),
        !is_test_path(&rel),
        !shell_files.contains(&rel),
    ];
    if !has_marker {
        if is_marker_required(facts) {
            errors.push(json!({ "kind": "MISSING_CIRCUIT_PURE_MARKER", "file": rel, "line": 1, "detail": format!("zero_debt file '{rel}' must contain '// @chip:circuit-pure' or be in shell manifest") }));
        }
        return;
    }
    pure_files.push(rel.clone());
    scan_pure_file_branches(&rel, &text, is_rust, zero_debt, errors);
}

pub(crate) fn scan_zero_branch_violations(
    root: &Path,
    files: &[PathBuf],
    zero_debt: bool,
    declared_dirs: &[String],
    shell_files: &BTreeSet<String>,
) -> (Vec<String>, Vec<Value>) {
    let (mut pure_files, mut errors) = (Vec::new(), Vec::new());
    let dir_prefixes: Vec<String> = declared_dirs
        .iter()
        .filter(|d| !d.trim().is_empty())
        .map(|d| format!("{}/", d.trim_end_matches('/')))
        .collect();
    for fpath in files {
        scan_single_zero_branch_file(
            root,
            fpath,
            zero_debt,
            &dir_prefixes,
            shell_files,
            &mut pure_files,
            &mut errors,
        );
    }
    pure_files.sort();
    (pure_files, errors)
}
