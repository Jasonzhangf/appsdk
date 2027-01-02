//! DAGpipe graph validation runtime integration.

mod embedded;
mod topology;
use embedded::*;
use pipeline_runtime::ontology::CompositeChip;
use topology::ensure_single_source_single_sink;

use pipeline_runtime::{compile, parse_graph_json, Graph, Registry};
use serde_json::{json, Value};
use std::collections::BTreeSet;

use crate::skeleton::fail;

#[cfg(test)]
pub(super) const FIX_LIFECYCLE_GRAPH: &str = include_str!(concat!(
    env!("OUT_DIR"),
    "/assets/contracts/dagpipe/fix-lifecycle.graph.json"
));
#[cfg(test)]
pub(super) const NOTIFICATION_LIFECYCLE_GRAPH: &str = include_str!(concat!(
    env!("OUT_DIR"),
    "/assets/contracts/dagpipe/notification.graph.json"
));
const DAGPIPE_GRAPH_MANIFEST: &str = include_str!(concat!(
    env!("OUT_DIR"),
    "/assets/docs/dagpipe/manifest.json"
));

pub(crate) fn run_cli(args: &mut std::iter::Peekable<std::vec::IntoIter<String>>) {
    let subcommand = args
        .next()
        .unwrap_or_else(|| fail("USAGE: appsdk dagpipe inspect | operators | validate"));
    type Action = fn(&mut crate::config::Args);
    const ACTIONS: &[(&str, Action)] = &[
        ("inspect", inspect),
        ("operators", operators_catalog),
        ("validate", validate),
    ];
    let (_, run) = table_engine::find_rule(ACTIONS, |row| row.0 == subcommand)
        .unwrap_or_else(|e| fail(e))
        .unwrap_or_else(|| fail("USAGE: appsdk dagpipe inspect | operators | validate"));
    run(args)
}
struct OperatorFilters {
    category: Option<String>,
    name: Option<String>,
    query: Option<String>,
}

fn take_unique_flag(slot: &mut Option<String>, args: &mut crate::config::Args, usage: &str) {
    if slot.is_some() {
        fail(usage);
    }
    *slot = Some(args.next().unwrap_or_else(|| fail(usage)));
}

fn parse_operator_filters(args: &mut crate::config::Args, usage: &str) -> OperatorFilters {
    let (mut category, mut name, mut query) = (None, None, None);
    while let Some(option) = args.next() {
        match option.as_str() {
            "--category" => take_unique_flag(&mut category, args, usage),
            "--name" => take_unique_flag(&mut name, args, usage),
            "--query" => {
                take_unique_flag(&mut query, args, usage);
                let normalized = query.as_deref().unwrap_or("").trim().to_ascii_lowercase();
                if normalized.is_empty() {
                    fail(usage);
                }
                query = Some(normalized);
            }
            _ => fail(usage),
        }
    }
    OperatorFilters {
        category,
        name,
        query,
    }
}

fn operator_matches(
    spec: &pipeline_runtime::operators::BaseOperatorSpec,
    filters: &OperatorFilters,
) -> bool {
    filters
        .category
        .as_deref()
        .is_none_or(|c| spec.category == c)
        && filters.name.as_deref().is_none_or(|n| spec.name == n)
        && filters.query.as_deref().is_none_or(|q| {
            format!(
                "{} {} {} {}",
                spec.category, spec.name, spec.role, spec.signature
            )
            .to_ascii_lowercase()
            .contains(q)
        })
}

