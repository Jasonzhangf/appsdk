// @chip:circuit-pure
//! Circuit port-wiring and cycle validation for `appsdk netlist`.

use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};

fn str_field<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn collect_chip_producers(
    cid: &str,
    entry: &str,
    chips: &[Value],
    errors: &mut Vec<Value>,
) -> (BTreeMap<String, String>, BTreeMap<String, usize>) {
    let mut producers = BTreeMap::from([(entry.to_string(), entry.to_string())]);
    let mut indeg = BTreeMap::new();
    chips.iter().for_each(|ch| {
        let id = str_field(ch, "id").to_string();
        let out_p = str_field(ch, "out_port").to_string();
        indeg.entry(id.clone()).or_insert(0);
        producers.insert(out_p.clone(), id.clone()).into_iter().for_each(|prev| {
            errors.push(json!({"kind": "DUPLICATE_PORT_PRODUCER", "circuit": cid, "detail": format!("port '{out_p}' produced by both '{prev}' and '{id}'") }));
        });
    });
    (producers, indeg)
}

fn wire_chip_inputs(
    cid: &str,
    entry: &str,
    exit: &str,
    chips: &[Value],
    producers: &BTreeMap<String, String>,
    indeg: &mut BTreeMap<String, usize>,
    errors: &mut Vec<Value>,
) -> (BTreeMap<String, Vec<String>>, Vec<Value>) {
    let mut adj: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut wires = Vec::new();
    chips.iter().for_each(|ch| {
        let id = str_field(ch, "id").to_string();
        let in_p = str_field(ch, "in_port").to_string();
        producers.get(&in_p).map_or_else(
            || {
                errors.push(json!({"kind": "UNPRODUCED_PORT", "circuit": cid, "detail": format!("chip '{id}' consumes unproduced port '{in_p}'") }));
            },
            |src| {
                wires.push(json!({"from": src, "to": id, "port": in_p}));
                (src != entry).then(|| {
                    adj.entry(src.clone()).or_default().push(id.clone());
                    *indeg.entry(id.clone()).or_insert(0) += 1;
                });
            },
        );
    });
    producers.get(exit).map_or_else(
        || {
            (!chips.is_empty()).then(|| {
                errors.push(json!({"kind": "UNPRODUCED_EXIT_PORT", "circuit": cid, "detail": format!("circuit '{cid}' exit port '{exit}' has no producer") }));
            });
        },
        |src| wires.push(json!({"from": src, "to": exit, "port": exit})),
    );
    (adj, wires)
}

fn pop_kahn(
    indeg: &mut BTreeMap<String, usize>,
    adj: &BTreeMap<String, Vec<String>>,
    q: &mut VecDeque<String>,
) -> Option<String> {
    let u = q.pop_front()?;
    adj.get(&u).into_iter().flatten().for_each(|v| {
        indeg.get_mut(v).into_iter().for_each(|d| {
            *d -= 1;
            (*d == 0).then(|| q.push_back(v.clone()));
        });
    });
    Some(u)
}

fn topo_sort_chips(
    mut indeg: BTreeMap<String, usize>,
    adj: &BTreeMap<String, Vec<String>>,
) -> Vec<String> {
    let mut q: VecDeque<String> = indeg
        .iter()
        .filter(|(_, d)| **d == 0)
        .map(|(k, _)| k.clone())
        .collect();
    std::iter::from_fn(|| pop_kahn(&mut indeg, adj, &mut q)).collect()
}

pub(crate) fn validate_topology(circuit: &mut Value) -> Vec<Value> {
    let mut errors = Vec::new();
    let cid = str_field(circuit, "id").to_string();
    let entry = str_field(circuit, "entry_port").to_string();
    let exit = str_field(circuit, "exit_port").to_string();
    let chips = circuit
        .get("chips")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let (producers, mut indeg) = collect_chip_producers(&cid, &entry, &chips, &mut errors);
    let (adj, wires) = wire_chip_inputs(
        &cid,
        &entry,
        &exit,
        &chips,
        &producers,
        &mut indeg,
        &mut errors,
    );
    let order = topo_sort_chips(indeg, &adj);
    (order.len() != chips.len()).then(|| {
        errors.push(json!({"kind": "CYCLE_DETECTED", "circuit": cid, "detail": format!("circuit '{cid}' contains a cycle") }));
    });
    circuit["topo_order"] = json!(order);
    circuit["wires"] = json!(wires);
    errors
}
