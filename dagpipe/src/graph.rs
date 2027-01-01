//! Deterministic SESE DAG topology validation, wave ordering, and reachability checks.

use crate::compiler::CompileError;
use crate::schema::{ArcId, Graph, IteratorKind, NodeId};
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphTopology {
    pub order: Vec<NodeId>,
    pub waves: Vec<Vec<NodeId>>,
}

struct GraphIndex {
    input_ids: BTreeSet<ArcId>,
    nodes: BTreeSet<NodeId>,
    output_owner: HashMap<ArcId, NodeId>,
}

struct WiredEdges {
    incoming: HashMap<NodeId, usize>,
    dependents: HashMap<NodeId, Vec<NodeId>>,
    predecessors: HashMap<NodeId, Vec<NodeId>>,
    external_consumers: HashMap<ArcId, Vec<NodeId>>,
}

/// Validates the graph's DAG shape and returns its deterministic topological plan.
/// Operator registration, ARC schema compatibility, and effect capabilities are
/// validated separately by `compile` against the project's `Registry`.
pub fn graph_topology(graph: &Graph) -> Result<GraphTopology, CompileError> {
    let index = validate_declarations(graph)?;
    let wired = wire_edges(graph, &index)?;
    let (order, waves) = topo_waves(&index.nodes, wired.incoming, &wired.dependents)?;
    verify_reachability(
        graph,
        &index,
        &wired.dependents,
        &wired.predecessors,
        &wired.external_consumers,
    )?;
    Ok(GraphTopology { order, waves })
}

fn validate_inputs(inputs: &[crate::schema::ArcContract]) -> Result<BTreeSet<ArcId>, CompileError> {
    let mut input_ids = BTreeSet::new();
    for input in inputs {
        if input.id.is_empty() || !input_ids.insert(input.id.clone()) {
            return Err(CompileError::new(format!(
                "empty or duplicate input ARC `{}`",
                input.id
            )));
        }
    }
    if input_ids.len() != 1 {
        return Err(CompileError::new(
            "an audited SESE Graph must declare exactly one input ARC; validate each object flow as a separate Graph".into(),
        ));
    }
    Ok(input_ids)
}

fn validate_node_decl(
    node: &crate::schema::Node,
    input_ids: &BTreeSet<ArcId>,
    nodes: &mut BTreeSet<NodeId>,
    output_owner: &mut HashMap<ArcId, NodeId>,
) -> Result<(), CompileError> {
    let id = &node.id;
    let err = if id.is_empty() || !nodes.insert(id.clone()) {
        Some(format!("empty or duplicate node id `{id}`"))
    } else if node.operator.is_empty() || node.operator_version.is_empty() {
        Some(format!(
            "node `{id}` must bind an Operator name and version"
        ))
    } else if node.inputs.is_empty() {
        Some(format!("node `{id}` must declare at least one input ARC"))
    } else if node.inputs.iter().collect::<BTreeSet<_>>().len() != node.inputs.len() {
        Some(format!("node `{id}` declares duplicate input ARCs"))
    } else if node.iterator == IteratorKind::Items && node.inputs.len() != 1 {
        Some(format!(
            "items iterator on `{id}` requires exactly one input ARC"
        ))
    } else {
        None
    };
    if let Some(msg) = err {
        return Err(CompileError::new(msg));
    }
    register_node_output(node, input_ids, output_owner)
}

fn register_node_output(
    node: &crate::schema::Node,
    input_ids: &BTreeSet<ArcId>,
    output_owner: &mut HashMap<ArcId, NodeId>,
) -> Result<(), CompileError> {
    let out_id = &node.output.id;
    if out_id.is_empty() || input_ids.contains(out_id) {
        return Err(CompileError::new(format!(
            "ARC `{out_id}` has multiple declarations"
        )));
    }
    if output_owner
        .insert(out_id.clone(), node.id.clone())
        .is_some()
    {
        return Err(CompileError::new(format!(
            "ARC `{out_id}` has multiple node producers"
        )));
    }
    Ok(())
}

