use super::overlap::extract_table_entries;
use super::table_rules::{check_rust_table_decl, std_finding};
use super::{ParsedChipTag, ParsedTableDecl, ReuseFinding, SourceFile, SourceLang};
use crate::operators::facts::{
    comments::{extract_comments, line_offsets, parse_tag_attrs},
    policy::sha256_short,
    rust_ast::extract_rust_structs,
};
use std::collections::BTreeMap;

const CANONICAL_TABLE_KINDS: &[&str] = &[
    "objects",
    "relations",
    "chips",
    "transitions",
    "decisions",
    "permissions",
    "protocols",
    "events",
    "resources",
    "config",
];

const DEPRECATED_TABLE_ALIASES: &[(&str, &str)] = &[
    ("object", "objects"),
    ("relation", "relations"),
    ("chip", "chips"),
    ("transition", "transitions"),
    ("fsm", "transitions"),
    ("decision", "decisions"),
    ("policy", "decisions"),
    ("permission", "permissions"),
    ("protocol", "protocols"),
    ("route", "protocols"),
    ("routes", "protocols"),
    ("ui", "protocols"),
    ("event", "events"),
    ("resource", "resources"),
];

fn canonical_kind(raw: &str) -> Option<&'static str> {
    CANONICAL_TABLE_KINDS.iter().find(|k| **k == raw).copied()
}

fn alias_target(raw: &str) -> Option<&'static str> {
    DEPRECATED_TABLE_ALIASES
        .iter()
        .find(|(a, _)| *a == raw)
        .map(|(_, t)| *t)
}

fn parse_ts_const_name(decl_head: &str) -> Option<String> {
    let rest = decl_head.trim();
    let rest = rest
        .strip_prefix("export ")
        .map(str::trim_start)
        .unwrap_or(rest);
    let after = rest
        .strip_prefix("const ")
        .or_else(|| rest.strip_prefix("let "))
        .or_else(|| rest.strip_prefix("var "))?;
    let name: String = after
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$')
        .collect();
    (!name.is_empty()).then_some(name)
}

fn load_rust_structs(file: &SourceFile) -> BTreeMap<String, Vec<(String, String)>> {
    if file.lang != SourceLang::Rust {
        return BTreeMap::new();
    }
    extract_rust_structs(&file.text)
        .unwrap_or_default()
        .into_iter()
        .map(|s| (s.name, s.fields))
        .collect()
}

fn parse_table_header(
    file: &SourceFile,
    lineno: usize,
    rest: &str,
    loc: &str,
    std_findings: &mut Vec<ReuseFinding>,
) -> Option<(String, BTreeMap<String, String>)> {
    let kind_len = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
        .count();
    let raw_kind = rest[..kind_len].to_ascii_lowercase();
    if raw_kind.is_empty() {
        std_findings.push(std_finding(
            format!("TABLE_INVALID_HEADER|{}|{lineno}", file.rel_path),
            "TABLE_INVALID_HEADER",
            loc.to_string(),
            "malformed @table: header with missing table kind".into(),
            "Use one of the 10 canonical @table:<kind> headers from table-spec.md; run `appsdk catalog search <table>` to reuse existing tables.",
        ));
        return None;
    }
    let (attrs, header_err) = parse_tag_attrs(&rest[kind_len..]);
    if let Some(err) = header_err {
        std_findings.push(std_finding(
            format!("TABLE_INVALID_HEADER|{}|{lineno}|{raw_kind}", file.rel_path),
            "TABLE_INVALID_HEADER",
            loc.to_string(),
            err,
            "Fix @table header attributes to valid key=value tokens (see table-spec.md).",
        ));
    }
    Some((raw_kind, attrs))
}

fn record_table_decl(
    file: &SourceFile,
    lineno: usize,
    rest: &str,
    lines: &[&str],
    offsets: &[usize],
    rust_structs: &BTreeMap<String, Vec<(String, String)>>,
    tables_out: &mut Vec<ParsedTableDecl>,
    std_findings: &mut Vec<ReuseFinding>,
) {
    let loc = format!("{}:{}", file.rel_path, lineno);
    let Some((raw_kind, attrs)) = parse_table_header(file, lineno, rest, &loc, std_findings) else {
        return;
    };
    let canon = classify_table_kind(&file.rel_path, lineno, &raw_kind, &loc, std_findings);
    let (decl_buf, eq_global_pos) = find_const_decl(lines, offsets, lineno - 1);
    let entries = eq_global_pos
        .map(|p| extract_table_entries(&file.text, p, file.lang))
        .unwrap_or_default();
    let const_name = if file.lang == SourceLang::Rust {
        check_rust_table_decl(
            file,
            &loc,
            canon,
            &decl_buf,
            eq_global_pos,
            rust_structs,
            std_findings,
        )
    } else {
        parse_ts_const_name(&decl_buf).unwrap_or_default()
    };
    tables_out.push(ParsedTableDecl {
        raw_kind,
        canonical_kind: canon.map(str::to_string),
        id: attrs.get("id").cloned().unwrap_or_default(),
        object: attrs.get("object").cloned().unwrap_or_default(),
        module: attrs.get("module").cloned().unwrap_or_default(),
        kind_attr: attrs.get("kind").cloned().unwrap_or_default(),
        rel_path: file.rel_path.clone(),
        line: lineno,
        const_name,
        entries,
    });
}

