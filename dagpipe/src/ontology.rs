//! Bind a declared object relation or a single-token flow once. No JSON
//! conversion of native states (including borrows and file locks).
use super::*;

mod chips;
#[doc(hidden)]
pub mod compat_ops;
mod index;
pub mod operators;
#[doc(hidden)]
pub mod sealed_ops;
#[doc(hidden)]
pub use chips::typed_circuit;
pub use chips::{bind_chips, gate, Chip, Effect, FixedChips, StaticChain};
pub use chips::{CompositeChip, TypedChip};
pub(crate) use index::compile as compile_index;
pub use index::{Actions, BoundRelation, Ontology, Relation, Transitions};
pub use operators::{
    arith, budget, cmp, compat, flag_lut, fold, fsm, geometry, graph, identity, logic, lut, mux,
    parse_gate, range, ring_dedup, sealed, timer,
};
pub use table_engine::TransitionRule;

#[derive(Debug)]
pub struct ObjectRule {
    pub object: &'static str,
    pub id_field: &'static str,
    pub authority_store: &'static str,
    pub derived_views: &'static str,
    pub owner: &'static str,
    pub stateful: bool,
}
impl ObjectRule {
    fn valid(&self) -> bool {
        [self.object, self.id_field, self.owner, self.authority_store]
            .iter()
            .all(|s| !s.trim().is_empty())
    }
    pub const fn new(
        object: &'static str,
        id_field: &'static str,
        authority_store: &'static str,
        derived_views: &'static str,
        owner: &'static str,
        stateful: bool,
    ) -> Self {
        Self {
            object,
            id_field,
            authority_store,
            derived_views,
            owner,
            stateful,
        }
    }
}
pub struct RelationRule {
    pub from: &'static str,
    pub relation: &'static str,
    pub to: &'static str,
    pub cardinality: &'static str,
    pub direction: &'static str,
}

/// A downward one-to-many ownership edge with both IDs in one envelope.
#[derive(Debug)]
pub struct Ownership<'a> {
    parent: &'a ObjectRule,
    child: &'a ObjectRule,
}
impl<'a> Ownership<'a> {
    /// Resolve exactly one directed relation and both object declarations.
    /// Other child types may share the same parent and relation name.
    pub fn load(
        objects: &'a [ObjectRule],
        relations: &[RelationRule],
        parent: &str,
        child: &str,
    ) -> Result<Self, &'static str> {
        let edge = table_engine::find_rule(relations, |r| {
            (r.from, r.relation, r.to) == (parent, "owns", child)
        })?
        .ok_or("ONTOLOGY_RELATION_MISSING")?;
        Self::bind(object(objects, parent)?, edge, object(objects, child)?)
    }
    pub fn bind(
        parent: &'a ObjectRule,
        edge: &RelationRule,
        child: &'a ObjectRule,
    ) -> Result<Self, &'static str> {
        if (edge.from, edge.relation, edge.to, edge.direction)
            != (parent.object, "owns", child.object, "downward")
            || *index::cardinality(edge.cardinality)?.start() != 0
        {
            return Err("ONTOLOGY_INVALID_OWNERSHIP_EDGE");
        }
        if parent.id_field == child.id_field || !parent.valid() || !child.valid() {
            return Err("ONTOLOGY_INVALID_OWNERSHIP_PORT");
        }
        Ok(Self { parent, child })
    }
    pub fn parent(&self) -> &'a ObjectRule {
        self.parent
    }
    pub fn child(&self) -> &'a ObjectRule {
        self.child
    }
    pub fn keys<'v>(&self, input: &'v Value) -> Result<(&'v str, &'v str), &'static str> {
        let read = |field: &'static str| {
            input
                .get(field)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or(field)
        };
        Ok((read(self.parent.id_field)?, read(self.child.id_field)?))
    }
}

fn object<'a>(objects: &'a [ObjectRule], name: &str) -> Result<&'a ObjectRule, &'static str> {
    table_engine::find_rule(objects, |o| o.object == name)?.ok_or("ONTOLOGY_OBJECT_MISSING")
}

/// A trusted signature for an object that must pass through every named
/// operator, unchanged between stages. Node IDs and internal ARC names are local.
pub struct ObjectFlow<'a> {
    pub input: &'a str,
    pub output: &'a str,
    pub steps: &'a [(&'a str, &'a str)],
}
impl ObjectFlow<'_> {
    pub fn validate(&self, graph: &Graph) -> Result<(), CompileError> {
        let topology = graph_topology(graph)?;
        if graph.inputs[0].id != self.input
            || graph.outputs[0] != self.output
            || topology.order.len() != self.steps.len()
        {
            return Err(CompileError::new(format!(
                "{}: object ports or required stage count mismatch",
                graph.id
            )));
        }
        let nodes: BTreeMap<_, _> = graph.nodes.iter().map(|n| (&n.id, n)).collect();
        let mut port = self.input;
        for (id, expected) in topology.order.iter().zip(self.steps) {
            let n = nodes[id];
            if (n.operator.as_str(), n.operator_version.as_str()) != *expected
                || n.inputs.len() != 1
                || n.inputs[0] != port
                || n.iterator != IteratorKind::Whole
                || n.input_selector != Selector::default()
                || n.output_selector != Selector::default()
            {
                return Err(CompileError::new(format!(
                    "{}:{id}: expected {}@{} from {port} without projection",
                    graph.id, expected.0, expected.1
                )));
            }
            port = &n.output.id;
        }
        Ok(())
    }
    pub fn compile(
        &self,
        graph: Graph,
        registry: &Registry,
        capabilities: &BTreeSet<String>,
    ) -> Result<CompiledGraph, CompileError> {
        self.validate(&graph)?;
        compile(graph, registry, capabilities)
    }
}

