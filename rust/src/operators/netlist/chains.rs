use super::chains_parse::{
    clean_step_fn, find_ident_call, parse_rust_chain_specs, parse_rust_chips, unquote, ChainSpec,
};
use super::scanner::{rel_posix, SourceScanner};
pub(crate) use super::topology::validate_topology;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn extract_circuits_and_sealed(
    root: &Path,
    files: &[PathBuf],
) -> (Vec<Value>, Vec<Value>) {
    let mut circuits = Vec::new();
    let mut sealed_refs = Vec::new();
    for fpath in files {
        let rel = rel_posix(root, fpath);
        let Ok(text) = fs::read_to_string(fpath) else {
            continue;
        };
        let is_rust = fpath.extension().and_then(|s| s.to_str()) == Some("rs");
        let scanner = SourceScanner::new(&text, is_rust);
        let file_sealed = extract_sealed_refs(&text, &rel, &scanner);
        sealed_refs.extend(file_sealed.iter().cloned());
        if is_rust {
            extract_rust_circuits(&text, &rel, &scanner, &file_sealed, &mut circuits);
        } else {
            extract_ts_circuits(&text, &rel, &scanner, &mut circuits);
        }
    }
    (circuits, sealed_refs)
}

fn extract_sealed_const_refs(text: &str, rel: &str, refs: &mut Vec<Value>) {
    for line in text.lines() {
        let t = line.trim();
        if t.contains("_CHIP_ID") && t.contains('=') && t.contains('"') {
            if let Some((_, rhs)) = t.split_once('=') {
                let id = unquote(rhs.trim_end_matches(';'));
                if !id.is_empty() {
                    refs.push(json!({"chip_id": id, "file": rel, "line": 1, "kind": "const"}));
                }
            }
        }
    }
}

fn extract_sealed_load_refs(
    text: &str,
    rel: &str,
    scanner: &SourceScanner<'_>,
    refs: &mut Vec<Value>,
) {
    let mut pos = 0;
    while let Some(rel_off) = text[pos..].find("load_from_sealed_catalog") {
        let start = pos + rel_off;
        if let Some(op) = text[start..].find('(').map(|o| start + o) {
            if let Some(cp) = scanner.find_matching(op, b'(', b')') {
                let id = unquote(&text[op + 1..cp]);
                if !id.is_empty() {
                    refs.push(json!({
                        "chip_id": id,
                        "file": rel,
                        "line": scanner.line_of(start),
                        "kind": "load_call",
                    }));
                }
                pos = cp + 1;
                continue;
            }
        }
        pos = start + 1;
    }
}

fn extract_sealed_refs(text: &str, rel: &str, scanner: &SourceScanner<'_>) -> Vec<Value> {
    let mut refs = Vec::new();
    extract_sealed_const_refs(text, rel, &mut refs);
    extract_sealed_load_refs(text, rel, scanner, &mut refs);
    refs
}

