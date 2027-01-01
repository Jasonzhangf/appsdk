use super::model::SourceLang;
use super::rust_ast::{extract_rust_facts_strict, extract_rust_structs};
use super::scan::{extract_facts_from_str, scan_workspace, ScanOptions};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);
impl TempDir {
    fn new(label: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("appsdk-facts-{label}-{nonce}"));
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
fn syn_extracts_markers_chains_cf_iter_and_allows() {
    let tag_tbl = concat!("@", "table:");
    let tag_chip = concat!("@", "chip:");
    let src = format!(
        r#"// {tag_chip}circuit-pure
use std::collections::BTreeMap;
pub use crate::foo::Bar;

// {tag_tbl}config id=demo.rules object=Demo module=demo
pub const RULES: &[(&str, &str)] = &[("a", "b")];

pub struct DemoItem {{
    pub key: &'static str,
    count: usize,
}}

#[allow(dead_code)]
pub fn run_chain(xs: &[i32]) -> bool {{
    if xs.is_empty() {{
        return false;
    }} else if xs.len() == 1 {{
        return true;
    }}
    let _hit = xs.iter().find(|v| **v == 2);
    let _pos = xs.iter().position(|v| **v == 3);
    let _any = xs.iter().any(|v| **v > 10);
    match xs[0] {{
        0 => true,
        _ => false,
    }}
}}

pub fn build_static() {{
    let _ = StaticChain::bind_chips(
        "verify",
        "req",
        "res",
        [
            Chip::new("load", "req", "loaded", Effect::Read, load_fn),
            Chip::new("check", "loaded", "res", Effect::Pure, check_fn),
        ],
    );
    let _ = Chain2::new(step_a, step_b);
    let _ = Chain3::new(step_a, step_b, step_c);
    let _ = Chain4::new(step_a, step_b, step_c, step_d);
}}

pub fn loops(items: &[i32]) -> i32 {{
    let mut sum = 0;
    for x in items {{
        sum += *x;
    }}
    while sum > 100 {{
        sum -= 10;
    }}
    sum
}}

#[cfg(test)]
mod tests {{
    #[test]
    fn ignored_in_prod() {{
        if true {{
            let _ = [1, 2].iter().any(|x| *x == 1);
        }}
    }}
}}
"#
    );

    let (facts, metas) = extract_rust_facts_strict("src/demo.rs", &src).unwrap();
    assert_eq!(facts.lang, SourceLang::Rust);
    assert!(facts.has_circuit_pure);
    assert_eq!(facts.tables.len(), 1);
    assert_eq!(facts.tables[0].id.as_deref(), Some("demo.rules"));
    assert_eq!(facts.tables[0].kind, "config");
    assert_eq!(facts.tables[0].symbol.as_deref(), Some("RULES"));
    assert_eq!(facts.chips.len(), 1);
    assert!(facts.chips[0].is_pure);

    assert_eq!(facts.structs.len(), 1);
    assert_eq!(facts.structs[0].name, "DemoItem");
    assert_eq!(facts.structs[0].fields.len(), 2);
    assert_eq!(facts.structs[0].fields[0].0, "key");
    assert_eq!(facts.structs[0].fields[1].1, "usize");

    assert_eq!(facts.imports.len(), 2);
    assert!(!facts.imports[0].is_pub_use);
    assert!(facts.imports[1].is_pub_use);

    assert_eq!(facts.chains.len(), 4);
    assert!(facts.chains[0].is_static_chain);
    assert_eq!(facts.chains[0].name, "verify");
    assert_eq!(facts.chains[0].stages, vec!["load", "check"]);
    assert!(!facts.chains[1].is_static_chain);
    assert_eq!(facts.chains[1].stages, vec!["step_a", "step_b"]);
    assert_eq!(facts.chains[2].stages.len(), 3);
    assert_eq!(facts.chains[3].stages.len(), 4);

    let prod_cf: Vec<&str> = facts
        .control_flow_hits
        .iter()
        .filter(|h| !h.in_test)
        .map(|h| h.kind.as_str())
        .collect();
    assert!(prod_cf.contains(&"if"));
    assert!(prod_cf.contains(&"match"));
    assert!(prod_cf.contains(&"for"));
    assert!(prod_cf.contains(&"while"));
    assert!(facts.control_flow_hits.iter().any(|h| h.in_test));

    let prod_iter: Vec<&str> = facts
        .iter_search_hits
        .iter()
        .filter(|h| !h.in_test)
        .map(|h| h.method.as_str())
        .collect();
    assert_eq!(prod_iter, vec!["find", "position", "any"]);
    assert!(facts.iter_search_hits.iter().any(|h| h.in_test));

    assert_eq!(facts.allow_attrs.len(), 1);
    assert!(facts.allow_attrs[0].attr.contains("dead_code"));
    assert!(!facts.allow_attrs[0].in_test);

    let run_fn = facts
        .functions
        .iter()
        .find(|f| f.name == "run_chain")
        .unwrap();
    assert!(run_fn.is_pub);
    assert!(!run_fn.is_test);
    assert!(run_fn.line > 0 && run_fn.end_line > run_fn.line);
    let test_fn = metas.iter().find(|m| m.name == "ignored_in_prod").unwrap();
    assert!(test_fn.is_test);
}

#[test]
fn comments_and_strings_do_not_trigger_ast_hits() {
    let src = r#"
pub fn clean() -> &'static str {
    // if true { match x { _ => {} } } [1].iter().find(|_| true);
    "for x in items { while true {} #[allow(dead_code)] StaticChain::bind_chips() }"
}
"#;
    let (facts, _) = extract_rust_facts_strict("src/clean.rs", src).unwrap();
    assert!(facts.control_flow_hits.is_empty());
    assert!(facts.iter_search_hits.is_empty());
    assert!(facts.allow_attrs.is_empty());
    assert!(facts.chains.is_empty());
}

