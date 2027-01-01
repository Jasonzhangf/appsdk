use super::scanner::SourceScanner;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub(super) struct ChainStep {
    pub id: String,
    pub in_port: String,
    pub out_port: String,
    pub effect: String,
}

#[derive(Debug, Clone)]
pub(super) struct ChainSpec {
    pub id: String,
    pub entry_port: String,
    pub exit_port: String,
    pub steps: Vec<ChainStep>,
}

pub(super) fn unquote(expr: &str) -> String {
    let t = expr.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

pub(super) fn clean_effect(expr: &str) -> String {
    let t = expr.trim();
    t.rsplit("::")
        .next()
        .unwrap_or(t)
        .rsplit('.')
        .next()
        .unwrap_or(t)
        .trim()
        .to_string()
}

pub(super) fn clean_step_fn(expr: &str) -> String {
    expr.trim().trim_start_matches('&').trim().to_string()
}

pub(super) fn find_ident_call(text: &str, name: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut pos = from;
    while let Some(rel) = text[pos..].find(name) {
        let (start, end) = (pos + rel, pos + rel + name.len());
        let ok_l =
            start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_');
        let ok_r =
            end >= bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
        if ok_l && ok_r {
            let mut cur = end;
            while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                cur += 1;
            }
            if bytes.get(cur) == Some(&b'(') {
                return Some((start, cur));
            }
        }
        pos = end;
    }
    None
}

pub(super) fn parse_rust_chain_specs(
    text: &str,
    scanner: &SourceScanner<'_>,
) -> BTreeMap<String, ChainSpec> {
    let (mut specs, mut pos) = (BTreeMap::new(), 0usize);
    while let Some(rel) = text[pos..].find("const ") {
        let after = pos + rel + 6;
        let Some(colon) = text[after..].find(':').map(|o| after + o) else {
            break;
        };
        let name = text[after..colon].trim().to_string();
        let Some(line_end) = text[colon..].find(';').map(|o| colon + o) else {
            break;
        };
        if let Some((next_pos, spec)) = try_parse_chain_spec(text, scanner, colon, line_end) {
            specs.insert(name, spec);
            pos = next_pos;
            continue;
        }
        pos = after;
    }
    specs
}

fn try_parse_chain_spec(
    text: &str,
    scanner: &SourceScanner<'_>,
    colon: usize,
    line_end: usize,
) -> Option<(usize, ChainSpec)> {
    let stmt = &text[colon..line_end];
    if !stmt.contains("ChipChainSpec") || !stmt.contains("ChipChainSpec::new") {
        return None;
    }
    let (_, open) = find_ident_call(text, "new", colon).filter(|(_, o)| *o < line_end)?;
    let close = scanner.find_matching(open, b'(', b')')?;
    let args = scanner.split_top_level(open + 1, close);
    if args.len() < 4 {
        return None;
    }
    Some((
        close + 1,
        ChainSpec {
            id: unquote(&args[0]),
            entry_port: unquote(&args[1]),
            exit_port: unquote(&args[2]),
            steps: parse_chain_steps(&args[3]),
        },
    ))
}

fn parse_chain_steps(steps_expr: &str) -> Vec<ChainStep> {
    let sub = SourceScanner::new(steps_expr, true);
    let mut steps = Vec::new();
    let mut spos = 0;
    while let Some(rel) = steps_expr[spos..].find("ChipStepSpec") {
        let start = spos + rel;
        let Some((_, open)) = find_ident_call(steps_expr, "new", start) else {
            break;
        };
        let Some(close) = sub.find_matching(open, b'(', b')') else {
            break;
        };
        let args = sub.split_top_level(open + 1, close);
        if args.len() >= 4 {
            steps.push(ChainStep {
                id: unquote(&args[0]),
                in_port: unquote(&args[1]),
                out_port: unquote(&args[2]),
                effect: clean_effect(&args[3]),
            });
        }
        spos = close + 1;
    }
    steps
}

pub(super) fn parse_rust_chips(array_expr: &str) -> Vec<Value> {
    let sub = SourceScanner::new(array_expr, true);
    let mut chips = Vec::new();
    let mut pos = 0;
    while let Some(rel_off) = array_expr[pos..].find("Chip::new") {
        let start = pos + rel_off;
        if let Some(open) = array_expr[start..].find('(').map(|o| start + o) {
            if let Some(close) = sub.find_matching(open, b'(', b')') {
                let args = sub.split_top_level(open + 1, close);
                if args.len() >= 5 {
                    chips.push(json!({
                        "id": unquote(&args[0]),
                        "in_port": unquote(&args[1]),
                        "out_port": unquote(&args[2]),
                        "effect": clean_effect(&args[3]),
                        "step_fn": clean_step_fn(&args[4]),
                    }));
                }
                pos = close + 1;
                continue;
            }
        }
        pos = start + 1;
    }
    chips
}
