use super::extract_rows::build_row_value;
use super::policy::{classify_tag_kind, TagKindClass, CODE_EXTS};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub(crate) struct ExtractedTables {
    pub tables: BTreeMap<String, Vec<Value>>,
    pub parse_errors: Vec<Value>,
}

pub(crate) fn empty_tables() -> BTreeMap<String, Vec<Value>> {
    [
        "objects",
        "relations",
        "transitions",
        "decisions",
        "protocols",
        "events",
        "permissions",
        "resources",
        "config",
        "chips",
        "routes",
    ]
    .into_iter()
    .map(|k| (k.to_string(), Vec::new()))
    .collect()
}

pub(crate) fn iter_code_files(root: &Path, subpaths: Option<&[String]>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let roots: Vec<PathBuf> = match subpaths {
        Some(sps) if !sps.is_empty() => sps
            .iter()
            .map(|sp| root.join(sp))
            .filter(|p| p.exists())
            .collect(),
        _ => vec![root.to_path_buf()],
    };
    for r in roots {
        if r.is_file() {
            if is_code_file(&r) {
                out.push(r);
            }
        } else {
            walk_code(&r, &mut out);
        }
    }
    out.sort();
    out.dedup();
    out
}

fn is_code_file(p: &Path) -> bool {
    CODE_EXTS.contains(&p.extension().and_then(|s| s.to_str()).unwrap_or(""))
}

fn walk_code(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if p.is_dir() {
            if !crate::operators::facts::policy::is_skip_dir(name) {
                walk_code(&p, out);
            }
        } else if p.is_file() && is_code_file(&p) {
            out.push(p);
        }
    }
}

pub(crate) fn parse_tag_attrs(attr_str: &str) -> BTreeMap<String, String> {
    let mut attrs = BTreeMap::new();
    for tok in attr_str.split_whitespace() {
        if let Some((k, v)) = tok.split_once('=') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
            if !key.is_empty() {
                attrs.insert(key, val);
            }
        }
    }
    attrs
}

pub(crate) fn match_table_tag_line(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim_start();
    let rest = if let Some(r) = trimmed.strip_prefix("//") {
        r
    } else if let Some(r) = trimmed.strip_prefix('#') {
        r
    } else {
        return None;
    };
    let after = rest.trim_start().strip_prefix("@table:")?;
    let end = after
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(after.len());
    if end == 0 {
        return None;
    }
    Some((after[..end].to_string(), after[end..].to_string()))
}

pub(crate) fn extract_workspace_tables(root: &Path, files: &[PathBuf]) -> ExtractedTables {
    let mut tables = empty_tables();
    let mut parse_errors = Vec::new();
    for fp in files {
        let Ok(text) = fs::read_to_string(fp) else {
            continue;
        };
        if !text.contains("@table:") {
            continue;
        }
        let rel = fp
            .strip_prefix(root)
            .unwrap_or(fp)
            .to_string_lossy()
            .replace('\\', "/");
        extract_file_tables(&text, &rel, &mut tables, &mut parse_errors);
    }
    ExtractedTables {
        tables,
        parse_errors,
    }
}

fn resolve_table_kind(
    raw_kind: &str,
    loc: &str,
    parse_errors: &mut Vec<Value>,
) -> Option<&'static str> {
    match classify_tag_kind(&raw_kind.to_ascii_lowercase()) {
        TagKindClass::Canonical(c) | TagKindClass::DeprecatedAlias(c) => Some(c),
        TagKindClass::Unknown => {
            parse_errors.push(json!({
                "code": "TABLE_PARSE_ERROR",
                "target": loc,
                "detail": format!("unknown @table:{raw_kind}"),
            }));
            None
        }
    }
}

fn table_tag_label(kind: &str, obj: &str, id: &str, rel: &str, lineno: usize) -> String {
    if !obj.is_empty() {
        obj.to_string()
    } else if !id.is_empty() {
        id.to_string()
    } else {
        format!("{kind}@{rel}:{lineno}")
    }
}

fn push_parsed_rows(
    lines: &[&str],
    idx: usize,
    kind: &str,
    attrs: &BTreeMap<String, String>,
    label: &str,
    module: &str,
    rel: &str,
    tables: &mut BTreeMap<String, Vec<Value>>,
) -> usize {
    let Some(block) = find_following_array_block(lines, idx) else {
        return 0;
    };
    let mut count = 0usize;
    for row in split_top_level(&block, b',') {
        let rt = row.trim();
        if rt.is_empty() {
            continue;
        }
        let mut row_val = build_row_value(kind, rt, label, module, rel, idx + 1);
        if let Some(init) = attrs.get("initial") {
            row_val["_initial"] = json!(init);
        }
        if let Some(term) = attrs.get("terminal") {
            row_val["_terminal"] = json!(term);
        }
        if let Some(bucket) = tables.get_mut(kind) {
            bucket.push(row_val);
            count += 1;
        }
    }
    count
}

