use serde_json::Value;
use std::collections::BTreeSet;

fn safe_node_id(prefix: &str, raw: &str) -> String {
    let slug: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let full = format!("{prefix}_{slug}");
    full.chars().take(64).collect()
}

fn qlabel(text: &str) -> String {
    text.replace('"', "'").replace('\n', " ").trim().to_string()
}

const ERROR_SECTIONS: &[(&str, &str)] = &[
    ("## Zero-Branch Errors", "zero_branch_errors"),
    ("## Shell Complexity Errors", "shell_complexity_errors"),
    ("## Sealed Ontology Errors", "sealed_ontology_errors"),
    ("## Banned Reimpl Errors", "banned_reimpl_errors"),
    ("## Placeholder & Mock Errors", "placeholder_errors"),
    ("## Registry Errors", "registry_errors"),
    ("## Reuse Errors", "reuse_errors"),
    ("## Topology Errors", "topology_errors"),
];

fn format_circuit_row(c: &Value) -> String {
    let cid = c["id"].as_str().unwrap_or("");
    let cold = c["cold_input"].as_str().unwrap_or("()");
    let entry = c["entry_port"].as_str().unwrap_or("");
    let exit = c["exit_port"].as_str().unwrap_or("");
    let mut chain_parts = vec![entry.to_string()];
    let mut effects = BTreeSet::new();
    for ch in c
        .get("chips")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        chain_parts.push(format!(
            "`{}`({})",
            ch["id"].as_str().unwrap_or(""),
            ch["out_port"].as_str().unwrap_or("")
        ));
        if let Some(ef) = ch["effect"].as_str() {
            effects.insert(ef.to_string());
        }
    }
    if !exit.is_empty() && !chain_parts.last().is_some_and(|l| l.contains(exit)) {
        chain_parts.push(exit.to_string());
    }
    let ef_str = if effects.is_empty() {
        "-".to_string()
    } else {
        effects.into_iter().collect::<Vec<_>>().join(", ")
    };
    let src = format!("{}:{}", c["file"].as_str().unwrap_or(""), c["line"]);
    format!(
        "| `{cid}` | - | `{cold}` | {} | {ef_str} | - | `{src}` |",
        chain_parts.join(" -> ")
    )
}

fn append_error_sections(netlist: &Value, lines: &mut Vec<String>) {
    for &(heading, key) in ERROR_SECTIONS {
        let Some(errs) = netlist
            .get(key)
            .and_then(Value::as_array)
            .filter(|e| !e.is_empty())
        else {
            continue;
        };
        lines.extend([String::new(), heading.to_string(), String::new()]);
        for err in errs {
            lines.push(format!(
                "- `{}`: {}",
                err["kind"].as_str().unwrap_or("ERROR"),
                err["detail"].as_str().unwrap_or("")
            ));
        }
    }
}

pub(crate) fn format_schematic_table(netlist: &Value) -> String {
    let s = &netlist["summary"];
    let mut lines = vec![
        "# Schematic Circuit Netlist".to_string(),
        String::new(),
        format!(
            "- Repo: `{}`  |  Circuits: {}  |  Chips: {}  |  Objects: {}  |  Transitions: {}  |  Permissions: {}  |  Sealed refs: {}  |  Topology errors: {}",
            netlist["repo_root"].as_str().unwrap_or(""),
            s["circuits"], s["chips"], s["objects"], s["transitions"], s["permissions"], s["sealed_refs"], s["topology_errors"],
        ),
        String::new(),
        "## Circuit Schematic Table".to_string(),
        String::new(),
        "| Circuit ID | Object / Table | Cold Input | Entry -> Wire Chain -> Exit | Effects | Sealed WASM | Source |".to_string(),
        "|---|---|---|---|---|---|---|".to_string(),
    ];
    for c in netlist
        .get("circuits")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        lines.push(format_circuit_row(c));
    }
    lines.extend([
        String::new(),
        "## Registry & Reuse Metrics".to_string(),
        String::new(),
        format!(
            "- Registered chips: {}  |  Circuit-pure files: {}  |  Zero-branch errors: {}  |  Shell complexity errors: {}  |  Sealed ontology errors: {}  |  Banned reimpl errors: {}  |  Placeholder errors: {}",
            s["registered_chips"], s["circuit_pure_files"], s["zero_branch_errors"], s["shell_complexity_errors"], s["sealed_ontology_errors"], s["banned_reimpl_errors"], s["placeholder_errors"],
        ),
    ]);
    append_error_sections(netlist, &mut lines);
    lines.join("\n") + "\n"
}

pub(crate) fn render_views(
    netlist: &Value,
    view: &str,
    obj_filter: Option<&str>,
    circuit_filter: Option<&str>,
) -> String {
    let mut sections = Vec::new();
    if matches!(view, "fsm" | "all") {
        sections.push(format!(
            "## Global State Transition Graph (FSM)\n\n{}",
            render_fsm_view(netlist, obj_filter)
        ));
    }
    if matches!(view, "execution" | "all") {
        sections.push(format!(
            "## Execution Netlist Graph\n\n{}",
            render_execution_view(netlist, circuit_filter)
        ));
    }
    if matches!(view, "flow" | "all") {
        sections.push(format!(
            "## Global Business Flow Graph\n\n{}",
            render_circuit_view(netlist, false)
        ));
    }
    if matches!(view, "permissions" | "all") {
        sections.push(format!(
            "## Global Permission & Trust Boundary Graph\n\n{}",
            render_circuit_view(netlist, true)
        ));
    }
    sections.join("\n")
}

