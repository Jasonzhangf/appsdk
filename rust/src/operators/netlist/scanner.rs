use super::policy::{SCAN_EXTS, TEST_PATH_HINTS};
use std::fs;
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
    let mut out = Vec::new();
    walk_sources(root, root, include_tests, &mut out);
    out.sort();
    out
}

fn walk_sources(root: &Path, dir: &Path, include_tests: bool, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if path.is_dir() {
            if crate::operators::facts::policy::is_skip_dir(name) || name.starts_with('.') {
                continue;
            }
            walk_sources(root, &path, include_tests, out);
        } else if path.is_file() {
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            if !SCAN_EXTS.contains(&ext) {
                continue;
            }
            let rel = rel_posix(root, &path);
            if !include_tests && is_test_path(&rel) {
                continue;
            }
            out.push(path);
        }
    }
}

pub(crate) fn rel_posix(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

pub(crate) struct SourceScanner<'a> {
    pub bytes: &'a [u8],
    pub text: &'a str,
    pub is_rust: bool,
    line_starts: Vec<usize>,
}

impl<'a> SourceScanner<'a> {
    pub(crate) fn new(text: &'a str, is_rust: bool) -> Self {
        let mut line_starts = vec![0];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i + 1);
            }
        }
        Self {
            bytes: text.as_bytes(),
            text,
            is_rust,
            line_starts,
        }
    }

    pub(crate) fn line_of(&self, pos: usize) -> usize {
        match self.line_starts.binary_search(&pos) {
            Ok(i) => i + 1,
            Err(i) => i,
        }
    }

    fn comment_end(&self, pos: usize) -> Option<usize> {
        let (b, n) = (self.bytes, self.bytes.len());
        if pos + 1 < n && b[pos] == b'/' && b[pos + 1] == b'/' {
            return Some(self.text[pos..].find('\n').map_or(n, |off| pos + off + 1));
        }
        if pos + 1 < n && b[pos] == b'/' && b[pos + 1] == b'*' {
            return Some(
                self.text[pos + 2..]
                    .find("*/")
                    .map_or(n, |off| pos + 2 + off + 2),
            );
        }
        None
    }

    fn is_raw_str_start(&self, pos: usize) -> bool {
        let (b, n) = (self.bytes, self.bytes.len());
        let starts_raw = b[pos] == b'r' || (b[pos] == b'b' && pos + 1 < n && b[pos + 1] == b'r');
        let prev_word = pos > 0 && (b[pos - 1].is_ascii_alphanumeric() || b[pos - 1] == b'_');
        starts_raw && !prev_word
    }

    fn string_or_char_end(&self, pos: usize) -> Option<usize> {
        let ch = self.bytes[pos];
        if ch == b'"' {
            return Some(skip_quoted(self.bytes, pos, b'"'));
        }
        if !self.is_rust && (ch == b'\'' || ch == b'`') {
            return Some(skip_quoted(self.bytes, pos, ch));
        }
        if self.is_rust && ch == b'\'' {
            return Some(skip_rust_char_or_lifetime(self.bytes, pos));
        }
        if self.is_rust && self.is_raw_str_start(pos) {
            return skip_rust_raw_str(self.text, pos);
        }
        None
    }

    pub(crate) fn advance_code(&self, pos: usize) -> usize {
        if pos >= self.bytes.len() {
            return self.bytes.len();
        }
        if let Some(end) = self.comment_end(pos) {
            return end;
        }
        if let Some(end) = self.string_or_char_end(pos) {
            return end;
        }
        pos + 1
    }

    pub(crate) fn find_matching(
        &self,
        open_pos: usize,
        open_ch: u8,
        close_ch: u8,
    ) -> Option<usize> {
        let (mut depth, mut pos) = (0usize, open_pos);
        while pos < self.bytes.len() {
            let nxt = self.advance_code(pos);
            if nxt != pos + 1 {
                pos = nxt;
                continue;
            }
            if self.bytes[pos] == open_ch {
                depth += 1;
            } else if self.bytes[pos] == close_ch {
                depth -= 1;
                if depth == 0 {
                    return Some(pos);
                }
            }
            pos += 1;
        }
        None
    }

    pub(crate) fn split_top_level(&self, start: usize, end: usize) -> Vec<String> {
        let mut parts = Vec::new();
        let (mut dp, mut db, mut dc) = (0usize, 0usize, 0usize);
        let (mut seg, mut pos) = (start, start);
        while pos < end {
            let nxt = self.advance_code(pos);
            if nxt != pos + 1 {
                pos = nxt;
                continue;
            }
            match self.bytes[pos] {
                b'(' => dp += 1,
                b')' => dp = dp.saturating_sub(1),
                b'[' => db += 1,
                b']' => db = db.saturating_sub(1),
                b'{' => dc += 1,
                b'}' => dc = dc.saturating_sub(1),
                b',' if dp == 0 && db == 0 && dc == 0 => {
                    let s = self.text[seg..pos].trim();
                    if !s.is_empty() {
                        parts.push(s.to_string());
                    }
                    seg = pos + 1;
                }
                _ => {}
            }
            pos += 1;
        }
        let tail = self.text[seg..end].trim();
        if !tail.is_empty() {
            parts.push(tail.to_string());
        }
        parts
    }
}

