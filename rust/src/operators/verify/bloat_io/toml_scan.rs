pub(super) use crate::skeleton::cargo_meta::{
    collect_array_lines as collect_toml_array_value, parse_string_array as parse_toml_string_array,
    parse_string_token as parse_toml_string_token,
};

pub(super) fn strip_toml_comment(line: &str) -> String {
    crate::skeleton::cargo_meta::strip_comment(line).to_string()
}

fn trim_sep(s: &str) -> &str {
    s.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',')
}

fn parse_inline_table_patterns<'a>(mut rest: &'a str, out: &mut Vec<String>) -> &'a str {
    loop {
        rest = trim_sep(rest);
        if rest.is_empty() {
            return rest;
        }
        if let Some(after) = rest.strip_prefix('}') {
            return after;
        }
        let Some((k, v)) = rest.split_once('=') else {
            return "";
        };
        let v_trim = v.trim_start();
        if let Some((val, used)) = parse_toml_string_token(v_trim) {
            if matches!(k.trim(), "ast" | "regex" | "pattern") {
                out.push(val);
            }
            rest = &v_trim[used..];
        } else if let Some(pos) = v_trim.find([',', '}']) {
            rest = &v_trim[pos..];
        } else {
            return "";
        }
    }
}

pub(super) fn parse_toml_pattern_texts(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = raw.trim().strip_prefix('[').unwrap_or(raw.trim());
    loop {
        rest = trim_sep(rest);
        if rest.is_empty() || rest.starts_with(']') {
            break;
        }
        if rest.starts_with(['"', '\'']) {
            let Some((val, used)) = parse_toml_string_token(rest) else {
                break;
            };
            out.push(val);
            rest = &rest[used..];
        } else if let Some(after_brace) = rest.strip_prefix('{') {
            rest = parse_inline_table_patterns(after_brace, &mut out);
        } else if let Some(pos) = rest.find([',', ']']) {
            rest = &rest[pos..];
            if rest.starts_with(']') {
                break;
            }
        } else {
            break;
        }
    }
    out
}

pub(super) fn toml_escape_string(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

pub(super) fn normalize_scope(raw: &str) -> String {
    let s = raw.trim().replace('\\', "/");
    let s = s.strip_prefix("./").unwrap_or(&s);
    let s = s.strip_suffix("/**").unwrap_or(s);
    s.strip_suffix("/*")
        .unwrap_or(s)
        .trim_end_matches('/')
        .to_string()
}

pub(super) fn effect_matches(
    id_lower: &str,
    pats_lower: &[String],
    id_needles: &[&str],
    pat_needles: &[&str],
) -> bool {
    id_needles.iter().any(|n| id_lower.contains(n))
        || pats_lower
            .iter()
            .any(|p| pat_needles.iter().any(|n| p.contains(n)))
}