fn render_fsm_view(netlist: &Value, obj_filter: Option<&str>) -> String {
    let mut lines = vec!["```mermaid".to_string(), "stateDiagram-v2".to_string()];
    let mut emitted = 0usize;
    if let Some(rows) = netlist
        .pointer("/tables/transitions")
        .and_then(Value::as_array)
    {
        for r in rows {
            let obj = r["Object"]
                .as_str()
                .or(r["name"].as_str())
                .unwrap_or("StateMachine");
            if obj_filter
                .is_some_and(|f| !obj.to_ascii_lowercase().contains(&f.to_ascii_lowercase()))
            {
                continue;
            }
            let fr = r["From"].as_str().unwrap_or("");
            let to = r["To"].as_str().unwrap_or("");
            let op = r["Op"].as_str().unwrap_or("step");
            if !fr.is_empty() && !to.is_empty() {
                let p = safe_node_id("M", obj);
                lines.push(format!(
                    "    {p}_{} --> {p}_{}: \"{}\"",
                    safe_node_id("S", fr),
                    safe_node_id("S", to),
                    qlabel(&format!("{obj}.{op}"))
                ));
                emitted += 1;
            }
        }
    }
    if emitted == 0 {
        lines.push("    state \"No @table:transitions found\" as EMPTY".to_string());
    }
    lines.push("```".to_string());
    lines.join("\n") + "\n"
}

fn render_execution_view(netlist: &Value, circuit_filter: Option<&str>) -> String {
    let mut lines = vec!["```mermaid".to_string(), "flowchart LR".to_string()];
    let mut shown = 0usize;
    if let Some(circuits) = netlist.get("circuits").and_then(Value::as_array) {
        for c in circuits {
            let cid = c["id"].as_str().unwrap_or("");
            if circuit_filter.is_some_and(|f| f != cid) {
                continue;
            }
            shown += 1;
            let sub_id = safe_node_id("CIRC", cid);
            lines.push(format!("    subgraph {sub_id}[\"{}\"]", qlabel(cid)));
            if let Some(chips) = c.get("chips").and_then(Value::as_array) {
                for ch in chips {
                    let ch_id = ch["id"].as_str().unwrap_or("");
                    let ef = ch["effect"].as_str().unwrap_or("");
                    lines.push(format!(
                        "        {}[\"{}\"]",
                        safe_node_id(&sub_id, ch_id),
                        qlabel(&format!("{ch_id} [{ef}]"))
                    ));
                }
            }
            lines.push("    end".to_string());
        }
    }
    if shown == 0 {
        lines.push("    EMPTY[\"No matching circuits found\"]".to_string());
    }
    lines.push("```".to_string());
    lines.join("\n") + "\n"
}

fn push_rendered_rows(
    arr: Option<&Vec<Value>>,
    lines: &mut Vec<String>,
    render_row: fn(&Value) -> String,
) -> bool {
    let mut emitted = false;
    for row in arr.into_iter().flatten() {
        lines.push(render_row(row));
        emitted = true;
    }
    emitted
}

fn render_permission_row(p: &Value) -> String {
    let actor = p["Actor"].as_str().unwrap_or("Actor");
    let target = p["Target"].as_str().unwrap_or("Target");
    format!(
        "    {}([\"{}\"]) --> {}[(\"{}\")]",
        safe_node_id("ACT", actor),
        qlabel(actor),
        safe_node_id("TGT", target),
        qlabel(target)
    )
}

fn render_object_row(o: &Value) -> String {
    let name = o["Object"]
        .as_str()
        .or(o["name"].as_str())
        .unwrap_or("Object");
    format!("    {}[(\"{}\")]", safe_node_id("OBJ", name), qlabel(name))
}

fn render_circuit_row(c: &Value) -> String {
    let cid = c["id"].as_str().unwrap_or("");
    format!(
        "    {}[\"Circuit: {}\"]",
        safe_node_id("FLOW_C", cid),
        qlabel(cid)
    )
}

fn render_circuit_view(netlist: &Value, is_permissions: bool) -> String {
    let header = if is_permissions {
        "flowchart LR"
    } else {
        "flowchart TD"
    };
    let mut lines = vec!["```mermaid".to_string(), header.to_string()];
    let emitted = if is_permissions {
        push_rendered_rows(
            netlist
                .pointer("/tables/permissions")
                .and_then(Value::as_array),
            &mut lines,
            render_permission_row,
        )
    } else {
        let obj = push_rendered_rows(
            netlist.pointer("/tables/objects").and_then(Value::as_array),
            &mut lines,
            render_object_row,
        );
        let cir = push_rendered_rows(
            netlist.get("circuits").and_then(Value::as_array),
            &mut lines,
            render_circuit_row,
        );
        obj | cir
    };
    if !emitted {
        let empty = if is_permissions {
            "    SAFE[\"All circuits Pure/Read or no permission gates required\"]"
        } else {
            "    EMPTY[\"Empty netlist flow\"]"
        };
        lines.push(empty.to_string());
    }
    lines.push("```".to_string());
    lines.join("\n") + "\n"
}