fn operators_catalog(args: &mut crate::config::Args) {
    const USAGE: &str =
        "USAGE: appsdk dagpipe operators [--category <category>] [--name <operator>] [--query <keyword>]";
    let filters = parse_operator_filters(args, USAGE);
    let all_ops = pipeline_runtime::operators::BASE_OPERATORS;
    if let Some(cat) = filters.category.as_deref() {
        if !all_ops.iter().any(|spec| spec.category == cat) {
            fail(format!("UNKNOWN_OPERATOR_CATEGORY:{cat}"));
        }
    }
    let ops: Vec<_> = all_ops
        .iter()
        .copied()
        .filter(|spec| operator_matches(spec, &filters))
        .collect();
    if ops.is_empty() {
        if let Some(op_name) = &filters.name {
            fail(format!("UNKNOWN_OPERATOR_NAME:{op_name}"));
        }
    }
    println!(
        "{}",
        json!({
            "crate": "pipeline_runtime::operators",
            "count": ops.len(),
            "operators": ops,
        })
    );
}
fn inspect(args: &mut crate::config::Args) {
    if args.next().is_some() {
        fail("USAGE: appsdk dagpipe inspect")
    }
    crate::skeleton::catalog().unwrap_or_else(|e| fail(e));
    let graphs = vec![
        crate::skeleton::pipeline().inspect(),
        super::init::graph(),
        super::memory::cli::graph(),
        super::memory::governance::graph(),
        super::verify::graph(),
        super::requirements::graph().unwrap_or_else(|e| fail(e)),
    ];
    let execution = graphs
        .iter()
        .map(|plan| (plan.graph.id.as_str(), &plan.execution))
        .collect::<std::collections::BTreeMap<_, _>>();
    if execution.len() != graphs.len() {
        fail("DAGPIPE_DUPLICATE_GRAPH_ID");
    }
    let chips = crate::config::ontology::CHIPS;
    if chips.len() != execution.len() || chips.iter().any(|c| !execution.contains_key(c.chip_id)) {
        fail("DAGPIPE_CHIP_REGISTRY_MISMATCH");
    }
    let report = json!({
        "commands":crate::config::COMMANDS,
        "objects":crate::config::ontology::OBJECTS.iter().map(|o|json!({"object":o.object,"id_field":o.id_field,"owner":o.owner,"authority_store":o.authority_store,"derived_views":o.derived_views,"stateful":o.stateful})).collect::<Vec<_>>(),
        "relations":crate::config::ontology::RELATIONS.iter().map(|e|json!({"from":e.from,"relation":e.relation,"to":e.to,"direction":e.direction,"cardinality":e.cardinality})).collect::<Vec<_>>(),
        "chips":chips,
        "execution":execution,
        "graphs":graphs.iter().map(|plan| &plan.graph).collect::<Vec<_>>()
    });
    println!("{report}");
}
fn validate(_: &mut crate::config::Args) {
    let result = validate_graph_contracts()
        .unwrap_or_else(|error| fail(format!("DAGPIPE_GRAPH_VALIDATION_FAILED:{error}")));
    println!(
        "{}",
        serde_json::to_string_pretty(&result).expect("dagpipe result is serializable")
    );
}

fn validate_graph_contracts() -> Result<Value, String> {
    validate_graph_contracts_with_manifest(DAGPIPE_GRAPH_MANIFEST)
}

fn manifest_entry_fields(entry: &Value) -> Result<(&str, &str), String> {
    let id = entry
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "DAGPIPE_GRAPH_MANIFEST_INVALID:id".to_owned())?;
    let path = entry
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| "DAGPIPE_GRAPH_MANIFEST_INVALID:path".to_owned())?;
    Ok((id, path))
}

fn collect_unique_manifest_paths<'a>(
    entries: &'a [Value],
) -> Result<std::collections::HashSet<&'a str>, String> {
    let mut seen_ids = std::collections::HashSet::new();
    let mut seen_paths = std::collections::HashSet::new();
    for entry in entries {
        let (id, path) = manifest_entry_fields(entry)?;
        if !seen_ids.insert(id) {
            return Err(format!("DAGPIPE_GRAPH_MANIFEST_DUPLICATE_ID:{id}"));
        }
        if !seen_paths.insert(path) {
            return Err(format!("DAGPIPE_GRAPH_MANIFEST_DUPLICATE_PATH:{path}"));
        }
    }
    Ok(seen_paths)
}

fn validate_manifest_entry(
    entry: &Value,
    embedded_paths: &[(&'static str, &'static str)],
) -> Result<Value, String> {
    let (id, path) = manifest_entry_fields(entry)?;
    let Some((_, source)) = embedded_paths.iter().find(|(ep, _)| *ep == path) else {
        return Err(format!("DAGPIPE_GRAPH_MANIFEST_MISSING_SOURCE:{path}"));
    };
    let graph =
        parse_graph_json(source).map_err(|error| format!("DAGPIPE_GRAPH_INVALID:{id}:{error}"))?;
    if graph.id != id {
        return Err(format!("DAGPIPE_GRAPH_ID_MISMATCH:{id}:{}", graph.id));
    }
    ensure_single_source_single_sink(&graph).map_err(|error| format!("{id}:{error}"))?;
    validate_graph_registry(&graph)?;
    let binding_kind = if design_graph_ids().contains(&graph.id.as_str()) {
        "design"
    } else {
        "executable"
    };
    Ok(json!({
        "id": id,
        "version": graph.version,
        "binding_kind": binding_kind,
        "single_source_single_sink": {"inputs": graph.inputs.len(), "outputs": graph.outputs.len()}
    }))
}

fn ensure_all_embedded_seen(
    embedded_paths: &[(&'static str, &'static str)],
    seen_paths: &std::collections::HashSet<&str>,
) -> Result<(), String> {
    for (path, _) in embedded_paths {
        if !seen_paths.contains(path) {
            return Err(format!("DAGPIPE_GRAPH_MANIFEST_MISSING_PATH:{path}"));
        }
    }
    Ok(())
}