fn extract_file_tables(
    text: &str,
    rel: &str,
    tables: &mut BTreeMap<String, Vec<Value>>,
    parse_errors: &mut Vec<Value>,
) {
    let lines: Vec<&str> = text.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        let Some((raw_kind, attr_raw)) = match_table_tag_line(line) else {
            continue;
        };
        let lineno = idx + 1;
        let loc = format!("{rel}:{lineno}");
        let Some(kind) = resolve_table_kind(&raw_kind, &loc, parse_errors) else {
            continue;
        };
        let attrs = parse_tag_attrs(&attr_raw);
        let obj = attrs.get("object").map(String::as_str).unwrap_or("");
        let module = attrs.get("module").map(String::as_str).unwrap_or("");
        let id = attrs.get("id").map(String::as_str).unwrap_or("");
        let label = table_tag_label(kind, obj, id, rel, lineno);
        if push_parsed_rows(&lines, idx, kind, &attrs, &label, module, rel, tables) == 0 {
            if let Some(bucket) = tables.get_mut(kind) {
                bucket.push(json!({
                    "name": label, "Object": obj, "Module": module, "_module": module,
                    "Id": id, "Source": loc, "file": rel, "line": lineno,
                }));
            }
        }
    }
}

fn find_following_array_block(lines: &[&str], tag_idx: usize) -> Option<String> {
    let mut joined = String::new();
    for line in lines.iter().skip(tag_idx + 1).take(12) {
        let t = line.trim();
        if t.is_empty() || t.starts_with("//") || t.starts_with("#[") {
            continue;
        }
        joined.push_str(line);
        joined.push('\n');
        if t.contains('=') {
            break;
        }
    }
    if !joined.contains('=') {
        return None;
    }
    let rest: String = lines
        .iter()
        .skip(tag_idx + 1)
        .take(400)
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    let eq_pos = rest.find('=')?;
    let after_eq = &rest[eq_pos + 1..];
    let bracket_off = after_eq.find('[')?;
    let open = eq_pos + 1 + bracket_off;
    extract_balanced_block(&rest, open, b'[', b']')
}

fn step_str_state(ch: u8, in_str: &mut bool, esc: &mut bool) -> bool {
    if !*in_str {
        if ch == b'"' {
            *in_str = true;
            return true;
        }
        return false;
    }
    if *esc {
        *esc = false;
    } else if ch == b'\\' {
        *esc = true;
    } else if ch == b'"' {
        *in_str = false;
    }
    true
}

pub(crate) fn extract_balanced_block(
    text: &str,
    open_pos: usize,
    open_ch: u8,
    close_ch: u8,
) -> Option<String> {
    let bytes = text.as_bytes();
    let (mut depth, mut in_str, mut esc, mut i) = (0usize, false, false, open_pos);
    while i < bytes.len() {
        let ch = bytes[i];
        if step_str_state(ch, &mut in_str, &mut esc) {
            i += 1;
            continue;
        }
        if ch == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i = text[i..].find('\n').map_or(bytes.len(), |o| i + o);
        } else if ch == open_ch {
            depth += 1;
        } else if ch == close_ch {
            depth -= 1;
            if depth == 0 {
                return Some(text[open_pos + 1..i].to_string());
            }
        }
        i += 1;
    }
    None
}

pub(crate) fn update_delim_depth(ch: u8, d: &mut [usize; 4]) {
    match ch {
        b'<' => d[0] += 1,
        b'>' => d[0] = d[0].saturating_sub(1),
        b'(' => d[1] += 1,
        b')' => d[1] = d[1].saturating_sub(1),
        b'[' => d[2] += 1,
        b']' => d[2] = d[2].saturating_sub(1),
        b'{' => d[3] += 1,
        b'}' => d[3] = d[3].saturating_sub(1),
        _ => {}
    }
}

pub(crate) fn split_top_level(text: &str, sep: u8) -> Vec<String> {
    let bytes = text.as_bytes();
    let (mut d, mut in_str, mut esc, mut start) = ([0usize; 4], false, false, 0usize);
    let mut out = Vec::new();
    for (i, &ch) in bytes.iter().enumerate() {
        if step_str_state(ch, &mut in_str, &mut esc) {
            continue;
        }
        if ch == sep && d == [0, 0, 0, 0] {
            let s = text[start..i].trim();
            if !s.is_empty() {
                out.push(s.to_string());
            }
            start = i + 1;
        } else {
            update_delim_depth(ch, &mut d);
        }
    }
    let tail = text[start..].trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}
