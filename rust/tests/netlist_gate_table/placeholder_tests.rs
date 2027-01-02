use crate::facts::placeholder_scan::scan_file_placeholders;

#[test]
fn placeholder_scan_detects_all_five_finding_kinds() {
    // 1. PLACEHOLDER_UNIMPLEMENTED_STUB
    let stub_rs = concat!(
        "pub fn a() { ",
        "to",
        "do!() }\n",
        "pub fn b() { ",
        "unimple",
        "mented!() }\n",
        "pub fn c() { ",
        "pa",
        "nic!(\"feature not implemented yet\"); }\n",
        "// TODO: stub\npub fn d() -> Result<(), ()> {\n    Ok(())\n}\n",
    );
    let stub_ts = "export function e() { throw new Error(\"not implemented\"); }\n";
    let stub_kt = "fun f() { TODO() }\n";
    let stub_swift = "func g() { fatalError(\"TODO wire api\") }\n";
    let stub_java = "void h() { throw new UnsupportedOperationException(\"not implemented\"); }\n";
    let stub_py = "def i():\n    raise NotImplementedError\n";
    for (rel, src) in [
        ("src/a.rs", stub_rs),
        ("src/e.ts", stub_ts),
        ("src/F.kt", stub_kt),
        ("src/G.swift", stub_swift),
        ("src/H.java", stub_java),
        ("src/i.py", stub_py),
    ] {
        let hits = scan_file_placeholders(rel, src, false);
        assert!(
            hits.iter()
                .any(|h| h.kind == "PLACEHOLDER_UNIMPLEMENTED_STUB"),
            "expected stub finding in {rel}, got {hits:?}"
        );
    }

    // 2. PLACEHOLDER_MOCK_PROD_FILE
    for rel in [
        "src/MockMonitorViews.tsx",
        "src/mock-monitor-probe.ts",
        "src/stub_client.rs",
        "src/NoOpTransport.ts",
        "src/fake_store.py",
    ] {
        let hits = scan_file_placeholders(rel, "export const x = 1;\n", false);
        assert_eq!(hits[0].kind, "PLACEHOLDER_MOCK_PROD_FILE", "failed {rel}");
    }

    // 3. PLACEHOLDER_MOCK_PROD_SYMBOL
    let sym_rs = r#"
pub struct MockClient {
    pub mock_sent_count: usize,
}
pub fn stub_fetch() -> usize { 0 }
"#;
    let sym_ts = r#"
export interface MonitorState {
    mockSentCount: number;
}
export class FakeGateway {}
"#;
    let sym_hits_rs = scan_file_placeholders("src/client.rs", sym_rs, false);
    assert_eq!(
        sym_hits_rs
            .iter()
            .filter(|h| h.kind == "PLACEHOLDER_MOCK_PROD_SYMBOL")
            .count(),
        3,
        "unexpected {sym_hits_rs:?}"
    );
    let sym_hits_ts = scan_file_placeholders("src/state.ts", sym_ts, false);
    assert_eq!(
        sym_hits_ts
            .iter()
            .filter(|h| h.kind == "PLACEHOLDER_MOCK_PROD_SYMBOL")
            .count(),
        2,
        "unexpected {sym_hits_ts:?}"
    );

    // 4. PLACEHOLDER_MOCK_FALLBACK_WIRING
    let fb_ts = r#"
import { MockMonitorStage } from './MockMonitorViews';
const a = real ?? MockMonitorStage;
const b = real || FakeData;
"#;
    let fb_rs = r#"
pub fn f(x: Option<usize>) -> usize {
    let a = x.unwrap_or(MockVal);
    a + x.unwrap_or_else(|| StubVal)
}
"#;
    let fb_hits_ts = scan_file_placeholders("src/view.ts", fb_ts, false);
    assert_eq!(
        fb_hits_ts
            .iter()
            .filter(|h| h.kind == "PLACEHOLDER_MOCK_FALLBACK_WIRING")
            .count(),
        3,
        "unexpected {fb_hits_ts:?}"
    );
    let fb_hits_rs = scan_file_placeholders("src/view.rs", fb_rs, false);
    assert_eq!(
        fb_hits_rs
            .iter()
            .filter(|h| h.kind == "PLACEHOLDER_MOCK_FALLBACK_WIRING")
            .count(),
        2,
        "unexpected {fb_hits_rs:?}"
    );

    // 5. PLACEHOLDER_TEST_INTERNAL_MOCK
    let test_ts = r#"
vi.mock("../operators/verify");
jest.mock("table_engine");
sinon.stub(policyModule, "check");
vi.mock("node:fs");
"#;
    let test_hits = scan_file_placeholders("tests/demo.test.ts", test_ts, true);
    assert_eq!(test_hits.len(), 3, "unexpected {test_hits:?}");
    assert!(test_hits
        .iter()
        .all(|h| h.kind == "PLACEHOLDER_TEST_INTERNAL_MOCK"));
}

