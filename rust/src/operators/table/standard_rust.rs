// @chip:circuit-pure
//! Pure Rust `@table:*` declaration parsing and standard-rule classification shared by
//! `table check-standard` and `verify::reuse_io`.

use super::policy::{
    has_fsm_row_suffix, is_fsm_row_type, is_standard_row_type, CANONICAL_KINDS, SCALAR_KEY_TYPES,
    TAG_KIND_ALIASES,
};
use crate::operators::facts::{
    comments::line_offsets,
    model::SourceLang,
    policy::any_rule_matches,
    rust_ast::extract_rust_structs,
    tokenize::{extract_balanced, split_top_level_commas, strip_comments_preserving_strings},
};
use pipeline_runtime::operators::{logic, lut, mux};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) struct TableRuleFinding {
    pub code: &'static str,
    pub fp_suffix: String,
    pub detail: String,
    pub remediation: String,
}

pub(crate) fn parse_rust_structs(text: &str) -> BTreeMap<String, Vec<(String, String)>> {
    extract_rust_structs(text)
        .unwrap_or_default()
        .into_iter()
        .map(|s| (s.name, s.fields))
        .collect()
}

pub(crate) fn is_scalar_key_type(ty: &str) -> bool {
    let t = ty.trim();
    logic::any(&[
        t.starts_with('&') && t.ends_with("str"),
        SCALAR_KEY_TYPES.contains(&t),
        t.starts_with(|c: char| c.is_ascii_uppercase())
            && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
    ])
}

pub(crate) fn strip_ref_lifetime(raw: &str) -> Option<&str> {
    let rest = raw.trim().strip_prefix('&')?.trim_start();
    mux::mux2_lazy(
        rest.starts_with('\''),
        rest,
        |r| {
            r.split_once(char::is_whitespace)
                .map(|(_, after)| after.trim())
        },
        Some,
    )
}

pub(crate) fn is_plain_str_slice_elem(elem_ty: &str) -> bool {
    let compact: String = elem_ty.chars().filter(|c| !c.is_whitespace()).collect();
    logic::any(&[
        strip_ref_lifetime(elem_ty) == Some("str"),
        compact == "&str",
        compact == "&'staticstr",
    ])
}

pub(crate) fn collect_const_decl_head(
    lines: &[&str],
    offsets: &[usize],
    start_idx: usize,
) -> (String, Option<usize>) {
    let mut decl_buf = String::new();
    let eq_pos = lines
        .iter()
        .enumerate()
        .skip(start_idx)
        .take(12)
        .filter(|(_, ln)| {
            let s = ln.trim();
            logic::none(&[s.is_empty(), s.starts_with("//"), s.starts_with("#[")])
        })
        .find_map(|(i, ln)| {
            decl_buf.push_str(mux::mux2(decl_buf.is_empty(), "", " "));
            decl_buf.push_str(ln.trim());
            ln.find('=').map(|off| offsets[i] + off)
        });
    (decl_buf, eq_pos)
}

pub(crate) fn parse_rust_const_decl(decl_head: &str) -> Option<(String, String)> {
    let trimmed = decl_head.trim();
    let after_vis = trimmed
        .strip_prefix("pub")
        .map(|after_pub| {
            let r = after_pub.trim_start();
            r.strip_prefix('(')
                .and_then(|_| r.find(')').map(|end| r[end + 1..].trim_start()))
                .unwrap_or(r)
        })
        .unwrap_or(trimmed);
    let rest = after_vis
        .strip_prefix("const ")
        .or_else(|| after_vis.strip_prefix("static "))?
        .trim_start();
    let (name, after_name) = rest.split_once(':')?;
    let name = name.trim();
    let valid_name =
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    mux::gate_opt(valid_name, ())?;
    let (ty, _) = after_name.split_once('=')?;
    let inner = strip_ref_lifetime(ty)?
        .strip_prefix('[')?
        .strip_suffix(']')?
        .trim();
    Some((name.to_string(), inner.to_string()))
}