#[test]
fn lexical_extracts_ts_py_sh_and_scan_skips_dirs() {
    let tmp = TempDir::new("scan");
    fs::create_dir_all(tmp.0.join("src")).unwrap();
    fs::create_dir_all(tmp.0.join("target")).unwrap();
    fs::create_dir_all(tmp.0.join("sealed")).unwrap();
    fs::create_dir_all(tmp.0.join("playground")).unwrap();

    fs::write(tmp.0.join("src/a.rs"), "pub fn ok() -> i32 { 1 }\n").unwrap();
    fs::write(
        tmp.0.join("src/b.ts"),
        "import x from 'y';\nexport function go(xs: number[]) { if (xs.length > 0) { return xs.find((v) => v > 1); } return 0; }\n",
    )
    .unwrap();
    fs::write(
        tmp.0.join("src/c.py"),
        "import os\ndef run(xs):\n  for x in xs:\n    return x\n",
    )
    .unwrap();
    fs::write(
        tmp.0.join("src/d.sh"),
        "#!/bin/sh\nhelper() {\n  if true; then echo ok; fi\n}\n",
    )
    .unwrap();
    fs::write(tmp.0.join("target/skip.rs"), "pub fn no() {}\n").unwrap();
    fs::write(tmp.0.join("sealed/skip.rs"), "pub fn no() {}\n").unwrap();
    fs::write(tmp.0.join("playground/skip.rs"), "pub fn no() {}\n").unwrap();

    let all = scan_workspace(&tmp.0, &ScanOptions::default());
    let paths: Vec<&str> = all.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, vec!["src/a.rs", "src/b.ts", "src/c.py", "src/d.sh"]);

    let ts = &all[1];
    assert_eq!(ts.lang, SourceLang::TypeScript);
    assert_eq!(ts.functions.len(), 1);
    assert_eq!(ts.imports.len(), 1);
    assert_eq!(ts.iter_search_hits.len(), 1);

    let py = &all[2];
    assert_eq!(py.lang, SourceLang::Python);
    assert_eq!(py.functions.len(), 1);
    assert_eq!(py.control_flow_hits.len(), 1);

    let sh = &all[3];
    assert_eq!(sh.lang, SourceLang::Shell);
    assert_eq!(sh.functions.len(), 1);

    let fallback = extract_facts_from_str("src/broken.rs", "fn oops( { if true { }");
    assert_eq!(fallback.lang, SourceLang::Rust);
    assert!(
        extract_rust_structs("pub struct S { a: u8 }")
            .unwrap()
            .len()
            == 1
    );
}

#[test]
fn ts_method_decl_preserves_full_identifier_and_skips_control_keywords() {
    let src = r#"
class Runner {
  constructor() {
    if (a) {
      return;
    }
    for (const x of xs) {
      return x;
    }
  }
  run(a: number) {
    if (a > 0) {
      return a;
    }
    return 0;
  }
}
"#;
    let extracted =
        super::lexical_ts::extract_ts_functions_with_sig(src, SourceLang::TypeScript, false, true);
    let names: Vec<&str> = extracted.iter().map(|(f, _)| f.name.as_str()).collect();
    for bad in ["f", "or", "un", "onstructor"] {
        assert!(
            !names.contains(&bad),
            "truncated identifier {bad:?} emitted in {names:?}"
        );
    }
    assert!(
        names.contains(&"constructor"),
        "missing constructor in {names:?}"
    );
    assert!(names.contains(&"run"), "missing run in {names:?}");
}
