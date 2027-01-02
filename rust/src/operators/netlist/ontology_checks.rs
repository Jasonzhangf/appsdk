use super::checks::{is_ident_char, read_ident, skip_ws};
use super::policy::FORBIDDEN_ONTOLOGY_DERIVES;
pub(crate) use super::reimpl_checks::scan_banned_reimpl;
use super::scanner::{mask_non_code_and_cfg_test, rel_posix, SourceScanner};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn extract_object_name(obj: &Value) -> Option<String> {
    for k in ["Object", "name"] {
        if let Some(s) = obj.get(k).and_then(Value::as_str) {
            let t = s.trim();
            if !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Some(t.to_string());
            }
        }
    }
    None
}

fn collect_object_names(tables: &Value) -> BTreeSet<String> {
    let Some(arr) = tables.get("objects").and_then(Value::as_array) else {
        return BTreeSet::new();
    };
    arr.iter().filter_map(extract_object_name).collect()
}

fn is_ontology_module(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    let fname = Path::new(&lower)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    matches!(fname, "ontology.rs" | "ontology.ts" | "ontology.tsx") || lower.contains("/ontology/")
}

fn has_table_objects_annotation(raw_lines: &[&str], def_line: usize) -> bool {
    let start = def_line.saturating_sub(6);
    let end = def_line.min(raw_lines.len());
    raw_lines[start..end].iter().any(|l| {
        let t = l.trim_start();
        (t.starts_with("//") || t.starts_with("/*") || t.starts_with('*'))
            && t.contains("@table:objects")
    })
}

fn is_scoped_ontology_type(rel: &str, raw_lines: &[&str], def_line: usize) -> bool {
    !has_external_dto(raw_lines, def_line)
        && (is_ontology_module(rel) || has_table_objects_annotation(raw_lines, def_line))
}

pub(crate) fn scan_sealed_ontology(root: &Path, files: &[PathBuf], tables: &Value) -> Vec<Value> {
    let obj_names = collect_object_names(tables);
    if obj_names.is_empty() {
        return Vec::new();
    }
    let mut errors = Vec::new();
    for fpath in files {
        let rel = rel_posix(root, fpath);
        let Ok(text) = fs::read_to_string(fpath) else {
            continue;
        };
        let is_rust = fpath.extension().and_then(|s| s.to_str()) == Some("rs");
        let raw_lines: Vec<&str> = text.lines().collect();
        let scanner = SourceScanner::new(&text, is_rust);
        let masked = mask_non_code_and_cfg_test(&text, is_rust);
        if is_rust {
            check_rust_sealed(&rel, &masked, &raw_lines, &scanner, &obj_names, &mut errors);
        } else {
            check_ts_sealed(&rel, &masked, &raw_lines, &scanner, &obj_names, &mut errors);
        }
    }
    errors
}

fn has_external_dto(raw_lines: &[&str], def_line: usize) -> bool {
    let start = def_line.saturating_sub(5);
    let end = def_line.min(raw_lines.len());
    raw_lines[start..end]
        .iter()
        .any(|l| l.contains("@ontology:external-dto"))
}