fn validate_outputs(
    outputs: &[ArcId],
    output_owner: &HashMap<ArcId, NodeId>,
) -> Result<(), CompileError> {
    if outputs.is_empty() {
        return Err(CompileError::new(
            "graph must declare at least one output ARC".into(),
        ));
    }
    let output_ids: BTreeSet<_> = outputs.iter().collect();
    if output_ids.len() != outputs.len() {
        return Err(CompileError::new(
            "graph declares a duplicate output ARC".into(),
        ));
    }
    if output_ids.len() != 1 {
        return Err(CompileError::new(
            "an audited SESE Graph must declare exactly one output ARC; validate each object flow as a separate Graph".into(),
        ));
    }
    for output in outputs {
        if !output_owner.contains_key(output) {
            return Err(CompileError::new(format!(
                "graph output `{output}` is not produced by a node"
            )));
        }
    }
    Ok(())
}

fn validate_declarations(graph: &Graph) -> Result<GraphIndex, CompileError> {
    if graph.id.is_empty() || graph.version.is_empty() {
        return Err(CompileError::new(
            "graph id and version are required".into(),
        ));
    }
    if graph.nodes.is_empty() {
        return Err(CompileError::new(
            "graph must contain at least one node".into(),
        ));
    }
    let input_ids = validate_inputs(&graph.inputs)?;
    let (mut nodes, mut output_owner) = (BTreeSet::new(), HashMap::new());
    for node in &graph.nodes {
        validate_node_decl(node, &input_ids, &mut nodes, &mut output_owner)?;
    }
    validate_outputs(&graph.outputs, &output_owner)?;
    Ok(GraphIndex {
        input_ids,
        nodes,
        output_owner,
    })
}

fn validate_edge_endpoints(
    graph: &Graph,
    index: &GraphIndex,
    edge: &crate::schema::Edge,
    edge_keys: &mut BTreeSet<(NodeId, ArcId)>,
) -> Result<(), CompileError> {
    if !index.nodes.contains(&edge.from) {
        return Err(CompileError::new(format!(
            "edge references missing source node `{}`",
            edge.from
        )));
    }
    if !index.nodes.contains(&edge.to) {
        return Err(CompileError::new(format!(
            "edge references missing target node `{}`",
            edge.to
        )));
    }
    let from = graph
        .nodes
        .iter()
        .find(|n| n.id == edge.from)
        .expect("validated source");
    let to = graph
        .nodes
        .iter()
        .find(|n| n.id == edge.to)
        .expect("validated target");
    if from.output.id != edge.arc_id {
        return Err(CompileError::new(format!(
            "edge ARC `{}` is not output of `{}`",
            edge.arc_id, edge.from
        )));
    }
    if !to.inputs.contains(&edge.arc_id) {
        return Err(CompileError::new(format!(
            "edge ARC `{}` is not declared input of `{}`",
            edge.arc_id, edge.to
        )));
    }
    if !edge_keys.insert((edge.to.clone(), edge.arc_id.clone())) {
        return Err(CompileError::new(format!(
            "duplicate dependency edge into `{}` for ARC `{}`",
            edge.to, edge.arc_id
        )));
    }
    Ok(())
}

fn collect_external_consumers(
    graph: &Graph,
    index: &GraphIndex,
    edge_keys: &BTreeSet<(NodeId, ArcId)>,
) -> Result<HashMap<ArcId, Vec<NodeId>>, CompileError> {
    let mut external = HashMap::<ArcId, Vec<NodeId>>::new();
    for node in &graph.nodes {
        for input in &node.inputs {
            if index.output_owner.contains_key(input) {
                if !edge_keys.contains(&(node.id.clone(), input.clone())) {
                    return Err(CompileError::new(format!(
                        "node `{}` reads `{input}` without a graph edge",
                        node.id
                    )));
                }
            } else if !index.input_ids.contains(input) {
                return Err(CompileError::new(format!(
                    "node `{}` reads undeclared ARC `{input}`",
                    node.id
                )));
            } else {
                external
                    .entry(input.clone())
                    .or_default()
                    .push(node.id.clone());
            }
        }
    }
    Ok(external)
}

