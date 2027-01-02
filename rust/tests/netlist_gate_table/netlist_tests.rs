use crate::netlist::{build_netlist_dir, netlist_cli, NetlistOptions};
use crate::TempDir;

#[test]
fn netlist_legacy_compat_allows_iter_search_when_zero_debt_false() {
    let tmp = TempDir::new("nl-legacy");
    tmp.write(
        "src/pure.rs",
        "// @chip:circuit-pure\npub fn legacy(items: &[i32]) -> bool {\n    let _a = items.iter().find(|x| **x == 1);\n    let _b = items.iter_mut().position(|x| *x == 2);\n    items.into_iter().any(|x| *x == 3)\n}\n",
    );
    let opts = NetlistOptions {
        root: tmp.path().to_path_buf(),
        strict: true,
        enforce_zero_branch: true,
        ..Default::default()
    };
    let (nl, rc) = build_netlist_dir(tmp.path(), &opts).expect("build netlist");
    assert_eq!(rc, 0, "legacy non-zero_debt should allow iter search: {nl}");
    assert_eq!(nl["summary"]["zero_branch_errors"], 0);
}

#[test]
fn netlist_zero_debt_blocks_iter_search_and_missing_marker() {
    let tmp = TempDir::new("nl-strict");
    tmp.write(
        ".appsdk/project.json",
        r#"{"zero_debt": true, "skeleton": "src/skeleton", "operators": "src/operators", "config": "src/config"}"#,
    );
    tmp.write(
        "src/operators/pure.rs",
        "// @chip:circuit-pure\npub fn bad(items: &[i32]) -> bool {\n    let _a = items.iter().find(|x| **x == 1);\n    let _b = items.iter_mut().position(|x| *x == 2);\n    items.into_iter().any(|x| *x == 3)\n}\n",
    );
    tmp.write("src/operators/nomarker.rs", "pub fn bare() -> i32 { 1 }\n");
    let opts = NetlistOptions {
        root: tmp.path().to_path_buf(),
        ..Default::default()
    };
    let (nl, rc) = build_netlist_dir(tmp.path(), &opts).expect("build netlist");
    assert_eq!(rc, 2);
    assert_eq!(nl["zero_debt"], true);
    let kinds: Vec<&str> = nl["zero_branch_errors"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["kind"].as_str())
        .collect();
    assert_eq!(
        kinds
            .iter()
            .filter(|k| **k == "HANDWRITTEN_ITER_SEARCH_IN_CHIP")
            .count(),
        3,
        "kinds={kinds:?}"
    );
    assert!(
        kinds.contains(&"MISSING_CIRCUIT_PURE_MARKER"),
        "kinds={kinds:?}"
    );
}