#[test]
fn placeholder_scan_respects_mandatory_whitelists() {
    // 1. Skipped directories
    for rel in [
        "vendor/MockClient.ts",
        "patches/stub_fix.rs",
        "third_party/fake.py",
        "fixtures/mock_data.ts",
        "node_modules/MockLib.js",
        "target/mock_out.rs",
        "dist/Stub.js",
        "evidence/mock.ts",
        "docs/MockGuide.ts",
        "memory/stub.rs",
    ] {
        assert!(
            scan_file_placeholders(rel, concat!("to", "do!()\n"), false).is_empty(),
            "should skip {rel}"
        );
    }

    // 2. UI placeholder attributes/selectors & template placeholders param
    let ui_ts = r#"
export function Input({ placeholders }: { placeholders: string[] }) {
    const attr = el.getAttribute('placeholder');
    return `<input placeholder="enter" data-p="::placeholder" />` + attr + placeholders.join(',');
}
"#;
    let ui_rs = r#"
pub fn render_template(placeholders: &[(&str, &str)]) -> String {
    let mut dummy = 1usize;
    let _ = dummy;
    let _ = "placeholder: not a stub";
    placeholders.len().to_string()
}
"#;
    assert!(scan_file_placeholders("src/ui.tsx", ui_ts, false).is_empty());
    assert!(scan_file_placeholders("src/tpl.rs", ui_rs, false).is_empty());

    // 3. Android Binder $Stub
    let binder = "import android.os.IClipboard$Stub;\nval s = IClipboard$Stub.asInterface(b);\n";
    assert!(scan_file_placeholders("src/Clip.kt", binder, false).is_empty());

    // 4. Enum variants & explicit Err(...) protocol denials
    let enum_and_err = r#"
pub enum Action {
    Noop,
    NoopEmptyCompact,
}
pub enum TestCommandKind {
    Placeholder,
}
pub fn deny() -> Result<(), String> {
    // comment mentioning MockClient and not implemented
    Err("PROTOCOL_DENIED".into())
}
#[cfg(test)]
mod tests {
    fn ok() {
        let _ = "placeholder";
    }
}
"#;
    assert!(
        scan_file_placeholders("src/proto.rs", enum_and_err, false).is_empty(),
        "enum/Err/comment/cfg(test) must not trigger"
    );

    // 5. Local variables, substring noop, and clean self-scan of placeholder files
    let self_like = r#"
pub fn record_noop_migration() -> usize {
    let mut dummy_std = 0usize;
    dummy_std += 1;
    dummy_std
}
"#;
    assert!(scan_file_placeholders("src/migration.rs", self_like, false).is_empty());
    assert!(scan_file_placeholders(
        "rust/src/operators/facts/placeholder_policy.rs",
        include_str!("../../src/operators/facts/placeholder_policy.rs"),
        false,
    )
    .is_empty());
    assert!(scan_file_placeholders(
        "rust/src/operators/facts/placeholder_scan.rs",
        include_str!("../../src/operators/facts/placeholder_scan.rs"),
        false,
    )
    .is_empty());
}
