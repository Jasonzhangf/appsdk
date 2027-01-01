//! Directory walker and bounded parallel file reader producing `Vec<SourceFileFacts>`.

#[cfg(test)]
use super::lexical::extract_lexical_facts;
#[cfg(test)]
use super::model::{SourceFileFacts, SourceLang};
use super::policy::{
    detect_lang, is_skip_dir, is_skipped_file_name, is_supported_source_lang, is_test_path,
};
#[cfg(test)]
use super::rust_ast::extract_rust_facts;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct ScanOptions {
    pub max_files: usize,
    pub max_file_bytes: u64,
    pub include_other_langs: bool,
    pub include_tests: bool,
    #[cfg(test)]
    pub max_threads: usize,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            max_files: 20_000,
            max_file_bytes: 2 * 1024 * 1024,
            include_other_langs: false,
            include_tests: true,
            #[cfg(test)]
            max_threads: 8,
        }
    }
}

pub fn collect_files_with(
    root: &Path,
    include_tests: bool,
    skip_dot_dirs: bool,
    exts: &[&str],
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    walk_filtered(
        root,
        root,
        include_tests,
        skip_dot_dirs,
        Some(exts),
        &ScanOptions {
            max_files: usize::MAX,
            max_file_bytes: u64::MAX,
            include_other_langs: true,
            include_tests,
            #[cfg(test)]
            max_threads: 1,
        },
        &mut paths,
    );
    paths.sort();
    paths
}

pub fn collect_source_paths(root: &Path, opts: &ScanOptions) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    walk_filtered(
        root,
        root,
        opts.include_tests,
        false,
        None,
        opts,
        &mut paths,
    );
    paths.sort();
    paths
}

fn record_source_file(
    root: &Path,
    path: PathBuf,
    name: &str,
    len: u64,
    include_tests: bool,
    exts: Option<&[&str]>,
    opts: &ScanOptions,
    out: &mut Vec<PathBuf>,
) {
    if len > opts.max_file_bytes || is_skipped_file_name(name) {
        return;
    }
    let rel = normalize_rel(root, &path);
    if let Some(allowed) = exts {
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        if !allowed.contains(&ext) {
            return;
        }
    } else if !opts.include_other_langs && !is_supported_source_lang(detect_lang(&rel)) {
        return;
    }
    if !include_tests && is_test_path(&rel) {
        return;
    }
    out.push(path);
}

fn visit_entry(
    root: &Path,
    path: PathBuf,
    include_tests: bool,
    skip_dot_dirs: bool,
    exts: Option<&[&str]>,
    opts: &ScanOptions,
    out: &mut Vec<PathBuf>,
) {
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return;
    };
    if meta.file_type().is_symlink() {
        return;
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if meta.is_dir() {
        if !is_skip_dir(name) && !(skip_dot_dirs && name.starts_with('.')) {
            walk_filtered(root, &path, include_tests, skip_dot_dirs, exts, opts, out);
        }
    } else if meta.is_file() {
        record_source_file(
            root,
            path.clone(),
            name,
            meta.len(),
            include_tests,
            exts,
            opts,
            out,
        );
    }
}

fn walk_filtered(
    root: &Path,
    dir: &Path,
    include_tests: bool,
    skip_dot_dirs: bool,
    exts: Option<&[&str]>,
    opts: &ScanOptions,
    out: &mut Vec<PathBuf>,
) {
    if out.len() >= opts.max_files {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if out.len() >= opts.max_files {
            return;
        }
        visit_entry(root, path, include_tests, skip_dot_dirs, exts, opts, out);
    }
}

pub fn normalize_rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

#[cfg(test)]
pub fn extract_facts_from_str(rel_path: &str, text: &str) -> SourceFileFacts {
    let lang = detect_lang(rel_path);
    match lang {
        SourceLang::Rust => extract_rust_facts(rel_path, text),
        _ => extract_lexical_facts(rel_path, text, lang),
    }
}

#[cfg(test)]
pub fn extract_file_facts(root: &Path, path: &Path) -> Option<SourceFileFacts> {
    let text = fs::read_to_string(path).ok()?;
    let rel = normalize_rel(root, path);
    Some(extract_facts_from_str(&rel, &text))
}

#[cfg(test)]
pub fn scan_workspace(root: &Path, opts: &ScanOptions) -> Vec<SourceFileFacts> {
    let paths = collect_source_paths(root, opts);
    if paths.len() < 32 || opts.max_threads <= 1 {
        return paths
            .iter()
            .filter_map(|p| extract_file_facts(root, p))
            .collect();
    }
    let avail = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1);
    let workers = avail.min(opts.max_threads).min(paths.len()).max(1);
    let chunk_size = paths.len().div_ceil(workers);
    let mut results = Vec::with_capacity(paths.len());
    std::thread::scope(|scope| {
        let handles: Vec<_> = paths
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .filter_map(|p| extract_file_facts(root, p))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for h in handles {
            if let Ok(part) = h.join() {
                results.extend(part);
            }
        }
    });
    results.sort_by(|a, b| a.path.cmp(&b.path));
    results
}
