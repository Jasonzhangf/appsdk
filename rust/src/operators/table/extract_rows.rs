// @chip:circuit-pure
//! Table-driven row value parsing helpers for `@table:*` extraction.

use super::extract::{extract_balanced_block, split_top_level};
use crate::operators::facts::policy::unquote_atom;
use pipeline_runtime::operators::{lut, mux};
use serde_json::{json, Value};
use std::collections::BTreeMap;

// (output_key, named_key, positional_idx)
type FieldSpec = (&'static str, &'static str, usize);

// @table:protocols id=table.extract_row_fields object=TableRow module=table
const KIND_ROW_FIELDS: &[(&str, &[FieldSpec])] = &[
    (
        "objects",
        &[
            ("IdField", "id_field", 1),
            ("AuthorityStore", "authority_store", 2),
            ("Owner", "owner", 4),
            ("Stateful", "stateful", 5),
        ],
    ),
    (
        "chips",
        &[
            ("ChipId", "chip_id", 0),
            ("chip_id", "chip_id", 0),
            ("Tier", "tier", 1),
            ("ColdPolicy", "cold_policy", 2),
            ("InPort", "in_port", 3),
            ("OutPort", "out_port", 4),
            ("Effect", "effect", 5),
            ("Owner", "owner", 6),
            ("SealedRef", "sealed_ref", 7),
        ],
    ),
    (
        "transitions",
        &[
            ("From", "from", 0),
            ("Op", "op", 1),
            ("Guard", "guard", 2),
            ("To", "to", 3),
            ("Emit", "emit", 4),
        ],
    ),
    (
        "permissions",
        &[
            ("Actor", "actor", 0),
            ("Channel", "channel", 1),
            ("Target", "target", 2),
            ("Effect", "effect", 3),
            ("Guard", "guard", 4),
        ],
    ),
];

// @table:protocols id=table.extract_row_label_keys object=TableRow module=table
const KIND_LABEL_KEYS: &[(&str, &[&str])] = &[("transitions", &["Object"])];

const DEFAULT_LABEL_KEYS: &[&str] = &["name", "Object"];

fn parse_named_fields(raw: &str) -> BTreeMap<String, String> {
    raw.find('{')
        .and_then(|open| extract_balanced_block(raw, open, b'{', b'}'))
        .map(|inner| {
            split_top_level(&inner, b',')
                .into_iter()
                .filter_map(|part| {
                    part.split_once(':')
                        .map(|(k, v)| (k.trim().to_string(), unquote_atom(v).to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_ctor_args(raw: &str) -> Vec<String> {
    raw.find('(')
        .and_then(|open| extract_balanced_block(raw, open, b'(', b')'))
        .map(|inner| {
            split_top_level(&inner, b',')
                .into_iter()
                .map(|s| unquote_atom(&s).to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn row_get(fields: &BTreeMap<String, String>, args: &[String], key: &str, idx: usize) -> String {
    fields
        .get(key)
        .cloned()
        .or_else(|| args.get(idx).cloned())
        .unwrap_or_default()
}

fn apply_row_fields(
    kind: &str,
    label: &str,
    fields: &BTreeMap<String, String>,
    args: &[String],
    obj: &mut Value,
) {
    let specs = lut::lookup_value(KIND_ROW_FIELDS, &kind).ok().flatten();
    let pairs: Vec<(&'static str, Value)> = mux::mux_opt_lazy(
        specs,
        |rows| {
            rows.iter()
                .map(|(ok, nk, idx)| (*ok, json!(row_get(fields, args, nk, *idx))))
                .collect()
        },
        || {
            DEFAULT_LABEL_KEYS
                .iter()
                .map(|k| (*k, json!(label)))
                .collect()
        },
    );
    pairs.into_iter().for_each(|(k, v)| obj[k] = v);
    lut::lookup_value(KIND_LABEL_KEYS, &kind)
        .ok()
        .flatten()
        .into_iter()
        .flatten()
        .for_each(|k| obj[*k] = json!(label));
}

pub(super) fn build_row_value(
    kind: &str,
    raw: &str,
    label: &str,
    module: &str,
    rel: &str,
    lineno: usize,
) -> Value {
    let fields = parse_named_fields(raw);
    let args = mux::mux2_lazy(fields.is_empty(), raw, parse_ctor_args, |_| Vec::new());
    let mut obj = json!({
        "Source": format!("{rel}:{lineno}"),
        "file": rel,
        "line": lineno,
        "_module": module,
    });
    apply_row_fields(kind, label, &fields, &args, &mut obj);
    mux::gate_opt(kind == "objects", ())
        .into_iter()
        .for_each(|_| {
            let name = row_get(&fields, &args, "object", 0);
            let fallback = row_get(&fields, &args, "name", 0);
            obj["Object"] = json!(mux::mux2_owned(name.is_empty(), fallback, name));
        });
    obj
}
