const ESCAPE_MAP: &[(u8, char)] = &[
    (b'n', '\n'),
    (b'r', '\r'),
    (b't', '\t'),
    (b'\\', '\\'),
    (b'"', '"'),
];

fn step_quote_state(
    bytes: &[u8],
    i: &mut usize,
    in_double: &mut bool,
    in_single: &mut bool,
) -> Option<u8> {
    let b = bytes[*i];
    if *in_double {
        if b == b'\\' {
            *i += 2;
            return None;
        }
        *in_double = b != b'"';
        *i += 1;
        return None;
    }
    if *in_single {
        *in_single = b != b'\'';
        *i += 1;
        return None;
    }
    if b == b'"' || b == b'\'' {
        *in_double = b == b'"';
        *in_single = b == b'\'';
        *i += 1;
        return None;
    }
    *i += 1;
    Some(b)
}

pub(super) fn strip_toml_comment(line: &str) -> String {
    let bytes = line.as_bytes();
    let (mut in_double, mut in_single, mut i) = (false, false, 0);
    while i < bytes.len() {
        let start = i;
        if step_quote_state(bytes, &mut i, &mut in_double, &mut in_single) == Some(b'#') {
            return line[..start].to_string();
        }
    }
    line.to_string()
}

pub(super) fn parse_toml_string_token(raw: &str) -> Option<(String, usize)> {
    let bytes = raw.as_bytes();
    let quote = *bytes.first()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let (mut out, mut i) = (String::new(), 1);
    while i < bytes.len() {
        let b = bytes[i];
        if quote == b'"' && b == b'\\' && i + 1 < bytes.len() {
            if let Some((_, ch)) = ESCAPE_MAP.iter().find(|(k, _)| *k == bytes[i + 1]) {
                out.push(*ch);
            } else {
                out.push('\\');
                out.push(bytes[i + 1] as char);
            }
            i += 2;
            continue;
        }
        if b == quote {
            return Some((out, i + 1));
        }
        let ch = raw[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }
    None
}

fn toml_bracket_depth(s: &str) -> isize {
    let bytes = s.as_bytes();
    let (mut in_double, mut in_single, mut depth, mut i) = (false, false, 0isize, 0);
    while i < bytes.len() {
        match step_quote_state(bytes, &mut i, &mut in_double, &mut in_single) {
            Some(b'[') => depth += 1,
            Some(b']') => depth -= 1,
            _ => {}
        }
    }
    depth
}

pub(super) fn collect_toml_array_value(lines: &[String], idx: &mut usize, initial: &str) -> String {
    let mut buf = initial.to_string();
    let mut depth = toml_bracket_depth(&buf);
    while depth > 0 && *idx + 1 < lines.len() {
        *idx += 1;
        let part = lines[*idx].trim();
        depth += toml_bracket_depth(part);
        buf.push(' ');
        buf.push_str(part);
    }
    buf
}

fn trim_sep(s: &str) -> &str {
    s.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',')
}

pub(super) fn parse_toml_string_array(raw: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut rest = raw.trim().strip_prefix('[').unwrap_or(raw.trim());
    loop {
        rest = trim_sep(rest);
        if rest.is_empty() || rest.starts_with(']') {
            break;
        }
        if let Some((val, used)) = parse_toml_string_token(rest) {
            items.push(val);
            rest = &rest[used..];
        } else if let Some(pos) = rest.find([',', ']']) {
            rest = &rest[pos..];
            if rest.starts_with(']') {
                break;
            }
        } else {
            break;
        }
    }
    items
}

pub(super) fn collect_toml_assignments(text: &str) -> Vec<(String, String, String)> {
    let mut entries = Vec::new();
    let mut section = String::new();
    let lines: Vec<String> = text.lines().map(strip_toml_comment).collect();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed.to_string();
        } else if let Some((k, v_start)) = (!trimmed.is_empty())
            .then(|| trimmed.split_once('='))
            .flatten()
        {
            let initial = v_start.trim();
            let val = if initial.starts_with('[') {
                collect_toml_array_value(&lines, &mut i, initial)
            } else {
                initial.to_string()
            };
            entries.push((section.clone(), k.trim().to_string(), val));
        }
        i += 1;
    }
    entries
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
