// @chip:circuit-pure
//! Pure classification tables and normalization helpers for source-fact extraction.

use super::model::SourceLang;
use pipeline_runtime::operators::{flag_lut::FlagRow, logic, lut, mux};
use sha2::{Digest, Sha256};

// @table:config id=facts.skip_dirs object=SourceFacts module=facts
pub const SKIP_DIRS: &[&str] = &[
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
    "build-control",
    "build-contracts",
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
    "sealed",
];

// @table:config id=facts.skip_file_suffixes object=SourceFacts module=facts
pub const SKIP_FILE_SUFFIXES: &[&str] = &[
    ".min.js",
    ".min.mjs",
    ".min.cjs",
    ".bundle.js",
    ".bundle.mjs",
    ".d.ts",
];

// @table:config id=facts.ext_lang object=SourceFacts module=facts
pub const EXT_LANG_MAP: &[(&str, SourceLang)] = &[
    ("rs", SourceLang::Rust),
    ("ts", SourceLang::TypeScript),
    ("tsx", SourceLang::TypeScript),
    ("js", SourceLang::JavaScript),
    ("jsx", SourceLang::JavaScript),
    ("mjs", SourceLang::JavaScript),
    ("cjs", SourceLang::JavaScript),
    ("py", SourceLang::Python),
    ("sh", SourceLang::Shell),
    ("bash", SourceLang::Shell),
    ("zsh", SourceLang::Shell),
    ("ps1", SourceLang::PowerShell),
    ("psm1", SourceLang::PowerShell),
];

// @table:config id=facts.test_suffixes object=SourceFacts module=facts
pub const TEST_FILE_SUFFIXES: &[&str] = &[
    "_test.rs",
    "_tests.rs",
    ".test.ts",
    ".test.tsx",
    ".test.js",
    ".test.jsx",
    ".test.mjs",
    ".test.cjs",
    ".spec.ts",
    ".spec.tsx",
    ".spec.js",
    ".spec.jsx",
    ".spec.mjs",
    ".spec.cjs",
    "_test.py",
];

// @table:config id=facts.iter_search_methods object=SourceFacts module=facts
pub const ITER_SEARCH_METHODS: &[&str] = &["any", "find", "position", "rposition", "find_map"];

// @table:config id=facts.iter_origin_methods object=SourceFacts module=facts
pub const ITER_ORIGIN_METHODS: &[&str] = &["iter", "into_iter", "iter_mut", "chars", "lines"];

// @table:config id=facts.chain_types object=SourceFacts module=facts
pub const CHAIN_TYPE_TABLE: &[(&str, bool)] = &[
    ("StaticChain", true),
    ("Chain2", false),
    ("Chain3", false),
    ("Chain4", false),
];

// @table:config id=facts.rust_keywords object=SourceFacts module=facts
pub const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while",
];

// @table:config id=facts.ts_js_keywords object=SourceFacts module=facts
pub const TS_JS_KEYWORDS: &[(&str, bool)] = &[
    ("as", false),
    ("async", false),
    ("await", false),
    ("break", false),
    ("case", true),
    ("catch", true),
    ("class", true),
    ("const", false),
    ("continue", false),
    ("default", false),
    ("delete", false),
    ("do", true),
    ("else", true),
    ("enum", false),
    ("export", false),
    ("extends", false),
    ("false", false),
    ("finally", false),
    ("for", true),
    ("from", false),
    ("function", true),
    ("if", true),
    ("import", false),
    ("in", false),
    ("instanceof", false),
    ("interface", false),
    ("let", false),
    ("new", true),
    ("null", false),
    ("of", false),
    ("return", true),
    ("static", false),
    ("super", false),
    ("switch", true),
    ("this", false),
    ("throw", true),
    ("true", false),
    ("try", false),
    ("type", false),
    ("typeof", false),
    ("undefined", false),
    ("var", false),
    ("void", false),
    ("while", true),
    ("with", true),
    ("yield", false),
];

// @table:config id=facts.py_control_keywords object=SourceFacts module=facts
pub const PY_CONTROL_KEYWORDS: &[&str] = &["if", "elif", "for", "while", "match"];

// @table:config id=facts.sh_control_keywords object=SourceFacts module=facts
pub const SH_CONTROL_KEYWORDS: &[&str] = &["if", "elif", "case", "for", "while", "until"];

// @table:config id=facts.ps_control_keywords object=SourceFacts module=facts
pub const PS_CONTROL_KEYWORDS: &[&str] = &["if", "elseif", "switch", "for", "foreach", "while"];

