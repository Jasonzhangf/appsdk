use super::policy::{SCAN_EXTS, TEST_PATH_HINTS};
pub(crate) use crate::operators::facts::mask::mask_non_code_and_cfg_test;
use crate::operators::facts::{
    comments::{has_comment_marker as fact_has_comment_marker, line_offsets},
    model::SourceLang,
    scan::{collect_files_with, normalize_rel},
    tokenize::{find_matching as fact_find_matching, split_top_level as fact_split_top_level},
};
use std::path::{Path, PathBuf};

pub(crate) fn normalize_rel_path(raw: &str) -> String {
    let mut norm = raw.trim().replace('\\', "/");
    while let Some(stripped) = norm.strip_prefix("./") {
        norm = stripped.to_string();
    }
    norm.trim_start_matches('/').to_string()
}

pub(crate) fn is_test_path(rel_path: &str) -> bool {
    let norm = format!("/{}", rel_path.replace('\\', "/"));
    if TEST_PATH_HINTS.iter().any(|h| norm.contains(h)) {
        return true;
    }
    let base = Path::new(rel_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    base.starts_with("test_")
        || base.starts_with("test-")
        || base == "tests.rs"
        || base.ends_with("_tests.rs")
}

pub(crate) fn collect_source_files(root: &Path, include_tests: bool) -> Vec<PathBuf> {
    collect_files_with(root, include_tests, true, SCAN_EXTS)
}

pub(crate) fn rel_posix(root: &Path, path: &Path) -> String {
    normalize_rel(root, path)
}

fn lang_from_flag(is_rust: bool) -> SourceLang {
    if is_rust {
        SourceLang::Rust
    } else {
        SourceLang::TypeScript
    }
}

pub(crate) struct SourceScanner<'a> {
    pub text: &'a str,
    pub is_rust: bool,
    line_starts: Vec<usize>,
}

impl<'a> SourceScanner<'a> {
    pub(crate) fn new(text: &'a str, is_rust: bool) -> Self {
        Self {
            text,
            is_rust,
            line_starts: line_offsets(text),
        }
    }

    pub(crate) fn line_of(&self, pos: usize) -> usize {
        match self.line_starts.binary_search(&pos) {
            Ok(i) => i + 1,
            Err(i) => i,
        }
    }

    pub(crate) fn find_matching(
        &self,
        open_pos: usize,
        open_ch: u8,
        close_ch: u8,
    ) -> Option<usize> {
        fact_find_matching(
            self.text,
            open_pos,
            open_ch,
            close_ch,
            lang_from_flag(self.is_rust),
        )
    }

    pub(crate) fn split_top_level(&self, start: usize, end: usize) -> Vec<String> {
        fact_split_top_level(
            &self.text[start..end],
            b',',
            false,
            lang_from_flag(self.is_rust),
        )
    }
}

pub(crate) fn has_comment_marker(text: &str, is_rust: bool, marker: &str) -> bool {
    fact_has_comment_marker(text, lang_from_flag(is_rust), marker)
}

pub(crate) fn skip_quoted(b: &[u8], pos: usize, quote: u8) -> usize {
    let mut dummy = 1usize;
    crate::operators::facts::tokenize::skip_quoted(b, pos, quote, true, &mut dummy)
}