#[test]
fn netlist_parses_chain2_chain3_chain4_and_registry() {
    let tmp = TempDir::new("nl-chains");
    let table_marker = format!("// @{} module=chip_registry", "table:chips");
    tmp.write(
        "src/registry.rs",
        &format!(
            "{table_marker}\npub const CHIP_REGISTRY: &[ChipRegistryRow] = &[\n    ChipRegistryRow {{ chip_id: \"alpha.circuit\", tier: \"L1\", cold_policy: \"P\", in_port: \"in\", out_port: \"out\", effect: \"Pure\", owner: \"alpha\", sealed_ref: \"\" }},\n    ChipRegistryRow {{ chip_id: \"beta.circuit\", tier: \"L1\", cold_policy: \"P\", in_port: \"in\", out_port: \"out\", effect: \"Pure\", owner: \"beta\", sealed_ref: \"\" }},\n    ChipRegistryRow {{ chip_id: \"gamma.circuit\", tier: \"L2\", cold_policy: \"P\", in_port: \"in\", out_port: \"out\", effect: \"Pure\", owner: \"gamma\", sealed_ref: \"\" }},\n];\n"
        ),
    );
    tmp.write(
        "src/chains.rs",
        r#"
pub const ALPHA_SPEC: ChipChainSpec<2> = ChipChainSpec::new(
    "alpha.circuit", "in", "out",
    [
        ChipStepSpec::new("a.s1", "in", "m1", Effect::Pure),
        ChipStepSpec::new("a.s2", "m1", "out", Effect::Pure),
    ],
);
pub fn build_alpha() -> Chain2<Ctx, In, Out> { Chain2::new(&ALPHA_SPEC, s1, s2) }

pub const BETA_SPEC: ChipChainSpec<3> = ChipChainSpec::new(
    "beta.circuit", "in", "out",
    [
        ChipStepSpec::new("b.s1", "in", "s1", Effect::Pure),
        ChipStepSpec::new("b.s2", "s1", "s2", Effect::Pure),
        ChipStepSpec::new("b.s3", "s2", "out", Effect::Pure),
    ],
);
pub fn build_beta() -> Chain3<Ctx, In, Out> { Chain3::new(&BETA_SPEC, b1, b2, b3) }

pub const GAMMA_SPEC: ChipChainSpec<4> = ChipChainSpec::new(
    "gamma.circuit", "in", "out",
    [
        ChipStepSpec::new("g.s1", "in", "s1", Effect::Pure),
        ChipStepSpec::new("g.s2", "s1", "s2", Effect::Pure),
        ChipStepSpec::new("g.s3", "s2", "s3", Effect::Pure),
        ChipStepSpec::new("g.s4", "s3", "out", Effect::Pure),
    ],
);
pub fn build_gamma() -> Chain4<Ctx, In, Out> { Chain4::new(&GAMMA_SPEC, g1, g2, g3, g4) }
"#,
    );
    let opts = NetlistOptions {
        root: tmp.path().to_path_buf(),
        strict: true,
        require_registry: true,
        ..Default::default()
    };
    let (nl, rc) = build_netlist_dir(tmp.path(), &opts).expect("build netlist");
    assert_eq!(rc, 0, "netlist={nl}");
    assert_eq!(nl["summary"]["circuits"], 3);
    assert_eq!(nl["summary"]["registry_errors"], 0);
    assert_eq!(nl["summary"]["topology_errors"], 0);
}

#[test]
fn netlist_shell_manifest_invalid_fails_closed() {
    for payload in [
        "{ broken json",
        r#"{"entries": [{"path": "src/shell.rs"}]}"#,
        r#"{"files": "not-a-list"}"#,
        r#"{"files": [{"max_loc": 100}]}"#,
        r#"{"files": ["   "]}"#,
    ] {
        let tmp = TempDir::new("nl-bad-manifest");
        tmp.write(".appsdk/shell-manifest.json", payload);
        let opts = NetlistOptions {
            root: tmp.path().to_path_buf(),
            enforce_shell_complexity: true,
            ..Default::default()
        };
        let (nl, rc) = build_netlist_dir(tmp.path(), &opts).expect("build");
        assert_eq!(rc, 2, "payload={payload}");
        assert_eq!(
            nl["shell_complexity_errors"][0]["kind"],
            "SHELL_MANIFEST_INVALID"
        );
    }
}

#[test]
fn netlist_cli_table_and_render_smoke() {
    let tmp = TempDir::new("nl-cli");
    tmp.write(
        "src/pure.rs",
        "// @chip:circuit-pure\npub const X: i32 = 1;\n",
    );
    let out = tmp.path().join("out.json");
    let mut args = vec![
        "build".to_string(),
        "--root".to_string(),
        tmp.path().to_string_lossy().into_owned(),
        "--out".to_string(),
        out.to_string_lossy().into_owned(),
    ]
    .into_iter()
    .peekable();
    assert_eq!(netlist_cli(&mut args).unwrap(), 0);
    assert!(out.is_file());
}