pub(crate) fn skip_quoted(b: &[u8], mut pos: usize, quote: u8) -> usize {
    pos += 1;
    while pos < b.len() {
        if b[pos] == b'\\' {
            pos += 2;
            continue;
        }
        if b[pos] == quote {
            return pos + 1;
        }
        pos += 1;
    }
    b.len()
}

fn skip_rust_char_or_lifetime(b: &[u8], pos: usize) -> usize {
    if pos + 1 >= b.len() {
        return pos + 1;
    }
    if b[pos + 1] == b'\\' {
        return skip_quoted(b, pos, b'\'');
    }
    if pos + 2 < b.len() && b[pos + 2] == b'\'' {
        return pos + 3;
    }
    pos + 1
}

fn skip_rust_raw_str(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut pos = start;
    if text[pos..].starts_with("br") {
        pos += 2;
    } else if bytes.get(pos) == Some(&b'r') {
        pos += 1;
    } else {
        return None;
    }
    let mut hashes = 0usize;
    while pos < bytes.len() && bytes[pos] == b'#' {
        hashes += 1;
        pos += 1;
    }
    if bytes.get(pos) != Some(&b'"') {
        return None;
    }
    pos += 1;
    let closing = format!("\"{}", "#".repeat(hashes));
    Some(
        text[pos..]
            .find(&closing)
            .map_or(bytes.len(), |off| pos + off + closing.len()),
    )
}

pub(crate) fn mask_non_code_and_cfg_test(text: &str, is_rust: bool) -> String {
    let scanner = SourceScanner::new(text, is_rust);
    let mut out = text.as_bytes().to_vec();
    let mut pos = 0;
    while pos < out.len() {
        let nxt = scanner.advance_code(pos);
        if nxt != pos + 1 {
            let end = nxt.min(out.len());
            mask_slice(&mut out, pos, end);
            pos = nxt;
            continue;
        }
        pos += 1;
    }
    if is_rust {
        let masked_str = String::from_utf8_lossy(&out).into_owned();
        mask_cfg_test_items(&masked_str, &mut out);
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn mask_slice(buf: &mut [u8], start: usize, end: usize) {
    for b in &mut buf[start..end] {
        if *b != b'\n' {
            *b = b' ';
        }
    }
}

pub(crate) fn has_comment_marker(text: &str, is_rust: bool, marker: &str) -> bool {
    let scanner = SourceScanner::new(text, is_rust);
    let mut pos = 0;
    while pos < scanner.bytes.len() {
        if let Some(end) = scanner.comment_end(pos) {
            if text[pos..end].contains(marker) {
                return true;
            }
            pos = end;
            continue;
        }
        pos = scanner.advance_code(pos);
    }
    false
}

fn is_cfg_test_attr(raw: &str) -> bool {
    let inner: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    inner == "cfg(test)"
}

fn skip_ws_and_attrs(masked: &str, mut cursor: usize) -> usize {
    let bytes = masked.as_bytes();
    cursor = super::checks::skip_ws(bytes, cursor);
    while cursor + 1 < bytes.len() && bytes[cursor] == b'#' && bytes[cursor + 1] == b'[' {
        let Some(e) = masked[cursor..].find(']') else {
            break;
        };
        cursor = super::checks::skip_ws(bytes, cursor + e + 1);
    }
    cursor
}

fn find_item_end(masked: &str, cursor: usize) -> usize {
    let bytes = masked.as_bytes();
    let scanner = SourceScanner::new(masked, true);
    let mut end = cursor;
    while end < bytes.len() {
        if bytes[end] == b'{' {
            return scanner
                .find_matching(end, b'{', b'}')
                .map_or(bytes.len(), |c| c + 1);
        }
        if bytes[end] == b';' {
            return end + 1;
        }
        end += 1;
    }
    end
}

fn mask_cfg_test_items(masked: &str, out: &mut [u8]) {
    let mut pos = 0;
    while let Some(rel) = masked[pos..].find("#[") {
        let attr_start = pos + rel;
        let Some(attr_end) = masked[attr_start..].find(']') else {
            break;
        };
        pos = attr_start + attr_end + 1;
        if !is_cfg_test_attr(&masked[attr_start + 2..attr_start + attr_end]) {
            continue;
        }
        let cursor = skip_ws_and_attrs(masked, pos);
        let end = find_item_end(masked, cursor);
        mask_slice(out, attr_start, end.min(out.len()));
        pos = end;
    }
}