fn collect_wasm_calls(text: &str, file_sealed: &[Value]) -> Vec<String> {
    if !(text.contains("SealedChipHost")
        || text.contains("load_from_sealed_catalog")
        || text.contains("SEALED_"))
    {
        return Vec::new();
    }
    file_sealed
        .iter()
        .filter_map(|s| s.get("chip_id").and_then(Value::as_str).map(str::to_string))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn build_chain_circuit_json(
    arity: usize,
    args: &[String],
    specs: &BTreeMap<String, ChainSpec>,
    rel: &str,
    line: usize,
    wasm_calls: &[String],
) -> Option<Value> {
    let spec_ref = args
        .first()
        .map(|s| s.trim().trim_start_matches('&').trim())
        .unwrap_or("");
    let spec = specs.get(spec_ref)?;
    if spec.steps.len() != arity || args.len() != arity + 1 {
        return None;
    }
    let chips: Vec<Value> = spec
        .steps
        .iter()
        .enumerate()
        .map(|(i, st)| {
            json!({
                "id": st.id,
                "in_port": st.in_port,
                "out_port": st.out_port,
                "effect": st.effect,
                "step_fn": clean_step_fn(&args[i + 1]),
            })
        })
        .collect();
    Some(json!({
        "id": spec.id,
        "language": "rust",
        "file": rel,
        "line": line,
        "fn": spec.id,
        "compiled_macro": false,
        "cold_input": "Ctx",
        "entry_port": spec.entry_port,
        "exit_port": spec.exit_port,
        "chips": chips,
        "wasm_calls": wasm_calls,
    }))
}

fn extract_chain_arity_circuits(
    arity: usize,
    text: &str,
    rel: &str,
    scanner: &SourceScanner<'_>,
    specs: &BTreeMap<String, ChainSpec>,
    wasm_calls: &[String],
    circuits: &mut Vec<Value>,
) {
    let marker = format!("Chain{arity}");
    let bytes = text.as_bytes();
    let mut pos = 0;
    while let Some(rel_off) = text[pos..].find(&marker) {
        let start = pos + rel_off;
        let end_marker = start + marker.len();
        let left_ok =
            start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_');
        if left_ok && text[end_marker..].trim_start().starts_with("::new") {
            if let Some(close) = find_ident_call(text, "new", end_marker)
                .and_then(|(_, open)| Some((open, scanner.find_matching(open, b'(', b')')?)))
            {
                let args = scanner.split_top_level(close.0 + 1, close.1);
                if let Some(c) = build_chain_circuit_json(
                    arity,
                    &args,
                    specs,
                    rel,
                    scanner.line_of(start),
                    wasm_calls,
                ) {
                    circuits.push(c);
                }
                pos = close.1 + 1;
                continue;
            }
        }
        pos = end_marker;
    }
}

fn extract_bind_call_circuits(
    needle: &str,
    language: &str,
    compiled_macro: bool,
    cold_input: &str,
    text: &str,
    rel: &str,
    scanner: &SourceScanner<'_>,
    wasm_calls: &[String],
    circuits: &mut Vec<Value>,
) {
    let code = super::scanner::mask_non_code_and_cfg_test(text, compiled_macro);
    let mut pos = 0;
    while let Some(rel_off) = code[pos..].find(needle) {
        let start = pos + rel_off;
        let end = start + needle.len();
        let open = crate::operators::facts::tokenize::skip_ws(code.as_bytes(), end);
        if !start.checked_sub(1).is_some_and(|i| {
            crate::operators::facts::tokenize::is_ident_continue(code.as_bytes()[i])
        }) && code.as_bytes().get(open) == Some(&b'(')
        {
            if let Some(close) = scanner.find_matching(open, b'(', b')') {
                let args = scanner.split_top_level(open + 1, close);
                if args.len() >= 4 {
                    let chips = if compiled_macro {
                        parse_rust_chips(&args[3])
                    } else {
                        Vec::new()
                    };
                    circuits.push(json!({
                        "id": unquote(&args[0]),
                        "language": language,
                        "file": rel,
                        "line": scanner.line_of(start),
                        "fn": unquote(&args[0]),
                        "compiled_macro": compiled_macro,
                        "cold_input": cold_input,
                        "entry_port": unquote(&args[1]),
                        "exit_port": unquote(&args[2]),
                        "chips": chips,
                        "wasm_calls": wasm_calls,
                    }));
                }
                pos = close + 1;
                continue;
            }
        }
        pos = end;
    }
}

fn extract_rust_circuits(
    text: &str,
    rel: &str,
    scanner: &SourceScanner<'_>,
    file_sealed: &[Value],
    circuits: &mut Vec<Value>,
) {
    let specs = parse_rust_chain_specs(text, scanner);
    let wasm_calls = collect_wasm_calls(text, file_sealed);
    for arity in 2..=9usize {
        extract_chain_arity_circuits(arity, text, rel, scanner, &specs, &wasm_calls, circuits);
    }
    extract_bind_call_circuits(
        "StaticChain::bind_chips",
        "rust",
        true,
        "()",
        text,
        rel,
        scanner,
        &wasm_calls,
        circuits,
    );
}

fn extract_ts_circuits(
    text: &str,
    rel: &str,
    scanner: &SourceScanner<'_>,
    circuits: &mut Vec<Value>,
) {
    extract_bind_call_circuits(
        "bindTypedChips",
        "ts",
        false,
        "unknown",
        text,
        rel,
        scanner,
        &[],
        circuits,
    );
}