pub(crate) fn parse_const_slice_elem(text: &str, tag_end: usize) -> Option<(String, usize)> {
    let slice = &text[tag_end..text.len().min(tag_end + 1200)];
    let lines: Vec<&str> = slice.lines().collect();
    let offsets: Vec<usize> = line_offsets(slice)
        .into_iter()
        .map(|o| tag_end + o)
        .collect();
    let (decl_buf, eq_pos) = collect_const_decl_head(&lines, &offsets, 0);
    let (_, elem) = parse_rust_const_decl(&decl_buf)?;
    Some((elem, eq_pos?))
}

pub(crate) fn is_all_true_tuples_in_body(body: &str, lang: SourceLang) -> bool {
    let cleaned = strip_comments_preserving_strings(body, lang);
    let items = split_top_level_commas(&cleaned, lang);
    !items.is_empty()
        && items.into_iter().all(|item| {
            item.trim()
                .strip_prefix('(')
                .and_then(|s| s.strip_suffix(')'))
                .is_some_and(|inner| {
                    let parts = split_top_level_commas(inner, lang);
                    parts.len() == 2 && parts[1].trim() == "true"
                })
        })
}

pub(crate) fn is_all_true_tuple_elem(elem_ty: &str, lang: SourceLang) -> Option<String> {
    let inner = elem_ty.strip_prefix('(')?.strip_suffix(')')?;
    let parts = split_top_level_commas(inner, lang);
    let key_ty = parts.first()?.trim();
    let valid = logic::all(&[
        parts.len() == 2,
        parts.get(1).is_some_and(|p| p.trim() == "bool"),
        !key_ty.starts_with(['(', '&']),
    ]);
    mux::gate_opt(valid, key_ty.to_string())
}

pub(super) fn is_all_true_whitelist(text: &str, eq_pos: usize, elem_ty: &str) -> Option<String> {
    let key_ty = is_all_true_tuple_elem(elem_ty, SourceLang::Rust)?;
    let open = eq_pos + 1 + text[eq_pos + 1..].find('[')?;
    let (block, _) = extract_balanced(text, open, b'[', b']', SourceLang::Rust)?;
    mux::gate_opt(is_all_true_tuples_in_body(&block, SourceLang::Rust), key_ty)
}

pub(crate) fn classify_tag_kind_finding(
    raw_kind: &str,
) -> (Option<&'static str>, Option<TableRuleFinding>) {
    let direct = table_engine::find_rule(CANONICAL_KINDS, |k| *k == raw_kind)
        .ok()
        .flatten()
        .copied();
    let alias_target = mux::gate_opt(direct.is_none(), ()).and_then(|_| {
        lut::lookup_value(TAG_KIND_ALIASES, &raw_kind)
            .ok()
            .flatten()
    });
    let canon = direct.or(alias_target);
    let finding = mux::mux_opt_lazy(
        alias_target,
        |target| {
            Some(TableRuleFinding {
                code: "TABLE_ALIAS_DEPRECATED",
                fp_suffix: raw_kind.to_string(),
                detail: format!("@table:{raw_kind} is deprecated; use @table:{target}"),
                remediation: format!(
                    "Replace @table:{raw_kind} with @table:{target}; run `appsdk catalog search {target}` to check existing tables."
                ),
            })
        },
        || {
            mux::gate_opt(
                canon.is_none(),
                TableRuleFinding {
                    code: "TABLE_UNKNOWN_KIND",
                    fp_suffix: raw_kind.to_string(),
                    detail: format!(
                        "unknown @table:{raw_kind}; allowed: {}",
                        CANONICAL_KINDS.join(", ")
                    ),
                    remediation: "Reclassify under one of the 10 canonical @table:* kinds or remove @table:* if it is a plain constant.".into(),
                },
            )
        },
    );
    (canon, finding)
}