fn wire_edges(graph: &Graph, index: &GraphIndex) -> Result<WiredEdges, CompileError> {
    let mut incoming: HashMap<NodeId, usize> =
        index.nodes.iter().cloned().map(|n| (n, 0)).collect();
    let (mut dependents, mut predecessors) = (
        HashMap::<NodeId, Vec<NodeId>>::new(),
        HashMap::<NodeId, Vec<NodeId>>::new(),
    );
    let mut edge_keys = BTreeSet::new();
    for edge in &graph.edges {
        validate_edge_endpoints(graph, index, edge, &mut edge_keys)?;
        *incoming.get_mut(&edge.to).expect("validated target") += 1;
        dependents
            .entry(edge.from.clone())
            .or_default()
            .push(edge.to.clone());
        predecessors
            .entry(edge.to.clone())
            .or_default()
            .push(edge.from.clone());
    }
    let external_consumers = collect_external_consumers(graph, index, &edge_keys)?;
    for children in dependents.values_mut() {
        children.sort();
    }
    Ok(WiredEdges {
        incoming,
        dependents,
        predecessors,
        external_consumers,
    })
}

fn topo_waves(
    nodes: &BTreeSet<NodeId>,
    mut incoming: HashMap<NodeId, usize>,
    dependents: &HashMap<NodeId, Vec<NodeId>>,
) -> Result<(Vec<NodeId>, Vec<Vec<NodeId>>), CompileError> {
    let mut ready: BTreeSet<NodeId> = incoming
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(id, _)| id.clone())
        .collect();
    let mut order = Vec::with_capacity(nodes.len());
    let mut waves = Vec::new();
    while !ready.is_empty() {
        let wave: Vec<_> = std::mem::take(&mut ready).into_iter().collect();
        for next in &wave {
            order.push(next.clone());
            if let Some(children) = dependents.get(next) {
                for child in children {
                    let count = incoming.get_mut(child).expect("validated target");
                    *count -= 1;
                    if *count == 0 {
                        ready.insert(child.clone());
                    }
                }
            }
        }
        waves.push(wave);
    }
    if order.len() != nodes.len() {
        return Err(CompileError::new("graph contains a cycle".into()));
    }
    Ok((order, waves))
}

fn traverse_nodes(seeds: Vec<NodeId>, adj: &HashMap<NodeId, Vec<NodeId>>) -> BTreeSet<NodeId> {
    let mut seen = BTreeSet::new();
    let mut pending = seeds;
    while let Some(node) = pending.pop() {
        if seen.insert(node.clone()) {
            if let Some(neighbors) = adj.get(&node) {
                pending.extend(neighbors.iter().cloned());
            }
        }
    }
    seen
}

fn verify_source_reachability(
    source_id: &str,
    outputs: &[ArcId],
    index: &GraphIndex,
    dependents: &HashMap<NodeId, Vec<NodeId>>,
    external_consumers: &HashMap<ArcId, Vec<NodeId>>,
) -> Result<(), CompileError> {
    let seeds = external_consumers
        .get(source_id)
        .cloned()
        .unwrap_or_default();
    if seeds.is_empty() {
        return Err(CompileError::new(format!(
            "source ARC `{source_id}` is not consumed by any node"
        )));
    }
    let reachable = traverse_nodes(seeds, dependents);
    let reached = outputs
        .iter()
        .filter(|arc| {
            index
                .output_owner
                .get(*arc)
                .is_some_and(|o| reachable.contains(o))
        })
        .count();
    if reached != 1 {
        return Err(CompileError::new(format!(
            "source ARC `{source_id}` reaches {reached} graph outputs; each source must reach exactly one"
        )));
    }
    Ok(())
}

fn verify_reachability(
    graph: &Graph,
    index: &GraphIndex,
    dependents: &HashMap<NodeId, Vec<NodeId>>,
    predecessors: &HashMap<NodeId, Vec<NodeId>>,
    external_consumers: &HashMap<ArcId, Vec<NodeId>>,
) -> Result<(), CompileError> {
    for source in &graph.inputs {
        verify_source_reachability(
            &source.id,
            &graph.outputs,
            index,
            dependents,
            external_consumers,
        )?;
    }
    let output_owners: Vec<_> = graph
        .outputs
        .iter()
        .filter_map(|arc| index.output_owner.get(arc).cloned())
        .collect();
    let can_reach_output = traverse_nodes(output_owners, predecessors);
    if let Some(dead) = index
        .nodes
        .iter()
        .find(|id| !can_reach_output.contains(*id))
    {
        return Err(CompileError::new(format!(
            "node `{dead}` cannot reach a declared graph output"
        )));
    }
    Ok(())
}