// @table:config id=facts.lang_keywords object=SourceFacts module=facts
pub const LANG_KEYWORDS: &[(SourceLang, &[&str])] = &[
    (SourceLang::Rust, RUST_KEYWORDS),
    (SourceLang::Python, PY_CONTROL_KEYWORDS),
    (SourceLang::Shell, SH_CONTROL_KEYWORDS),
    (SourceLang::PowerShell, PS_CONTROL_KEYWORDS),
    (SourceLang::Other, &[]),
];

// @table:config id=facts.lang_control_keywords object=SourceFacts module=facts
pub const LANG_CONTROL_KEYWORDS: &[(SourceLang, &[&str])] = &[
    (SourceLang::TypeScript, &["if", "switch", "for", "while"]),
    (SourceLang::JavaScript, &["if", "switch", "for", "while"]),
    (SourceLang::Python, PY_CONTROL_KEYWORDS),
    (SourceLang::Shell, SH_CONTROL_KEYWORDS),
    (SourceLang::PowerShell, PS_CONTROL_KEYWORDS),
    (SourceLang::Rust, &["if", "match", "for", "while", "loop"]),
    (SourceLang::Other, &[]),
];

// @table:config id=facts.lang_lex_profile object=SourceFacts module=facts
// (lang, hash_comment, single_quote_str)
const LANG_LEX_PROFILE: &[(SourceLang, bool, bool)] = &[
    (SourceLang::Python, true, true),
    (SourceLang::Shell, true, true),
    (SourceLang::PowerShell, true, true),
    (SourceLang::TypeScript, false, true),
    (SourceLang::JavaScript, false, true),
];

// @table:config id=facts.lang_slash_comment object=SourceFacts module=facts
const SLASH_COMMENT_LANGS: &[SourceLang] = &[
    SourceLang::Rust,
    SourceLang::TypeScript,
    SourceLang::JavaScript,
    SourceLang::Other,
];

// @table:config id=facts.lang_template_strings object=SourceFacts module=facts
const TEMPLATE_STRING_LANGS: &[SourceLang] = &[SourceLang::TypeScript, SourceLang::JavaScript];

pub fn detect_lang(path: &str) -> SourceLang {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    lut::lookup_value(EXT_LANG_MAP, &ext.as_str())
        .ok()
        .flatten()
        .unwrap_or(SourceLang::Other)
}

pub fn is_supported_source_lang(lang: SourceLang) -> bool {
    !matches!(lang, SourceLang::Other)
}

pub fn is_ts_or_js(lang: SourceLang) -> bool {
    TEMPLATE_STRING_LANGS.contains(&lang)
}

pub fn uses_hash_comments(lang: SourceLang) -> bool {
    table_engine::find_rule(LANG_LEX_PROFILE, |(l, hash, _)| *l == lang && *hash)
        .ok()
        .flatten()
        .is_some()
}

pub fn uses_slash_comments(lang: SourceLang) -> bool {
    SLASH_COMMENT_LANGS.contains(&lang)
}

pub fn supports_single_quote_strings(lang: SourceLang) -> bool {
    table_engine::find_rule(LANG_LEX_PROFILE, |(l, _, single_q)| *l == lang && *single_q)
        .ok()
        .flatten()
        .is_some()
}

pub fn is_skip_dir(name: &str) -> bool {
    SKIP_DIRS.contains(&name)
}

pub fn is_skipped_file_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    any_rule_matches(SKIP_FILE_SUFFIXES, |suffix| lower.ends_with(suffix))
}

pub fn is_test_path(rel_path: &str) -> bool {
    let lower = rel_path.to_ascii_lowercase();
    let file_name = lower.rsplit('/').next().unwrap_or(&lower);
    logic::any(&[
        lower.starts_with("tests/"),
        lower.contains("/tests/"),
        file_name == "tests.rs",
        file_name.starts_with("test_") && file_name.ends_with(".py"),
        any_rule_matches(TEST_FILE_SUFFIXES, |s| file_name.ends_with(s)),
    ])
}

pub fn is_build_rs_path(rel_path: &str) -> bool {
    let norm = rel_path.replace('\\', "/");
    logic::any(&[norm == "build.rs", norm.ends_with("/build.rs")])
}

pub fn is_iter_search_method(method: &str) -> bool {
    ITER_SEARCH_METHODS.contains(&method)
}

pub fn is_iter_origin_method(method: &str) -> bool {
    ITER_ORIGIN_METHODS.contains(&method)
}