pub(crate) fn table_id_key_and_label(
    canon: &str,
    id: &str,
    object: &str,
    module: &str,
    kind_attr: &str,
) -> Option<(String, String)> {
    let explicit = mux::gate_opt(!id.is_empty(), (format!("id:{id}"), format!("id={id}")));
    let kind_suffix = mux::mux2_owned(
        kind_attr.is_empty(),
        String::new(),
        format!(" kind={kind_attr}"),
    );
    let legacy = mux::gate_opt(
        !object.is_empty(),
        (
            format!("legacy:{canon}:{object}:{module}:{kind_attr}"),
            format!("kind={canon} object={object} module={module}{kind_suffix}"),
        ),
    );
    explicit.or(legacy)
}

fn is_bespoke_fsm_struct(elem_base: &str, fields: &[(String, String)]) -> bool {
    let names: BTreeSet<&str> = fields.iter().map(|(n, _)| n.as_str()).collect();
    logic::any(&[
        names.contains("allowed_states") && names.contains("op"),
        names.contains("states") && names.contains("op") && names.contains("action"),
        has_fsm_row_suffix(elem_base),
    ])
}

fn is_kv_wrapper_struct(fields: &[(String, String)]) -> bool {
    logic::all(&[
        fields.len() == 2,
        fields.first().is_some_and(|(_, t0)| is_scalar_key_type(t0)),
        fields.get(1).is_some_and(|(_, t1)| {
            logic::none(&[
                t1.contains("[Option<bool>;"),
                t1.starts_with("&["),
                t1.starts_with("&'static ["),
            ])
        }),
    ])
}

fn mk_finding(
    code: &'static str,
    fp_suffix: String,
    detail: String,
    remediation: &'static str,
) -> TableRuleFinding {
    TableRuleFinding {
        code,
        fp_suffix,
        detail,
        remediation: remediation.into(),
    }
}

fn eval_struct_wrapper(
    elem_base: &str,
    fp: &str,
    fields: &[(String, String)],
) -> Option<TableRuleFinding> {
    let single = mux::gate_opt(fields.len() == 1, ())
        .and_then(|_| fields.first())
        .map(|(f0, t0)| {
            mk_finding(
                "TABLE_SINGLE_FIELD_WRAPPER",
                fp.to_string(),
                format!("struct `{elem_base}` wraps a single field `{f0}: {t0}`; use plain `const &[{t0}]`"),
                "Delete the 1-field wrapper struct and use a plain slice (see table-spec.md).",
            )
        });
    let kv = mux::gate_opt(is_kv_wrapper_struct(fields), ()).map(|_| {
        let ((n0, t0), (n1, t1)) = (&fields[0], &fields[1]);
        mk_finding(
            "TABLE_KV_WRAPPER_STRUCT",
            fp.to_string(),
            format!("2-field KV wrapper `{elem_base} {{ {n0}, {n1} }}`; use `&[({t0}, {t1})]` or AliasRow/PrefixRouteRow"),
            "Replace 2-field KV wrapper struct with a tuple slice `&[(K, V)]` or AliasRow/PrefixRouteRow.",
        )
    });
    single.or(kv)
}

fn eval_decision_struct(
    elem_base: &str,
    fp: &str,
    fields: &[(String, String)],
) -> Option<TableRuleFinding> {
    let has_flag = any_rule_matches(fields, |(_, t)| t.contains("[Option<bool>;"));
    let flag_row = mux::gate_opt(has_flag, ()).map(|_| {
        mk_finding(
            "TABLE_BESPOKE_FLAG_ROW",
            fp.to_string(),
            format!("struct `{elem_base}` duplicates `FlagRow<O, N>`; reuse `pipeline_runtime::operators::flag_lut::FlagRow`"),
            "Replace custom flag row struct with `pipeline_runtime::operators::flag_lut::FlagRow<O, N>` (run `appsdk catalog search FlagRow`).",
        )
    });
    let fsm_row = mux::gate_opt(is_bespoke_fsm_struct(elem_base, fields), ()).map(|_| {
        mk_finding(
            "TABLE_BESPOKE_FSM_ROW",
            fp.to_string(),
            format!("struct `{elem_base}` under @table:decisions looks like FSM/enabled_ops; move to @table:transitions and reuse TransitionRow/EnabledOpRow/TransitionRule"),
            "Move to @table:transitions and reuse standard FSM row types (run `appsdk catalog search Transition`).",
        )
    });
    flag_row.or(fsm_row)
}

