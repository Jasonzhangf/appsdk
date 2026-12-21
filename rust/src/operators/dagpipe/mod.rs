//! DAGpipe graph validation and notification runtime integration.

mod embedded;
use embedded::*;
use pipeline_runtime::ontology::CompositeChip;

use pipeline_runtime::{
    compile, graph_topology, parse_graph_json, EffectReplay, Graph, Operator, OperatorContext,
    Registry, ValueType,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

use crate::skeleton::{assert_project_root_safe, fail};

pub(super) const FIX_LIFECYCLE_GRAPH: &str =
    include_str!("../../../../contracts/dagpipe/fix-lifecycle.graph.json");
pub(super) const NOTIFICATION_LIFECYCLE_GRAPH: &str =
    include_str!("../../../../contracts/dagpipe/notification.graph.json");
const DAGPIPE_GRAPH_MANIFEST: &str = include_str!("../../../../docs/dagpipe/manifest.json");
pub(super) const COMMUNICATION_EVENT_SCHEMA: &str =
    include_str!("../../../../contracts/communication/communication-event.schema.json");

pub(crate) fn run_cli(args: &mut std::iter::Peekable<std::vec::IntoIter<String>>) {
    let subcommand = args.next().unwrap_or_else(|| {
        fail("USAGE: appsdk dagpipe inspect | operators | validate | validate-notifications <project> [--graph <path>]")
    });
    type Action = fn(&mut crate::config::Args);
    const ACTIONS: &[(&str, Action)] = &[
        ("inspect", inspect),
        ("operators", operators_catalog),
        ("validate", validate),
        ("validate-notifications", validate_notifications),
    ];
    let (_, run) = table_engine::find_rule(ACTIONS, |row|row.0 == subcommand)
        .unwrap_or_else(|e|fail(e))
        .unwrap_or_else(||fail("USAGE: appsdk dagpipe inspect | operators | validate | validate-notifications <project> [--graph <path>]"));
    run(args)
}
fn operators_catalog(args: &mut crate::config::Args) {
    const USAGE: &str =
        "USAGE: appsdk dagpipe operators [--category <category>] [--name <operator>] [--query <keyword>]";
    let mut category: Option<String> = None;
    let mut name: Option<String> = None;
    let mut query: Option<String> = None;
    while let Some(option) = args.next() {
        match option.as_str() {
            "--category" => {
                if category.is_some() {
                    fail(USAGE);
                }
                category = Some(args.next().unwrap_or_else(|| fail(USAGE)));
            }
            "--name" => {
                if name.is_some() {
                    fail(USAGE);
                }
                name = Some(args.next().unwrap_or_else(|| fail(USAGE)));
            }
            "--query" => {
                if query.is_some() {
                    fail(USAGE);
                }
                let q = args.next().unwrap_or_else(|| fail(USAGE));
                if q.trim().is_empty() {
                    fail(USAGE);
                }
                query = Some(q.trim().to_ascii_lowercase());
            }
            _ => fail(USAGE),
        }
    }
    let all_ops = pipeline_runtime::operators::BASE_OPERATORS;
    if let Some(cat) = &category {
        if !all_ops.iter().any(|spec| spec.category == cat.as_str()) {
            fail(format!("UNKNOWN_OPERATOR_CATEGORY:{cat}"));
        }
    }
    let ops: Vec<_> = all_ops
        .iter()
        .copied()
        .filter(|spec| category.as_deref().is_none_or(|c| spec.category == c))
        .filter(|spec| name.as_deref().is_none_or(|n| spec.name == n))
        .filter(|spec| {
            query.as_deref().is_none_or(|q| {
                spec.category.to_ascii_lowercase().contains(q)
                    || spec.name.to_ascii_lowercase().contains(q)
                    || spec.role.to_ascii_lowercase().contains(q)
                    || spec.signature.to_ascii_lowercase().contains(q)
            })
        })
        .collect();
    if ops.is_empty() {
        if let Some(op_name) = &name {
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
    let mut graphs = vec![
        crate::skeleton::pipeline().inspect(),
        super::init::graph(),
        super::memory::cli::graph(),
        super::memory::governance::graph(),
        super::verify::graph(),
        super::requirements::graph().unwrap_or_else(|e| fail(e)),
        super::communication::store_events::graph(),
    ];
    graphs.extend(super::goal::graphs());
    graphs.extend(super::bug::graphs());
    let execution = graphs
        .iter()
        .map(|plan| (plan.graph.id.as_str(), &plan.execution))
        .collect::<std::collections::BTreeMap<_, _>>();
    if execution.len() != graphs.len() {
        fail("DAGPIPE_DUPLICATE_GRAPH_ID");
    }
    let report = json!({
        "commands":crate::config::COMMANDS,
        "objects":crate::config::ontology::OBJECTS.iter().map(|o|json!({"object":o.object,"id_field":o.id_field,"owner":o.owner,"authority_store":o.authority_store,"derived_views":o.derived_views,"stateful":o.stateful})).collect::<Vec<_>>(),
        "relations":crate::config::ontology::RELATIONS.iter().map(|e|json!({"from":e.from,"relation":e.relation,"to":e.to,"direction":e.direction,"cardinality":e.cardinality})).collect::<Vec<_>>(),
        "communication_operations":super::communication::store_events::operations(),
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
fn validate_notifications(args: &mut crate::config::Args) {
    let root = std::path::PathBuf::from(args.next().unwrap_or_else(|| {
        fail("USAGE: appsdk dagpipe validate-notifications <project> [--graph <path>]")
    }));
    let mut graph_path = None;
    while let Some(option) = args.next() {
        match option.as_str() {
            "--graph" => {
                if graph_path.is_some() {
                    fail("USAGE: appsdk dagpipe validate-notifications <project> [--graph <path>]");
                }
                graph_path = Some(std::path::PathBuf::from(args.next().unwrap_or_else(|| {
                    fail("USAGE: appsdk dagpipe validate-notifications <project> [--graph <path>]")
                })));
            }
            _ => fail("USAGE: appsdk dagpipe validate-notifications <project> [--graph <path>]"),
        }
    }
    assert_project_root_safe(&root);
    let root = root
        .canonicalize()
        .unwrap_or_else(|error| fail(format!("PROJECT_ROOT_MISSING:{error}")));
    let started_at = chrono::Utc::now().to_rfc3339();
    let started = std::time::Instant::now();
    let result = validate_notification_objects(&root, graph_path.as_deref());
    if let Err(error) = notification::append_notification_invocation(
        &root,
        &started_at,
        started.elapsed().as_millis(),
        graph_path.is_some(),
        &result,
    ) {
        eprintln!("COMMAND_INVOCATION_LOG_WRITE_FAILED:{error}");
    }
    let result =
        result.unwrap_or_else(|error| fail(format!("DAGPIPE_NOTIFICATION_OBJECT_INVALID:{error}")));
    println!(
        "{}",
        serde_json::to_string_pretty(&result).expect("dagpipe result is serializable")
    );
}

fn validate_graph_contracts() -> Result<Value, String> {
    validate_graph_contracts_with_manifest(DAGPIPE_GRAPH_MANIFEST)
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
    let mut seen_ids = std::collections::HashSet::new();
    let mut seen_paths = std::collections::HashSet::new();
    for entry in entries {
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "DAGPIPE_GRAPH_MANIFEST_INVALID:id".to_owned())?;
        let path = entry
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| "DAGPIPE_GRAPH_MANIFEST_INVALID:path".to_owned())?;
        if !seen_ids.insert(id) {
            return Err(format!("DAGPIPE_GRAPH_MANIFEST_DUPLICATE_ID:{id}"));
        }
        if !seen_paths.insert(path) {
            return Err(format!("DAGPIPE_GRAPH_MANIFEST_DUPLICATE_PATH:{path}"));
        }
    }
    if entries.len() != embedded_paths.len() {
        return Err(format!(
            "DAGPIPE_GRAPH_MANIFEST_MISMATCH:manifest={} embedded={}",
            entries.len(),
            embedded_paths.len()
        ));
    }
    let mut graphs = Vec::new();
    for entry in entries {
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "DAGPIPE_GRAPH_MANIFEST_INVALID:id".to_owned())?;
        let path = entry
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| "DAGPIPE_GRAPH_MANIFEST_INVALID:path".to_owned())?;
        let Some((_, source)) = embedded_paths
            .iter()
            .find(|(embedded_path, _)| *embedded_path == path)
        else {
            return Err(format!("DAGPIPE_GRAPH_MANIFEST_MISSING_SOURCE:{path}"));
        };
        let graph = parse_graph_json(source)
            .map_err(|error| format!("DAGPIPE_GRAPH_INVALID:{id}:{error}"))?;
        if graph.id != id {
            return Err(format!("DAGPIPE_GRAPH_ID_MISMATCH:{id}:{}", graph.id));
        }
        ensure_single_source_single_sink(&graph).map_err(|error| format!("{id}:{error}"))?;
        validate_graph_registry(&graph)?;
        graphs.push(json!({
            "id": id,
            "version": graph.version,
            "binding_kind": if design_graph_ids().contains(&graph.id.as_str()) {
                "design"
            } else {
                "executable"
            },
            "single_source_single_sink": {"inputs": graph.inputs.len(), "outputs": graph.outputs.len()}
        }));
    }
    for (path, _) in embedded_paths {
        if !seen_paths.contains(path) {
            return Err(format!("DAGPIPE_GRAPH_MANIFEST_MISSING_PATH:{path}"));
        }
    }
    Ok(json!({
        "single_source_single_sink": true,
        "compiled_registry": true,
        "graphs": graphs,
        "manifest": manifest,
    }))
}

fn validate_graph_registry(graph: &Graph) -> Result<(), String> {
    if graph.id == "appsdk-notification-object" {
        notification::notification_flow()
            .validate(graph)
            .map_err(|e| e.to_string())?;
    }
    let design_graph_ids = design_graph_ids();
    let design_operators: Vec<&'static str> = if design_graph_ids.contains(&graph.id.as_str()) {
        design_graph_operator_names().into()
    } else {
        Vec::new()
    };
    let mut registry = Registry::default();
    register_fix_operators(&mut registry)?;
    register_notification_operators(&mut registry)?;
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

mod notification;
use notification::{register_notification_operators, validate_notification_objects};

pub(super) fn ensure_single_source_single_sink(
    graph: &pipeline_runtime::Graph,
) -> Result<(), String> {
    if graph.inputs.len() != 1 || graph.outputs.len() != 1 {
        return Err(format!(
            "DAGPIPE_GRAPH_MUST_BE_SINGLE_SOURCE_SINGLE_SINK:inputs={} outputs={}",
            graph.inputs.len(),
            graph.outputs.len()
        ));
    }
    let mut consumers = std::collections::HashMap::<&str, Vec<&str>>::new();
    for node in &graph.nodes {
        if node.inputs.len() != 1 {
            return Err(format!(
                "DAGPIPE_NODE_MUST_HAVE_SINGLE_INPUT:{} inputs={}",
                node.id,
                node.inputs.len()
            ));
        }
        consumers
            .entry(node.inputs[0].as_str())
            .or_default()
            .push(node.id.as_str());
    }
    for (arc, nodes) in &consumers {
        if nodes.len() != 1 {
            return Err(format!(
                "DAGPIPE_ARC_MUST_HAVE_SINGLE_SINK:{} sinks={}",
                arc,
                nodes.len()
            ));
        }
    }
    let mut producers = std::collections::HashMap::<&str, &str>::new();
    for node in &graph.nodes {
        if producers
            .insert(node.output.id.as_str(), node.id.as_str())
            .is_some()
        {
            return Err(format!(
                "DAGPIPE_ARC_MUST_HAVE_SINGLE_SOURCE:{}",
                node.output.id
            ));
        }
    }
    if !producers.contains_key(graph.outputs[0].as_str()) {
        return Err(format!("DAGPIPE_GRAPH_OUTPUT_UNBOUND:{}", graph.outputs[0]));
    }
    let declared_output = graph.outputs[0].as_str();
    for (arc, _) in &producers {
        if !consumers.contains_key(arc) && declared_output != *arc {
            return Err(format!("DAGPIPE_ARC_UNCONSUMED:{arc}"));
        }
    }
    let mut edge_arcs = std::collections::HashSet::new();
    for edge in &graph.edges {
        if !edge_arcs.insert(edge.arc_id.as_str()) {
            return Err(format!(
                "DAGPIPE_ARC_MUST_HAVE_SINGLE_SOURCE:{}",
                edge.arc_id
            ));
        }
        if consumers.get(edge.arc_id.as_str()).map(Vec::len) != Some(1) {
            return Err(format!("DAGPIPE_ARC_MUST_HAVE_SINGLE_SINK:{}", edge.arc_id));
        }
    }
    // Single-input/single-output per node is necessary but not sufficient for
    // SESE: only the shared topology validator rejects cycles, edge endpoint
    // mismatches, dead nodes, and undeclared input arcs.
    graph_topology(graph).map_err(|error| format!("DAGPIPE_GRAPH_TOPOLOGY_INVALID:{error}"))?;
    Ok(())
}

fn register_fix_operators(registry: &mut Registry) -> Result<(), String> {
    for name in [
        "appsdk.lifecycle.claim",
        "appsdk.lifecycle.candidate",
        "appsdk.lifecycle.review",
        "appsdk.lifecycle.effectiveness",
        "appsdk.lifecycle.remote",
        "appsdk.lifecycle.promotion",
    ] {
        registry
            .register(FixOperator { name })
            .map_err(|error| format!("DAGPIPE_OPERATOR_REGISTER_FAILED:{error}"))?;
    }
    Ok(())
}

struct FixOperator {
    name: &'static str,
}

impl Operator for FixOperator {
    fn name(&self) -> &'static str {
        self.name
    }

    fn version(&self) -> &'static str {
        "1"
    }

    fn input_type(&self) -> ValueType {
        ValueType::Any
    }

    fn output_type(&self) -> ValueType {
        ValueType::Any
    }

    fn replay(&self) -> EffectReplay {
        EffectReplay::NonReplayable
    }

    fn execute(&self, input: Value, _context: &OperatorContext) -> Result<Value, String> {
        Ok(input)
    }
}

pub(super) struct UtcStamp;

impl UtcStamp {
    pub(super) fn now() -> u128 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests;