fn validate_graph_contracts_with_manifest(raw_manifest: &str) -> Result<Value, String> {
    let manifest: Value = serde_json::from_str(raw_manifest)
        .map_err(|error| format!("DAGPIPE_GRAPH_MANIFEST_INVALID:{error}"))?;
    if manifest.get("schema_version").and_then(Value::as_u64) != Some(1) {
        return Err("DAGPIPE_GRAPH_MANIFEST_INVALID:schema_version".to_owned());
    }
    let entries = manifest
        .get("graphs")
        .and_then(Value::as_array)
        .ok_or_else(|| "DAGPIPE_GRAPH_MANIFEST_INVALID:graphs".to_owned())?;
    let embedded_paths = embedded_graph_paths();
    let seen_paths = collect_unique_manifest_paths(entries)?;
    if entries.len() != embedded_paths.len() {
        return Err(format!(
            "DAGPIPE_GRAPH_MANIFEST_MISMATCH:manifest={} embedded={}",
            entries.len(),
            embedded_paths.len()
        ));
    }
    let graphs = entries
        .iter()
        .map(|entry| validate_manifest_entry(entry, &embedded_paths))
        .collect::<Result<Vec<_>, _>>()?;
    ensure_all_embedded_seen(&embedded_paths, &seen_paths)?;
    Ok(json!({
        "single_source_single_sink": true,
        "compiled_registry": true,
        "graphs": graphs,
        "manifest": manifest,
    }))
}

fn validate_graph_registry(graph: &Graph) -> Result<(), String> {
    let design_graph_ids = design_graph_ids();
    let design_operators: Vec<&'static str> = if design_graph_ids.contains(&graph.id.as_str()) {
        design_graph_operator_names().into()
    } else {
        Vec::new()
    };
    let mut registry = Registry::default();
    register_contract_graph_operators(&mut registry)?;
    for name in &design_operators {
        registry
            .register(DesignGraphOperator {
                name,
                version: design_graph_operator_version(name),
            })
            .map_err(|error| format!("DAGPIPE_OPERATOR_REGISTER_FAILED:{error}"))?;
    }
    ensure_graph_nodes_use_registered_operators(
        graph,
        &design_graph_ids,
        design_operators.as_slice(),
    )?;
    let capabilities = BTreeSet::new();
    compile(graph.clone(), &registry, &capabilities)
        .map_err(|error| format!("DAGPIPE_COMPILE_FAILED:{error}"))?;
    Ok(())
}

fn ensure_graph_nodes_use_registered_operators(
    graph: &Graph,
    design_graph_ids: &[&str],
    registered_design_operators: &[&'static str],
) -> Result<(), String> {
    let requires_design_operators = design_graph_ids.contains(&graph.id.as_str());
    let known_design_operators = design_graph_operator_names();
    for node in &graph.nodes {
        let is_design_operator = known_design_operators.contains(&node.operator.as_str());
        if is_design_operator && !requires_design_operators {
            return Err(format!(
                "DAGPIPE_DESIGN_OPERATOR_GRAPH_SCOPE_INVALID:{}:{}:{}",
                graph.id, node.id, node.operator
            ));
        }
        if requires_design_operators
            && !registered_design_operators.contains(&node.operator.as_str())
        {
            return Err(format!(
                "DAGPIPE_DESIGN_GRAPH_OPERATOR_SCOPE_INVALID:{}:{}:{}",
                graph.id, node.id, node.operator
            ));
        }
    }
    if graph.nodes.is_empty() {
        return Err(format!("DAGPIPE_GRAPH_MUST_HAVE_NODES:{}", graph.id));
    }
    Ok(())
}

const CONTRACT_GRAPH_OPERATORS: &[&str] = &[
    "appsdk.lifecycle.claim",
    "appsdk.lifecycle.candidate",
    "appsdk.lifecycle.review",
    "appsdk.lifecycle.effectiveness",
    "appsdk.lifecycle.remote",
    "appsdk.lifecycle.promotion",
    "appsdk.communication.notification_source_validate",
    "appsdk.communication.notification_delivery_validate",
    "appsdk.communication.notification_terminal_accept",
];

fn register_contract_graph_operators(registry: &mut Registry) -> Result<(), String> {
    for &name in CONTRACT_GRAPH_OPERATORS {
        registry
            .register(DesignGraphOperator { name, version: "1" })
            .map_err(|error| format!("DAGPIPE_OPERATOR_REGISTER_FAILED:{error}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
