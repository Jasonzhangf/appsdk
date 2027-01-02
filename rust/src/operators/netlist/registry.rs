// @chip:circuit-pure
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

// @table:config id=netlist.chip_registry_fields object=ChipRegistry module=netlist
const CHIP_FIELDS: &[(&str, &str, &str, &str)] = &[
    ("tier", "Tier", "tier", "L1"),
    ("cold_policy", "ColdPolicy", "cold_policy", ""),
    ("in_port", "InPort", "in_port", ""),
    ("out_port", "OutPort", "out_port", ""),
    ("effect", "Effect", "effect", "Pure"),
    ("owner", "Owner", "owner", ""),
    ("sealed_ref", "SealedRef", "sealed_ref", ""),
];

fn normalize_chip_row(r: &Value) -> Option<Value> {
    let cid = r
        .get("ChipId")
        .or_else(|| r.get("chip_id"))
        .and_then(Value::as_str)?
        .trim();
    (!cid.is_empty()).then(|| {
        let mut out = Map::new();
        out.insert("chip_id".to_string(), json!(cid));
        CHIP_FIELDS.iter().for_each(|&(out_k, pascal, snake, def)| {
            let v = r
                .get(pascal)
                .or_else(|| r.get(snake))
                .and_then(Value::as_str)
                .unwrap_or(def);
            out.insert(out_k.to_string(), json!(v));
        });
        let source = r.get("Source").and_then(Value::as_str).unwrap_or("");
        out.insert("source".to_string(), json!(source));
        Value::Object(out)
    })
}

pub(crate) fn normalize_chip_registry(rows: Option<&Vec<Value>>) -> Vec<Value> {
    rows.into_iter()
        .flatten()
        .filter_map(normalize_chip_row)
        .collect()
}

fn collect_registry_errors(
    registry: &[Value],
    circuits: &[Value],
    require_registry: bool,
) -> Vec<Value> {
    require_registry
        .then(|| {
            let registered_ids: BTreeSet<&str> = registry
                .iter()
                .filter_map(|r| r["chip_id"].as_str())
                .collect();
            circuits
                .iter()
                .filter_map(|c| c["id"].as_str())
                .filter(|cid| !registered_ids.contains(cid))
                .map(|cid| {
                    json!({
                        "kind": "UNREGISTERED_CIRCUIT",
                        "circuit": cid,
                        "detail": format!("circuit '{cid}' is not registered in @table:chips"),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn count_reused_step_fns(circuits: &[Value]) -> usize {
    circuits
        .iter()
        .flat_map(|c| c["chips"].as_array().into_iter().flatten())
        .filter_map(|ch| ch["step_fn"].as_str())
        .fold(BTreeMap::<&str, usize>::new(), |mut acc, sf| {
            *acc.entry(sf).or_insert(0) += 1;
            acc
        })
        .values()
        .filter(|v| **v >= 2)
        .count()
}

fn count_tiers(registry: &[Value]) -> BTreeMap<&'static str, usize> {
    registry.iter().fold(
        BTreeMap::from([("L0", 0), ("L1", 0), ("L2", 0)]),
        |mut acc, r| {
            let t = r["tier"].as_str().unwrap_or("L1");
            acc.get_mut(t).into_iter().for_each(|c| *c += 1);
            acc
        },
    )
}

pub(crate) fn compute_registry_and_reuse(
    registry: &[Value],
    circuits: &[Value],
    require_registry: bool,
) -> (Vec<Value>, Vec<Value>, Value) {
    let reg_errors = collect_registry_errors(registry, circuits, require_registry);
    let single_chip: Vec<String> = circuits
        .iter()
        .filter(|c| c["chips"].as_array().map_or(0, Vec::len) == 1)
        .filter_map(|c| c["id"].as_str().map(str::to_string))
        .collect();
    let reuse_errors = (!single_chip.is_empty())
        .then(|| {
            vec![json!({
                "kind": "SINGLE_CHIP_CIRCUIT",
                "detail": format!("1-chip wrapper circuits: {}", single_chip.join(", ")),
            })]
        })
        .unwrap_or_default();
    let metrics = json!({
        "registered_chips": registry.len(),
        "tier_counts": count_tiers(registry),
        "reused_step_fns": count_reused_step_fns(circuits),
        "single_chip_circuits": single_chip,
        "empty_cold_circuits": circuits.iter().filter(|c| c["cold_input"].as_str() == Some("()")).count(),
    });
    (reg_errors, reuse_errors, metrics)
}

fn ensure_entry<'a>(map: &'a mut BTreeMap<String, Value>, file: &str) -> &'a mut Value {
    map.entry(file.to_string())
        .or_insert_with(|| json!({"circuits": [], "tables": [], "wasm_chips": []}))
}

fn push_index_field(index: &mut BTreeMap<String, Value>, file: &str, field: &str, value: Value) {
    let _ = ensure_entry(index, file)[field]
        .as_array_mut()
        .map(|arr| arr.push(value));
}

pub(crate) fn build_file_index(
    circuits: &[Value],
    tables: &Value,
    sealed_refs: &[Value],
    pure_files: &[String],
) -> Value {
    let mut index: BTreeMap<String, Value> = BTreeMap::new();
    [
        ("circuits", circuits, "id"),
        ("wasm_chips", sealed_refs, "chip_id"),
    ]
    .into_iter()
    .for_each(|(bucket, items, key)| {
        items.iter().for_each(|item| {
            item["file"]
                .as_str()
                .into_iter()
                .for_each(|f| push_index_field(&mut index, f, bucket, item[key].clone()));
        });
    });
    tables
        .as_object()
        .into_iter()
        .flatten()
        .for_each(|(kind, rows)| {
            rows.as_array().into_iter().flatten().for_each(|r| {
                r["file"]
                    .as_str()
                    .into_iter()
                    .for_each(|f| push_index_field(&mut index, f, "tables", json!(kind)));
            });
        });
    pure_files.iter().for_each(|f| {
        ensure_entry(&mut index, f);
    });
    json!(index)
}
