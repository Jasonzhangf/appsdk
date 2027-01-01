//! Rust struct and const-slice type inspection helpers for `table check-standard`.

use super::extract::{extract_balanced_block, split_top_level};
use super::policy::SCALAR_KEY_TYPES;
use std::collections::BTreeMap;

fn parse_struct_fields(body: &str) -> Vec<(String, String)> {
    let cleaned: String = body
        .lines()
        .filter(|l| !l.trim_start().starts_with("//") && !l.trim_start().starts_with("#["))
        .collect::<Vec<_>>()
        .join("\n");
    let mut fields = Vec::new();
    for item in split_top_level(&cleaned, b',') {
        let Some((fname_raw, ftype_raw)) = item.trim().split_once(':') else {
            continue;
        };
        let fname = strip_pub(fname_raw.trim());
        let ftype = ftype_raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if !fname.is_empty()
            && fname.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !ftype.is_empty()
        {
            fields.push((fname.to_string(), ftype));
        }
    }
    fields
}

fn try_parse_struct_at(text: &str, pos: usize) -> Option<(String, Vec<(String, String)>)> {
    let bytes = text.as_bytes();
    let start = pos - 7;
    if start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        return None;
    }
    let rest = text[pos..].trim_start();
    let name_end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    let name = &rest[..name_end];
    if name.is_empty() || !name.starts_with(|c: char| c.is_ascii_uppercase()) {
        return None;
    }
    let after_name = text.len() - rest.len() + name_end;
    let tail = &text[after_name..];
    let bo = tail.find('{')?;
    if tail.find(';').is_some_and(|so| so < bo) {
        return None;
    }
    let body = extract_balanced_block(text, after_name + bo, b'{', b'}')?;
    Some((name.to_string(), parse_struct_fields(&body)))
}

pub(crate) fn parse_rust_structs(text: &str) -> BTreeMap<String, Vec<(String, String)>> {
    let mut structs = BTreeMap::new();
    let mut pos = 0;
    while let Some(rel) = text[pos..].find("struct ") {
        pos = pos + rel + 7;
        if let Some((name, fields)) = try_parse_struct_at(text, pos) {
            structs.insert(name, fields);
        }
    }
    structs
}

fn strip_pub(s: &str) -> &str {
    if let Some(rest) = s.strip_prefix("pub") {
        if rest.starts_with('(') {
            if let Some(close) = rest.find(')') {
                return rest[close + 1..].trim();
            }
        }
        if rest.starts_with(|c: char| c.is_whitespace()) {
            return rest.trim();
        }
    }
    s
}

pub(super) fn is_scalar_key_type(ty: &str) -> bool {
    let t = ty.trim();
    if t.starts_with('&') && t.ends_with("str") {
        return true;
    }
    if SCALAR_KEY_TYPES.contains(&t) {
        return true;
    }
    t.starts_with(|c: char| c.is_ascii_uppercase())
        && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub(super) fn is_plain_str_slice_elem(elem_ty: &str) -> bool {
    let compact: String = elem_ty.chars().filter(|c| !c.is_whitespace()).collect();
    compact == "&str"
        || compact == "&'staticstr"
        || (compact.starts_with("&'") && compact.ends_with("str"))
}

pub(super) fn parse_const_slice_elem(text: &str, tag_end: usize) -> Option<(String, usize)> {
    let slice = &text[tag_end..text.len().min(tag_end + 1200)];
    let mut decl_buf = String::new();
    let mut eq_abs = None;
    let mut cursor = tag_end;
    for line in slice.split_inclusive('\n').take(12) {
        let line_start = cursor;
        cursor += line.len();
        let st = line.trim();
        if st.is_empty() || st.starts_with("//") || st.starts_with("#[") {
            continue;
        }
        decl_buf.push_str(st);
        decl_buf.push(' ');
        if let Some(off) = line.find('=') {
            eq_abs = Some(line_start + off);
            break;
        }
    }
    let eq_pos = eq_abs?;
    let kw_pos = decl_buf
        .find("const ")
        .or_else(|| decl_buf.find("static "))?;
    let after_kw = &decl_buf[kw_pos..];
    let after_kw_before_eq = after_kw.split('=').next().unwrap_or(after_kw);
    let colon = after_kw_before_eq.find(':')?;
    let ty_part = after_kw_before_eq[colon + 1..].trim();
    let open = ty_part.find('[')?;
    let close = ty_part.rfind(']')?;
    if close <= open {
        return None;
    }
    let elem = ty_part[open + 1..close].trim().to_string();
    Some((elem, eq_pos))
}

pub(super) fn is_all_true_whitelist(text: &str, eq_pos: usize, elem_ty: &str) -> Option<String> {
    let inner = elem_ty.strip_prefix('(')?.strip_suffix(')')?;
    let parts = split_top_level(inner, b',');
    if parts.len() != 2 || parts[1].trim() != "bool" {
        return None;
    }
    let key_ty = parts[0].trim();
    if key_ty.starts_with('(') || key_ty.starts_with("&[") {
        return None;
    }
    let after_eq = &text[eq_pos + 1..];
    let bracket_off = after_eq.find('[')?;
    let block = extract_balanced_block(text, eq_pos + 1 + bracket_off, b'[', b']')?;
    let items = split_top_level(&block, b',');
    if items.is_empty() {
        return None;
    }
    let all_true = items.iter().all(|it| {
        let t = it.trim();
        let Some(open) = t.find('(') else {
            return false;
        };
        let Some(tup) = extract_balanced_block(t, open, b'(', b')') else {
            return false;
        };
        let elems = split_top_level(&tup, b',');
        elems.len() == 2 && elems[1].trim() == "true"
    });
    if all_true {
        Some(key_ty.to_string())
    } else {
        None
    }
}
