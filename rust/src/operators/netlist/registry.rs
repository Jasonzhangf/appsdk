use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn normalize_chip_registry(rows: Option<&Vec<Value>>) -> Vec<Value> {
    let Some(rows) = rows else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|r| {
            let cid = r.get("ChipId").or_else(|| r.get("chip_id")).and_then(Value::as_str)?.trim();
            if cid.is_empty() {
                return None;
            }
            Some(json!({
                "chip_id": cid,
                "tier": r.get("Tier").or_else(|| r.get("tier")).and_then(Value::as_str).unwrap_or("L1"),
                "cold_policy": r.get("ColdPolicy").or_else(|| r.get("cold_policy")).and_then(Value::as_str).unwrap_or(""),
                "in_port": r.get("InPort").or_else(|| r.get("in_port")).and_then(Value::as_str).unwrap_or(""),
                "out_port": r.get("OutPort").or_else(|| r.get("out_port")).and_then(Value::as_str).unwrap_or(""),
                "effect": r.get("Effect").or_else(|| r.get("effect")).and_then(Value::as_str).unwrap_or("Pure"),
                "owner": r.get("Owner").or_else(|| r.get("owner")).and_then(Value::as_str).unwrap_or(""),
                "sealed_ref": r.get("SealedRef").or_else(|| r.get("sealed_ref")).and_then(Value::as_str).unwrap_or(""),
                "source": r.get("Source").and_then(Value::as_str).unwrap_or(""),
            }))
        })
        .collect()
}

fn collect_registry_errors(
    registry: &[Value],
    circuits: &[Value],
    require_registry: bool,
) -> Vec<Value> {
    if !require_registry {
        return Vec::new();
    }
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
}

fn count_reused_step_fns(circuits: &[Value]) -> usize {
    let mut step_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for c in circuits {
        let Some(chips) = c["chips"].as_array() else {
            continue;
        };
        for sf in chips.iter().filter_map(|ch| ch["step_fn"].as_str()) {
            *step_counts.entry(sf).or_insert(0) += 1;
        }
    }
    step_counts.values().filter(|v| **v >= 2).count()
}

fn count_tiers(registry: &[Value]) -> BTreeMap<&'static str, usize> {
    let mut tier_counts: BTreeMap<&'static str, usize> =
        BTreeMap::from([("L0", 0), ("L1", 0), ("L2", 0)]);
    for r in registry {
        let t = r["tier"].as_str().unwrap_or("L1");
        if let Some(c) = tier_counts.get_mut(t) {
            *c += 1;
        }
    }
    tier_counts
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
    let reuse_errors = if single_chip.is_empty() {
        Vec::new()
    } else {
        vec![json!({
            "kind": "SINGLE_CHIP_CIRCUIT",
            "detail": format!("1-chip wrapper circuits: {}", single_chip.join(", ")),
        })]
    };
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
    if let Some(arr) = ensure_entry(index, file)[field].as_array_mut() {
        arr.push(value);
    }
}

fn index_tables(index: &mut BTreeMap<String, Value>, tables: &Value) {
    let Some(map) = tables.as_object() else {
        return;
    };
    for (kind, rows) in map {
        for r in rows.as_array().into_iter().flatten() {
            if let Some(f) = r["file"].as_str() {
                push_index_field(index, f, "tables", json!(kind));
            }
        }
    }
}

pub(crate) fn build_file_index(
    circuits: &[Value],
    tables: &Value,
    sealed_refs: &[Value],
    pure_files: &[String],
) -> Value {
    let mut index: BTreeMap<String, Value> = BTreeMap::new();
    for c in circuits {
        if let Some(f) = c["file"].as_str() {
            push_index_field(&mut index, f, "circuits", c["id"].clone());
        }
    }
    index_tables(&mut index, tables);
    for s in sealed_refs {
        if let Some(f) = s["file"].as_str() {
            push_index_field(&mut index, f, "wasm_chips", s["chip_id"].clone());
        }
    }
    for f in pure_files {
        ensure_entry(&mut index, f);
    }
    json!(index)
}