#[test]
fn netlist_circuit_pure_marker_ignores_string_literals() {
    let tmp = TempDir::new("nl-marker-str");
    tmp.write(
        ".appsdk/project.json",
        r#"{"zero_debt": true, "skeleton": "src/skeleton", "operators": "src/operators", "config": "src/config"}"#,
    );
    tmp.write(
        "src/operators/msg.rs",
        "pub fn msg(x: bool) -> &'static str {\n    if x { \"must contain '// @chip:circuit-pure'\" } else { \"ok\" }\n}\n",
    );
    let opts = NetlistOptions {
        root: tmp.path().to_path_buf(),
        enforce_zero_branch: true,
        ..Default::default()
    };
    let (nl, _) = build_netlist_dir(tmp.path(), &opts).expect("build netlist");
    let errs = nl["zero_branch_errors"].as_array().unwrap();
    assert!(
        !errs
            .iter()
            .any(|e| e["kind"] == "HANDWRITTEN_BRANCH_IN_CHIP"),
        "string literal marker must not trigger HANDWRITTEN_BRANCH_IN_CHIP: {errs:?}"
    );
    assert!(
        nl["circuit_pure_files"].as_array().unwrap().is_empty(),
        "string literal must not classify file as circuit-pure: {nl}"
    );
}

#[test]
fn netlist_sealed_ontology_scopes_to_annotated_or_ontology_modules() {
    let tmp = TempDir::new("nl-onto-scope");
    let tag_obj = format!("// @{} module=demo", "table:objects");
    tmp.write(
        "src/ontology.rs",
        &format!(
            "{tag_obj}\npub const OBJECTS: &[(&str, &str)] = &[(\"Graph\", \"id\")];\n#[derive(Default)]\npub struct Graph {{ pub id: String }}\n"
        ),
    );
    tmp.write(
        "src/schema.rs",
        "#[derive(Default)]\npub struct Graph { pub id: String }\n",
    );
    tmp.write(
        "src/annotated.rs",
        &format!("{tag_obj}\npub struct Graph {{ pub id: String }}\n"),
    );
    let opts = NetlistOptions {
        root: tmp.path().to_path_buf(),
        enforce_sealed_ontology: true,
        ..Default::default()
    };
    let (nl, rc) = build_netlist_dir(tmp.path(), &opts).expect("build netlist");
    assert_eq!(rc, 2);
    let errs = nl["sealed_ontology_errors"].as_array().unwrap();
    assert!(
        errs.iter().any(|e| e["file"] == "src/ontology.rs"),
        "ontology.rs should be checked: {errs:?}"
    );
    assert!(
        errs.iter().any(|e| e["file"] == "src/annotated.rs"),
        "annotated struct should be checked: {errs:?}"
    );
    assert!(
        !errs.iter().any(|e| e["file"] == "src/schema.rs"),
        "unrelated schema.rs DTO must not false-positive: {errs:?}"
    );
}

#[test]
fn netlist_missing_marker_skips_pure_hubs_models_and_test_files() {
    let tmp = TempDir::new("nl-exempt");
    tmp.write(
        ".appsdk/project.json",
        r#"{"zero_debt": true, "skeleton": "src/skeleton", "operators": "src/operators", "config": "src/config"}"#,
    );
    tmp.write("src/operators/mod.rs", "pub mod sub;\n");
    tmp.write("src/operators/model.rs", "pub struct Dto { pub id: u64 }\n");
    tmp.write("src/operators/tests.rs", "pub fn helper() {}\n");
    tmp.write("src/operators/foo_tests.rs", "pub fn helper() {}\n");
    tmp.write("src/operators/active/mod.rs", "pub fn run() -> i32 { 1 }\n");
    let opts = NetlistOptions {
        root: tmp.path().to_path_buf(),
        enforce_zero_branch: true,
        ..Default::default()
    };
    let (nl, _) = build_netlist_dir(tmp.path(), &opts).expect("build netlist");
    let flagged: Vec<&str> = nl["zero_branch_errors"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "MISSING_CIRCUIT_PURE_MARKER")
        .filter_map(|e| e["file"].as_str())
        .collect();
    assert_eq!(flagged, vec!["src/operators/active/mod.rs"]);
}