fn eval_struct_finding(
    canonical_kind: &str,
    elem_base: &str,
    const_name: &str,
    fields: &[(String, String)],
) -> Option<TableRuleFinding> {
    let fp = mux::mux2_owned(
        const_name.is_empty(),
        elem_base.to_string(),
        format!("{elem_base}|{const_name}"),
    );
    let decision = mux::gate_opt(canonical_kind == "decisions", ())
        .and_then(|_| eval_decision_struct(elem_base, &fp, fields));
    let single = mux::gate_opt(fields.len() == 1, ())
        .and_then(|_| eval_struct_wrapper(elem_base, &fp, fields));
    single
        .or(decision)
        .or_else(|| eval_struct_wrapper(elem_base, &fp, fields))
}

fn eval_decision_list_finding(
    const_name: &str,
    elem_ty: &str,
    all_true_key: Option<&str>,
) -> Option<TableRuleFinding> {
    let plain_str = mux::gate_opt(is_plain_str_slice_elem(elem_ty), ()).map(|_| {
        mk_finding(
            "TABLE_MISCLASSIFIED_CONSTANT_LIST",
            const_name.to_string(),
            format!("@table:decisions annotates plain string slice `&[{elem_ty}]`; drop @table:*"),
            "Remove @table:decisions from plain constant lists; check `appsdk catalog search` before creating new lists.",
        )
    });
    let whitelist = all_true_key.map(|key_ty| {
        mk_finding(
            "TABLE_MISCLASSIFIED_CONSTANT_LIST",
            const_name.to_string(),
            format!("@table:decisions annotates all-`true` whitelist `&[{elem_ty}]`; use plain `const &[{key_ty}]`"),
            "Use a plain `const &[T]` slice without @table:decisions and `lut::contains_key` if lookup is needed.",
        )
    });
    plain_str.or(whitelist)
}

pub(crate) fn eval_rust_table_findings(
    canonical_kind: &str,
    const_name: &str,
    elem_ty: &str,
    all_true_key: Option<&str>,
    rust_structs: &BTreeMap<String, Vec<(String, String)>>,
) -> Vec<TableRuleFinding> {
    let is_decisions = canonical_kind == "decisions";
    let elem_base = elem_ty.split(['<', '(', ' ']).next().unwrap_or("").trim();
    let list_finding = mux::gate_opt(is_decisions, ())
        .and_then(|_| eval_decision_list_finding(const_name, elem_ty, all_true_key));
    let row_finding = mux::mux2_lazy(
        is_standard_row_type(elem_base),
        (
            is_decisions && is_fsm_row_type(elem_base),
            elem_base,
            const_name,
        ),
        |(bad, eb, cn)| {
            mux::gate_opt(bad, ()).map(|_| {
                mk_finding(
                    "TABLE_BESPOKE_FSM_ROW",
                    cn.to_string(),
                    format!("`{eb}` belongs under @table:transitions, not @table:decisions"),
                    "Move FSM row declarations under @table:transitions (see table-spec.md).",
                )
            })
        },
        |(_, eb, cn)| {
            rust_structs
                .get(eb)
                .and_then(|fields| eval_struct_finding(canonical_kind, eb, cn, fields))
        },
    );
    [list_finding, row_finding].into_iter().flatten().collect()
}
