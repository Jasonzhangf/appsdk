//! Small deterministic DAG runtime.
//!
//! The compiler is the only path from an authoring [`Graph`] to execution. The
//! resulting [`CompiledGraph`] owns a frozen topology and resolved operators;
//! operators receive values, not access to the ARC store or scheduler.

use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub mod catalog;
mod compiler;
pub mod ontology;
mod policy;
mod runtime;
mod runtime_exec;
mod runtime_items;
mod runtime_types;
mod schema;
#[path = "graph.rs"]
mod topology;

pub use compiler::{
    compile, CompileError, CompiledGraph, EffectReplay, Operator, OperatorContext, OperatorEvent,
    Registry,
};
pub use ontology::operators;
pub use ontology::{
    arith, budget, cmp, compat, flag_lut, fold, fsm, gate, geometry, graph, identity, logic, lut,
    mux, parse_gate, range, ring_dedup, sealed, timer,
};
pub use runtime::Runtime;
pub use runtime_types::{
    ArcValue, Cancellation, ErrorKind, Event, ExecutionFailure, ExecutionResult, Hook,
    RuntimeError, StateMachine, Transition,
};
pub use schema::{
    edge, parse_graph_json, ArcContract, ArcId, Edge, FieldPredicate, Graph, Identity,
    IteratorKind, Node, NodeId, Selector, ValueType,
};
pub use topology::{graph_topology, GraphTopology};

#[cfg(test)]
#[path = "lib_tests/mod.rs"]
mod tests;