fn scan_keyword_decls(
    rel: &str,
    masked: &str,
    raw_lines: &[&str],
    scanner: &SourceScanner<'_>,
    keyword: &str,
    obj_names: &BTreeSet<String>,
    errors: &mut Vec<Value>,
    check_decl: fn(&str, &str, usize, &str, usize, &[&str], &SourceScanner<'_>, &mut Vec<Value>),
) {
    let bytes = masked.as_bytes();
    let mut pos = 0;
    while pos < bytes.len() {
        if !bytes[pos].is_ascii_alphabetic() && bytes[pos] != b'_' {
            pos += 1;
            continue;
        }
        let (kw, after) = read_ident(bytes, pos);
        if kw == keyword && (pos == 0 || !is_ident_char(bytes[pos - 1])) {
            let (name, ne) = read_ident(bytes, skip_ws(bytes, after));
            let def_line = scanner.line_of(pos);
            if obj_names.contains(&name) && is_scoped_ontology_type(rel, raw_lines, def_line) {
                check_decl(rel, &name, def_line, masked, ne, raw_lines, scanner, errors);
            }
        }
        pos = after;
    }
}

fn check_rust_decl(
    rel: &str,
    name: &str,
    def_line: usize,
    masked: &str,
    ne: usize,
    raw_lines: &[&str],
    scanner: &SourceScanner<'_>,
    errors: &mut Vec<Value>,
) {
    check_rust_derives(rel, name, def_line, raw_lines, errors);
    check_rust_struct_fields(rel, name, def_line, masked, ne, scanner, errors);
}

fn check_rust_sealed(
    rel: &str,
    masked: &str,
    raw_lines: &[&str],
    scanner: &SourceScanner<'_>,
    obj_names: &BTreeSet<String>,
    errors: &mut Vec<Value>,
) {
    scan_keyword_decls(
        rel,
        masked,
        raw_lines,
        scanner,
        "struct",
        obj_names,
        errors,
        check_rust_decl,
    );
}

fn check_rust_derives(
    rel: &str,
    name: &str,
    def_line: usize,
    raw_lines: &[&str],
    errors: &mut Vec<Value>,
) {
    let lb = def_line.saturating_sub(6);
    let attr_block = raw_lines[lb..def_line.min(raw_lines.len())].join("\n");
    for trait_name in FORBIDDEN_ONTOLOGY_DERIVES {
        if attr_block.contains("derive") && contains_word(&attr_block, trait_name) {
            errors.push(json!({
                "kind": "SEALED_ONTOLOGY_FORBIDDEN_DERIVE",
                "object": name,
                "trait": trait_name,
                "file": rel,
                "line": def_line,
                "detail": format!("@table:objects struct '{name}' at '{rel}:{def_line}' derives forbidden trait '{trait_name}'"),
            }));
        }
    }
}

fn contains_word(haystack: &str, word: &str) -> bool {
    let hb = haystack.as_bytes();
    let mut pos = 0;
    while let Some(rel) = haystack[pos..].find(word) {
        let (s, e) = (pos + rel, pos + rel + word.len());
        if (s == 0 || !is_ident_char(hb[s - 1])) && (e >= hb.len() || !is_ident_char(hb[e])) {
            return true;
        }
        pos = e;
    }
    false
}

fn find_struct_open_delim(bytes: &[u8], mut cur: usize) -> Option<(usize, u8, u8)> {
    let (mut da, mut dp, mut db) = (0usize, 0usize, 0usize);
    while cur < bytes.len() {
        let at_top = da == 0 && dp == 0 && db == 0;
        match bytes[cur] {
            b'<' => da += 1,
            b'>' => da = da.saturating_sub(1),
            b'(' if at_top => return Some((cur, b'(', b')')),
            b'(' => dp += 1,
            b')' => dp = dp.saturating_sub(1),
            b'[' => db += 1,
            b']' => db = db.saturating_sub(1),
            b'{' if at_top => return Some((cur, b'{', b'}')),
            b';' if at_top => return None,
            _ => {}
        }
        cur += 1;
    }
    None
}

fn check_rust_struct_fields(
    rel: &str,
    name: &str,
    def_line: usize,
    masked: &str,
    cur: usize,
    scanner: &SourceScanner<'_>,
    errors: &mut Vec<Value>,
) {
    let Some((open_pos, open_ch, close_ch)) = find_struct_open_delim(masked.as_bytes(), cur) else {
        return;
    };
    let Some(end_pos) = scanner.find_matching(open_pos, open_ch, close_ch) else {
        return;
    };
    for field in scanner.split_top_level(open_pos + 1, end_pos) {
        let cleaned = strip_leading_attrs(&field);
        if let Some(rest) = strip_pub_prefix(cleaned) {
            let (kw, _) = read_ident(rest.as_bytes(), 0);
            if matches!(kw.as_str(), "fn" | "const" | "type") {
                continue;
            }
            errors.push(json!({
                "kind": "SEALED_ONTOLOGY_PUBLIC_FIELD",
                "object": name,
                "field": kw,
                "file": rel,
                "line": def_line,
                "detail": format!("@table:objects struct '{name}' at '{rel}:{def_line}' exposes public field"),
            }));
        }
    }
}

fn strip_leading_attrs(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        if s.starts_with("#[") {
            if let Some(e) = s.find(']') {
                s = &s[e + 1..];
                continue;
            }
        }
        return s;
    }
}

