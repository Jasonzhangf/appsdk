use super::scanner::SourceScanner;
use std::collections::BTreeSet;

#[derive(Debug, Clone)]
pub(crate) struct FnSpan {
    pub name: String,
    pub start_line: usize,
    pub end_line: usize,
    pub body: String,
}

pub(crate) fn extract_functions(masked: &str, scanner: &SourceScanner<'_>) -> Vec<FnSpan> {
    if scanner.is_rust {
        extract_rust_fns(masked, scanner)
    } else {
        extract_ts_fns(masked, scanner)
    }
}

pub(super) fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

pub(crate) fn read_ident(bytes: &[u8], start: usize) -> (String, usize) {
    let mut end = start;
    while end < bytes.len() && is_ident_char(bytes[end]) {
        end += 1;
    }
    (
        String::from_utf8_lossy(&bytes[start..end]).into_owned(),
        end,
    )
}

pub(super) fn skip_ws(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    pos
}

fn skip_ts_return_object(masked: &str, scanner: &SourceScanner<'_>, pos: usize) -> Option<usize> {
    if scanner.is_rust {
        return None;
    }
    let close = scanner.find_matching(pos, b'{', b'}')?;
    let bytes = masked.as_bytes();
    let after = skip_ws(bytes, close + 1);
    (after < bytes.len() && (bytes[after] == b'{' || bytes[after..].starts_with(b"=>")))
        .then_some(after)
}

fn find_body_brace(masked: &str, scanner: &SourceScanner<'_>, mut pos: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    let mut d = [0usize; 4];
    while pos < bytes.len() {
        let ch = bytes[pos];
        if d[..3] == [0, 0, 0] && ch == b';' {
            return None;
        }
        if d[..3] == [0, 0, 0] && ch == b'{' {
            if let Some(after) = skip_ts_return_object(masked, scanner, pos) {
                pos = after;
                continue;
            }
            return Some(pos);
        }
        crate::operators::table::extract::update_delim_depth(ch, &mut d);
        pos += 1;
    }
    None
}

fn extract_rust_fns(masked: &str, scanner: &SourceScanner<'_>) -> Vec<FnSpan> {
    let bytes = masked.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0;
    while pos + 2 < bytes.len() {
        if &bytes[pos..pos + 2] == b"fn"
            && (pos == 0 || !is_ident_char(bytes[pos - 1]))
            && bytes.get(pos + 2).is_some_and(|c| c.is_ascii_whitespace())
        {
            let (name, ne) = read_ident(bytes, skip_ws(bytes, pos + 2));
            if !name.is_empty() {
                if let Some(open) = find_body_brace(masked, scanner, ne) {
                    if let Some(close) = scanner.find_matching(open, b'{', b'}') {
                        out.push(FnSpan {
                            name,
                            start_line: scanner.line_of(pos),
                            end_line: scanner.line_of(close),
                            body: masked[open + 1..close].to_string(),
                        });
                        pos = close + 1;
                        continue;
                    }
                }
            }
        }
        pos += 1;
    }
    out
}

const JS_NON_METHOD: &[&str] = &[
    "if",
    "else",
    "for",
    "while",
    "do",
    "switch",
    "case",
    "default",
    "catch",
    "try",
    "finally",
    "with",
    "return",
    "throw",
    "new",
    "typeof",
    "void",
    "delete",
    "await",
    "yield",
    "super",
    "function",
    "class",
    "import",
    "export",
    "extends",
    "implements",
];

fn push_fn(
    out: &mut Vec<FnSpan>,
    seen: &mut BTreeSet<usize>,
    masked: &str,
    scanner: &SourceScanner<'_>,
    name: String,
    pos: usize,
    open: usize,
    close: usize,
) {
    if seen.insert(open) {
        out.push(FnSpan {
            name,
            start_line: scanner.line_of(pos),
            end_line: scanner.line_of(close),
            body: masked[open + 1..close].to_string(),
        });
    }
}

fn try_ts_function_decl(
    masked: &str,
    scanner: &SourceScanner<'_>,
    after_kw: usize,
) -> Option<(String, usize, usize)> {
    let bytes = masked.as_bytes();
    let mut ns = skip_ws(bytes, after_kw);
    if bytes.get(ns) == Some(&b'*') {
        ns = skip_ws(bytes, ns + 1);
    }
    let (name, ne) = read_ident(bytes, ns);
    if name.is_empty() {
        return None;
    }
    let open = find_body_brace(masked, scanner, ne)?;
    let close = scanner.find_matching(open, b'{', b'}')?;
    Some((name, open, close))
}

fn try_ts_var_arrow(
    masked: &str,
    scanner: &SourceScanner<'_>,
    after_kw: usize,
) -> Option<(String, usize, usize)> {
    let bytes = masked.as_bytes();
    let (name, ne) = read_ident(bytes, skip_ws(bytes, after_kw));
    let eq = skip_ws(bytes, ne);
    if name.is_empty() || bytes.get(eq) != Some(&b'=') {
        return None;
    }
    let (o, c) = find_arrow_body(masked, scanner, skip_ws(bytes, eq + 1))?;
    Some((name, o, c))
}

