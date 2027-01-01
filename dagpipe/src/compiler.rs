//! Operator trait, registry, and immutable graph compilation.

use crate::policy;
use crate::schema::{ArcContract, ArcId, Graph, Identity, Node, NodeId, ValueType};
use crate::topology::graph_topology;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EffectReplay {
    Replayable,
    Idempotent,
    NonReplayable,
    RequiresConfirmation,
}

pub trait Operator: Send + Sync {
    fn name(&self) -> &'static str;
    fn version(&self) -> &'static str;
    fn input_type(&self) -> ValueType {
        ValueType::Any
    }
    fn output_type(&self) -> ValueType {
        ValueType::Any
    }
    fn effects(&self) -> &'static [&'static str] {
        &[]
    }
    fn replay(&self) -> EffectReplay {
        policy::default_replay(self.effects())
    }
    fn declared_events(&self) -> &'static [&'static str] {
        &[]
    }
    fn emitted_events(&self, _output: &Value) -> Vec<OperatorEvent> {
        Vec::new()
    }
    fn execute(&self, input: Value, context: &OperatorContext) -> Result<Value, String>;
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct OperatorEvent {
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperatorContext {
    pub identity: Identity,
    pub node_id: NodeId,
}

#[derive(Default, Clone)]
pub struct Registry {
    operators: HashMap<(String, String), Arc<dyn Operator>>,
}

impl Registry {
    pub fn register(&mut self, operator: impl Operator + 'static) -> Result<(), CompileError> {
        let name = operator.name().to_owned();
        let version = operator.version().to_owned();
        let key = (name.clone(), version.clone());
        if self.operators.contains_key(&key) {
            return Err(CompileError::new(format!(
                "duplicate operator `{name}@{version}`"
            )));
        }
        self.operators.insert(key, Arc::new(operator));
        Ok(())
    }
}

#[derive(Clone)]
pub(crate) struct CompiledNode {
    pub(crate) node: Node,
    pub(crate) operator: Arc<dyn Operator>,
    pub(crate) effects: Vec<String>,
    pub(crate) declared_events: BTreeSet<String>,
}

/// Opaque immutable graph. Fields stay private so callers cannot mutate runtime topology.
#[derive(Clone)]
pub struct CompiledGraph {
    pub(crate) id: String,
    pub(crate) version: String,
    pub(crate) inputs: Vec<ArcContract>,
    pub(crate) nodes: BTreeMap<NodeId, CompiledNode>,
    pub(crate) order: Vec<NodeId>,
    pub(crate) waves: Vec<Vec<NodeId>>,
    pub(crate) outputs: Vec<ArcId>,
}

impl CompiledGraph {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn version(&self) -> &str {
        &self.version
    }
    pub fn node_ids(&self) -> impl Iterator<Item = &str> {
        self.order.iter().map(String::as_str)
    }
}

impl fmt::Debug for CompiledGraph {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompiledGraph")
            .field("id", &self.id)
            .field("version", &self.version)
            .field("node_ids", &self.order)
            .field("waves", &self.waves)
            .field("outputs", &self.outputs)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompileError {
    pub message: String,
}

impl CompileError {
    pub(crate) fn new(message: String) -> Self {
        Self { message }
    }
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CompileError {}

fn validate_declared_events(
    node_id: &str,
    events: &[&str],
) -> Result<BTreeSet<String>, CompileError> {
    if events.len() > policy::MAX_OPERATOR_EVENT_COUNT {
        return Err(CompileError::new(format!(
            "node `{node_id}` declares too many operator events"
        )));
    }
    let mut declared = BTreeSet::new();
    for event_name in events {
        if !policy::valid_operator_event_id(event_name)
            || !declared.insert((*event_name).to_owned())
        {
            return Err(CompileError::new(format!(
                "node `{node_id}` declares an invalid or duplicate operator event identifier"
            )));
        }
    }
    Ok(declared)
}

fn compile_node(
    node: &Node,
    registry: &Registry,
    capabilities: &BTreeSet<String>,
) -> Result<CompiledNode, CompileError> {
    let operator_key = (node.operator.clone(), node.operator_version.clone());
    let operator = registry
        .operators
        .get(&operator_key)
        .cloned()
        .ok_or_else(|| {
            CompileError::new(format!(
                "node `{}` references missing operator `{}@{}`",
                node.id, node.operator, node.operator_version
            ))
        })?;
    if !policy::output_contract_ok(&node.iterator, &operator.output_type(), &node.output.schema) {
        return Err(CompileError::new(format!(
            "node `{}` output contract is incompatible with operator `{}`",
            node.id, node.operator
        )));
    }
    let declared_events = validate_declared_events(&node.id, operator.declared_events())?;
    for effect in operator.effects() {
        if !capabilities.contains(*effect) {
            return Err(CompileError::new(format!(
                "node `{}` requires undeclared capability `{effect}`",
                node.id
            )));
        }
    }
    let effects = operator.effects().iter().map(|s| (*s).to_owned()).collect();
    Ok(CompiledNode {
        node: node.clone(),
        operator,
        effects,
        declared_events,
    })
}

fn validate_node_inputs(
    node: &CompiledNode,
    nodes: &BTreeMap<NodeId, CompiledNode>,
    graph_inputs: &[ArcContract],
) -> Result<(), CompileError> {
    let source_types: Vec<_> = node
        .node
        .inputs
        .iter()
        .map(|input| {
            nodes
                .values()
                .find(|candidate| candidate.node.output.id == *input)
                .map(|candidate| candidate.node.output.schema.clone())
                .or_else(|| {
                    graph_inputs
                        .iter()
                        .find(|decl| decl.id == *input)
                        .map(|decl| decl.schema.clone())
                })
                .expect("input validated")
        })
        .collect();
    if !policy::input_contract_ok(
        &node.node.iterator,
        &source_types,
        &node.operator.input_type(),
    ) {
        return Err(CompileError::new(format!(
            "node `{}` input binding is incompatible with operator `{}` input",
            node.node.id, node.node.operator
        )));
    }
    Ok(())
}

pub fn compile(
    graph: Graph,
    registry: &Registry,
    capabilities: &BTreeSet<String>,
) -> Result<CompiledGraph, CompileError> {
    let topology = graph_topology(&graph)?;
    let mut nodes = BTreeMap::new();
    for node in &graph.nodes {
        nodes.insert(node.id.clone(), compile_node(node, registry, capabilities)?);
    }
    for node in nodes.values() {
        validate_node_inputs(node, &nodes, &graph.inputs)?;
    }
    Ok(CompiledGraph {
        id: graph.id,
        version: graph.version,
        inputs: graph.inputs,
        nodes,
        order: topology.order,
        waves: topology.waves,
        outputs: graph.outputs,
    })
}