fn strip_pub_prefix(s: &str) -> Option<&str> {
    let rest = s.strip_prefix("pub")?;
    if rest.starts_with('(') {
        return Some(rest[rest.find(')')? + 1..].trim_start());
    }
    if rest.starts_with(|c: char| c.is_whitespace()) {
        return Some(rest.trim_start());
    }
    None
}

fn has_ts_leaked_public_field(body: &str) -> bool {
    let leaked_field = body.lines().any(|ln| {
        let t = ln.trim();
        t.starts_with("public ")
            && !t.starts_with("public readonly ")
            && !t.contains('(')
            && !t.starts_with("public get ")
            && !t.starts_with("public set ")
    });
    let leaked_ctor = body.find("constructor(").is_some_and(|cs| {
        let p_open = cs + "constructor".len();
        let sub = SourceScanner::new(body, false);
        sub.find_matching(p_open, b'(', b')').is_some_and(|pc| {
            body[p_open + 1..pc].split(',').any(|p| {
                let pt = p.trim();
                pt.starts_with("public ") && !pt.starts_with("public readonly ")
            })
        })
    });
    leaked_field || leaked_ctor
}

fn inspect_ts_class(
    rel: &str,
    name: &str,
    def_line: usize,
    masked: &str,
    ne: usize,
    scanner: &SourceScanner<'_>,
    errors: &mut Vec<Value>,
) {
    let Some(open) = masked[ne..].find('{').map(|o| ne + o) else {
        return;
    };
    let Some(close) = scanner.find_matching(open, b'{', b'}') else {
        return;
    };
    if has_ts_leaked_public_field(&masked[open + 1..close]) {
        errors.push(json!({
            "kind": "SEALED_ONTOLOGY_PUBLIC_FIELD",
            "object": name,
            "file": rel,
            "line": def_line,
            "detail": format!("@table:objects class '{name}' at '{rel}:{def_line}' exposes public mutable field"),
        }));
    }
}

fn check_ts_decl(
    rel: &str,
    name: &str,
    def_line: usize,
    masked: &str,
    ne: usize,
    _raw_lines: &[&str],
    scanner: &SourceScanner<'_>,
    errors: &mut Vec<Value>,
) {
    inspect_ts_class(rel, name, def_line, masked, ne, scanner, errors);
}

pub(crate) fn scan_placeholders(root: &Path, files: &[PathBuf]) -> Vec<Value> {
    let mut errors = Vec::new();
    for fpath in files {
        let rel = rel_posix(root, fpath);
        if super::scanner::is_test_path(&rel) {
            continue;
        }
        let Ok(text) = fs::read_to_string(fpath) else {
            continue;
        };
        for f in
            crate::operators::facts::placeholder_scan::scan_file_placeholders(&rel, &text, false)
        {
            if let Ok(val) = serde_json::to_value(f) {
                errors.push(val);
            }
        }
    }
    errors
}

fn check_ts_sealed(
    rel: &str,
    masked: &str,
    raw_lines: &[&str],
    scanner: &SourceScanner<'_>,
    obj_names: &BTreeSet<String>,
    errors: &mut Vec<Value>,
) {
    scan_keyword_decls(
        rel,
        masked,
        raw_lines,
        scanner,
        "class",
        obj_names,
        errors,
        check_ts_decl,
    );
}