pub(super) fn scan_tables_and_chips(
    file: &SourceFile,
    tables_out: &mut Vec<ParsedTableDecl>,
    chips_out: &mut Vec<ParsedChipTag>,
    std_findings: &mut Vec<ReuseFinding>,
) {
    let rust_structs = load_rust_structs(file);
    let lines: Vec<&str> = file.text.lines().collect();
    let offsets = line_offsets(&file.text);
    let comment_lines: BTreeMap<usize, String> =
        extract_comments(&file.text, file.lang.to_fact_lang())
            .into_iter()
            .filter(|c| c.is_line_comment && c.is_line_start)
            .map(|c| (c.line, c.text))
            .collect();
    for (lineno, after_comment) in comment_lines {
        let after_ws = after_comment.trim_start();
        if let Some(rest) = after_ws.strip_prefix("@chip:") {
            let chip_tok = rest.split_whitespace().next().unwrap_or("").trim();
            if !chip_tok.is_empty() {
                chips_out.push(ParsedChipTag {
                    chip_id: chip_tok.to_string(),
                    rel_path: file.rel_path.clone(),
                    line: lineno,
                });
            }
            continue;
        }
        if let Some(rest) = after_ws.strip_prefix("@table:") {
            record_table_decl(
                file,
                lineno,
                rest,
                &lines,
                &offsets,
                &rust_structs,
                tables_out,
                std_findings,
            );
        }
    }
}

fn classify_table_kind(
    rel: &str,
    lineno: usize,
    raw_kind: &str,
    loc: &str,
    out: &mut Vec<ReuseFinding>,
) -> Option<&'static str> {
    if let Some(c) = canonical_kind(raw_kind) {
        return Some(c);
    }
    if let Some(target) = alias_target(raw_kind) {
        let rem = format!(
            "Replace @table:{raw_kind} with @table:{target}; run `appsdk catalog search {target}` to check existing tables."
        );
        out.push(std_finding(
            format!("TABLE_ALIAS_DEPRECATED|{rel}|{lineno}|{raw_kind}"),
            "TABLE_ALIAS_DEPRECATED",
            loc.to_string(),
            format!("@table:{raw_kind} is deprecated; use @table:{target}"),
            &rem,
        ));
        return Some(target);
    }
    out.push(std_finding(
        format!("TABLE_UNKNOWN_KIND|{rel}|{lineno}|{raw_kind}"),
        "TABLE_UNKNOWN_KIND",
        loc.to_string(),
        format!(
            "unknown @table:{raw_kind}; allowed: {}",
            CANONICAL_TABLE_KINDS.join(", ")
        ),
        "Reclassify under one of the 10 canonical @table:* kinds or remove @table:* if it is a plain constant.",
    ));
    None
}

fn find_const_decl(lines: &[&str], offsets: &[usize], idx: usize) -> (String, Option<usize>) {
    let mut decl_buf = String::new();
    for next_idx in (idx + 1)..lines.len().min(idx + 13) {
        let ln = lines[next_idx];
        let s = ln.trim();
        if s.is_empty() || s.starts_with("//") || s.starts_with("#[") {
            continue;
        }
        if !decl_buf.is_empty() {
            decl_buf.push(' ');
        }
        decl_buf.push_str(s);
        if let Some(eq_rel) = ln.find('=') {
            return (decl_buf, Some(offsets[next_idx] + eq_rel));
        }
    }
    (decl_buf, None)
}

pub(super) fn check_duplicate_table_ids(
    tables: &[ParsedTableDecl],
    std_findings: &mut Vec<ReuseFinding>,
) {
    let mut seen: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut labels: BTreeMap<String, String> = BTreeMap::new();
    for tbl in tables {
        let Some(ref canon) = tbl.canonical_kind else {
            continue;
        };
        let (key, label) = if !tbl.id.is_empty() {
            (format!("id:{}", tbl.id), format!("id={}", tbl.id))
        } else if !tbl.object.is_empty() {
            let k = format!(
                "legacy:{canon}:{}:{}:{}",
                tbl.object, tbl.module, tbl.kind_attr
            );
            let mut l = format!("kind={canon} object={} module={}", tbl.object, tbl.module);
            if !tbl.kind_attr.is_empty() {
                l.push_str(&format!(" kind={}", tbl.kind_attr));
            }
            (k, l)
        } else {
            continue;
        };
        seen.entry(key.clone())
            .or_default()
            .push(format!("{}:{}", tbl.rel_path, tbl.line));
        labels.entry(key).or_insert(label);
    }
    for (key, locs) in seen {
        if locs.len() > 1 {
            std_findings.push(ReuseFinding {
                fingerprint: sha256_short(&format!("TABLE_DUPLICATE_ID|{key}")),
                code: "TABLE_DUPLICATE_ID".into(),
                category: "table_standard".into(),
                location: locs[0].clone(),
                related_locations: locs[1..].to_vec(),
                detail: format!(
                    "duplicate declaration ({}) also at: {}",
                    labels[&key],
                    locs[1..].join(", ")
                ),
                remediation: "Consolidate shared declarations into `config/` or assign distinct id=<module.name>; check `appsdk catalog search`.".into(),
            });
        }
    }
}