fn try_ts_method(
    masked: &str,
    scanner: &SourceScanner<'_>,
    after_kw: usize,
) -> Option<(usize, usize)> {
    let bytes = masked.as_bytes();
    let next = skip_ws(bytes, after_kw);
    if bytes.get(next) != Some(&b'(') {
        return None;
    }
    let cp = scanner.find_matching(next, b'(', b')')?;
    let acp = skip_ws(bytes, cp + 1);
    let open = match bytes.get(acp) {
        Some(b':') => find_body_brace(masked, scanner, acp + 1)?,
        Some(b'{') => acp,
        _ => return None,
    };
    Some((open, scanner.find_matching(open, b'{', b'}')?))
}

fn extract_ts_fns(masked: &str, scanner: &SourceScanner<'_>) -> Vec<FnSpan> {
    let bytes = masked.as_bytes();
    let (mut out, mut seen) = (Vec::new(), BTreeSet::new());
    let mut pos = 0;
    while pos < bytes.len() {
        let is_start = (bytes[pos].is_ascii_alphabetic() || matches!(bytes[pos], b'_' | b'$'))
            && (pos == 0 || !is_ident_char(bytes[pos - 1]));
        if !is_start {
            pos += 1;
            continue;
        }
        let (kw, after_kw) = read_ident(bytes, pos);
        let found = if kw == "function" {
            try_ts_function_decl(masked, scanner, after_kw)
        } else if matches!(kw.as_str(), "const" | "let" | "var") {
            try_ts_var_arrow(masked, scanner, after_kw)
        } else if !JS_NON_METHOD.contains(&kw.as_str()) {
            try_ts_method(masked, scanner, after_kw).map(|(o, c)| (kw, o, c))
        } else {
            None
        };
        if let Some((name, o, c)) = found {
            push_fn(&mut out, &mut seen, masked, scanner, name, pos, o, c);
        }
        pos = after_kw;
    }
    out
}

fn skip_generic_params(bytes: &[u8], mut cur: usize) -> usize {
    if bytes.get(cur) != Some(&b'<') {
        return cur;
    }
    let mut d = 0usize;
    while cur < bytes.len() {
        if bytes[cur] == b'<' {
            d += 1;
        } else if bytes[cur] == b'>' {
            d -= 1;
            if d == 0 {
                return skip_ws(bytes, cur + 1);
            }
        }
        cur += 1;
    }
    cur
}

fn find_arrow_body(
    masked: &str,
    scanner: &SourceScanner<'_>,
    start: usize,
) -> Option<(usize, usize)> {
    let bytes = masked.as_bytes();
    let mut cur = start;
    if masked[cur..].starts_with("async")
        && bytes.get(cur + 5).is_some_and(|c| c.is_ascii_whitespace())
    {
        cur = skip_ws(bytes, cur + 5);
    }
    cur = skip_generic_params(bytes, cur);
    if bytes.get(cur) != Some(&b'(') {
        return None;
    }
    let cp = scanner.find_matching(cur, b'(', b')')?;
    let (mut scan, mut d) = (cp + 1, [0usize; 4]);
    while scan + 1 < bytes.len() {
        if d[..3] == [0, 0, 0] && bytes[scan] == b';' {
            return None;
        }
        if d[..3] == [0, 0, 0] && bytes[scan] == b'=' && bytes[scan + 1] == b'>' {
            let open = skip_ws(bytes, scan + 2);
            return (bytes.get(open) == Some(&b'{'))
                .then(|| Some((open, scanner.find_matching(open, b'{', b'}')?)))
                .flatten();
        }
        crate::operators::table::extract::update_delim_depth(bytes[scan], &mut d);
        scan += 1;
    }
    None
}

fn is_branch_keyword(tok: &str, is_rust: bool) -> bool {
    if is_rust {
        matches!(tok, "if" | "match" | "for" | "while" | "loop")
    } else {
        matches!(tok, "if" | "switch" | "for" | "while")
    }
}

fn step_branch_token(bytes: &[u8], pos: usize, is_rust: bool) -> (usize, usize) {
    let prev = if pos > 0 { bytes[pos - 1] } else { b' ' };
    let (tok, end) = read_ident(bytes, pos);
    if prev == b'.' || prev == b':' {
        return (0, end);
    }
    if tok == "else" {
        let (nt, ne) = read_ident(bytes, skip_ws(bytes, end));
        if nt == "if" {
            return (1, ne);
        }
    }
    let hit = is_branch_keyword(&tok, is_rust) && bytes.get(end) != Some(&b':');
    (usize::from(hit), end)
}

pub(crate) fn count_branch_keywords(body: &str, is_rust: bool) -> usize {
    let (bytes, mut count, mut pos) = (body.as_bytes(), 0usize, 0usize);
    while pos < bytes.len() {
        if !bytes[pos].is_ascii_alphabetic() && bytes[pos] != b'_' {
            pos += 1;
            continue;
        }
        let (add, next) = step_branch_token(bytes, pos, is_rust);
        count += add;
        pos = next;
    }
    count
}
