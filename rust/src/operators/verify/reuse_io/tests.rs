use super::duplicates::{
    check_code_duplicates, check_code_duplicates_for_lang, extract_rust_functions_with,
    CODE_DUP_JACCARD_MIN, CODE_DUP_NGRAM,
};
use super::{
    inspect_and_decide, scan_catalog_symbols, scan_project, ParsedFunction, SourceFile, SourceLang,
    MAX_FILE_BYTES,
};
use crate::operators::facts::policy::sha256_short;
use std::collections::BTreeSet;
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

fn extract_rust_functions(file: &SourceFile) -> Vec<ParsedFunction> {
    extract_rust_functions_with(file, true, true)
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
    assert_eq!(inspect_and_decide(&tmp.0).unwrap().status, "clean");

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
        "pub fn compute_alpha(items: &[i64], scale: i64, offset: i64) -> i64 { let mut total = 0; let mut count = 0; for item in items { if *item > offset { let adjusted = (*item - offset) * scale; total += adjusted; count += 1; } } if count > 0 { total / count } else { 0 } }\n",
    )
    .unwrap();
    fs::write(
        tmp.0.join("src/b.rs"),
        "pub fn compute_beta(values: &[i64], factor: i64, bias: i64) -> i64 { let mut acc = 0; let mut seen = 0; for v in values { if *v > bias { let shifted = (*v - bias) * factor; acc += shifted; seen += 1; } } if seen > 0 { acc / seen } else { 0 } }\n",
    )
    .unwrap();
    fs::write(
        tmp.0.join("src/a.ts"),
        "export function scoreItems(list: number[], weight: number, floor: number): number { let sum = 0; let hits = 0; for (const el of list) { if (el > floor) { const scaled = (el - floor) * weight; sum += scaled; hits += 1; } } if (hits > 0) { return sum / hits; } return 0; }\n",
    )
    .unwrap();
    fs::write(
        tmp.0.join("src/b.ts"),
        "export function rankEntries(rows: number[], mult: number, base: number): number { let total = 0; let cnt = 0; for (const r of rows) { if (r > base) { const norm = (r - base) * mult; total += norm; cnt += 1; } } if (cnt > 0) { return total / cnt; } return 0; }\n",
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
        sets.push(
            f.tokens
                .windows(CODE_DUP_NGRAM)
                .map(|w| w.iter().map(String::as_str).collect())
                .collect(),
        );
    }
    let mut out = BTreeSet::new();
    for i in 0..functions.len() {
        for j in (i + 1)..functions.len() {
            if functions[i].lang != functions[j].lang {
                continue;
            }
            let inter = sets[i].intersection(&sets[j]).count();
            let union = sets[i].len() + sets[j].len() - inter;
            if union > 0 && inter as f64 / union as f64 >= CODE_DUP_JACCARD_MIN {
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
    let common_prefix: Vec<String> = (0..18).map(|k| format!("PRE_{k}")).collect();
    for idx in 0..140usize {
        let mut toks = common_prefix.clone();
        for k in 0..28usize {
            toks.push(format!("U_{}_{}", (idx * 31 + k) % 97, k));
        }
        funcs.push(make_fn(format!("synth_{idx}"), toks));
    }
    let base_toks: Vec<String> = (0..50).map(|k| format!("B_{k}")).collect();
    funcs.push(make_fn("clone_a".into(), base_toks.clone()));
    funcs.push(make_fn("clone_b".into(), base_toks.clone()));
    let mut near_74 = base_toks.clone();
    for item in near_74.iter_mut().skip(43) {
        *item = format!("D74_{item}");
    }
    let mut near_75 = base_toks;
    for item in near_75.iter_mut().skip(44) {
        *item = format!("D75_{item}");
    }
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
    let boilerplate: Vec<String> = [
        "let", "ID", "=", "ID", ".", "ID", "(", "ID", ")", ";", "if", "ID", "{", "return", "ID",
        ";", "}", "let", "ID", "=", "ID", "+", "NUM", ";",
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
    for (name, path, line) in [
        ("real_clone_one", "src/dup_a.rs", 10),
        ("real_clone_two", "src/dup_b.rs", 20),
    ] {
        funcs.push(ParsedFunction {
            lang: SourceLang::Rust,
            name: name.into(),
            rel_path: path.into(),
            line,
            signature: format!("fn {name}()"),
            tokens: clone_toks.clone(),
        });
    }
    let mut findings = Vec::new();
    check_code_duplicates(&funcs, &mut findings);
    let expected_fp =
        sha256_short("CODE_DUPLICATE|src/dup_a.rs::real_clone_one|src/dup_b.rs::real_clone_two");
    assert!(findings.iter().any(|f| f.fingerprint == expected_fp));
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
    fs::write(
        tmp.0.join("src/huge.rs"),
        format!(
            "pub fn skip_oversized() {{ }}\n{}",
            " ".repeat((MAX_FILE_BYTES as usize) + 128)
        ),
    )
    .unwrap();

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
