//! Single-source/single-sink topology validation and stub operator for DAGPipe validation.

use pipeline_runtime::{graph_topology, EffectReplay, Operator, OperatorContext, ValueType};
use serde_json::Value;

use std::collections::{HashMap, HashSet};

fn collect_consumers(graph: &pipeline_runtime::Graph) -> Result<HashMap<&str, Vec<&str>>, String> {
    let mut consumers = HashMap::<&str, Vec<&str>>::new();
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
                "DAGPIPE_ARC_MUST_HAVE_SINGLE_SINK:{arc} sinks={}",
                nodes.len()
            ));
        }
    }
    Ok(consumers)
}

fn collect_producers(graph: &pipeline_runtime::Graph) -> Result<HashMap<&str, &str>, String> {
    let mut producers = HashMap::<&str, &str>::new();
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
    Ok(producers)
}

fn check_outputs_and_consumption(
    declared_output: &str,
    producers: &HashMap<&str, &str>,
    consumers: &HashMap<&str, Vec<&str>>,
) -> Result<(), String> {
    if !producers.contains_key(declared_output) {
        return Err(format!("DAGPIPE_GRAPH_OUTPUT_UNBOUND:{declared_output}"));
    }
    for arc in producers.keys() {
        if !consumers.contains_key(arc) && declared_output != *arc {
            return Err(format!("DAGPIPE_ARC_UNCONSUMED:{arc}"));
        }
    }
    Ok(())
}

fn check_edge_arcs(
    graph: &pipeline_runtime::Graph,
    consumers: &HashMap<&str, Vec<&str>>,
) -> Result<(), String> {
    let mut edge_arcs = HashSet::new();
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
    Ok(())
}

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
    let consumers = collect_consumers(graph)?;
    let producers = collect_producers(graph)?;
    check_outputs_and_consumption(graph.outputs[0].as_str(), &producers, &consumers)?;
    check_edge_arcs(graph, &consumers)?;
    // Single-input/single-output per node is necessary but not sufficient for
    // SESE: only the shared topology validator rejects cycles, edge endpoint
    // mismatches, dead nodes, and undeclared input arcs.
    graph_topology(graph).map_err(|error| format!("DAGPIPE_GRAPH_TOPOLOGY_INVALID:{error}"))?;
    Ok(())
}

pub(super) struct FixOperator {
    pub(super) name: &'static str,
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