pub struct Inspection {
    pub graph: Graph,
    pub execution: Vec<ExecutionStep>,
}
#[derive(Serialize)]
pub struct ExecutionStep {
    pub chip: String,
    pub effect: Option<Effect>,
}

/// Immutable native-state DAG. Only the scheduler owns the compiled order.
pub struct CompiledChain<C, S, O, const N: usize> {
    layout: Arc<Layout<N>>,
    steps: [table_engine::Step<C, S, O>; N],
}
struct Layout<const N: usize> {
    effects: BTreeMap<String, Effect>,
    graph: Graph,
    order: [usize; N],
}
impl<C, S, O, const N: usize> CompiledChain<C, S, O, N> {
    /// Only semantic chips declare effects. Legacy rows have no annotation.
    pub fn effect(&self, node: &str) -> Option<Effect> {
        self.layout.effects.get(node).copied()
    }
    /// The graph that produced the execution order, for inspection and export.
    pub fn graph(&self) -> &Graph {
        &self.layout.graph
    }
    pub fn inspect(&self) -> Inspection {
        Inspection {
            graph: self.graph().clone(),
            execution: self
                .execution_order()
                .map(|chip| ExecutionStep {
                    chip: chip.into(),
                    effect: self.effect(chip),
                })
                .collect(),
        }
    }
    pub fn execution_order(&self) -> impl Iterator<Item = &str> {
        self.layout
            .order
            .iter()
            .map(|&i| self.graph().nodes[i].id.as_str())
    }

    #[inline(always)]
    pub fn run(&self, context: &C, input: S) -> Result<O, String> {
        let steps = &self.steps;
        table_engine::execute(steps, context, input)
    }
}

/// Compile typed (chip, input ARC, output ARC, function) rows. The same
/// topology verifier as JSON DAGs orders the linear, move-only success path.
/// Early refusal and completion return to the caller through ControlFlow.
pub fn bind_chain<C, S, O, const N: usize>(
    id: &str,
    input: &str,
    output: &str,
    rows: [(&str, &str, &str, table_engine::Step<C, S, O>); N],
) -> Result<CompiledChain<C, S, O, N>, CompileError> {
    let layout = Arc::new(layout(
        id,
        input,
        output,
        rows.map(|(name, from, to, _)| (name, from, to)),
    )?);
    Ok(CompiledChain {
        steps: layout.order.map(|i| rows[i].3),
        layout,
    })
}

fn layout<const N: usize>(
    id: &str,
    input: &str,
    output: &str,
    rows: [(&str, &str, &str); N],
) -> Result<Layout<N>, CompileError> {
    let graph = chain_graph(id, input, output, &rows);
    let order = graph_topology(&graph)?.order;
    let indices: BTreeMap<_, _> = rows.iter().enumerate().map(|(i, r)| (r.0, i)).collect();
    Ok(Layout {
        effects: BTreeMap::new(),
        graph,
        order: std::array::from_fn(|i| indices[order[i].as_str()]),
    })
}

/// Authoring graph for both the host compiler and dynamically bound chains.
/// Call graph_topology before consuming an untrusted declaration.
pub fn chain_graph(id: &str, input: &str, output: &str, rows: &[(&str, &str, &str)]) -> Graph {
    let arc = |name: &str| ArcContract {
        id: name.into(),
        schema: ValueType::Any,
    };
    let mut graph = Graph {
        id: id.into(),
        version: "1".into(),
        inputs: vec![arc(input)],
        outputs: vec![output.into()],
        nodes: Vec::with_capacity(rows.len()),
        edges: vec![],
    };
    let mut producers = BTreeMap::new();
    for &(name, from, to) in rows {
        graph.nodes.push(Node {
            id: name.into(),
            operator: name.into(),
            operator_version: "1".into(),
            inputs: vec![from.into()],
            output: arc(to),
            input_selector: Selector::default(),
            output_selector: Selector::default(),
            iterator: IteratorKind::Whole,
        });
        producers.insert(to, name);
    }
    for &(name, from, _) in rows {
        if let Some(parent) = producers.get(from) {
            graph.edges.push(edge(parent, name, from));
        }
    }
    graph
}
