use super::reuse_policy::{evaluate_reuse, verdict_to_result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const BASELINE_REL_PATH: &str = ".appsdk/reuse-baseline.json";
pub(crate) const WAIVERS_REL_PATH: &str = ".appsdk/reuse-waivers.json";
pub(crate) const BASELINE_VERSION: u32 = 1;
const MIN_WAIVER_REASON_LEN: usize = 12;

const TABLE_OVERLAP_JACCARD_MIN: f64 = 0.60;
const TABLE_SUBSET_MIN_ENTRIES: usize = 3;
const TABLE_SUBSET_CONTAINMENT_MIN: f64 = 0.85;
const MAX_TABLE_OVERLAP_FINDINGS: usize = 5_000;

const CODE_DUP_MIN_TOKENS: usize = 40;
const CODE_DUP_NGRAM: usize = 5;
const CODE_DUP_JACCARD_MIN: f64 = 0.75;
const MAX_POSTING_BUCKET: usize = 2_048;
const MAX_DUPS_PER_FUNCTION: usize = 64;
const MAX_CODE_DUP_FINDINGS: usize = 10_000;

const MAX_SCAN_FILES: usize = 20_000;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

const SKIP_DIRS: &[&str] = &[
    ".git",
    ".tables",
    ".ha-scratch",
    ".worktrees",
    ".appsdk-control",
    "worktrees",
    "playground",
    ".cargo",
    ".cache",
    "tmp",
    ".tmp",
    ".pnpm-store",
    ".turbo",
    ".parcel-cache",
    ".svelte-kit",
    ".nuxt",
    "Pods",
    "DerivedData",
    "storybook-static",
    "playwright-report",
    ".mypy_cache",
    ".pytest_cache",
    "third_party",
    "site-packages",
    "__snapshots__",
    "target",
    "node_modules",
    "dist",
    "build",
    "collab",
    "vendor",
    "__pycache__",
    ".venv",
    ".next",
    ".gradle",
    "out",
    "coverage",
    "generated",
    "fixtures",
];

const SKIP_FILE_SUFFIXES: &[&str] = &[
    ".min.js",
    ".min.mjs",
    ".min.cjs",
    ".bundle.js",
    ".bundle.mjs",
    ".d.ts",
];

const RUST_EXTS: &[&str] = &["rs"];
const TS_JS_EXTS: &[&str] = &["ts", "tsx", "js", "jsx", "mjs", "cjs"];

const CANONICAL_TABLE_KINDS: &[&str] = &[
    "objects",
    "relations",
    "chips",
    "transitions",
    "decisions",
    "permissions",
    "protocols",
    "events",
    "resources",
    "config",
];

const DEPRECATED_TABLE_ALIASES: &[(&str, &str)] = &[
    ("object", "objects"),
    ("relation", "relations"),
    ("chip", "chips"),
    ("transition", "transitions"),
    ("fsm", "transitions"),
    ("decision", "decisions"),
    ("policy", "decisions"),
    ("permission", "permissions"),
    ("protocol", "protocols"),
    ("route", "protocols"),
    ("routes", "protocols"),
    ("ui", "protocols"),
    ("event", "events"),
    ("resource", "resources"),
];

const STANDARD_RUST_ROW_TYPES: &[&str] = &[
    "AliasRow",
    "PrefixRouteRow",
    "FlagRow",
    "ObjectRule",
    "RelationRule",
    "TransitionRule",
    "TransitionRow",
    "EnabledOpRow",
    "RangeBucketRow",
    "RetryBackoffRow",
];

const FSM_ROW_SUFFIXES: &[&str] = &[
    "TransitionRule",
    "EnabledOpRule",
    "TransitionRow",
    "EnabledOpRow",
];

const BOILERPLATE_FN_NAMES: &[&str] = &[
    "new",
    "default",
    "fmt",
    "as_str",
    "from",
    "into",
    "clone",
    "eq",
    "ne",
    "hash",
    "drop",
    "deref",
    "deref_mut",
    "index",
    "index_mut",
    "display",
    "debug",
    "partial_cmp",
    "cmp",
    "try_from",
    "try_into",
    "to_string",
    "as_ref",
    "as_mut",
    "borrow",
    "borrow_mut",
    "serialize",
    "deserialize",
    "main",
    "constructor",
];

const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while",
];

