// @chip:circuit-pure
use pipeline_runtime::operators::mux;
use serde_json::Value;
use std::collections::BTreeSet;

type ViewFn = fn(&Value, Option<&str>, Option<&str>) -> String;

// @table:config id=netlist.error_sections object=NetlistRender module=netlist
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

// @table:config id=netlist.render_views object=NetlistRender module=netlist
const VIEW_SECTIONS: &[(&str, &str, ViewFn)] = &[
    (
        "fsm",
        "## Global State Transition Graph (FSM)",
        |nl, obj, _| render_fsm_view(nl, obj),
    ),
    ("execution", "## Execution Netlist Graph", |nl, _, circ| {
        render_execution_view(nl, circ)
    }),
    ("flow", "## Global Business Flow Graph", |nl, _, _| {
        render_circuit_view(nl, false)
    }),
    (
        "permissions",
        "## Global Permission & Trust Boundary Graph",
        |nl, _, _| render_circuit_view(nl, true),
    ),
];

fn safe_node_id(prefix: &str, raw: &str) -> String {
    let slug: String = raw
        .chars()
        .map(|c| mux::mux2(c.is_ascii_alphanumeric() || c == '_', c, '_'))
        .collect();
    format!("{prefix}_{slug}").chars().take(64).collect()
}

fn qlabel(text: &str) -> String {
    text.replace('"', "'").replace('\n', " ").trim().to_string()
}

fn format_circuit_row(c: &Value) -> String {
    let cid = c["id"].as_str().unwrap_or("");
    let cold = c["cold_input"].as_str().unwrap_or("()");
    let entry = c["entry_port"].as_str().unwrap_or("");
    let exit = c["exit_port"].as_str().unwrap_or("");
    let mut chain_parts = vec![entry.to_string()];
    let mut effects = BTreeSet::new();
    c.get("chips")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .for_each(|ch| {
            chain_parts.push(format!(
                "`{}`({})",
                ch["id"].as_str().unwrap_or(""),
                ch["out_port"].as_str().unwrap_or("")
            ));
            ch["effect"].as_str().into_iter().for_each(|ef| {
                effects.insert(ef.to_string());
            });
        });
    (!exit.is_empty() && !chain_parts.last().is_some_and(|l| l.contains(exit)))
        .then(|| chain_parts.push(exit.to_string()));
    let ef_str = (!effects.is_empty())
        .then(|| effects.into_iter().collect::<Vec<_>>().join(", "))
        .unwrap_or_else(|| "-".to_string());
    let src = format!("{}:{}", c["file"].as_str().unwrap_or(""), c["line"]);
    format!(
        "| `{cid}` | - | `{cold}` | {} | {ef_str} | - | `{src}` |",
        chain_parts.join(" -> ")
    )
}

fn append_error_sections(netlist: &Value, lines: &mut Vec<String>) {
    ERROR_SECTIONS.iter().for_each(|&(heading, key)| {
        netlist
            .get(key)
            .and_then(Value::as_array)
            .filter(|e| !e.is_empty())
            .into_iter()
            .for_each(|errs| {
                lines.extend([String::new(), heading.to_string(), String::new()]);
                lines.extend(errs.iter().map(|err| {
                    format!(
                        "- `{}`: {}",
                        err["kind"].as_str().unwrap_or("ERROR"),
                        err["detail"].as_str().unwrap_or("")
                    )
                }));
            });
    });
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
    lines.extend(
        netlist
            .get("circuits")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(format_circuit_row),
    );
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
    VIEW_SECTIONS
        .iter()
        .filter(|(k, _, _)| view == "all" || *k == view)
        .map(|(_, heading, f)| format!("{heading}\n\n{}", f(netlist, obj_filter, circuit_filter)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_fsm_row(r: &Value, obj_filter: Option<&str>) -> Option<String> {
    let obj = r["Object"]
        .as_str()
        .or(r["name"].as_str())
        .unwrap_or("StateMachine");
    let matches_filter =
        obj_filter.is_none_or(|f| obj.to_ascii_lowercase().contains(&f.to_ascii_lowercase()));
    let (fr, to) = (
        r["From"].as_str().unwrap_or(""),
        r["To"].as_str().unwrap_or(""),
    );
    let op = r["Op"].as_str().unwrap_or("step");
    (matches_filter && !fr.is_empty() && !to.is_empty()).then(|| {
        let p = safe_node_id("M", obj);
        format!(
            "    {p}_{} --> {p}_{}: \"{}\"",
            safe_node_id("S", fr),
            safe_node_id("S", to),
            qlabel(&format!("{obj}.{op}"))
        )
    })
}

fn render_fsm_view(netlist: &Value, obj_filter: Option<&str>) -> String {
    let body: Vec<String> = netlist
        .pointer("/tables/transitions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| format_fsm_row(r, obj_filter))
        .collect();
    wrap_mermaid(
        "stateDiagram-v2",
        body,
        "    state \"No @table:transitions found\" as EMPTY",
    )
}

fn render_execution_view(netlist: &Value, circuit_filter: Option<&str>) -> String {
    let body: Vec<String> = netlist
        .get("circuits")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|c| circuit_filter.is_none_or(|f| f == c["id"].as_str().unwrap_or("")))
        .flat_map(|c| {
            let cid = c["id"].as_str().unwrap_or("");
            let sub_id = safe_node_id("CIRC", cid);
            let mut block = vec![format!("    subgraph {sub_id}[\"{}\"]", qlabel(cid))];
            block.extend(
                c.get("chips")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|ch| {
                        let ch_id = ch["id"].as_str().unwrap_or("");
                        let ef = ch["effect"].as_str().unwrap_or("");
                        format!(
                            "        {}[\"{}\"]",
                            safe_node_id(&sub_id, ch_id),
                            qlabel(&format!("{ch_id} [{ef}]"))
                        )
                    }),
            );
            block.push("    end".to_string());
            block
        })
        .collect();
    wrap_mermaid(
        "flowchart LR",
        body,
        "    EMPTY[\"No matching circuits found\"]",
    )
}

fn wrap_mermaid(header: &str, body: Vec<String>, empty_line: &str) -> String {
    let mut lines = vec!["```mermaid".to_string(), header.to_string()];
    let fallback = body.is_empty();
    lines.extend(body);
    fallback.then(|| lines.push(empty_line.to_string()));
    lines.push("```".to_string());
    lines.join("\n") + "\n"
}

fn render_rows(arr: Option<&Vec<Value>>, render_row: fn(&Value) -> String) -> Vec<String> {
    arr.into_iter().flatten().map(render_row).collect()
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
    let header = mux::mux2(is_permissions, "flowchart LR", "flowchart TD");
    let empty = mux::mux2(
        is_permissions,
        "    SAFE[\"All circuits Pure/Read or no permission gates required\"]",
        "    EMPTY[\"Empty netlist flow\"]",
    );
    let body = is_permissions
        .then(|| {
            render_rows(
                netlist
                    .pointer("/tables/permissions")
                    .and_then(Value::as_array),
                render_permission_row,
            )
        })
        .unwrap_or_else(|| {
            let mut rows = render_rows(
                netlist.pointer("/tables/objects").and_then(Value::as_array),
                render_object_row,
            );
            rows.extend(render_rows(
                netlist.get("circuits").and_then(Value::as_array),
                render_circuit_row,
            ));
            rows
        });
    wrap_mermaid(header, body, empty)
}
