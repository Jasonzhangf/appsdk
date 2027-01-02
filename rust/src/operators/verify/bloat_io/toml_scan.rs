// @chip:circuit-pure
use crate::operators::facts::policy::any_rule_matches;
pub(super) use crate::skeleton::cargo_meta::{
    collect_array_lines as collect_toml_array_value, parse_string_array as parse_toml_string_array,
    parse_string_token as parse_toml_string_token,
};
use pipeline_runtime::operators::{logic, mux};

// @table:config id=verify.bloat_inline_pattern_keys object=BloatGate module=verify
const INLINE_PATTERN_KEYS: &[&str] = &["ast", "regex", "pattern"];

pub(super) fn strip_toml_comment(line: &str) -> String {
    crate::skeleton::cargo_meta::strip_comment(line).to_string()
}

fn trim_sep(s: &str) -> &str {
    s.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',')
}

fn step_inline_table<'a>(rest: &'a str, out: &mut Vec<String>) -> Option<&'a str> {
    let s = trim_sep(rest);
    let active = !s.is_empty() && !s.starts_with('}');
    let (k, v) = active.then(|| s.split_once('=')).flatten()?;
    let v_trim = v.trim_start();
    parse_toml_string_token(v_trim).map_or_else(
        || v_trim.find([',', '}']).map(|pos| &v_trim[pos..]),
        |(val, used)| {
            INLINE_PATTERN_KEYS
                .contains(&k.trim())
                .then(|| out.push(val));
            Some(&v_trim[used..])
        },
    )
}

fn parse_inline_table_patterns<'a>(rest: &'a str, out: &mut Vec<String>) -> &'a str {
    let mut cur = rest;
    std::iter::from_fn(|| {
        let next = step_inline_table(cur, out)?;
        cur = next;
        Some(())
    })
    .for_each(|_| {});
    trim_sep(cur).strip_prefix('}').unwrap_or("")
}

fn step_pattern_text<'a>(rest: &'a str, out: &mut Vec<String>) -> Option<&'a str> {
    let s = trim_sep(rest);
    (!s.is_empty() && !s.starts_with(']')).then_some(())?;
    mux::priority_mux_lazy(
        (s, out),
        [
            (s.starts_with(['"', '\'']), |(s, out)| {
                parse_toml_string_token(s).map(|(val, used)| {
                    out.push(val);
                    &s[used..]
                })
            }),
            (s.starts_with('{'), |(s, out)| {
                s.strip_prefix('{')
                    .map(|after| parse_inline_table_patterns(after, out))
            }),
        ],
        |(s, _)| {
            s.find([',', ']']).and_then(|pos| {
                let tail = &s[pos..];
                (!tail.starts_with(']')).then_some(tail)
            })
        },
    )
}

pub(super) fn parse_toml_pattern_texts(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let trimmed = raw.trim();
    let mut cur = trimmed.strip_prefix('[').unwrap_or(trimmed);
    std::iter::from_fn(|| {
        let next = step_pattern_text(cur, &mut out)?;
        cur = next;
        Some(())
    })
    .for_each(|_| {});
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
    logic::or(
        any_rule_matches(id_needles, |n| id_lower.contains(*n)),
        any_rule_matches(pats_lower, |p| {
            any_rule_matches(pat_needles, |n| p.contains(*n))
        }),
    )
}
