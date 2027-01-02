// @chip:circuit-pure
//! Pure `@table:*` and `@chip:*` tag scanning and duplicate-ID detection for `verify::reuse_io`.

use super::overlap::extract_table_entries;
use super::table_rules::{check_rust_table_decl, std_finding};
use super::{ParsedChipTag, ParsedTableDecl, ReuseFinding, SourceFile, SourceLang};
use crate::operators::facts::{
    comments::{extract_comments, line_offsets, parse_tag_attrs},
    policy::sha256_short,
};
use crate::operators::table::standard_rust::{
    classify_tag_kind_finding, collect_const_decl_head, parse_rust_structs, table_id_key_and_label,
};
use pipeline_runtime::operators::{logic, mux};
use std::collections::BTreeMap;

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
    mux::gate_opt(!name.is_empty(), name)
}

fn load_rust_structs(file: &SourceFile) -> BTreeMap<String, Vec<(String, String)>> {
    mux::mux2_lazy(
        file.lang == SourceLang::Rust,
        file.text.as_str(),
        parse_rust_structs,
        |_| BTreeMap::new(),
    )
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
    mux::gate_opt(raw_kind.is_empty(), ()).into_iter().for_each(|_| {
        std_findings.push(std_finding(
            format!("TABLE_INVALID_HEADER|{}|{lineno}", file.rel_path),
            "TABLE_INVALID_HEADER",
            loc.to_string(),
            "malformed @table: header with missing table kind".into(),
            "Use one of the 10 canonical @table:<kind> headers from table-spec.md; run `appsdk catalog search <table>` to reuse existing tables.",
        ));
    });
    mux::gate_opt(!raw_kind.is_empty(), ())?;
    let (attrs, header_err) = parse_tag_attrs(&rest[kind_len..]);
    header_err.into_iter().for_each(|err| {
        std_findings.push(std_finding(
            format!("TABLE_INVALID_HEADER|{}|{lineno}|{raw_kind}", file.rel_path),
            "TABLE_INVALID_HEADER",
            loc.to_string(),
            err,
            "Fix @table header attributes to valid key=value tokens (see table-spec.md).",
        ));
    });
    Some((raw_kind, attrs))
}

fn push_kind_finding(
    rel_path: &str,
    lineno: usize,
    loc: &str,
    finding: Option<crate::operators::table::standard_rust::TableRuleFinding>,
    std_findings: &mut Vec<ReuseFinding>,
) {
    finding.into_iter().for_each(|f| {
        let fp_key = format!("{}|{rel_path}|{lineno}|{}", f.code, f.fp_suffix);
        std_findings.push(std_finding(
            fp_key,
            f.code,
            loc.to_string(),
            f.detail,
            &f.remediation,
        ));
    });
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
    let (canon, kind_finding) = classify_tag_kind_finding(&raw_kind);
    push_kind_finding(&file.rel_path, lineno, &loc, kind_finding, std_findings);
    let (decl_buf, eq_global_pos) = collect_const_decl_head(lines, offsets, lineno);
    let entries = eq_global_pos
        .map(|p| extract_table_entries(&file.text, p, file.lang))
        .unwrap_or_default();
    let const_name = mux::mux2_lazy(
        file.lang == SourceLang::Rust,
        (decl_buf, std_findings),
        |(buf, findings)| {
            check_rust_table_decl(
                file,
                &loc,
                canon,
                &buf,
                eq_global_pos,
                rust_structs,
                findings,
            )
        },
        |(buf, _)| parse_ts_const_name(&buf).unwrap_or_default(),
    );
    let attr = |k: &str| attrs.get(k).cloned().unwrap_or_default();
    tables_out.push(ParsedTableDecl {
        raw_kind,
        canonical_kind: canon.map(str::to_string),
        id: attr("id"),
        object: attr("object"),
        module: attr("module"),
        kind_attr: attr("kind"),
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
            .filter(|c| logic::all(&[c.is_line_comment, c.is_line_start]))
            .map(|c| (c.line, c.text))
            .collect();
    comment_lines
        .into_iter()
        .for_each(|(lineno, after_comment)| {
            let after_ws = after_comment.trim_start();
            let chip_tok = after_ws
                .strip_prefix("@chip:")
                .map(|rest| rest.split_whitespace().next().unwrap_or("").trim())
                .filter(|t| !t.is_empty());
            chip_tok.into_iter().for_each(|tok| {
                chips_out.push(ParsedChipTag {
                    chip_id: tok.to_string(),
                    rel_path: file.rel_path.clone(),
                    line: lineno,
                });
            });
            after_ws
                .strip_prefix("@table:")
                .into_iter()
                .for_each(|rest| {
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
                });
        });
}

pub(super) fn check_duplicate_table_ids(
    tables: &[ParsedTableDecl],
    std_findings: &mut Vec<ReuseFinding>,
) {
    let (seen, labels) = tables.iter().fold(
        (
            BTreeMap::<String, Vec<String>>::new(),
            BTreeMap::<String, String>::new(),
        ),
        |(mut seen, mut labels), tbl| {
            let pair = tbl.canonical_kind.as_deref().and_then(|canon| {
                table_id_key_and_label(canon, &tbl.id, &tbl.object, &tbl.module, &tbl.kind_attr)
            });
            pair.into_iter().for_each(|(key, label)| {
                seen.entry(key.clone())
                    .or_default()
                    .push(format!("{}:{}", tbl.rel_path, tbl.line));
                labels.entry(key).or_insert(label);
            });
            (seen, labels)
        },
    );
    seen.into_iter()
        .filter(|(_, locs)| locs.len() > 1)
        .for_each(|(key, locs)| {
            let finding = ReuseFinding {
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
            };
            std_findings.push(finding);
        });
}
