//! Row value parsing helpers for `@table:*` extraction.

use super::extract::{extract_balanced_block, split_top_level};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn unquote(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

fn parse_named_fields(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Some(open) = raw.find('{') else {
        return map;
    };
    let Some(inner) = extract_balanced_block(raw, open, b'{', b'}') else {
        return map;
    };
    for part in split_top_level(&inner, b',') {
        if let Some((k, v)) = part.split_once(':') {
            map.insert(k.trim().to_string(), unquote(v));
        }
    }
    map
}

fn parse_ctor_args(raw: &str) -> Vec<String> {
    let Some(open) = raw.find('(') else {
        return Vec::new();
    };
    let Some(inner) = extract_balanced_block(raw, open, b'(', b')') else {
        return Vec::new();
    };
    split_top_level(&inner, b',')
        .into_iter()
        .map(|s| unquote(&s))
        .collect()
}

struct ParsedRow<'a> {
    fields: BTreeMap<String, String>,
    args: Vec<String>,
    label: &'a str,
    module: &'a str,
    rel: &'a str,
    lineno: usize,
    src: String,
}

impl ParsedRow<'_> {
    fn get(&self, key: &str, idx: usize) -> String {
        self.fields
            .get(key)
            .cloned()
            .or_else(|| self.args.get(idx).cloned())
            .unwrap_or_default()
    }

    fn base_object(&self) -> Value {
        json!({
            "Source": self.src,
            "file": self.rel,
            "line": self.lineno,
            "_module": self.module,
        })
    }
}

fn kind_row_value(kind: &str, row: &ParsedRow<'_>) -> Value {
    let mut obj = row.base_object();
    match kind {
        "objects" => {
            let name = row.get("object", 0);
            obj["Object"] = json!(if !name.is_empty() {
                name
            } else {
                row.get("name", 0)
            });
            obj["IdField"] = json!(row.get("id_field", 1));
            obj["AuthorityStore"] = json!(row.get("authority_store", 2));
            obj["Owner"] = json!(row.get("owner", 4));
            obj["Stateful"] = json!(row.get("stateful", 5));
        }
        "chips" => {
            let chip_id = row.get("chip_id", 0);
            obj["ChipId"] = json!(chip_id);
            obj["chip_id"] = json!(chip_id);
            obj["Tier"] = json!(row.get("tier", 1));
            obj["ColdPolicy"] = json!(row.get("cold_policy", 2));
            obj["InPort"] = json!(row.get("in_port", 3));
            obj["OutPort"] = json!(row.get("out_port", 4));
            obj["Effect"] = json!(row.get("effect", 5));
            obj["Owner"] = json!(row.get("owner", 6));
            obj["SealedRef"] = json!(row.get("sealed_ref", 7));
        }
        "transitions" => {
            obj["Object"] = json!(row.label);
            obj["From"] = json!(row.get("from", 0));
            obj["Op"] = json!(row.get("op", 1));
            obj["Guard"] = json!(row.get("guard", 2));
            obj["To"] = json!(row.get("to", 3));
            obj["Emit"] = json!(row.get("emit", 4));
        }
        "permissions" => {
            obj["Actor"] = json!(row.get("actor", 0));
            obj["Channel"] = json!(row.get("channel", 1));
            obj["Target"] = json!(row.get("target", 2));
            obj["Effect"] = json!(row.get("effect", 3));
            obj["Guard"] = json!(row.get("guard", 4));
        }
        _ => {
            obj["name"] = json!(row.label);
            obj["Object"] = json!(row.label);
        }
    }
    obj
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
    let args = if fields.is_empty() {
        parse_ctor_args(raw)
    } else {
        Vec::new()
    };
    let row = ParsedRow {
        fields,
        args,
        label,
        module,
        rel,
        lineno,
        src: format!("{rel}:{lineno}"),
    };
    kind_row_value(kind, &row)
}
