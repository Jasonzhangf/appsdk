use crate::facts::model::{SourceFileFacts, SourceLang, TableDeclFact};
use crate::table::{check_standard_dir, standard, table_cli};
use crate::TempDir;

#[test]
fn table_check_standard_catches_all_key_violations() {
    let tmp = TempDir::new("tbl-std");
    let tag_dec = format!("// @{} id=dup.one", "table:decisions");
    let tag_dec2 = format!("// @{} id=dup.one", "table:decisions");
    let tag_const = format!("// @{} id=const.list", "table:decisions");
    let tag_wl = format!("// @{} id=wl.all_true", "table:decisions");
    let tag_kv = format!("// @{} id=kv.wrap", "table:protocols");
    let tag_alias = format!("// @{} id=old.fsm", "table:fsm");
    let tag_unk = format!("// @{} id=bad.kind", "table:mystery");
    tmp.write(
        "src/tables.rs",
        &format!(
            r#"
struct Pair {{ key: &'static str, value: &'static str }}

{tag_dec}
pub const D1: &[FlagRow<bool, 1>] = &[];

{tag_dec2}
pub const D2: &[FlagRow<bool, 1>] = &[];

{tag_const}
pub const NAMES: &[&str] = &["a", "b"];

{tag_wl}
pub const ALLOW: &[(&str, bool)] = &[("x", true), ("y", true)];

{tag_kv}
pub const PAIRS: &[Pair] = &[];

{tag_alias}
pub const TRANS: &[TransitionRow] = &[];

{tag_unk}
pub const MYST: &[(&str, &str)] = &[];
"#
        ),
    );
    let report = check_standard_dir(tmp.path());
    assert_eq!(report["ok"], false, "report={report}");
    let codes: Vec<&str> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["code"].as_str())
        .collect();
    assert!(codes.contains(&"TABLE_DUPLICATE_ID"), "codes={codes:?}");
    assert!(
        codes.contains(&"TABLE_MISCLASSIFIED_CONSTANT_LIST"),
        "codes={codes:?}"
    );
    assert!(
        codes.contains(&"TABLE_KV_WRAPPER_STRUCT"),
        "codes={codes:?}"
    );
    assert!(codes.contains(&"TABLE_ALIAS_DEPRECATED"), "codes={codes:?}");
    assert!(codes.contains(&"TABLE_UNKNOWN_KIND"), "codes={codes:?}");

    let mut args = vec![
        "check-standard".to_string(),
        "--root".to_string(),
        tmp.path().to_string_lossy().into_owned(),
        "--strict".to_string(),
    ]
    .into_iter()
    .peekable();
    assert_eq!(table_cli(&mut args).unwrap(), 1);
}

#[test]
fn table_extract_dag_and_facts_adapter() {
    let tmp = TempDir::new("tbl-dag");
    let tag_tr = format!("// @{} object=Job module=jobs", "table:transitions");
    tmp.write(
        "src/job.rs",
        &format!(
            r#"
{tag_tr}
pub const JOB_TRANSITIONS: &[Row] = &[
    Row {{ from: "Idle", op: "start", guard: "-", to: "Running", emit: "-" }},
];
"#
        ),
    );
    let mut args = vec![
        "extract".to_string(),
        "--root".to_string(),
        tmp.path().to_string_lossy().into_owned(),
        "--json".to_string(),
    ]
    .into_iter()
    .peekable();
    assert_eq!(table_cli(&mut args).unwrap(), 0);

    let mut dag_args = vec![
        "dag".to_string(),
        "--root".to_string(),
        tmp.path().to_string_lossy().into_owned(),
        "--view".to_string(),
        "fsm".to_string(),
    ]
    .into_iter()
    .peekable();
    assert_eq!(table_cli(&mut dag_args).unwrap(), 0);

    let facts = vec![SourceFileFacts {
        path: "src/x.rs".to_string(),
        lang: SourceLang::Rust,
        total_loc: 1,
        prod_loc: 1,
        is_test: false,
        has_circuit_pure: true,
        tables: vec![TableDeclFact {
            id: Some("x.1".to_string()),
            kind: "fsm".to_string(),
            object: None,
            module: None,
            symbol: None,
            fields: vec![],
            row_count: 0,
            line: 1,
            raw_header: "@table:fsm".to_string(),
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
    let fr = standard::check_standard_from_facts(tmp.path(), &facts);
    assert_eq!(fr["ok"], false);
    assert_eq!(fr["findings"][0]["code"], "TABLE_ALIAS_DEPRECATED");
}