const TS_JS_KEYWORDS: &[&str] = &[
    "as",
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "from",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "of",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

const TS_CONTROL_KEYWORDS: &[&str] = &[
    "if", "for", "while", "switch", "catch", "with", "return", "throw", "new", "else", "do",
    "case", "function", "class",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceLang {
    Rust,
    TsJs,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ReuseFinding {
    pub fingerprint: String,
    pub code: String,
    pub category: String,
    pub location: String,
    pub related_locations: Vec<String>,
    pub detail: String,
    pub remediation: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct BaselineEntry {
    pub fingerprint: String,
    pub code: String,
    pub location: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ReuseBaseline {
    pub version: u32,
    pub findings: Vec<BaselineEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReuseWaiver {
    pub fingerprint: String,
    pub owner: String,
    pub reason: String,
}

#[derive(Clone, Debug)]
pub(crate) struct ReuseReport {
    pub status: &'static str,
    pub findings_count: usize,
    pub baseline_count: usize,
    pub waiver_count: usize,
    pub findings: Vec<ReuseFinding>,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedTableDecl {
    pub raw_kind: String,
    pub canonical_kind: Option<String>,
    pub id: String,
    pub object: String,
    pub module: String,
    pub kind_attr: String,
    pub rel_path: String,
    pub line: usize,
    pub const_name: String,
    pub entries: BTreeSet<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedChipTag {
    pub chip_id: String,
    pub rel_path: String,
    pub line: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedFunction {
    pub lang: SourceLang,
    pub name: String,
    pub rel_path: String,
    pub line: usize,
    pub signature: String,
    pub tokens: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct SourceFile {
    pub rel_path: String,
    pub lang: SourceLang,
    pub text: String,
    pub is_test_file: bool,
}

pub(crate) struct CatalogTableSummary {
    pub raw_kind: String,
    pub id: String,
    pub object: String,
    pub module: String,
    pub rel_path: String,
    pub line: usize,
    pub const_name: String,
    pub entry_count: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct CatalogFunction {
    pub name: String,
    pub rel_path: String,
    pub line: usize,
    pub signature: String,
}

pub(crate) struct CatalogIndex {
    pub tables: Vec<CatalogTableSummary>,
    pub chips: Vec<ParsedChipTag>,
    pub functions: Vec<CatalogFunction>,
}

pub(crate) struct ScanSummary {
    pub inline_waiver_findings: Vec<ReuseFinding>,
    pub table_standard_findings: Vec<ReuseFinding>,
    pub table_overlap_findings: Vec<ReuseFinding>,
    pub code_duplicate_findings: Vec<ReuseFinding>,
}

fn sha256_short(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(16);
    for b in &digest[..8] {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn file_lang(path: &Path) -> Option<SourceLang> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if RUST_EXTS.contains(&ext.as_str()) {
        Some(SourceLang::Rust)
    } else if TS_JS_EXTS.contains(&ext.as_str()) {
        Some(SourceLang::TsJs)
    } else {
        None
    }
}

fn is_test_path(rel_path: &str) -> bool {
    let lower = rel_path.to_ascii_lowercase();
    let file_name = lower.rsplit('/').next().unwrap_or(&lower);
    lower.starts_with("tests/")
        || lower.contains("/tests/")
        || file_name == "tests.rs"
        || file_name.ends_with("_test.rs")
        || file_name.ends_with("_tests.rs")
        || file_name.ends_with(".test.ts")
        || file_name.ends_with(".test.tsx")
        || file_name.ends_with(".test.js")
        || file_name.ends_with(".test.jsx")
        || file_name.ends_with(".test.mjs")
        || file_name.ends_with(".test.cjs")
        || file_name.ends_with(".spec.ts")
        || file_name.ends_with(".spec.tsx")
        || file_name.ends_with(".spec.js")
        || file_name.ends_with(".spec.jsx")
        || file_name.ends_with(".spec.mjs")
        || file_name.ends_with(".spec.cjs")
}

fn is_skipped_source_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return true;
    };
    let lower = name.to_ascii_lowercase();
    SKIP_FILE_SUFFIXES
        .iter()
        .any(|suffix| lower.ends_with(suffix))
}

fn walk_dir(dir: &Path, out: &mut Vec<PathBuf>) {
    if out.len() >= MAX_SCAN_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if out.len() >= MAX_SCAN_FILES {
            return;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if SKIP_DIRS.contains(&name) {
                continue;
            }
            walk_dir(&path, out);
        } else if meta.is_file()
            && meta.len() <= MAX_FILE_BYTES
            && file_lang(&path).is_some()
            && !is_skipped_source_name(&path)
        {
            out.push(path);
        }
    }
}

fn collect_source_paths(root: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    walk_dir(root, &mut paths);
    paths.sort();
    paths
}

fn load_single_source_file(root: &Path, path: &Path) -> Option<SourceFile> {
    let lang = file_lang(path)?;
    let text = fs::read_to_string(path).ok()?;
    let rel = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    Some(SourceFile {
        is_test_file: is_test_path(&rel),
        rel_path: rel,
        lang,
        text,
    })
}

/// Extract comments (with 1-based line numbers) and produce code with comments/strings blanked.
struct CommentSpan {
    line: usize,
    is_line_comment: bool,
    is_line_start: bool,
    text: String,
}

fn is_only_line_ws_before(bytes: &[u8], pos: usize) -> bool {
    let mut k = pos;
    while k > 0 && bytes[k - 1] != b'\n' {
        if !bytes[k - 1].is_ascii_whitespace() {
            return false;
        }
        k -= 1;
    }
    true
}

fn is_rust_char_literal_end(bytes: &[u8], start: usize) -> Option<usize> {
    // start points at opening '\''
    if start + 1 >= bytes.len() {
        return None;
    }
    if bytes[start + 1] == b'\\' {
        let mut j = start + 2;
        while j < bytes.len() && j <= start + 12 {
            if bytes[j] == b'\'' {
                return Some(j + 1);
            }
            if bytes[j] == b'\n' {
                return None;
            }
            j += 1;
        }
        None
    } else {
        // UTF-8 char followed by '\''
        let s = std::str::from_utf8(&bytes[start + 1..]).ok()?;
        let ch = s.chars().next()?;
        let end = start + 1 + ch.len_utf8();
        if end < bytes.len() && bytes[end] == b'\'' {
            Some(end + 1)
        } else {
            None
        }
    }
}

fn rust_raw_string_hashes(bytes: &[u8], start: usize) -> Option<(usize, usize)> {
    // start points at 'r' or 'b' followed by 'r'
    let mut i = start;
    if bytes[i] == b'b' {
        i += 1;
        if i >= bytes.len() || bytes[i] != b'r' {
            return None;
        }
    }
    if bytes[i] != b'r' {
        return None;
    }
    if start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        return None;
    }
    i += 1;
    let mut hashes = 0usize;
    while i < bytes.len() && bytes[i] == b'#' {
        hashes += 1;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'"' {
        Some((i + 1, hashes))
    } else {
        None
    }
}

fn extract_comments(text: &str, lang: SourceLang) -> Vec<CommentSpan> {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut comments = Vec::new();
    while i < n {
        let b = bytes[i];
        if b == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        // Raw string literal in Rust
        if lang == SourceLang::Rust && (b == b'r' || b == b'b') {
            if let Some((body_start, hashes)) = rust_raw_string_hashes(bytes, i) {
                i = body_start;
                while i < n {
                    if bytes[i] == b'\n' {
                        line += 1;
                    }
                    if bytes[i] == b'"' {
                        let mut ok = true;
                        for k in 0..hashes {
                            if i + 1 + k >= n || bytes[i + 1 + k] != b'#' {
                                ok = false;
                                break;
                            }
                        }
                        if ok {
                            i += 1 + hashes;
                            break;
                        }
                    }
                    i += 1;
                }
                continue;
            }
        }
        // Line comment
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            let start_line = line;
            let at_start = is_only_line_ws_before(bytes, i);
            let start = i + 2;
            i += 2;
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            let slice = String::from_utf8_lossy(&bytes[start..i]).into_owned();
            comments.push(CommentSpan {
                line: start_line,
                is_line_comment: true,
                is_line_start: at_start,
                text: slice,
            });
            continue;
        }
        // Block comment
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            let start_line = line;
            let at_start = is_only_line_ws_before(bytes, i);
            let start = i + 2;
            i += 2;
            let mut depth = 1usize;
            while i < n && depth > 0 {
                if bytes[i] == b'\n' {
                    line += 1;
                }
                if lang == SourceLang::Rust && bytes[i] == b'/' && i + 1 < n && bytes[i + 1] == b'*'
                {
                    depth += 1;
                    i += 2;
                    continue;
                }
                if bytes[i] == b'*' && i + 1 < n && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                    continue;
                }
                i += 1;
            }
            let end = if depth == 0 && i >= 2 { i - 2 } else { i };
            let slice = String::from_utf8_lossy(&bytes[start..end]).into_owned();
            comments.push(CommentSpan {
                line: start_line,
                is_line_comment: false,
                is_line_start: at_start,
                text: slice,
            });
            continue;
        }
        // Double-quoted string
        if b == b'"' {
            i += 1;
            while i < n {
                if bytes[i] == b'\n' {
                    line += 1;
                }
                if bytes[i] == b'\\' {
                    if i + 1 < n && bytes[i + 1] == b'\n' {
                        line += 1;
                    }
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        // Single-quoted string (TS/JS) or char literal (Rust)
        if b == b'\'' {
            if lang == SourceLang::Rust {
                if let Some(end) = is_rust_char_literal_end(bytes, i) {
                    i = end;
                    continue;
                }
                // Lifetime token: advance past '\''
                i += 1;
                continue;
            } else {
                i += 1;
                while i < n {
                    if bytes[i] == b'\n' {
                        line += 1;
                    }
                    if bytes[i] == b'\\' {
                        if i + 1 < n && bytes[i + 1] == b'\n' {
                            line += 1;
                        }
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'\'' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
        }
        // Template literal (TS/JS)
        if lang == SourceLang::TsJs && b == b'`' {
            i += 1;
            while i < n {
                if bytes[i] == b'\n' {
                    line += 1;
                }
                if bytes[i] == b'\\' {
                    if i + 1 < n && bytes[i + 1] == b'\n' {
                        line += 1;
                    }
                    i += 2;
                    continue;
                }
                if bytes[i] == b'`' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    comments
}

fn check_inline_waivers(file: &SourceFile, out: &mut Vec<ReuseFinding>) {
    let needle = "@reuse:waiver";
    for comment in extract_comments(&file.text, file.lang) {
        if comment.text.to_ascii_lowercase().contains(needle) {
            let loc = format!("{}:{}", file.rel_path, comment.line);
            let fp = sha256_short(&format!("INLINE_WAIVER|{}|{}", file.rel_path, comment.line));
            out.push(ReuseFinding {
                fingerprint: fp,
                code: "REUSE_INLINE_WAIVER_FORBIDDEN".into(),
                category: "inline_waiver".into(),
                location: loc,
                related_locations: Vec::new(),
                detail: "inline @reuse:waiver comment is forbidden".into(),
                remediation: format!(
                    "Remove the inline comment and record justified waivers in {WAIVERS_REL_PATH} with fingerprint, owner, and reason (>= {MIN_WAIVER_REASON_LEN} chars)."
                ),
            });
        }
    }
}

fn parse_tag_attrs(raw: &str) -> (BTreeMap<String, String>, Option<String>) {
    let mut attrs = BTreeMap::new();
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let n = bytes.len();
    while i < n {
        while i < n && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= n {
            break;
        }
        let key_start = i;
        while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'-') {
            i += 1;
        }
        if i == key_start || i >= n || bytes[i] != b'=' {
            let bad = String::from_utf8_lossy(&bytes[key_start..n])
                .trim()
                .to_string();
            return (
                attrs,
                Some(format!("invalid attribute token '{bad}' in @table header")),
            );
        }
        let key = String::from_utf8_lossy(&bytes[key_start..i]).to_ascii_lowercase();
        i += 1; // skip '='
        if i >= n {
            return (attrs, Some(format!("missing value for attribute '{key}'")));
        }
        let val = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            i += 1;
            let v_start = i;
            while i < n && bytes[i] != quote {
                i += 1;
            }
            if i >= n {
                return (attrs, Some(format!("unclosed quote in attribute '{key}'")));
            }
            let v = String::from_utf8_lossy(&bytes[v_start..i]).into_owned();
            i += 1;
            v
        } else {
            let v_start = i;
            while i < n && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            String::from_utf8_lossy(&bytes[v_start..i]).into_owned()
        };
        if key == "id" && val.trim().is_empty() {
            return (attrs, Some("empty id= attribute in @table header".into()));
        }
        attrs.insert(key, val);
    }
    (attrs, None)
}

fn parse_rust_structs(text: &str) -> BTreeMap<String, Vec<(String, String)>> {
    let mut structs = BTreeMap::new();
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    while i < n {
        if bytes[i] == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'"' {
            i += 1;
            while i < n {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if bytes[i..].starts_with(b"struct")
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
            && i + 6 < n
            && bytes[i + 6].is_ascii_whitespace()
        {
            let mut j = i + 6;
            while j < n && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            let name_start = j;
            while j < n && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            let name = String::from_utf8_lossy(&bytes[name_start..j]).into_owned();
            if name.is_empty() || !name.as_bytes()[0].is_ascii_uppercase() {
                i = j;
                continue;
            }
            while j < n && bytes[j] != b'{' && bytes[j] != b';' {
                j += 1;
            }
            if j < n && bytes[j] == b'{' {
                if let Some((body, end)) = extract_balanced(text, j, b'{', b'}', SourceLang::Rust) {
                    let mut fields = Vec::new();
                    let cleaned = strip_comments_preserving_strings(&body, SourceLang::Rust);
                    for part in split_top_level_fields(&cleaned) {
                        let trimmed = part.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        // Strip leading #[...] attributes
                        let mut rest = trimmed;
                        while rest.starts_with("#[") {
                            if let Some(close) = rest.find(']') {
                                rest = rest[close + 1..].trim();
                            } else {
                                break;
                            }
                        }
                        if let Some((lhs, rhs)) = rest.split_once(':') {
                            let fname = lhs
                                .split_whitespace()
                                .last()
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            let ftype = rhs.split_whitespace().collect::<Vec<_>>().join(" ");
                            if !fname.is_empty()
                                && fname
                                    .bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                                && !ftype.is_empty()
                            {
                                fields.push((fname, ftype));
                            }
                        }
                    }
                    structs.insert(name, fields);
                    i = end + 1;
                    continue;
                }
            }
            i = j + 1;
            continue;
        }
        i += 1;
    }
    structs
}

fn extract_balanced(
    text: &str,
    open_pos: usize,
    open_b: u8,
    close_b: u8,
    lang: SourceLang,
) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    let n = bytes.len();
    if open_pos >= n || bytes[open_pos] != open_b {
        return None;
    }
    let mut i = open_pos + 1;
    let mut depth = 1usize;
    while i < n {
        let b = bytes[i];
        if lang == SourceLang::Rust && (b == b'r' || b == b'b') {
            if let Some((body_start, hashes)) = rust_raw_string_hashes(bytes, i) {
                i = body_start;
                while i < n {
                    if bytes[i] == b'"' {
                        let mut ok = true;
                        for k in 0..hashes {
                            if i + 1 + k >= n || bytes[i + 1 + k] != b'#' {
                                ok = false;
                                break;
                            }
                        }
                        if ok {
                            i += 1 + hashes;
                            break;
                        }
                    }
                    i += 1;
                }
                continue;
            }
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            i += 2;
            let mut cdepth = 1usize;
            while i < n && cdepth > 0 {
                if lang == SourceLang::Rust && bytes[i] == b'/' && i + 1 < n && bytes[i + 1] == b'*'
                {
                    cdepth += 1;
                    i += 2;
                    continue;
                }
                if bytes[i] == b'*' && i + 1 < n && bytes[i + 1] == b'/' {
                    cdepth -= 1;
                    i += 2;
                    continue;
                }
                i += 1;
            }
            continue;
        }
        if b == b'"' {
            i += 1;
            while i < n {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if b == b'\'' {
            if lang == SourceLang::Rust {
                if let Some(end) = is_rust_char_literal_end(bytes, i) {
                    i = end;
                    continue;
                }
                i += 1;
                continue;
            } else {
                i += 1;
                while i < n {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'\'' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
        }
        if lang == SourceLang::TsJs && b == b'`' {
            i += 1;
            while i < n {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'`' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if b == open_b {
            depth += 1;
        } else if b == close_b {
            depth -= 1;
            if depth == 0 {
                let body = String::from_utf8_lossy(&bytes[open_pos + 1..i]).into_owned();
                return Some((body, i));
            }
        }
        i += 1;
    }
    None
}

fn strip_comments_preserving_strings(text: &str, lang: SourceLang) -> String {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut out = Vec::with_capacity(n);
    let mut i = 0usize;
    while i < n {
        let b = bytes[i];
        if lang == SourceLang::Rust && (b == b'r' || b == b'b') {
            if let Some((body_start, hashes)) = rust_raw_string_hashes(bytes, i) {
                let start = i;
                i = body_start;
                while i < n {
                    if bytes[i] == b'"' {
                        let mut ok = true;
                        for k in 0..hashes {
                            if i + 1 + k >= n || bytes[i + 1 + k] != b'#' {
                                ok = false;
                                break;
                            }
                        }
                        if ok {
                            i += 1 + hashes;
                            break;
                        }
                    }
                    i += 1;
                }
                out.extend_from_slice(&bytes[start..i]);
                continue;
            }
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            i += 2;
            let mut depth = 1usize;
            while i < n && depth > 0 {
                if lang == SourceLang::Rust && bytes[i] == b'/' && i + 1 < n && bytes[i + 1] == b'*'
                {
                    depth += 1;
                    i += 2;
                    continue;
                }
                if bytes[i] == b'*' && i + 1 < n && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                    continue;
                }
                if bytes[i] == b'\n' {
                    out.push(b'\n');
                }
                i += 1;
            }
            out.push(b' ');
            continue;
        }
        if b == b'"' {
            let start = i;
            i += 1;
            while i < n {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.extend_from_slice(&bytes[start..i]);
            continue;
        }
        if b == b'\'' {
            if lang == SourceLang::Rust {
                if let Some(end) = is_rust_char_literal_end(bytes, i) {
                    out.extend_from_slice(&bytes[i..end]);
                    i = end;
                    continue;
                }
                out.push(b);
                i += 1;
                continue;
            } else {
                let start = i;
                i += 1;
                while i < n {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'\'' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                out.extend_from_slice(&bytes[start..i]);
                continue;
            }
        }
        if lang == SourceLang::TsJs && b == b'`' {
            let start = i;
            i += 1;
            while i < n {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'`' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.extend_from_slice(&bytes[start..i]);
            continue;
        }
        out.push(b);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn split_top_level_fields(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = body.as_bytes();
    let mut start = 0usize;
    let mut angle = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' | b'`'
                if bytes[i] != b'\'' || is_rust_char_literal_end(bytes, i).is_some() =>
            {
                let q = bytes[i];
                if q == b'\'' {
                    if let Some(end) = is_rust_char_literal_end(bytes, i) {
                        i = end;
                        continue;
                    }
                }
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == q {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
            b'<' => angle += 1,
            b'>' => angle = angle.saturating_sub(1),
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b',' if angle == 0 && paren == 0 && bracket == 0 && brace == 0 => {
                let piece = body[start..i].trim();
                if !piece.is_empty() {
                    out.push(piece.to_string());
                }
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    let tail = body[start..].trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

fn split_top_level_commas(body: &str, lang: SourceLang) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = body.as_bytes();
    let mut start = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if lang == SourceLang::Rust && (b == b'r' || b == b'b') {
            if let Some((body_start, hashes)) = rust_raw_string_hashes(bytes, i) {
                i = body_start;
                while i < bytes.len() {
                    if bytes[i] == b'"' {
                        let mut ok = true;
                        for k in 0..hashes {
                            if i + 1 + k >= bytes.len() || bytes[i + 1 + k] != b'#' {
                                ok = false;
                                break;
                            }
                        }
                        if ok {
                            i += 1 + hashes;
                            break;
                        }
                    }
                    i += 1;
                }
                continue;
            }
        }
        if b == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if b == b'\'' {
            if lang == SourceLang::Rust {
                if let Some(end) = is_rust_char_literal_end(bytes, i) {
                    i = end;
                    continue;
                }
                i += 1;
                continue;
            } else {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'\'' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
        }
        if lang == SourceLang::TsJs && b == b'`' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'`' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        match b {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b',' if paren == 0 && bracket == 0 && brace == 0 => {
                let piece = body[start..i].trim();
                if !piece.is_empty() {
                    out.push(piece.to_string());
                }
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    let tail = body[start..].trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

fn canonical_kind(raw: &str) -> Option<&'static str> {
    if let Some(k) = CANONICAL_TABLE_KINDS.iter().find(|k| **k == raw) {
        return Some(*k);
    }
    None
}

fn alias_target(raw: &str) -> Option<&'static str> {
    DEPRECATED_TABLE_ALIASES
        .iter()
        .find(|(alias, _)| *alias == raw)
        .map(|(_, target)| *target)
}

fn is_scalar_rust_key(ty: &str) -> bool {
    let t = ty.trim();
    if matches!(
        t,
        "str"
            | "String"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "usize"
            | "isize"
            | "char"
            | "bool"
    ) {
        return true;
    }
    if let Some(rest) = t.strip_prefix('&') {
        let rest = rest.trim_start();
        let rest = if rest.starts_with('\'') {
            rest.split_once(char::is_whitespace)
                .map(|(_, after)| after.trim())
                .unwrap_or("")
        } else {
            rest
        };
        if rest == "str" {
            return true;
        }
    }
    let mut chars = t.chars();
    if let Some(first) = chars.next() {
        first.is_ascii_uppercase() && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    } else {
        false
    }
}

fn is_plain_str_slice_elem(elem: &str) -> bool {
    let t = elem.trim();
    if let Some(rest) = t.strip_prefix('&') {
        let rest = rest.trim_start();
        let rest = if rest.starts_with('\'') {
            rest.split_once(char::is_whitespace)
                .map(|(_, after)| after.trim())
                .unwrap_or("")
        } else {
            rest
        };
        return rest == "str";
    }
    false
}

fn parse_rust_const_decl(decl_head: &str) -> Option<(String, String)> {
    let trimmed = decl_head.trim();
    let rest = if let Some(after_pub) = trimmed.strip_prefix("pub") {
        let mut r = after_pub.trim_start();
        if r.starts_with('(') {
            let close = r.find(')')?;
            r = r[close + 1..].trim_start();
        }
        r
    } else {
        trimmed
    };
    let rest = rest
        .strip_prefix("const ")
        .or_else(|| rest.strip_prefix("static "))?
        .trim_start();
    let (name, after_name) = rest.split_once(':')?;
    let name = name.trim();
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return None;
    }
    let (ty, _) = after_name.split_once('=')?;
    let ty = ty.trim();
    let after_amp = ty.strip_prefix('&')?.trim_start();
    let after_lt = if after_amp.starts_with('\'') {
        after_amp
            .split_once(char::is_whitespace)
            .map(|(_, r)| r.trim_start())?
    } else {
        after_amp
    };
    let inner = after_lt.strip_prefix('[')?.strip_suffix(']')?.trim();
    Some((name.to_string(), inner.to_string()))
}

fn parse_ts_const_name(decl_head: &str) -> Option<String> {
    let mut rest = decl_head.trim();
    if let Some(after) = rest.strip_prefix("export ") {
        rest = after.trim_start();
    }
    if let Some(after) = rest
        .strip_prefix("const ")
        .or_else(|| rest.strip_prefix("let "))
        .or_else(|| rest.strip_prefix("var "))
    {
        let name: String = after
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$')
            .collect();
        if !name.is_empty() {
            return Some(name);
        }
    }
    None
}

fn normalize_atom(s: &str) -> String {
    let mut t = s.trim();
    while t.ends_with("as const") {
        t = t[..t.len() - "as const".len()].trim();
    }
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"'))
            || (t.starts_with('\'') && t.ends_with('\''))
            || (t.starts_with('`') && t.ends_with('`')))
    {
        t = &t[1..t.len() - 1];
    }
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn normalize_entry_item(raw: &str, lang: SourceLang) -> String {
    let cleaned = strip_comments_preserving_strings(raw, lang);
    let mut t = cleaned.trim();
    while t.ends_with("as const") {
        t = t[..t.len() - "as const".len()].trim();
    }
    // Struct literal `TypeName { k: v, ... }` or plain object `{ k: v, ... }`
    let brace_inner = if t.starts_with('{') && t.ends_with('}') {
        Some(&t[1..t.len() - 1])
    } else if let Some(pos) = t.find('{') {
        let prefix = t[..pos].trim();
        if !prefix.is_empty()
            && prefix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b':')
            && t.ends_with('}')
        {
            Some(&t[pos + 1..t.len() - 1])
        } else {
            None
        }
    } else {
        None
    };
    if let Some(inner) = brace_inner {
        let mut kvs = Vec::new();
        for pair in split_top_level_commas(inner, lang) {
            // Match single ':' (not '::')
            if let Some(colon_idx) = find_single_colon(&pair) {
                let k = normalize_atom(&pair[..colon_idx]).to_ascii_lowercase();
                let v = normalize_atom(&pair[colon_idx + 1..]);
                kvs.push(format!("{k}={v}"));
            } else {
                kvs.push(normalize_atom(&pair));
            }
        }
        kvs.sort();
        return format!("{{{}}}", kvs.join(","));
    }
    // Constructor call `Rule::new(...)` or tuple `(...)` or array `[...]`
    let seq_inner =
        if (t.starts_with('(') && t.ends_with(')')) || (t.starts_with('[') && t.ends_with(']')) {
            Some(&t[1..t.len() - 1])
        } else if let Some(pos) = t.find('(') {
            let prefix = t[..pos].trim();
            if !prefix.is_empty()
                && prefix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b':')
                && t.ends_with(')')
            {
                Some(&t[pos + 1..t.len() - 1])
            } else {
                None
            }
        } else {
            None
        };
    if let Some(inner) = seq_inner {
        let parts: Vec<String> = split_top_level_commas(inner, lang)
            .into_iter()
            .map(|p| normalize_atom(&p))
            .collect();
        return format!("({})", parts.join(","));
    }
    // Object property map entry `key: value`
    if let Some(colon_idx) = find_single_colon(t) {
        let k = normalize_atom(&t[..colon_idx]);
        let v = normalize_entry_item(&t[colon_idx + 1..], lang);
        return format!("{k}=>{v}");
    }
    normalize_atom(t)
}

fn find_single_colon(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' | b'`' => {
                let q = bytes[i];
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == q {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b':' if paren == 0 && bracket == 0 && brace == 0 => {
                let prev_colon = i > 0 && bytes[i - 1] == b':';
                let next_colon = i + 1 < bytes.len() && bytes[i + 1] == b':';
                if !prev_colon && !next_colon {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn locate_container(text: &str, eq_pos: usize, lang: SourceLang) -> Option<(u8, String)> {
    let bytes = text.as_bytes();
    let limit = (eq_pos + 800).min(bytes.len());
    let mut i = eq_pos + 1;
    while i < limit {
        let b = bytes[i];
        if b == b';' {
            return None;
        }
        if b == b'[' {
            let (inner, _) = extract_balanced(text, i, b'[', b']', lang)?;
            return Some((b'[', inner));
        }
        if b == b'{' {
            let (inner, _) = extract_balanced(text, i, b'{', b'}', lang)?;
            return Some((b'{', inner));
        }
        if b == b'(' {
            let (inner, _) = extract_balanced(text, i, b'(', b')', lang)?;
            let trimmed = inner.trim_start();
            if trimmed.starts_with('[') {
                let off = inner.find('[')?;
                let (nested, _) = extract_balanced(&inner, off, b'[', b']', lang)?;
                return Some((b'[', nested));
            }
            if trimmed.starts_with('{') {
                let off = inner.find('{')?;
                let (nested, _) = extract_balanced(&inner, off, b'{', b'}', lang)?;
                return Some((b'{', nested));
            }
            return Some((b'(', inner));
        }
        i += 1;
    }
    None
}

fn extract_table_entries(text: &str, eq_pos: usize, lang: SourceLang) -> BTreeSet<String> {
    let Some((_, body)) = locate_container(text, eq_pos, lang) else {
        return BTreeSet::new();
    };
    let cleaned = strip_comments_preserving_strings(&body, lang);
    let mut entries = BTreeSet::new();
    for item in split_top_level_commas(&cleaned, lang) {
        let norm = normalize_entry_item(&item, lang);
        if !norm.is_empty() {
            entries.insert(norm);
        }
    }
    entries
}

fn is_all_true_bool_tuples(text: &str, eq_pos: usize, lang: SourceLang) -> bool {
    let Some((_, body)) = locate_container(text, eq_pos, lang) else {
        return false;
    };
    let cleaned = strip_comments_preserving_strings(&body, lang);
    let items = split_top_level_commas(&cleaned, lang);
    if items.is_empty() {
        return false;
    }
    for item in items {
        let trimmed = item.trim();
        let inner = match trimmed.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
            Some(s) => s,
            None => return false,
        };
        let parts = split_top_level_commas(inner, lang);
        if parts.len() != 2 || parts[1].trim() != "true" {
            return false;
        }
    }
    true
}

fn scan_tables_and_chips(
    file: &SourceFile,
    tables_out: &mut Vec<ParsedTableDecl>,
    chips_out: &mut Vec<ParsedChipTag>,
    std_findings: &mut Vec<ReuseFinding>,
) {
    let rust_structs = if file.lang == SourceLang::Rust {
        parse_rust_structs(&file.text)
    } else {
        BTreeMap::new()
    };

    let lines: Vec<&str> = file.text.lines().collect();
    let mut line_offsets = Vec::with_capacity(lines.len() + 1);
    let mut offset = 0usize;
    for ln in file.text.split_inclusive('\n') {
        line_offsets.push(offset);
        offset += ln.len();
    }
    if line_offsets.len() < lines.len() {
        line_offsets.push(offset);
    }

    let comment_lines: BTreeMap<usize, String> = extract_comments(&file.text, file.lang)
        .into_iter()
        .filter(|c| c.is_line_comment && c.is_line_start)
        .map(|c| (c.line, c.text))
        .collect();

    for (lineno, after_comment) in comment_lines {
        let idx = lineno - 1;

        // @chip:<id> annotations (only real line-start comments, never inside strings)
        let after_ws = after_comment.trim_start();
        if let Some(rest) = after_ws.strip_prefix("@chip:") {
            let chip_tok = rest.split_whitespace().next().unwrap_or("").trim();
            if !chip_tok.is_empty() {
                chips_out.push(ParsedChipTag {
                    chip_id: chip_tok.to_string(),
                    rel_path: file.rel_path.clone(),
                    line: lineno,
                });
            }
            continue;
        }

        // Match @table:<kind> annotations (only real line-start comments, never inside strings)
        let Some(rest) = after_ws.strip_prefix("@table:") else {
            continue;
        };
        let kind_len = rest
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
            .count();
        let raw_kind = rest[..kind_len].to_ascii_lowercase();
        let attr_str = &rest[kind_len..];
        let loc = format!("{}:{}", file.rel_path, lineno);

        if raw_kind.is_empty() {
            let fp = sha256_short(&format!(
                "TABLE_INVALID_HEADER|{}|{}",
                file.rel_path, lineno
            ));
            std_findings.push(ReuseFinding {
                fingerprint: fp,
                code: "TABLE_INVALID_HEADER".into(),
                category: "table_standard".into(),
                location: loc.clone(),
                related_locations: Vec::new(),
                detail: "malformed @table: header with missing table kind".into(),
                remediation: "Use one of the 10 canonical @table:<kind> headers from table-spec.md; run `appsdk catalog search <table>` to reuse existing tables.".into(),
            });
            continue;
        }

        let (attrs, header_err) = parse_tag_attrs(attr_str);
        if let Some(err) = &header_err {
            let fp = sha256_short(&format!(
                "TABLE_INVALID_HEADER|{}|{}|{raw_kind}",
                file.rel_path, lineno
            ));
            std_findings.push(ReuseFinding {
                fingerprint: fp,
                code: "TABLE_INVALID_HEADER".into(),
                category: "table_standard".into(),
                location: loc.clone(),
                related_locations: Vec::new(),
                detail: err.clone(),
                remediation:
                    "Fix @table header attributes to valid key=value tokens (see table-spec.md)."
                        .into(),
            });
        }

        let canon = if let Some(c) = canonical_kind(&raw_kind) {
            Some(c)
        } else if let Some(target) = alias_target(&raw_kind) {
            let fp = sha256_short(&format!(
                "TABLE_ALIAS_DEPRECATED|{}|{}|{raw_kind}",
                file.rel_path, lineno
            ));
            std_findings.push(ReuseFinding {
                fingerprint: fp,
                code: "TABLE_ALIAS_DEPRECATED".into(),
                category: "table_standard".into(),
                location: loc.clone(),
                related_locations: Vec::new(),
                detail: format!("@table:{raw_kind} is deprecated; use @table:{target}"),
                remediation: format!(
                    "Replace @table:{raw_kind} with @table:{target}; run `appsdk catalog search {target}` to check existing tables."
                ),
            });
            Some(target)
        } else {
            let fp = sha256_short(&format!(
                "TABLE_UNKNOWN_KIND|{}|{}|{raw_kind}",
                file.rel_path, lineno
            ));
            std_findings.push(ReuseFinding {
                fingerprint: fp,
                code: "TABLE_UNKNOWN_KIND".into(),
                category: "table_standard".into(),
                location: loc.clone(),
                related_locations: Vec::new(),
                detail: format!(
                    "unknown @table:{raw_kind}; allowed: {}",
                    CANONICAL_TABLE_KINDS.join(", ")
                ),
                remediation: "Reclassify under one of the 10 canonical @table:* kinds or remove @table:* if it is a plain constant.".into(),
            });
            None
        };

        // Locate following const/static declaration (allow doc/cfg attributes in between)
        let mut decl_buf = String::new();
        let mut eq_global_pos: Option<usize> = None;
        for next_idx in (idx + 1)..lines.len().min(idx + 13) {
            let ln = lines[next_idx];
            let s = ln.trim();
            if s.is_empty() || s.starts_with("//") || s.starts_with("#[") {
                continue;
            }
            if !decl_buf.is_empty() {
                decl_buf.push(' ');
            }
            decl_buf.push_str(s);
            if let Some(eq_rel) = ln.find('=') {
                eq_global_pos = Some(line_offsets[next_idx] + eq_rel);
                break;
            }
        }

        let mut const_name = String::new();
        let mut entries = BTreeSet::new();
        if let Some(eq_pos) = eq_global_pos {
            entries = extract_table_entries(&file.text, eq_pos, file.lang);
        }

        if file.lang == SourceLang::Rust {
            if let Some((cname, elem_ty)) = parse_rust_const_decl(&decl_buf) {
                const_name = cname;
                if let Some(canonical_kind) = canon {
                    let elem_base = elem_ty.split(['<', '(', ' ']).next().unwrap_or("").trim();

                    // Misclassified constant list / all-true whitelist
                    if canonical_kind == "decisions" {
                        if is_plain_str_slice_elem(&elem_ty) {
                            let fp = sha256_short(&format!(
                                "TABLE_MISCLASSIFIED_CONSTANT_LIST|{}|{const_name}",
                                file.rel_path
                            ));
                            std_findings.push(ReuseFinding {
                                fingerprint: fp,
                                code: "TABLE_MISCLASSIFIED_CONSTANT_LIST".into(),
                                category: "table_standard".into(),
                                location: loc.clone(),
                                related_locations: Vec::new(),
                                detail: format!(
                                    "@table:decisions annotates plain string slice `&[{elem_ty}]`; drop @table:*"
                                ),
                                remediation: "Remove @table:decisions from plain constant lists; check `appsdk catalog search` before creating new lists.".into(),
                            });
                        } else if elem_ty.starts_with('(') && elem_ty.ends_with(')') {
                            let tup_parts = split_top_level_fields(&elem_ty[1..elem_ty.len() - 1]);
                            if tup_parts.len() == 2
                                && tup_parts[1].trim() == "bool"
                                && !tup_parts[0].trim().starts_with('(')
                                && !tup_parts[0].trim().starts_with("&[")
                            {
                                if let Some(eq_pos) = eq_global_pos {
                                    if is_all_true_bool_tuples(&file.text, eq_pos, file.lang) {
                                        let fp = sha256_short(&format!(
                                            "TABLE_MISCLASSIFIED_CONSTANT_LIST|{}|{const_name}",
                                            file.rel_path
                                        ));
                                        std_findings.push(ReuseFinding {
                                            fingerprint: fp,
                                            code: "TABLE_MISCLASSIFIED_CONSTANT_LIST".into(),
                                            category: "table_standard".into(),
                                            location: loc.clone(),
                                            related_locations: Vec::new(),
                                            detail: format!(
                                                "@table:decisions annotates all-`true` whitelist `&[{elem_ty}]`; use plain `const &[{}]`",
                                                tup_parts[0].trim()
                                            ),
                                            remediation: "Use a plain `const &[T]` slice without @table:decisions and `lut::contains_key` if lookup is needed.".into(),
                                        });
                                    }
                                }
                            }
                        }
                    }

                    if STANDARD_RUST_ROW_TYPES.contains(&elem_base) {
                        if canonical_kind == "decisions"
                            && matches!(
                                elem_base,
                                "TransitionRule" | "TransitionRow" | "EnabledOpRow"
                            )
                        {
                            let fp = sha256_short(&format!(
                                "TABLE_BESPOKE_FSM_ROW|{}|{const_name}",
                                file.rel_path
                            ));
                            std_findings.push(ReuseFinding {
                                fingerprint: fp,
                                code: "TABLE_BESPOKE_FSM_ROW".into(),
                                category: "table_standard".into(),
                                location: loc.clone(),
                                related_locations: Vec::new(),
                                detail: format!(
                                    "`{elem_base}` belongs under @table:transitions, not @table:decisions"
                                ),
                                remediation: "Move FSM row declarations under @table:transitions (see table-spec.md).".into(),
                            });
                        }
                    } else if let Some(fields) = rust_structs.get(elem_base) {
                        let field_names: BTreeSet<&str> =
                            fields.iter().map(|(n, _)| n.as_str()).collect();
                        let field_types: Vec<&str> =
                            fields.iter().map(|(_, t)| t.as_str()).collect();

                        if fields.len() == 1 {
                            let fp = sha256_short(&format!(
                                "TABLE_SINGLE_FIELD_WRAPPER|{}|{elem_base}|{const_name}",
                                file.rel_path
                            ));
                            std_findings.push(ReuseFinding {
                                fingerprint: fp,
                                code: "TABLE_SINGLE_FIELD_WRAPPER".into(),
                                category: "table_standard".into(),
                                location: loc.clone(),
                                related_locations: Vec::new(),
                                detail: format!(
                                    "struct `{elem_base}` wraps a single field `{}: {}`; use plain `const &[{}]`",
                                    fields[0].0, fields[0].1, fields[0].1
                                ),
                                remediation: "Delete the 1-field wrapper struct and use a plain slice (see table-spec.md).".into(),
                            });
                        } else if canonical_kind == "decisions"
                            && field_types.iter().any(|t| t.contains("[Option<bool>;"))
                        {
                            let fp = sha256_short(&format!(
                                "TABLE_BESPOKE_FLAG_ROW|{}|{elem_base}|{const_name}",
                                file.rel_path
                            ));
                            std_findings.push(ReuseFinding {
                                fingerprint: fp,
                                code: "TABLE_BESPOKE_FLAG_ROW".into(),
                                category: "table_standard".into(),
                                location: loc.clone(),
                                related_locations: Vec::new(),
                                detail: format!(
                                    "struct `{elem_base}` duplicates `FlagRow<O, N>`; reuse `pipeline_runtime::operators::flag_lut::FlagRow`"
                                ),
                                remediation: "Replace custom flag row struct with `pipeline_runtime::operators::flag_lut::FlagRow<O, N>` (run `appsdk catalog search FlagRow`).".into(),
                            });
                        } else if canonical_kind == "decisions"
                            && ((field_names.contains("allowed_states")
                                && field_names.contains("op"))
                                || (field_names.contains("states")
                                    && field_names.contains("op")
                                    && field_names.contains("action"))
                                || FSM_ROW_SUFFIXES.iter().any(|s| elem_base.ends_with(s)))
                        {
                            let fp = sha256_short(&format!(
                                "TABLE_BESPOKE_FSM_ROW|{}|{elem_base}|{const_name}",
                                file.rel_path
                            ));
                            std_findings.push(ReuseFinding {
                                fingerprint: fp,
                                code: "TABLE_BESPOKE_FSM_ROW".into(),
                                category: "table_standard".into(),
                                location: loc.clone(),
                                related_locations: Vec::new(),
                                detail: format!(
                                    "struct `{elem_base}` under @table:decisions looks like FSM/enabled_ops; move to @table:transitions and reuse TransitionRow/EnabledOpRow/TransitionRule"
                                ),
                                remediation: "Move to @table:transitions and reuse standard FSM row types (run `appsdk catalog search Transition`).".into(),
                            });
                        } else if fields.len() == 2 {
                            let t0 = &fields[0].1;
                            let t1 = &fields[1].1;
                            if is_scalar_rust_key(t0)
                                && !t1.contains("[Option<bool>;")
                                && !t1.starts_with("&[")
                                && !t1.starts_with("&'static [")
                            {
                                let fp = sha256_short(&format!(
                                    "TABLE_KV_WRAPPER_STRUCT|{}|{elem_base}|{const_name}",
                                    file.rel_path
                                ));
                                std_findings.push(ReuseFinding {
                                    fingerprint: fp,
                                    code: "TABLE_KV_WRAPPER_STRUCT".into(),
                                    category: "table_standard".into(),
                                    location: loc.clone(),
                                    related_locations: Vec::new(),
                                    detail: format!(
                                        "2-field KV wrapper `{elem_base} {{ {}, {} }}`; use `&[({t0}, {t1})]` or AliasRow/PrefixRouteRow",
                                        fields[0].0, fields[1].0
                                    ),
                                    remediation: "Replace 2-field KV wrapper struct with a tuple slice `&[(K, V)]` or AliasRow/PrefixRouteRow.".into(),
                                });
                            }
                        }
                    }
                }
            }
        } else if let Some(cname) = parse_ts_const_name(&decl_buf) {
            const_name = cname;
        }

        tables_out.push(ParsedTableDecl {
            raw_kind,
            canonical_kind: canon.map(str::to_string),
            id: attrs.get("id").cloned().unwrap_or_default(),
            object: attrs.get("object").cloned().unwrap_or_default(),
            module: attrs.get("module").cloned().unwrap_or_default(),
            kind_attr: attrs.get("kind").cloned().unwrap_or_default(),
            rel_path: file.rel_path.clone(),
            line: lineno,
            const_name,
            entries,
        });
    }
}

fn check_duplicate_table_ids(tables: &[ParsedTableDecl], std_findings: &mut Vec<ReuseFinding>) {
    let mut seen: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut labels: BTreeMap<String, String> = BTreeMap::new();
    for tbl in tables {
        let Some(ref canon) = tbl.canonical_kind else {
            continue;
        };
        let (key, label) = if !tbl.id.is_empty() {
            (format!("id:{}", tbl.id), format!("id={}", tbl.id))
        } else if !tbl.object.is_empty() {
            let k = format!(
                "legacy:{canon}:{}:{}:{}",
                tbl.object, tbl.module, tbl.kind_attr
            );
            let mut l = format!("kind={canon} object={} module={}", tbl.object, tbl.module);
            if !tbl.kind_attr.is_empty() {
                l.push_str(&format!(" kind={}", tbl.kind_attr));
            }
            (k, l)
        } else {
            continue;
        };
        seen.entry(key.clone())
            .or_default()
            .push(format!("{}:{}", tbl.rel_path, tbl.line));
        labels.entry(key).or_insert(label);
    }
    for (key, locs) in seen {
        if locs.len() > 1 {
            let fp = sha256_short(&format!("TABLE_DUPLICATE_ID|{key}"));
            let label = &labels[&key];
            std_findings.push(ReuseFinding {
                fingerprint: fp,
                code: "TABLE_DUPLICATE_ID".into(),
                category: "table_standard".into(),
                location: locs[0].clone(),
                related_locations: locs[1..].to_vec(),
                detail: format!(
                    "duplicate declaration ({label}) also at: {}",
                    locs[1..].join(", ")
                ),
                remediation: "Consolidate shared declarations into `config/` or assign distinct id=<module.name>; check `appsdk catalog search`.".into(),
            });
        }
    }
}

fn check_table_overlaps(tables: &[ParsedTableDecl], out: &mut Vec<ReuseFinding>) {
    let candidates: Vec<&ParsedTableDecl> = tables
        .iter()
        .filter(|t| t.entries.len() >= 2 && t.canonical_kind.is_some())
        .collect();
    if candidates.len() < 2 {
        return;
    }

    let mut inverted: HashMap<&str, Vec<usize>> = HashMap::new();
    for (idx, tbl) in candidates.iter().enumerate() {
        for entry in &tbl.entries {
            let bucket = inverted.entry(entry.as_str()).or_default();
            if bucket.len() < MAX_POSTING_BUCKET {
                bucket.push(idx);
            }
        }
    }

    let mut seen_stamp: Vec<u32> = vec![0; candidates.len()];
    let mut stamp: u32 = 0;
    let mut candidate_indices: Vec<usize> = Vec::new();

    for i in 0..candidates.len() {
        if out.len() >= MAX_TABLE_OVERLAP_FINDINGS {
            break;
        }
        stamp = stamp.wrapping_add(1);
        if stamp == 0 {
            seen_stamp.fill(0);
            stamp = 1;
        }
        candidate_indices.clear();

        let a = candidates[i];
        for entry in &a.entries {
            let Some(bucket) = inverted.get(entry.as_str()) else {
                continue;
            };
            for &j in bucket {
                if j <= i || seen_stamp[j] == stamp {
                    continue;
                }
                seen_stamp[j] = stamp;
                candidate_indices.push(j);
            }
        }
        candidate_indices.sort_unstable();

        for &j in &candidate_indices {
            if out.len() >= MAX_TABLE_OVERLAP_FINDINGS {
                break;
            }
            let b = candidates[j];
            let inter = a.entries.intersection(&b.entries).count();
            if inter == 0 {
                continue;
            }
            let union = a.entries.len() + b.entries.len() - inter;
            let min_len = a.entries.len().min(b.entries.len());
            let jaccard = inter as f64 / union as f64;
            let containment = inter as f64 / min_len as f64;
            let is_overlap = jaccard >= TABLE_OVERLAP_JACCARD_MIN;
            let is_subset =
                min_len >= TABLE_SUBSET_MIN_ENTRIES && containment >= TABLE_SUBSET_CONTAINMENT_MIN;
            if is_overlap || is_subset {
                let mut pair_keys = [
                    format!("{}::{}::{}", a.rel_path, a.const_name, a.id),
                    format!("{}::{}::{}", b.rel_path, b.const_name, b.id),
                ];
                pair_keys.sort();
                let fp = sha256_short(&format!("TABLE_OVERLAP|{}|{}", pair_keys[0], pair_keys[1]));
                let loc_a = format!("{}:{}", a.rel_path, a.line);
                let loc_b = format!("{}:{}", b.rel_path, b.line);
                let term = if !a.object.is_empty() {
                    a.object.as_str()
                } else if !a.const_name.is_empty() {
                    a.const_name.as_str()
                } else {
                    a.raw_kind.as_str()
                };
                out.push(ReuseFinding {
                    fingerprint: fp,
                    code: "REUSE_TABLE_OVERLAP".into(),
                    category: "table_overlap".into(),
                    location: loc_a,
                    related_locations: vec![loc_b],
                    detail: format!(
                        "table overlap between `{}` ({} entries) and `{}` ({} entries): shared={}, jaccard={:.2}, containment={:.2}",
                        if a.const_name.is_empty() { &a.id } else { &a.const_name },
                        a.entries.len(),
                        if b.const_name.is_empty() { &b.id } else { &b.const_name },
                        b.entries.len(),
                        inter,
                        jaccard,
                        containment,
                    ),
                    remediation: format!(
                        "Consolidate shared table entries into `config/` and run `appsdk catalog search {term}` before adding new tables."
                    ),
                });
            }
        }
    }
    out.sort_by(|a, b| {
        (&a.fingerprint, &a.location, &a.related_locations).cmp(&(
            &b.fingerprint,
            &b.location,
            &b.related_locations,
        ))
    });
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

fn normalize_code_tokens(body: &str, lang: SourceLang) -> Vec<String> {
    let keywords = match lang {
        SourceLang::Rust => RUST_KEYWORDS,
        SourceLang::TsJs => TS_JS_KEYWORDS,
    };
    let bytes = body.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut tokens = Vec::new();
    while i < n {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Comments
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            i += 2;
            let mut depth = 1usize;
            while i < n && depth > 0 {
                if lang == SourceLang::Rust && bytes[i] == b'/' && i + 1 < n && bytes[i + 1] == b'*'
                {
                    depth += 1;
                    i += 2;
                    continue;
                }
                if bytes[i] == b'*' && i + 1 < n && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                    continue;
                }
                i += 1;
            }
            continue;
        }
        // Rust raw strings
        if lang == SourceLang::Rust && (b == b'r' || b == b'b') {
            if let Some((body_start, hashes)) = rust_raw_string_hashes(bytes, i) {
                i = body_start;
                while i < n {
                    if bytes[i] == b'"' {
                        let mut ok = true;
                        for k in 0..hashes {
                            if i + 1 + k >= n || bytes[i + 1 + k] != b'#' {
                                ok = false;
                                break;
                            }
                        }
                        if ok {
                            i += 1 + hashes;
                            break;
                        }
                    }
                    i += 1;
                }
                tokens.push("STR".into());
                continue;
            }
        }
        // Strings / chars / templates
        if b == b'"' {
            i += 1;
            while i < n {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            tokens.push("STR".into());
            continue;
        }
        if b == b'\'' {
            if lang == SourceLang::Rust {
                if let Some(end) = is_rust_char_literal_end(bytes, i) {
                    i = end;
                    tokens.push("STR".into());
                    continue;
                }
                // Lifetime
                i += 1;
                while i < n && is_ident_continue(bytes[i]) {
                    i += 1;
                }
                tokens.push("LT".into());
                continue;
            } else {
                i += 1;
                while i < n {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'\'' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                tokens.push("STR".into());
                continue;
            }
        }
        if lang == SourceLang::TsJs && b == b'`' {
            i += 1;
            while i < n {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'`' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            tokens.push("STR".into());
            continue;
        }
        // Numeric literals
        if b.is_ascii_digit() {
            while i < n
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
            {
                i += 1;
            }
            tokens.push("NUM".into());
            continue;
        }
        // Identifiers / keywords
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < n && is_ident_continue(bytes[i]) {
                i += 1;
            }
            let ident = std::str::from_utf8(&bytes[start..i]).unwrap_or("");
            if keywords.contains(&ident) {
                tokens.push(format!("K:{ident}"));
            } else {
                tokens.push("ID".into());
            }
            continue;
        }
        // Multi-char operators
        if i + 2 < n && &bytes[i..i + 3] == b"..." {
            tokens.push("...".into());
            i += 3;
            continue;
        }
        if i + 1 < n {
            let two = &bytes[i..i + 2];
            if matches!(
                two,
                b"::"
                    | b"=>"
                    | b"->"
                    | b"=="
                    | b"!="
                    | b"<="
                    | b">="
                    | b"&&"
                    | b"||"
                    | b"+="
                    | b"-="
                    | b"*="
                    | b"/="
                    | b"%="
                    | b"<<"
                    | b">>"
                    | b".."
            ) {
                tokens.push(String::from_utf8_lossy(two).into_owned());
                i += 2;
                continue;
            }
        }
        tokens.push((b as char).to_string());
        i += 1;
    }
    tokens
}

fn line_number_at(text: &str, byte_pos: usize) -> usize {
    text.as_bytes()[..byte_pos.min(text.len())]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}

fn preceding_attr_matches(text: &str, byte_pos: usize, needle: &str, max_lines: usize) -> bool {
    let bytes = text.as_bytes();
    let clamped = byte_pos.min(text.len());
    let cur_line_start = bytes[..clamped]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |p| p + 1);
    let cur_prefix = text[cur_line_start..clamped].trim();
    if cur_prefix.starts_with("#[") && cur_prefix.contains(needle) {
        return true;
    }
    if cur_prefix.contains(';') || cur_prefix.contains('{') || cur_prefix.contains('}') {
        return false;
    }
    let mut end = cur_line_start.saturating_sub(1);
    let mut inspected = 0usize;
    while end > 0 && inspected < max_lines {
        let line_start = bytes[..end]
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |p| p + 1);
        let t = text[line_start..end].trim();
        inspected += 1;
        end = line_start.saturating_sub(1);
        if t.is_empty() || t.starts_with("//") {
            continue;
        }
        if t.starts_with("#[") && t.contains(needle) {
            return true;
        }
        if !t.starts_with("#[") {
            break;
        }
    }
    false
}

fn is_cfg_test_before(text: &str, byte_pos: usize) -> bool {
    preceding_attr_matches(text, byte_pos, "cfg(test)", 6)
}

fn is_compile_chips_before(text: &str, byte_pos: usize) -> bool {
    preceding_attr_matches(text, byte_pos, "compile_chips", 8)
}

fn is_build_rs_path(rel_path: &str) -> bool {
    rel_path == "build.rs" || rel_path.ends_with("/build.rs")
}

fn extract_rust_functions_with(
    file: &SourceFile,
    tokenize: bool,
    exempt_generated: bool,
) -> Vec<ParsedFunction> {
    if exempt_generated && is_build_rs_path(&file.rel_path) {
        return Vec::new();
    }
    let mut fns = Vec::new();
    let text = &file.text;
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut skip_depth: Option<usize> = None;
    let mut brace_depth = 0usize;

    while i < n {
        let b = bytes[i];
        // Skip comments and strings while tracking brace depth
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            i += 2;
            let mut cdepth = 1usize;
            while i < n && cdepth > 0 {
                if bytes[i] == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
                    cdepth += 1;
                    i += 2;
                    continue;
                }
                if bytes[i] == b'*' && i + 1 < n && bytes[i + 1] == b'/' {
                    cdepth -= 1;
                    i += 2;
                    continue;
                }
                i += 1;
            }
            continue;
        }
        if b == b'r' || b == b'b' {
            if let Some((body_start, hashes)) = rust_raw_string_hashes(bytes, i) {
                i = body_start;
                while i < n {
                    if bytes[i] == b'"' {
                        let mut ok = true;
                        for k in 0..hashes {
                            if i + 1 + k >= n || bytes[i + 1 + k] != b'#' {
                                ok = false;
                                break;
                            }
                        }
                        if ok {
                            i += 1 + hashes;
                            break;
                        }
                    }
                    i += 1;
                }
                continue;
            }
        }
        if b == b'"' {
            i += 1;
            while i < n {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if b == b'\'' {
            if let Some(end) = is_rust_char_literal_end(bytes, i) {
                i = end;
                continue;
            }
            i += 1;
            continue;
        }
        if b == b'{' {
            brace_depth += 1;
            i += 1;
            continue;
        }
        if b == b'}' {
            if skip_depth == Some(brace_depth) {
                skip_depth = None;
            }
            brace_depth = brace_depth.saturating_sub(1);
            i += 1;
            continue;
        }

        // Skip #[cfg(test)] mod tests { ... }
        if skip_depth.is_none()
            && bytes[i..].starts_with(b"mod")
            && (i == 0 || !is_ident_continue(bytes[i - 1]))
            && i + 3 < n
            && bytes[i + 3].is_ascii_whitespace()
        {
            if is_cfg_test_before(text, i) {
                let mut j = i + 3;
                while j < n && bytes[j] != b'{' && bytes[j] != b';' {
                    j += 1;
                }
                if j < n && bytes[j] == b'{' {
                    brace_depth += 1;
                    skip_depth = Some(brace_depth);
                    i = j + 1;
                    continue;
                }
            }
        }

        if skip_depth.is_none()
            && bytes[i..].starts_with(b"fn")
            && (i == 0 || !is_ident_continue(bytes[i - 1]))
            && i + 2 < n
            && bytes[i + 2].is_ascii_whitespace()
        {
            let fn_pos = i;
            let mut j = i + 2;
            while j < n && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            let name_start = j;
            while j < n && is_ident_continue(bytes[j]) {
                j += 1;
            }
            let name = String::from_utf8_lossy(&bytes[name_start..j]).into_owned();
            if name.is_empty() {
                i = j;
                continue;
            }
            // Skip generics <...>
            while j < n && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < n && bytes[j] == b'<' {
                let mut ad = 1usize;
                j += 1;
                while j < n && ad > 0 {
                    if bytes[j] == b'<' {
                        ad += 1;
                    } else if bytes[j] == b'>' {
                        ad -= 1;
                    }
                    j += 1;
                }
                while j < n && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
            }
            if j < n && bytes[j] == b'(' {
                let Some((_, close_p)) = extract_balanced(text, j, b'(', b')', SourceLang::Rust)
                else {
                    i = j + 1;
                    continue;
                };
                j = close_p + 1;
                while j < n && bytes[j] != b'{' && bytes[j] != b';' {
                    j += 1;
                }
                if j < n && bytes[j] == b'{' {
                    let lineno = line_number_at(text, fn_pos);
                    let sig = text[fn_pos..j]
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                    if let Some((body, end_brace)) =
                        extract_balanced(text, j, b'{', b'}', SourceLang::Rust)
                    {
                        let skip_for_attr = is_cfg_test_before(text, fn_pos)
                            || (exempt_generated && is_compile_chips_before(text, fn_pos));
                        if !skip_for_attr {
                            let tokens = if tokenize {
                                normalize_code_tokens(&body, SourceLang::Rust)
                            } else {
                                Vec::new()
                            };
                            fns.push(ParsedFunction {
                                lang: SourceLang::Rust,
                                name,
                                rel_path: file.rel_path.clone(),
                                line: lineno,
                                signature: sig,
                                tokens,
                            });
                        }
                        // Note: keep outer `i` advancing normally past inner functions?
                        // Wait: for top-level functions advance past the body; nested closures are inside body.
                        i = end_brace + 1;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    fns
}

#[cfg(test)]
fn extract_rust_functions(file: &SourceFile) -> Vec<ParsedFunction> {
    extract_rust_functions_with(file, true, true)
}

fn extract_ts_functions_with(file: &SourceFile, tokenize: bool) -> Vec<ParsedFunction> {
    let mut fns = Vec::new();
    let text = &file.text;
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;

    while i < n {
        let b = bytes[i];
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < n && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        if b == b'"' || b == b'\'' || b == b'`' {
            let q = b;
            i += 1;
            while i < n {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == q {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }

        // Pattern 1: `function [*] <name>(...) [: ...] { ... }`
        if bytes[i..].starts_with(b"function")
            && (i == 0 || !is_ident_continue(bytes[i - 1]))
            && i + 8 < n
            && (bytes[i + 8].is_ascii_whitespace() || bytes[i + 8] == b'*')
        {
            let fn_pos = i;
            let mut j = i + 8;
            while j < n && (bytes[j].is_ascii_whitespace() || bytes[j] == b'*') {
                j += 1;
            }
            let name_start = j;
            while j < n && is_ident_continue(bytes[j]) {
                j += 1;
            }
            let name = String::from_utf8_lossy(&bytes[name_start..j]).into_owned();
            if !name.is_empty() {
                while j < n && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < n && bytes[j] == b'<' {
                    let mut ad = 1usize;
                    j += 1;
                    while j < n && ad > 0 {
                        if bytes[j] == b'<' {
                            ad += 1;
                        } else if bytes[j] == b'>' {
                            ad -= 1;
                        }
                        j += 1;
                    }
                    while j < n && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                }
                if j < n && bytes[j] == b'(' {
                    if let Some((_, close_p)) =
                        extract_balanced(text, j, b'(', b')', SourceLang::TsJs)
                    {
                        j = close_p + 1;
                        while j < n && bytes[j] != b'{' && bytes[j] != b';' {
                            j += 1;
                        }
                        if j < n && bytes[j] == b'{' {
                            if let Some((body, end_brace)) =
                                extract_balanced(text, j, b'{', b'}', SourceLang::TsJs)
                            {
                                let sig = text[fn_pos..j]
                                    .split_whitespace()
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                fns.push(ParsedFunction {
                                    lang: SourceLang::TsJs,
                                    name,
                                    rel_path: file.rel_path.clone(),
                                    line: line_number_at(text, fn_pos),
                                    signature: sig,
                                    tokens: if tokenize {
                                        normalize_code_tokens(&body, SourceLang::TsJs)
                                    } else {
                                        Vec::new()
                                    },
                                });
                                i = end_brace + 1;
                                continue;
                            }
                        }
                    }
                }
            }
        }

        // Pattern 2: `const|let|var <name> = [async] (...) [:] => { ... }`
        let decl_kw = if bytes[i..].starts_with(b"const")
            && (i == 0 || !is_ident_continue(bytes[i - 1]))
            && i + 5 < n
            && bytes[i + 5].is_ascii_whitespace()
        {
            Some(5usize)
        } else if bytes[i..].starts_with(b"let")
            && (i == 0 || !is_ident_continue(bytes[i - 1]))
            && i + 3 < n
            && bytes[i + 3].is_ascii_whitespace()
        {
            Some(3usize)
        } else if bytes[i..].starts_with(b"var")
            && (i == 0 || !is_ident_continue(bytes[i - 1]))
            && i + 3 < n
            && bytes[i + 3].is_ascii_whitespace()
        {
            Some(3usize)
        } else {
            None
        };
        if let Some(kw_len) = decl_kw {
            let fn_pos = i;
            let mut j = i + kw_len;
            while j < n && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            let name_start = j;
            while j < n && is_ident_continue(bytes[j]) {
                j += 1;
            }
            let name = String::from_utf8_lossy(&bytes[name_start..j]).into_owned();
            if !name.is_empty() {
                while j < n && bytes[j] != b'=' && bytes[j] != b';' && bytes[j] != b'\n' {
                    j += 1;
                }
                if j < n && bytes[j] == b'=' && (j + 1 >= n || bytes[j + 1] != b'=') {
                    j += 1;
                    while j < n && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if bytes[j..].starts_with(b"async")
                        && j + 5 < n
                        && bytes[j + 5].is_ascii_whitespace()
                    {
                        j += 5;
                        while j < n && bytes[j].is_ascii_whitespace() {
                            j += 1;
                        }
                    }
                    // Look for `=> {` before `;`
                    let mut k = j;
                    let limit = (j + 600).min(n);
                    let mut arrow_pos = None;
                    while k + 1 < limit {
                        if bytes[k] == b';' {
                            break;
                        }
                        if bytes[k] == b'=' && bytes[k + 1] == b'>' {
                            arrow_pos = Some(k);
                            break;
                        }
                        k += 1;
                    }
                    if let Some(ap) = arrow_pos {
                        let mut bpos = ap + 2;
                        while bpos < n && bytes[bpos].is_ascii_whitespace() {
                            bpos += 1;
                        }
                        if bpos < n && bytes[bpos] == b'{' {
                            if let Some((body, end_brace)) =
                                extract_balanced(text, bpos, b'{', b'}', SourceLang::TsJs)
                            {
                                let sig = text[fn_pos..ap + 2]
                                    .split_whitespace()
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                fns.push(ParsedFunction {
                                    lang: SourceLang::TsJs,
                                    name,
                                    rel_path: file.rel_path.clone(),
                                    line: line_number_at(text, fn_pos),
                                    signature: sig,
                                    tokens: if tokenize {
                                        normalize_code_tokens(&body, SourceLang::TsJs)
                                    } else {
                                        Vec::new()
                                    },
                                });
                                i = end_brace + 1;
                                continue;
                            }
                        }
                    }
                }
            }
        }

        // Pattern 3: Class/object method `<name>(...) [: ...] { ... }` at line start
        if is_ident_start(b) && is_only_line_ws_before(bytes, i) {
            {
                let start = i;
                let mut j = i + 1;
                while j < n && is_ident_continue(bytes[j]) {
                    j += 1;
                }
                let word = String::from_utf8_lossy(&bytes[start..j]).into_owned();
                if !TS_CONTROL_KEYWORDS.contains(&word.as_str()) {
                    let mut mpos = j;
                    let mut mname = word;
                    if matches!(
                        mname.as_str(),
                        "async" | "static" | "public" | "private" | "protected" | "override"
                    ) {
                        while mpos < n && bytes[mpos].is_ascii_whitespace() {
                            mpos += 1;
                        }
                        let ns = mpos;
                        while mpos < n && is_ident_continue(bytes[mpos]) {
                            mpos += 1;
                        }
                        if mpos > ns {
                            mname = String::from_utf8_lossy(&bytes[ns..mpos]).into_owned();
                        }
                    }
                    if !TS_CONTROL_KEYWORDS.contains(&mname.as_str()) && mpos < n {
                        let mut p = mpos;
                        while p < n && bytes[p].is_ascii_whitespace() {
                            p += 1;
                        }
                        if p < n && bytes[p] == b'(' {
                            if let Some((_, close_p)) =
                                extract_balanced(text, p, b'(', b')', SourceLang::TsJs)
                            {
                                let mut q = close_p + 1;
                                while q < n
                                    && bytes[q] != b'{'
                                    && bytes[q] != b';'
                                    && bytes[q] != b'\n'
                                {
                                    q += 1;
                                }
                                if q < n && bytes[q] == b'{' {
                                    if let Some((body, end_brace)) =
                                        extract_balanced(text, q, b'{', b'}', SourceLang::TsJs)
                                    {
                                        let sig = text[start..q]
                                            .split_whitespace()
                                            .collect::<Vec<_>>()
                                            .join(" ");
                                        fns.push(ParsedFunction {
                                            lang: SourceLang::TsJs,
                                            name: mname,
                                            rel_path: file.rel_path.clone(),
                                            line: line_number_at(text, start),
                                            signature: sig,
                                            tokens: if tokenize {
                                                normalize_code_tokens(&body, SourceLang::TsJs)
                                            } else {
                                                Vec::new()
                                            },
                                        });
                                        i = end_brace + 1;
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        i += 1;
    }
    fns
}

fn sorted_intersection_at_least(a: &[u32], b: &[u32], min_inter: usize) -> Option<usize> {
    let (mut ia, mut ib) = (0usize, 0usize);
    let mut inter = 0usize;
    while ia < a.len() && ib < b.len() {
        let rem_a = a.len() - ia;
        let rem_b = b.len() - ib;
        if inter + rem_a.min(rem_b) < min_inter {
            return None;
        }
        match a[ia].cmp(&b[ib]) {
            std::cmp::Ordering::Less => ia += 1,
            std::cmp::Ordering::Greater => ib += 1,
            std::cmp::Ordering::Equal => {
                inter += 1;
                ia += 1;
                ib += 1;
            }
        }
    }
    (inter >= min_inter).then_some(inter)
}

fn build_code_dup_finding(a: &ParsedFunction, b: &ParsedFunction, jaccard: f64) -> ReuseFinding {
    let mut pair_keys = [
        format!("{}::{}", a.rel_path, a.name),
        format!("{}::{}", b.rel_path, b.name),
    ];
    pair_keys.sort();
    let fp = sha256_short(&format!("CODE_DUPLICATE|{}|{}", pair_keys[0], pair_keys[1]));
    let loc_a = format!("{}:{}", a.rel_path, a.line);
    let loc_b = format!("{}:{}", b.rel_path, b.line);
    ReuseFinding {
        fingerprint: fp,
        code: "REUSE_CODE_DUPLICATE".into(),
        category: "code_duplicate".into(),
        location: loc_a,
        related_locations: vec![loc_b],
        detail: format!(
            "near-duplicate function skeleton `{}` ({} tokens) and `{}` ({} tokens): 5-gram jaccard={:.2}",
            a.name,
            a.tokens.len(),
            b.name,
            b.tokens.len(),
            jaccard
        ),
        remediation: format!(
            "Extract shared logic or reuse an existing operator (`appsdk catalog search {}`); if splitting a chip, use `chip-change-gate record-split` / `verify-split`.",
            a.name
        ),
    }
}

fn check_code_duplicates_for_lang(
    eligible: &[&ParsedFunction],
    out: &mut Vec<ReuseFinding>,
    posting_bucket_cap: usize,
) {
    if eligible.len() < 2 || out.len() >= MAX_CODE_DUP_FINDINGS {
        return;
    }

    // 1. Intern tokens and extract unique 5-grams with global document frequency.
    let mut token_vocab: HashMap<&str, u32> = HashMap::new();
    let mut next_tok_id = 0u32;
    let mut gram_vocab: HashMap<[u32; CODE_DUP_NGRAM], u32> = HashMap::new();
    let mut gram_raw: Vec<[u32; CODE_DUP_NGRAM]> = Vec::new();
    let mut gram_df: Vec<u32> = Vec::new();
    let mut raw_sets: Vec<Vec<u32>> = Vec::with_capacity(eligible.len());

    let mut ids_buf: Vec<u32> = Vec::new();
    let mut seen_grams: Vec<u32> = Vec::new();
    for func in eligible {
        ids_buf.clear();
        ids_buf.reserve(func.tokens.len());
        for t in &func.tokens {
            let id = if let Some(&id) = token_vocab.get(t.as_str()) {
                id
            } else {
                let id = next_tok_id;
                next_tok_id += 1;
                token_vocab.insert(t.as_str(), id);
                id
            };
            ids_buf.push(id);
        }
        seen_grams.clear();
        for win in ids_buf.windows(CODE_DUP_NGRAM) {
            let gram = [win[0], win[1], win[2], win[3], win[4]];
            let gid = if let Some(&gid) = gram_vocab.get(&gram) {
                gid
            } else {
                let gid = gram_raw.len() as u32;
                gram_vocab.insert(gram, gid);
                gram_raw.push(gram);
                gram_df.push(0);
                gid
            };
            seen_grams.push(gid);
        }
        seen_grams.sort_unstable();
        seen_grams.dedup();
        for &gid in &seen_grams {
            gram_df[gid as usize] = gram_df[gid as usize].saturating_add(1);
        }
        raw_sets.push(std::mem::take(&mut seen_grams));
    }
    drop(token_vocab);
    drop(gram_vocab);
    drop(ids_buf);

    let num_grams = gram_raw.len();
    if num_grams == 0 {
        return;
    }

    // 2. Remap 5-gram IDs to ascending DF rank (rarest first; deterministic tie-break).
    let mut order: Vec<u32> = (0..num_grams as u32).collect();
    order.sort_unstable_by_key(|&gid| (gram_df[gid as usize], gram_raw[gid as usize]));
    let mut rank_of: Vec<u32> = vec![0; num_grams];
    for (rank, &gid) in order.iter().enumerate() {
        rank_of[gid as usize] = rank as u32;
    }
    drop(order);
    drop(gram_raw);
    drop(gram_df);

    for set in &mut raw_sets {
        for gid in set.iter_mut() {
            *gid = rank_of[*gid as usize];
        }
        set.sort_unstable();
    }
    drop(rank_of);

    // 3. Sort functions by ascending unique 5-gram count for exact Bayardo AllPairs bounds.
    let mut fn_order: Vec<usize> = (0..eligible.len()).collect();
    fn_order.sort_unstable_by_key(|&idx| (raw_sets[idx].len(), idx));

    let mut postings: Vec<Vec<usize>> = vec![Vec::new(); num_grams];
    let mut posting_start: Vec<usize> = vec![0; num_grams];
    let mut seen_stamp: Vec<u32> = vec![0; fn_order.len()];
    let mut stamp: u32 = 0;
    let mut candidates: Vec<usize> = Vec::new();
    let mut dup_counts: Vec<usize> = vec![0; fn_order.len()];

    for pos_b in 0..fn_order.len() {
        if out.len() >= MAX_CODE_DUP_FINDINGS {
            break;
        }
        let orig_b = fn_order[pos_b];
        let set_b = &raw_sets[orig_b];
        let len_b = set_b.len();
        if len_b == 0 {
            continue;
        }

        // Probe prefix for tau = 3/4: len_b - ceil(3 * len_b / 4) + 1.
        let probe_prefix = (len_b - (3 * len_b).div_ceil(4) + 1).min(len_b);
        stamp = stamp.wrapping_add(1);
        if stamp == 0 {
            seen_stamp.fill(0);
            stamp = 1;
        }
        candidates.clear();

        for &gram in &set_b[..probe_prefix] {
            let g = gram as usize;
            let bucket = &postings[g];
            let mut start = posting_start[g];
            // Length filter: require 4 * len_a >= 3 * len_b.
            while start < bucket.len() && 4 * raw_sets[fn_order[bucket[start]]].len() < 3 * len_b {
                start += 1;
            }
            posting_start[g] = start;
            for &pos_a in &bucket[start..] {
                if seen_stamp[pos_a] == stamp {
                    continue;
                }
                seen_stamp[pos_a] = stamp;
                candidates.push(pos_a);
            }
        }

        for &pos_a in &candidates {
            if out.len() >= MAX_CODE_DUP_FINDINGS || dup_counts[pos_b] >= MAX_DUPS_PER_FUNCTION {
                break;
            }
            if dup_counts[pos_a] >= MAX_DUPS_PER_FUNCTION {
                continue;
            }
            let orig_a = fn_order[pos_a];
            let set_a = &raw_sets[orig_a];
            let len_a = set_a.len();
            let min_inter = (3 * (len_a + len_b)).div_ceil(7);
            let Some(inter) = sorted_intersection_at_least(set_a, set_b, min_inter) else {
                continue;
            };
            let union = len_a + len_b - inter;
            if union == 0 {
                continue;
            }
            let jaccard = inter as f64 / union as f64;
            if jaccard >= CODE_DUP_JACCARD_MIN {
                out.push(build_code_dup_finding(
                    eligible[orig_a],
                    eligible[orig_b],
                    jaccard,
                ));
                dup_counts[pos_a] += 1;
                dup_counts[pos_b] += 1;
            }
        }

        // Index prefix for future len_c >= len_b: len_b - ceil(6 * len_b / 7) + 1.
        let index_prefix = (len_b - (6 * len_b).div_ceil(7) + 1).min(len_b);
        for &gram in &set_b[..index_prefix] {
            let bucket = &mut postings[gram as usize];
            if bucket.len() < posting_bucket_cap {
                bucket.push(pos_b);
            }
        }
    }
}

fn check_code_duplicates(functions: &[ParsedFunction], out: &mut Vec<ReuseFinding>) {
    let mut rust_fns: Vec<&ParsedFunction> = Vec::new();
    let mut ts_fns: Vec<&ParsedFunction> = Vec::new();
    for f in functions {
        if BOILERPLATE_FN_NAMES.contains(&f.name.as_str()) || f.tokens.len() < CODE_DUP_MIN_TOKENS {
            continue;
        }
        match f.lang {
            SourceLang::Rust => rust_fns.push(f),
            SourceLang::TsJs => ts_fns.push(f),
        }
    }
    check_code_duplicates_for_lang(&rust_fns, out, MAX_POSTING_BUCKET);
    check_code_duplicates_for_lang(&ts_fns, out, MAX_POSTING_BUCKET);
    out.sort_by(|a, b| {
        (&a.fingerprint, &a.location, &a.related_locations).cmp(&(
            &b.fingerprint,
            &b.location,
            &b.related_locations,
        ))
    });
}

pub(crate) fn scan_catalog_symbols(root: &Path) -> CatalogIndex {
    let mut tables = Vec::new();
    let mut chips = Vec::new();
    let mut functions = Vec::new();
    let mut file_tables = Vec::new();
    let mut dummy_std = Vec::new();

    for path in collect_source_paths(root) {
        let Some(file) = load_single_source_file(root, &path) else {
            continue;
        };
        file_tables.clear();
        dummy_std.clear();
        scan_tables_and_chips(&file, &mut file_tables, &mut chips, &mut dummy_std);
        for tbl in file_tables.drain(..) {
            tables.push(CatalogTableSummary {
                raw_kind: tbl.raw_kind,
                id: tbl.id,
                object: tbl.object,
                module: tbl.module,
                rel_path: tbl.rel_path,
                line: tbl.line,
                const_name: tbl.const_name,
                entry_count: tbl.entries.len(),
            });
        }
        if !file.is_test_file {
            let parsed_fns = match file.lang {
                SourceLang::Rust => extract_rust_functions_with(&file, false, false),
                SourceLang::TsJs => extract_ts_functions_with(&file, false),
            };
            for func in parsed_fns {
                functions.push(CatalogFunction {
                    name: func.name,
                    rel_path: func.rel_path,
                    line: func.line,
                    signature: func.signature,
                });
            }
        }
    }

    CatalogIndex {
        tables,
        chips,
        functions,
    }
}

pub(crate) fn scan_project(root: &Path) -> ScanSummary {
    let mut inline_waiver_findings = Vec::new();
    let mut table_standard_findings = Vec::new();
    let mut table_overlap_findings = Vec::new();
    let mut code_duplicate_findings = Vec::new();
    let mut tables = Vec::new();
    let mut chips = Vec::new();
    let mut functions = Vec::new();

    for path in collect_source_paths(root) {
        let Some(file) = load_single_source_file(root, &path) else {
            continue;
        };
        check_inline_waivers(&file, &mut inline_waiver_findings);
        scan_tables_and_chips(&file, &mut tables, &mut chips, &mut table_standard_findings);
        if !file.is_test_file {
            match file.lang {
                SourceLang::Rust => {
                    functions.extend(extract_rust_functions_with(&file, true, true))
                }
                SourceLang::TsJs => functions.extend(extract_ts_functions_with(&file, true)),
            }
        }
    }

    check_duplicate_table_ids(&tables, &mut table_standard_findings);
    check_table_overlaps(&tables, &mut table_overlap_findings);
    check_code_duplicates(&functions, &mut code_duplicate_findings);

    ScanSummary {
        inline_waiver_findings,
        table_standard_findings,
        table_overlap_findings,
        code_duplicate_findings,
    }
}

fn load_waivers(root: &Path) -> (Vec<ReuseWaiver>, Vec<ReuseFinding>, bool) {
    let path = root.join(WAIVERS_REL_PATH);
    if !path.exists() {
        return (Vec::new(), Vec::new(), false);
    }
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(error) => {
            return (
                Vec::new(),
                vec![ReuseFinding {
                    fingerprint: sha256_short("WAIVERS_READ_ERROR"),
                    code: "REUSE_WAIVER_INVALID".into(),
                    category: "invalid_waiver".into(),
                    location: WAIVERS_REL_PATH.into(),
                    related_locations: Vec::new(),
                    detail: format!("failed to read {WAIVERS_REL_PATH}: {error}"),
                    remediation: format!("Fix {WAIVERS_REL_PATH} permissions or JSON syntax."),
                }],
                true,
            );
        }
    };
    let parsed: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(error) => {
            return (
                Vec::new(),
                vec![ReuseFinding {
                    fingerprint: sha256_short("WAIVERS_MALFORMED_JSON"),
                    code: "REUSE_WAIVER_INVALID".into(),
                    category: "invalid_waiver".into(),
                    location: WAIVERS_REL_PATH.into(),
                    related_locations: Vec::new(),
                    detail: format!("malformed JSON in {WAIVERS_REL_PATH}: {error}"),
                    remediation: format!(
                        "Provide valid JSON array or `{{\"waivers\": [...]}}` in {WAIVERS_REL_PATH}."
                    ),
                }],
                true,
            );
        }
    };
    let items = if let Some(arr) = parsed.as_array() {
        arr
    } else if let Some(arr) = parsed.get("waivers").and_then(Value::as_array) {
        arr
    } else {
        return (
            Vec::new(),
            vec![ReuseFinding {
                fingerprint: sha256_short("WAIVERS_BAD_SCHEMA"),
                code: "REUSE_WAIVER_INVALID".into(),
                category: "invalid_waiver".into(),
                location: WAIVERS_REL_PATH.into(),
                related_locations: Vec::new(),
                detail: format!("{WAIVERS_REL_PATH} must be an array or `{{\"waivers\": [...]}}`"),
                remediation: format!(
                    "Each entry needs non-empty `fingerprint`, `owner`, and `reason` (>= {MIN_WAIVER_REASON_LEN} chars)."
                ),
            }],
            true,
        );
    };

    let mut waivers = Vec::new();
    let mut invalid = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            invalid.push(ReuseFinding {
                fingerprint: sha256_short(&format!("WAIVER_INVALID_ENTRY|{idx}")),
                code: "REUSE_WAIVER_INVALID".into(),
                category: "invalid_waiver".into(),
                location: format!("{WAIVERS_REL_PATH}[{idx}]"),
                related_locations: Vec::new(),
                detail: "waiver entry must be a JSON object".into(),
                remediation: format!(
                    "Include non-empty `fingerprint`, `owner`, and `reason` (>= {MIN_WAIVER_REASON_LEN} chars)."
                ),
            });
            continue;
        };
        let fp = obj
            .get("fingerprint")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let owner = obj
            .get("owner")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let reason = obj
            .get("reason")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if fp.is_empty() || owner.is_empty() || reason.chars().count() < MIN_WAIVER_REASON_LEN {
            invalid.push(ReuseFinding {
                fingerprint: sha256_short(&format!("WAIVER_INVALID_ENTRY|{idx}|{fp}")),
                code: "REUSE_WAIVER_INVALID".into(),
                category: "invalid_waiver".into(),
                location: format!("{WAIVERS_REL_PATH}[{idx}]"),
                related_locations: Vec::new(),
                detail: format!(
                    "waiver entry requires non-empty fingerprint, non-empty owner, and reason >= {MIN_WAIVER_REASON_LEN} chars"
                ),
                remediation: format!(
                    "Update {WAIVERS_REL_PATH}[{idx}] with valid `fingerprint`, `owner`, and `reason`."
                ),
            });
            continue;
        }
        waivers.push(ReuseWaiver {
            fingerprint: fp.to_string(),
            owner: owner.to_string(),
            reason: reason.to_string(),
        });
    }
    let has_invalid = !invalid.is_empty();
    (waivers, invalid, has_invalid)
}

fn load_baseline(root: &Path) -> (Option<ReuseBaseline>, Vec<ReuseFinding>, bool) {
    let path = root.join(BASELINE_REL_PATH);
    if !path.exists() {
        return (None, Vec::new(), false);
    }
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(error) => {
            return (
                None,
                vec![ReuseFinding {
                    fingerprint: sha256_short("BASELINE_READ_ERROR"),
                    code: "REUSE_BASELINE_INVALID".into(),
                    category: "baseline_regression".into(),
                    location: BASELINE_REL_PATH.into(),
                    related_locations: Vec::new(),
                    detail: format!("failed to read {BASELINE_REL_PATH}: {error}"),
                    remediation: "Regenerate with `appsdk catalog baseline --write`.".into(),
                }],
                true,
            );
        }
    };
    let parsed: ReuseBaseline = match serde_json::from_str::<ReuseBaseline>(&raw) {
        Ok(b) if b.version == BASELINE_VERSION => b,
        Ok(b) => {
            return (
                None,
                vec![ReuseFinding {
                    fingerprint: sha256_short("BASELINE_VERSION_ERROR"),
                    code: "REUSE_BASELINE_INVALID".into(),
                    category: "baseline_regression".into(),
                    location: BASELINE_REL_PATH.into(),
                    related_locations: Vec::new(),
                    detail: format!(
                        "unsupported baseline version {} (expected {BASELINE_VERSION})",
                        b.version
                    ),
                    remediation: "Regenerate with `appsdk catalog baseline --write`.".into(),
                }],
                true,
            );
        }
        Err(error) => {
            return (
                None,
                vec![ReuseFinding {
                    fingerprint: sha256_short("BASELINE_MALFORMED_JSON"),
                    code: "REUSE_BASELINE_INVALID".into(),
                    category: "baseline_regression".into(),
                    location: BASELINE_REL_PATH.into(),
                    related_locations: Vec::new(),
                    detail: format!("malformed JSON in {BASELINE_REL_PATH}: {error}"),
                    remediation: "Regenerate with `appsdk catalog baseline --write`.".into(),
                }],
                true,
            );
        }
    };
    (Some(parsed), Vec::new(), false)
}

fn filter_waived(findings: Vec<ReuseFinding>, waived: &BTreeSet<&str>) -> Vec<ReuseFinding> {
    findings
        .into_iter()
        .filter(|f| !waived.contains(f.fingerprint.as_str()))
        .collect()
}

pub(crate) fn compute_baseline(root: &Path) -> ReuseBaseline {
    let summary = scan_project(root);
    let (waivers, _, _) = load_waivers(root);
    let waived: BTreeSet<&str> = waivers.iter().map(|w| w.fingerprint.as_str()).collect();
    let mut entries = Vec::new();
    for f in filter_waived(summary.table_standard_findings, &waived)
        .into_iter()
        .chain(filter_waived(summary.table_overlap_findings, &waived))
        .chain(filter_waived(summary.code_duplicate_findings, &waived))
    {
        entries.push(BaselineEntry {
            fingerprint: f.fingerprint,
            code: f.code,
            location: f.location,
        });
    }
    entries.sort_by(|a, b| {
        (&a.fingerprint, &a.code, &a.location).cmp(&(&b.fingerprint, &b.code, &b.location))
    });
    ReuseBaseline {
        version: BASELINE_VERSION,
        findings: entries,
    }
}

pub(crate) fn inspect_and_decide(root: &Path) -> Result<ReuseReport, String> {
    let summary = scan_project(root);
    let (waivers, invalid_waiver_findings, has_invalid_waiver) = load_waivers(root);
    let waived: BTreeSet<&str> = waivers.iter().map(|w| w.fingerprint.as_str()).collect();
    let (baseline_opt, baseline_err_findings, baseline_invalid) = load_baseline(root);

    let has_inline_waiver = !summary.inline_waiver_findings.is_empty();
    let table_std = filter_waived(summary.table_standard_findings, &waived);
    let table_overlap = filter_waived(summary.table_overlap_findings, &waived);
    let code_dup = filter_waived(summary.code_duplicate_findings, &waived);

    // Shrink-only ratchet baseline counts.
    let mut baseline_budget: BTreeMap<String, usize> = BTreeMap::new();
    let baseline_count = baseline_opt.as_ref().map_or(0, |b| b.findings.len());
    if let Some(ref baseline) = baseline_opt {
        for entry in &baseline.findings {
            *baseline_budget
                .entry(entry.fingerprint.clone())
                .or_insert(0) += 1;
        }
    }

    let mut apply_baseline = |items: Vec<ReuseFinding>| -> Vec<ReuseFinding> {
        if baseline_opt.is_none() {
            return items;
        }
        let mut new_items = Vec::new();
        for item in items {
            let count = baseline_budget.entry(item.fingerprint.clone()).or_insert(0);
            if *count > 0 {
                *count -= 1;
            } else {
                new_items.push(item);
            }
        }
        new_items
    };

    let new_table_std = apply_baseline(table_std);
    let new_table_overlap = apply_baseline(table_overlap);
    let new_code_dup = apply_baseline(code_dup);

    let has_new_table_std = !new_table_std.is_empty();
    let has_new_table_overlap = !new_table_overlap.is_empty();
    let has_new_code_dup = !new_code_dup.is_empty();
    let has_baseline_regression = baseline_invalid
        || (baseline_opt.is_some()
            && (has_new_table_std || has_new_table_overlap || has_new_code_dup));

    let mut all_findings = Vec::new();
    all_findings.extend(summary.inline_waiver_findings);
    all_findings.extend(invalid_waiver_findings);
    all_findings.extend(baseline_err_findings);
    all_findings.extend(new_table_std);
    all_findings.extend(new_table_overlap);
    all_findings.extend(new_code_dup);

    let row = evaluate_reuse([
        has_inline_waiver,
        has_invalid_waiver,
        has_new_table_std,
        has_new_table_overlap,
        has_new_code_dup,
        has_baseline_regression,
    ])?;

    let detail = if row.is_clean {
        String::new()
    } else {
        let details: Vec<String> = all_findings
            .iter()
            .map(|f| {
                let rel = if f.related_locations.is_empty() {
                    String::new()
                } else {
                    format!(" (related: {})", f.related_locations.join(", "))
                };
                format!(
                    "[{} fp={}] {}{}: {} | remediation: {}",
                    f.code, f.fingerprint, f.location, rel, f.detail, f.remediation
                )
            })
            .collect();
        format!(
            "reuse_status={} findings={} baseline={} waivers={}; {}",
            row.status,
            all_findings.len(),
            baseline_count,
            waivers.len(),
            details.join(" || ")
        )
    };

    let status = verdict_to_result(row, detail)?;
    Ok(ReuseReport {
        status,
        findings_count: all_findings.len(),
        baseline_count,
        waiver_count: waivers.len(),
        findings: all_findings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!("appsdk-reuse-io-{label}-{nonce}"));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn inline_waiver_is_detected_in_comments_not_strings() {
        let tmp = TempDir::new("inline-waiver");
        fs::create_dir_all(tmp.0.join("src")).unwrap();
        let needle = format!("@{}waiver", "reuse:");
        fs::write(
            tmp.0.join("src/lib.rs"),
            format!("pub fn ok() -> &'static str {{ \"{needle}\" }}\n"),
        )
        .unwrap();
        let report = inspect_and_decide(&tmp.0).unwrap();
        assert_eq!(report.status, "clean");

        fs::write(
            tmp.0.join("src/lib.rs"),
            format!("// {needle}\npub fn bad() {{}}\n"),
        )
        .unwrap();
        let err = inspect_and_decide(&tmp.0).unwrap_err();
        assert!(err.starts_with("REUSE_INLINE_WAIVER_FORBIDDEN:"));
    }

    #[test]
    fn rust_table_standard_rules_detect_violations() {
        let tmp = TempDir::new("table-std");
        fs::create_dir_all(tmp.0.join("src")).unwrap();
        let tag = concat!("@", "table:");
        fs::write(
            tmp.0.join("src/lib.rs"),
            format!(
                "struct OneField {{ x: &'static str }}\n// {tag}decisions id=dup.one\nconst A: &[OneField] = &[OneField {{ x: \"a\" }}];\n// {tag}decision id=dup.one\nconst B: &[&str] = &[\"x\"];\n// {tag}bogus id=bad.kind\nconst C: &[(&str, &str)] = &[(\"a\", \"b\")];\n"
            ),
        )
        .unwrap();
        let summary = scan_project(&tmp.0);
        let codes: BTreeSet<&str> = summary
            .table_standard_findings
            .iter()
            .map(|f| f.code.as_str())
            .collect();
        assert!(codes.contains("TABLE_SINGLE_FIELD_WRAPPER"), "{codes:?}");
        assert!(codes.contains("TABLE_ALIAS_DEPRECATED"), "{codes:?}");
        assert!(codes.contains("TABLE_UNKNOWN_KIND"), "{codes:?}");
        assert!(
            codes.contains("TABLE_MISCLASSIFIED_CONSTANT_LIST"),
            "{codes:?}"
        );
        assert!(codes.contains("TABLE_DUPLICATE_ID"), "{codes:?}");
    }

    #[test]
    fn table_overlap_detects_jaccard_and_subset() {
        let tmp = TempDir::new("table-overlap");
        fs::create_dir_all(tmp.0.join("src")).unwrap();
        let tag = concat!("@", "table:");
        fs::write(
            tmp.0.join("src/a.rs"),
            format!(
                "// {tag}protocols id=map.a direction=internal\nconst MAP_A: &[(&str, &str)] = &[\n    (\"k1\", \"v1\"),\n    (\"k2\", \"v2\"),\n    (\"k3\", \"v3\"),\n    (\"k4\", \"v4\"),\n    (\"k5\", \"v5\"),\n];\n"
            ),
        )
        .unwrap();
        fs::write(
            tmp.0.join("src/b.rs"),
            format!(
                "// {tag}protocols id=map.b direction=internal\nconst MAP_B: &[(&str, &str)] = &[\n    (\"k1\", \"v1\"),\n    (\"k2\", \"v2\"),\n    (\"k3\", \"v3\"),\n];\n"
            ),
        )
        .unwrap();
        let summary = scan_project(&tmp.0);
        assert_eq!(summary.table_overlap_findings.len(), 1);
        assert_eq!(
            summary.table_overlap_findings[0].code,
            "REUSE_TABLE_OVERLAP"
        );
    }

    #[test]
    fn code_duplicate_detects_renamed_rust_and_ts_functions() {
        let tmp = TempDir::new("code-dup");
        fs::create_dir_all(tmp.0.join("src")).unwrap();
        fs::write(
            tmp.0.join("src/a.rs"),
            r#"
pub fn compute_alpha(items: &[i64], scale: i64, offset: i64) -> i64 {
    let mut total = 0;
    let mut count = 0;
    for item in items {
        if *item > offset {
            let adjusted = (*item - offset) * scale;
            total += adjusted;
            count += 1;
        }
    }
    if count > 0 {
        total / count
    } else {
        0
    }
}
"#,
        )
        .unwrap();
        fs::write(
            tmp.0.join("src/b.rs"),
            r#"
pub fn compute_beta(values: &[i64], factor: i64, bias: i64) -> i64 {
    let mut acc = 0;
    let mut seen = 0;
    for v in values {
        if *v > bias {
            let shifted = (*v - bias) * factor;
            acc += shifted;
            seen += 1;
        }
    }
    if seen > 0 {
        acc / seen
    } else {
        0
    }
}
"#,
        )
        .unwrap();
        fs::write(
            tmp.0.join("src/a.ts"),
            r#"
export function scoreItems(list: number[], weight: number, floor: number): number {
  let sum = 0;
  let hits = 0;
  for (const el of list) {
    if (el > floor) {
      const scaled = (el - floor) * weight;
      sum += scaled;
      hits += 1;
    }
  }
  if (hits > 0) {
    return sum / hits;
  }
  return 0;
}
"#,
        )
        .unwrap();
        fs::write(
            tmp.0.join("src/b.ts"),
            r#"
export function rankEntries(rows: number[], mult: number, base: number): number {
  let total = 0;
  let cnt = 0;
  for (const r of rows) {
    if (r > base) {
      const norm = (r - base) * mult;
      total += norm;
      cnt += 1;
    }
  }
  if (cnt > 0) {
    return total / cnt;
  }
  return 0;
}
"#,
        )
        .unwrap();
        let summary = scan_project(&tmp.0);
        assert_eq!(
            summary.code_duplicate_findings.len(),
            2,
            "expected 1 Rust + 1 TS duplicate pair, got: {:?}",
            summary.code_duplicate_findings
        );
    }

    #[test]
    fn extract_ts_functions_handles_non_ascii_jsx_without_panic() {
        let tmp = TempDir::new("non-ascii-tsx");
        fs::create_dir_all(tmp.0.join("src")).unwrap();
        fs::write(
            tmp.0.join("src/App.tsx"),
            "export const App = () => <div>确定</div>;\nexport function greet(name: string) { return `你好 ${name}`; }\n",
        )
        .unwrap();
        let summary = scan_project(&tmp.0);
        assert!(summary.inline_waiver_findings.is_empty());
        assert!(summary.code_duplicate_findings.is_empty());
    }

    fn brute_force_code_dup_fps(functions: &[ParsedFunction]) -> BTreeSet<String> {
        let mut sets: Vec<BTreeSet<Vec<&str>>> = Vec::new();
        for f in functions {
            let mut s = BTreeSet::new();
            for win in f.tokens.windows(CODE_DUP_NGRAM) {
                s.insert(win.iter().map(String::as_str).collect());
            }
            sets.push(s);
        }
        let mut out = BTreeSet::new();
        for i in 0..functions.len() {
            for j in (i + 1)..functions.len() {
                if functions[i].lang != functions[j].lang {
                    continue;
                }
                let inter = sets[i].intersection(&sets[j]).count();
                let union = sets[i].len() + sets[j].len() - inter;
                if union == 0 {
                    continue;
                }
                if inter as f64 / union as f64 >= CODE_DUP_JACCARD_MIN {
                    let mut pair_keys = [
                        format!("{}::{}", functions[i].rel_path, functions[i].name),
                        format!("{}::{}", functions[j].rel_path, functions[j].name),
                    ];
                    pair_keys.sort();
                    out.insert(sha256_short(&format!(
                        "CODE_DUPLICATE|{}|{}",
                        pair_keys[0], pair_keys[1]
                    )));
                }
            }
        }
        out
    }

    #[test]
    fn allpairs_prefix_filter_matches_bruteforce_exactly() {
        let mut funcs = Vec::new();
        let make_fn = |name: String, tokens: Vec<String>| ParsedFunction {
            lang: SourceLang::Rust,
            name,
            rel_path: "src/synth.rs".into(),
            line: 1,
            signature: "fn synth()".into(),
            tokens,
        };

        // 140 distinct functions sharing heavy common boilerplate prefix + unique tails
        let common_prefix: Vec<String> = (0..18).map(|k| format!("PRE_{k}")).collect();
        for idx in 0..140usize {
            let mut toks = common_prefix.clone();
            for k in 0..28usize {
                toks.push(format!("U_{}_{}", (idx * 31 + k) % 97, k));
            }
            funcs.push(make_fn(format!("synth_{idx}"), toks));
        }

        // Exact clone pair
        let base_toks: Vec<String> = (0..50).map(|k| format!("B_{k}")).collect();
        funcs.push(make_fn("clone_a".into(), base_toks.clone()));
        funcs.push(make_fn("clone_b".into(), base_toks.clone()));

        // Boundary pairs with distinct 5-grams around jaccard 0.74, 0.75, 0.76
        // For length 50 -> 46 unique 5-grams: replacing tail k tokens shifts overlap cleanly.
        let mut near_74 = base_toks.clone();
        for item in near_74.iter_mut().skip(43) {
            *item = format!("D74_{item}");
        }
        let mut near_75 = base_toks.clone();
        for item in near_75.iter_mut().skip(44) {
            *item = format!("D75_{item}");
        }
        // Longer pair with 100 tokens -> 96 unique 5-grams
        let long_base: Vec<String> = (0..100).map(|k| format!("L_{k}")).collect();
        let mut long_76 = long_base.clone();
        for item in long_76.iter_mut().skip(88) {
            *item = format!("X_{item}");
        }
        let mut long_74 = long_base.clone();
        for item in long_74.iter_mut().skip(85) {
            *item = format!("Y_{item}");
        }
        funcs.push(make_fn("near_74".into(), near_74));
        funcs.push(make_fn("near_75".into(), near_75));
        funcs.push(make_fn("long_base".into(), long_base));
        funcs.push(make_fn("long_76".into(), long_76));
        funcs.push(make_fn("long_74".into(), long_74));

        let expected = brute_force_code_dup_fps(&funcs);
        assert!(!expected.is_empty());

        let refs: Vec<&ParsedFunction> = funcs.iter().collect();
        let mut actual_findings = Vec::new();
        check_code_duplicates_for_lang(&refs, &mut actual_findings, usize::MAX);
        let actual: BTreeSet<String> = actual_findings.into_iter().map(|f| f.fingerprint).collect();

        assert_eq!(actual, expected);
    }

    #[test]
    fn check_code_duplicates_handles_large_boilerplate_corpus_fast_and_bounded() {
        let mut funcs = Vec::with_capacity(1502);
        let boilerplate: Vec<String> = vec![
            "let", "ID", "=", "ID", ".", "ID", "(", "ID", ")", ";", "if", "ID", "{", "return",
            "ID", ";", "}", "let", "ID", "=", "ID", "+", "NUM", ";",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();

        for i in 0..1500usize {
            let mut toks = boilerplate.clone();
            for k in 0..24usize {
                toks.push(format!("OP_{}_{}", (i + k * 7) % 1009, (i * 3 + k) % 251));
            }
            funcs.push(ParsedFunction {
                lang: SourceLang::Rust,
                name: format!("boiler_{i}"),
                rel_path: format!("src/m_{}.rs", i % 50),
                line: i + 1,
                signature: "fn boiler()".into(),
                tokens: toks,
            });
        }

        let clone_toks: Vec<String> = (0..52).map(|k| format!("UNIQUE_CLONE_{k}")).collect();
        funcs.push(ParsedFunction {
            lang: SourceLang::Rust,
            name: "real_clone_one".into(),
            rel_path: "src/dup_a.rs".into(),
            line: 10,
            signature: "fn real_clone_one()".into(),
            tokens: clone_toks.clone(),
        });
        funcs.push(ParsedFunction {
            lang: SourceLang::Rust,
            name: "real_clone_two".into(),
            rel_path: "src/dup_b.rs".into(),
            line: 20,
            signature: "fn real_clone_two()".into(),
            tokens: clone_toks,
        });

        let mut findings = Vec::new();
        check_code_duplicates(&funcs, &mut findings);
        let expected_fp = sha256_short(
            "CODE_DUPLICATE|src/dup_a.rs::real_clone_one|src/dup_b.rs::real_clone_two",
        );
        assert!(
            findings.iter().any(|f| f.fingerprint == expected_fp),
            "expected real clone pair in findings: {:?}",
            findings
        );
    }

    #[test]
    fn scan_catalog_symbols_skips_noise_dirs_minified_and_oversized_files() {
        let tmp = TempDir::new("catalog-noise-skip");
        fs::create_dir_all(tmp.0.join("src")).unwrap();
        fs::create_dir_all(tmp.0.join("playground/sub")).unwrap();
        fs::create_dir_all(tmp.0.join(".cargo/registry")).unwrap();

        fs::write(
            tmp.0.join("src/real.rs"),
            "pub fn keep_me_real(x: i32) -> i32 { x + 1 }\n",
        )
        .unwrap();
        fs::write(
            tmp.0.join("playground/sub/noise.rs"),
            "pub fn skip_playground() -> i32 { 1 }\n",
        )
        .unwrap();
        fs::write(
            tmp.0.join(".cargo/registry/noise.rs"),
            "pub fn skip_cargo() -> i32 { 1 }\n",
        )
        .unwrap();
        fs::write(
            tmp.0.join("src/app.min.js"),
            "function skipMinified(){return 1;}\n",
        )
        .unwrap();
        let big = format!(
            "pub fn skip_oversized() {{ }}\n{}",
            " ".repeat((MAX_FILE_BYTES as usize) + 128)
        );
        fs::write(tmp.0.join("src/huge.rs"), big).unwrap();

        let index = scan_catalog_symbols(&tmp.0);
        let names: BTreeSet<&str> = index.functions.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains("keep_me_real"), "got: {names:?}");
        assert!(!names.contains("skip_playground"), "got: {names:?}");
        assert!(!names.contains("skip_cargo"), "got: {names:?}");
        assert!(!names.contains("skipMinified"), "got: {names:?}");
        assert!(!names.contains("skip_oversized"), "got: {names:?}");
    }

    #[test]
    fn compile_chips_netlist_builders_and_build_rs_are_exempt_from_code_duplicate_pairs() {
        let tmp = TempDir::new("compile-chips-exempt");
        fs::create_dir_all(tmp.0.join("crates/ops/src")).unwrap();
        let netlist_src = r#"
#[compile_chips(typed)]
pub fn alpha_chip() -> impl CompositeChip<Policy, AlphaReq, AlphaOut> {
    StaticChain::bind_chips(
        "AlphaChip",
        "alpha_in",
        "alpha_out",
        [
            Chip::new("ValidateAlphaChip", "alpha_in", "val_a", Effect::Pure, alpha_validate),
            Chip::new("AlphaChip", "val_a", "alpha_out", Effect::Pure, alpha_eval),
        ],
    )
}

#[compile_chips(typed)]
pub fn beta_chip() -> impl CompositeChip<Policy, BetaReq, BetaOut> {
    StaticChain::bind_chips(
        "BetaChip",
        "beta_in",
        "beta_out",
        [
            Chip::new("ValidateBetaChip", "beta_in", "val_b", Effect::Pure, beta_validate),
            Chip::new("BetaChip", "val_b", "beta_out", Effect::Pure, beta_eval),
        ],
    )
}
"#;
        let build_src = "fn main() { let a = 1 + 2 + 3 + 4 + 5 + 6 + 7 + 8 + 9 + 10 + 11 + 12 + 13 + 14 + 15 + 16 + 17 + 18; println!(\"{a}\"); }\n";
        fs::write(tmp.0.join("crates/ops/src/shared_chips.rs"), netlist_src).unwrap();
        fs::write(tmp.0.join("crates/ops/build.rs"), build_src).unwrap();

        let f_netlist = SourceFile {
            rel_path: "crates/ops/src/shared_chips.rs".into(),
            lang: SourceLang::Rust,
            text: netlist_src.into(),
            is_test_file: false,
        };
        let f_build = SourceFile {
            rel_path: "crates/ops/build.rs".into(),
            lang: SourceLang::Rust,
            text: build_src.into(),
            is_test_file: false,
        };
        assert!(extract_rust_functions(&f_netlist).is_empty());
        assert!(extract_rust_functions(&f_build).is_empty());

        let index = scan_catalog_symbols(&tmp.0);
        let names: BTreeSet<&str> = index.functions.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains("alpha_chip"), "got: {names:?}");
        assert!(names.contains("beta_chip"), "got: {names:?}");
    }
}
