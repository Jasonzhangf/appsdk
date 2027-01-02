// @chip:circuit-pure
//! Pure classification tables and matching helpers for placeholder/mock scanning.

use super::policy::any_rule_matches;
use pipeline_runtime::operators::{logic, lut, mux};

pub(crate) const KIND_UNIMPLEMENTED_STUB: &str = "PLACEHOLDER_UNIMPLEMENTED_STUB";
pub(crate) const KIND_MOCK_PROD_FILE: &str = "PLACEHOLDER_MOCK_PROD_FILE";
pub(crate) const KIND_MOCK_PROD_SYMBOL: &str = "PLACEHOLDER_MOCK_PROD_SYMBOL";
pub(crate) const KIND_MOCK_FALLBACK_WIRING: &str = "PLACEHOLDER_MOCK_FALLBACK_WIRING";
pub(crate) const KIND_TEST_INTERNAL_MOCK: &str = "PLACEHOLDER_TEST_INTERNAL_MOCK";

// @table:config id=facts.placeholder_remediations object=PlaceholderFinding module=facts
const REMEDIATIONS: &[(&str, &str)] = &[
    (
        KIND_UNIMPLEMENTED_STUB,
        "Replace stub or return explicit protocol Err(...).",
    ),
    (
        KIND_MOCK_PROD_FILE,
        "Remove mock/stub/fake/dummy/noop file from prod or move to tests/.",
    ),
    (
        KIND_MOCK_PROD_SYMBOL,
        "Replace mock/stub/fake/dummy/noop prod symbol or field.",
    ),
    (
        KIND_MOCK_FALLBACK_WIRING,
        "Remove mock fallback/import from prod; fail closed.",
    ),
    (
        KIND_TEST_INTERNAL_MOCK,
        "Mock only external I/O, not internal operators/chips/fsm/policy.",
    ),
];

// @table:config id=facts.placeholder_skip_paths object=PlaceholderFinding module=facts
const SKIP_PATHS: &[&str] = &[
    "/vendor/",
    "/patches/",
    "/third_party/",
    "/fixtures/",
    "/node_modules/",
    "/target/",
    "/dist/",
    "/evidence/",
    "/docs/",
    "/memory/",
    "/tmp/",
];

// @table:config id=facts.placeholder_exts object=PlaceholderFinding module=facts
const SCANNABLE_EXTS: &str = "|rs|ts|tsx|mts|cts|js|jsx|mjs|cjs|py|kt|kts|java|swift|go|cs|";

// @table:config id=facts.placeholder_mock_exact object=PlaceholderFinding module=facts
const MOCK_EXACT: &[&str] = &["mock", "stub", "fake", "dummy", "noop"];

// @table:config id=facts.placeholder_mock_snake object=PlaceholderFinding module=facts
const MOCK_SNAKE: &[&str] = &["mock_", "stub_", "fake_", "dummy_", "noop_"];

// @table:config id=facts.placeholder_mock_dash object=PlaceholderFinding module=facts
const MOCK_DASH: &[&str] = &["mock-", "stub-", "fake-", "dummy-", "noop-"];

// @table:config id=facts.placeholder_mock_pascal object=PlaceholderFinding module=facts
const MOCK_PASCAL: &[&str] = &["Mock", "Stub", "Fake", "Dummy", "Noop", "NoOp"];

// @table:config id=facts.placeholder_decl_keywords object=PlaceholderFinding module=facts
const DECL_KEYWORDS: &str = "|struct|fn|class|interface|function|const|type|";

// @table:config id=facts.placeholder_decl_modifiers object=PlaceholderFinding module=facts
const DECL_MODIFIERS: &str = "|pub|export|default|async|abstract|declare|unsafe|extern|static|private|protected|public|readonly|override|final|internal|open|data|";

// @table:config id=facts.placeholder_stub_markers object=PlaceholderFinding module=facts
pub(crate) const STUB_CODE_MARKERS: &[(&str, bool, &str)] = &[
    ("todo!(", false, "todo!()"),
    ("unimplemented!(", false, "unimplemented!()"),
    ("NotImplementedError", true, "NotImplementedError"),
    ("TODO(", false, "TODO()"),
];

// @table:config id=facts.placeholder_stub_calls object=PlaceholderFinding module=facts
pub(crate) const STUB_CALL_RULES: &[(&str, &[&str], &str)] = &[
    (
        "panic!(",
        &["not implemented", "unimplemented", "todo:", "todo "],
        "panic!",
    ),
    (
        "throw new Error(",
        &["not implemented", "unimplemented", "todo:", "todo "],
        "throw new Error",
    ),
    (
        "throw Error(",
        &["not implemented", "unimplemented", "todo:", "todo "],
        "throw Error",
    ),
    (
        "fatalError(",
        &["todo", "not implemented", "unimplemented"],
        "fatalError",
    ),
    (
        "UnsupportedOperationException(",
        &["not implemented", "unimplemented", "todo"],
        "UnsupportedOperationException",
    ),
];

// @table:config id=facts.placeholder_trivial_bodies object=PlaceholderFinding module=facts
const TRIVIAL_BODIES: &str = "||()|Ok(())|None|pass|return|return;|return null|return null;|return undefined|return undefined;|return []|return [];|return {}|return {};|return true|return true;|return false|return false;|";

// @table:config id=facts.placeholder_stub_signals object=PlaceholderFinding module=facts
const STUB_SIGNALS: &[&str] = &[
    "placeholder",
    "not implemented",
    "unimplemented",
    "todo",
    "fixme",
    "stub",
    "fake",
    "mock",
];