#[test]
fn netlist_bind_call_ignores_non_code_and_identifier_suffixes() {
    let tmp = TempDir::new("bind-boundaries");
    let rust = tmp.write(
        "src/sample.rs",
        r##"
/* StaticChain::bind_chips("block", "a", "b", []); */
#[doc = "StaticChain::bind_chips(\"doc\", \"a\", \"b\", [])"]
struct Row;
const EXAMPLE: &str = r#"StaticChain::bind_chips("raw", "a", "b", [])"#;
#[cfg(test)]
fn test_only() { StaticChain::bind_chips("test", "a", "b", []); }
fn real() {
    NotStaticChain::bind_chips("suffix", "a", "b", []);
    StaticChain::bind_chips_extra("extended", "a", "b", []);
    StaticChain::bind_chips /* allowed gap */ ("rust.live", "in", "out", []);
}
"##,
    );
    let ts = tmp.write(
        "src/sample.ts",
        r#"
// bindTypedChips("comment", "a", "b", []);
const example = "bindTypedChips('string', 'a', 'b', [])";
prefixbindTypedChips("suffix", "a", "b", []);
$bindTypedChips("dollar", "a", "b", []);
bindTypedChipsExtra("extended", "a", "b", []);
bindTypedChips /* allowed gap */ ("ts.live", "in", "out", []);
"#,
    );
    let (circuits, _) =
        crate::netlist::chains::extract_circuits_and_sealed(tmp.path(), &[rust, ts]);
    let ids: Vec<_> = circuits.iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids, vec!["rust.live", "ts.live"]);
}

#[test]
fn netlist_bind_call_does_not_extract_derive_as_circuit() {
    let tmp = TempDir::new("bind-comment");
    let file = tmp.write(
        "src/sample.rs",
        r#"// Every live StaticChain::bind_chips circuit is registered here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Row;
fn real() {
    StaticChain::bind_chips("demo.circuit", "frame", "plan", [chip_a, chip_b]);
}
"#,
    );
    let (circuits, _) = crate::netlist::chains::extract_circuits_and_sealed(tmp.path(), &[file]);
    assert_eq!(circuits.len(), 1, "{circuits:?}");
    assert_eq!(circuits[0]["id"], "demo.circuit");
    assert_eq!(circuits[0]["entry_port"], "frame");
    assert_eq!(circuits[0]["exit_port"], "plan");
}

#[test]
fn netlist_placeholder_gate_blocks_violations_and_honors_whitelists() {
    let tmp_bad = TempDir::new("nl-ph-bad");
    tmp_bad.write(
        "src/operators/chip.rs",
        "// @chip:circuit-pure\npub fn f() { todo!(); }\n",
    );
    let opts = crate::netlist::NetlistOptions {
        root: tmp_bad.path().to_path_buf(),
        strict: true,
        enforce_no_placeholder: true,
        ..Default::default()
    };
    let (nl, rc) = crate::netlist::build_netlist_dir(tmp_bad.path(), &opts).expect("build");
    assert_eq!(rc, 2, "{nl}");
    assert!(
        nl["summary"]["placeholder_errors"].as_u64().unwrap_or(0) >= 1,
        "{nl}"
    );

    let tmp_ok = TempDir::new("nl-ph-ok");
    tmp_ok.write(
        "src/ui/form.tsx",
        "export const Input = () => <input placeholder=\"name\" />;\n",
    );
    tmp_ok.write(
        "src/tpl.rs",
        "pub fn render(placeholders: &[(&str, &str)]) -> usize { placeholders.len() }\n",
    );
    tmp_ok.write(
        "src/android/Clip.java",
        "public class Clip { Object s = android.content.IClipboard$Stub.asInterface(null); }\n",
    );
    tmp_ok.write("vendor/legacy.rs", "pub struct MockVendor;\n");
    tmp_ok.write("patches/fix.rs", "pub fn stub_patch() {}\n");
    tmp_ok.write(
        "src/proto.rs",
        "pub enum Action { Noop }\npub fn deny() -> Result<(), &'static str> { Err(\"NOT_SUPPORTED\") }\n",
    );
    let ok_opts = crate::netlist::NetlistOptions {
        root: tmp_ok.path().to_path_buf(),
        strict: true,
        enforce_no_placeholder: true,
        ..Default::default()
    };
    let (nl_ok, rc_ok) = crate::netlist::build_netlist_dir(tmp_ok.path(), &ok_opts).expect("build");
    assert_eq!(rc_ok, 0, "{nl_ok}");
    assert_eq!(
        nl_ok["summary"]["placeholder_errors"].as_u64(),
        Some(0),
        "{nl_ok}"
    );
}
