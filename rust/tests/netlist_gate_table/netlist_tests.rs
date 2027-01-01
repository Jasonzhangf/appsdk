use crate::facts::model::{SourceFileFacts, SourceLang, TableDeclFact};
use crate::netlist::{build_netlist_dir, build_netlist_from_facts, netlist_cli, NetlistOptions};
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
fn netlist_facts_adapter_works() {
    let tmp = TempDir::new("nl-facts");
    let facts = vec![SourceFileFacts {
        path: "src/a.rs".to_string(),
        lang: SourceLang::Rust,
        total_loc: 5,
        prod_loc: 5,
        is_test: false,
        has_circuit_pure: true,
        tables: vec![TableDeclFact {
            id: Some("demo.t".to_string()),
            kind: "decisions".to_string(),
            object: Some("Demo".to_string()),
            module: Some("demo".to_string()),
            symbol: None,
            fields: vec![],
            row_count: 1,
            line: 1,
            raw_header: "@table:decisions".to_string(),
        }],
        chips: vec![],
        chains: vec![],
        functions: vec![],
        structs: vec![],
        imports: vec![],
        control_flow_hits: vec![],
        iter_search_hits: vec![],
        allow_attrs: vec![],
    }];
    let opts = NetlistOptions {
        root: tmp.path().to_path_buf(),
        ..Default::default()
    };
    let (nl, rc) = build_netlist_from_facts(tmp.path(), &facts, &opts);
    assert_eq!(rc, 0);
    assert_eq!(nl["tables"]["decisions"].as_array().unwrap().len(), 1);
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