// @table:config id=facts.placeholder_test_mock_calls object=PlaceholderFinding module=facts
pub(crate) const TEST_MOCK_CALLS: &[&str] = &[
    "vi.mock(",
    "vi.doMock(",
    "jest.mock(",
    "jest.doMock(",
    "sinon.stub(",
];

// @table:config id=facts.placeholder_internal_targets object=PlaceholderFinding module=facts
const INTERNAL_TARGETS: &[&str] = &[
    "operators/",
    "chips/",
    "fsm/",
    "policy",
    "table_engine",
    "pipeline_runtime",
];

// @table:config id=facts.placeholder_ui_whitelist object=PlaceholderFinding module=facts
const UI_WHITELIST: &[&str] = &[
    "placeholder=",
    "placeholder:",
    "::placeholder",
    "getattribute('placeholder')",
    "getattribute(\"placeholder\")",
    "placeholders",
];

// @table:config id=facts.placeholder_fallback_ops object=PlaceholderFinding module=facts
pub(crate) const FALLBACK_OPS: &[&str] = &["??", "||"];

pub(crate) fn remediation_for(kind: &str) -> &'static str {
    lut::lookup_value(REMEDIATIONS, &kind)
        .ok()
        .flatten()
        .unwrap_or("Remove placeholder/mock code from production.")
}

pub(crate) fn should_skip_path(rel: &str) -> bool {
    let slash = rel.replace('\\', "/");
    let padded = format!("/{}", slash.strip_prefix("./").unwrap_or(&slash));
    any_rule_matches(SKIP_PATHS, |seg| padded.contains(seg))
}

pub(crate) fn file_name_of(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

pub(crate) fn file_stem_of(name: &str) -> &str {
    name.split('.').next().unwrap_or(name)
}

pub(crate) fn is_scannable_ext(rel: &str) -> bool {
    let ext = file_name_of(rel)
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    SCANNABLE_EXTS.contains(&format!("|{ext}|"))
}

fn is_tail(rest: &str, allow_dash: bool) -> bool {
    rest.bytes().next().is_none_or(|b| {
        logic::any(&[
            b.is_ascii_uppercase(),
            b.is_ascii_digit(),
            b == b'_',
            allow_dash && b == b'-',
        ])
    })
}

fn is_binder_stub(ident: &str) -> bool {
    ident.contains("$Stub")
}

fn has_pascal(ident: &str, prefixes: &[&str], allow_dash: bool) -> bool {
    any_rule_matches(prefixes, |p| {
        ident
            .strip_prefix(p)
            .is_some_and(|r| is_tail(r, allow_dash))
    })
}

pub(crate) fn is_mock_filename(rel: &str) -> bool {
    let name = file_name_of(rel);
    let stem = file_stem_of(name);
    let lower = stem.to_ascii_lowercase();
    logic::all(&[
        !is_binder_stub(name),
        logic::any(&[
            MOCK_EXACT.contains(&lower.as_str()),
            any_rule_matches(MOCK_SNAKE, |p| lower.starts_with(p)),
            any_rule_matches(MOCK_DASH, |p| lower.starts_with(p)),
            has_pascal(stem, MOCK_PASCAL, true),
        ]),
    ])
}

pub(crate) fn is_mock_symbol_name(name: &str) -> bool {
    logic::all(&[
        !is_binder_stub(name),
        logic::any(&[
            has_pascal(name, MOCK_PASCAL, false),
            any_rule_matches(MOCK_SNAKE, |p| name.starts_with(p)),
        ]),
    ])
}

pub(crate) fn is_mock_field_name(name: &str) -> bool {
    let camel = name
        .strip_prefix("mock")
        .and_then(|r| r.bytes().next())
        .is_some_and(|b| b.is_ascii_uppercase());
    logic::all(&[
        !is_binder_stub(name),
        logic::any(&[
            camel,
            any_rule_matches(&MOCK_SNAKE[..3], |p| name.starts_with(p)),
        ]),
    ])
}

pub(crate) fn is_mock_import_name(name: &str) -> bool {
    logic::all(&[
        !is_binder_stub(name),
        logic::any(&[
            has_pascal(name, &MOCK_PASCAL[..3], false),
            any_rule_matches(&MOCK_SNAKE[..3], |p| name.starts_with(p)),
        ]),
    ])
}

pub(crate) fn is_mock_module_stem(stem: &str) -> bool {
    let lower = stem.to_ascii_lowercase();
    logic::all(&[
        !is_binder_stub(stem),
        logic::any(&[
            MOCK_EXACT[..3].contains(&lower.as_str()),
            any_rule_matches(&MOCK_SNAKE[..3], |p| lower.starts_with(p)),
            any_rule_matches(&MOCK_DASH[..3], |p| lower.starts_with(p)),
            has_pascal(stem, &MOCK_PASCAL[..3], true),
        ]),
    ])
}

pub(crate) fn is_internal_mock_target(arg: &str) -> bool {
    any_rule_matches(INTERNAL_TARGETS, |n| arg.contains(n))
}

pub(crate) fn is_trivial_stub_body(body: &str) -> bool {
    TRIVIAL_BODIES.contains(&format!("|{}|", body.trim()))
}

pub(crate) fn has_stub_signal(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let ui_only = logic::all(&[
        lower.contains("placeholder"),
        any_rule_matches(UI_WHITELIST, |w| lower.contains(w)),
    ]);
    mux::mux2(
        ui_only,
        false,
        any_rule_matches(STUB_SIGNALS, |s| lower.contains(s)),
    )
}

pub(crate) fn is_decl_keyword(word: &str) -> bool {
    DECL_KEYWORDS.contains(&format!("|{word}|"))
}

pub(crate) fn is_decl_modifier(word: &str) -> bool {
    DECL_MODIFIERS.contains(&format!("|{word}|"))
}