pub fn chain_kind_is_static(type_name: &str) -> Option<bool> {
    lut::lookup_value(CHAIN_TYPE_TABLE, &type_name)
        .ok()
        .flatten()
}

pub fn keywords_for(lang: SourceLang) -> &'static [&'static str] {
    lut::lookup_value(LANG_KEYWORDS, &lang)
        .ok()
        .flatten()
        .unwrap_or(&[])
}

pub fn is_ts_control_keyword(ident: &str) -> bool {
    lut::enabled_key(TS_JS_KEYWORDS, &ident).unwrap_or(false)
}

pub fn is_keyword_for(lang: SourceLang, ident: &str) -> bool {
    mux::mux2(
        is_ts_or_js(lang),
        lut::contains_key(TS_JS_KEYWORDS, &ident).unwrap_or(false),
        keywords_for(lang).contains(&ident),
    )
}

pub(crate) fn matches_flag_row_n<const N: usize>(
    rule: &[Option<bool>; N],
    actual: &[bool; N],
) -> bool {
    rule.iter()
        .zip(actual.iter())
        .all(|(expected, value)| lut::cell_eq(*expected, *value))
}

pub(crate) fn decide_flag_pla_n<const N: usize, R: Copy>(
    rows: &[FlagRow<R, N>],
    facts: [bool; N],
    fallback: R,
) -> R {
    lut::pla_unique(
        rows,
        |row| matches_flag_row_n(&row.when, &facts),
        |row| Ok(row.out),
    )
    .unwrap_or(fallback)
}

pub(crate) fn any_rule_matches<R>(rows: &[R], pred: impl Fn(&R) -> bool) -> bool {
    table_engine::decide(rows, table_engine::Mode::Ordered, pred, |_| Ok(true)).is_ok()
}

pub fn control_keywords_for(lang: SourceLang) -> &'static [&'static str] {
    lut::lookup_value(LANG_CONTROL_KEYWORDS, &lang)
        .ok()
        .flatten()
        .unwrap_or(&[])
}

pub fn sha256_short(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hash_tokens(tokens: &[String]) -> String {
    let joined = tokens.join("\x1f");
    sha256_short(&joined)
}

pub fn total_line_count(text: &str) -> usize {
    text.lines().count()
}

pub fn strip_as_const(s: &str) -> &str {
    s.trim()
        .strip_suffix("as const")
        .map(str::trim)
        .unwrap_or_else(|| s.trim())
}

pub fn unquote_atom(s: &str) -> &str {
    let t = strip_as_const(s);
    let quoted = logic::any(&[
        t.starts_with('"') && t.ends_with('"'),
        t.starts_with('\'') && t.ends_with('\''),
        t.starts_with('`') && t.ends_with('`'),
    ]);
    (t.len() >= 2 && quoted)
        .then(|| &t[1..t.len() - 1])
        .unwrap_or(t)
}

pub fn normalize_atom(s: &str) -> String {
    unquote_atom(s)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_languages_and_test_paths() {
        assert_eq!(detect_lang("src/lib.rs"), SourceLang::Rust);
        assert_eq!(detect_lang("web/app.tsx"), SourceLang::TypeScript);
        assert_eq!(detect_lang("web/app.mjs"), SourceLang::JavaScript);
        assert_eq!(detect_lang("tools/run.py"), SourceLang::Python);
        assert_eq!(detect_lang("scripts/install.sh"), SourceLang::Shell);
        assert_eq!(detect_lang("scripts/install.ps1"), SourceLang::PowerShell);
        assert_eq!(detect_lang("README.md"), SourceLang::Other);

        assert!(is_test_path("tests/smoke.rs"));
        assert!(is_test_path("rust/src/foo_test.rs"));
        assert!(is_test_path("web/foo.spec.ts"));
        assert!(is_test_path("scripts/test_core.py"));
        assert!(!is_test_path("rust/src/operators/verify.rs"));
    }

    #[test]
    fn classifies_skip_dirs_and_chains() {
        assert!(is_skip_dir("target"));
        assert!(is_skip_dir("sealed"));
        assert!(is_skip_dir("DerivedData"));
        assert!(!is_skip_dir("operators"));
        assert_eq!(chain_kind_is_static("StaticChain"), Some(true));
        assert_eq!(chain_kind_is_static("Chain2"), Some(false));
        assert_eq!(chain_kind_is_static("Chain3"), Some(false));
        assert_eq!(chain_kind_is_static("Chain4"), Some(false));
        assert_eq!(chain_kind_is_static("Vec"), None);
    }
}
