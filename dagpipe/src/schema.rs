//! Authoring schema types for DAGPipe graphs, ARCs, selectors, and edges.

use crate::compiler::CompileError;
use crate::policy;
use crate::runtime_types::RuntimeError;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

pub type NodeId = String;
pub type ArcId = String;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Identity {
    pub project_id: String,
    pub graph_id: String,
    pub graph_version: String,
    pub execution_id: String,
    pub attempt_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ValueTypeKind {
    Any,
    Null,
    Boolean,
    Number,
    String,
    Array,
    ArrayOf,
    Object,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum ValueType {
    Any,
    Null,
    Boolean,
    Number,
    String,
    Array,
    ArrayOf(Box<ValueType>),
    Object,
}

impl ValueType {
    pub(crate) fn kind(&self) -> ValueTypeKind {
        match self {
            Self::Any => ValueTypeKind::Any,
            Self::Null => ValueTypeKind::Null,
            Self::Boolean => ValueTypeKind::Boolean,
            Self::Number => ValueTypeKind::Number,
            Self::String => ValueTypeKind::String,
            Self::Array => ValueTypeKind::Array,
            Self::ArrayOf(_) => ValueTypeKind::ArrayOf,
            Self::Object => ValueTypeKind::Object,
        }
    }

    pub(crate) fn item_type(&self) -> Option<&ValueType> {
        match self {
            Self::ArrayOf(item) => Some(item),
            _ => None,
        }
    }

    pub(crate) fn accepts(&self, value: &Value) -> bool {
        policy::value_type_accepts(self, value)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArcContract {
    pub id: ArcId,
    pub schema: ValueType,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Edge {
    pub from: NodeId,
    pub to: NodeId,
    pub arc_id: ArcId,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Selector {
    /// Top-level object keys to retain. Empty means retain all keys.
    pub include: BTreeSet<String>,
    /// Top-level object keys to remove after inclusion.
    pub exclude: BTreeSet<String>,
    #[serde(default)]
    pub predicate: Option<FieldPredicate>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum FieldPredicate {
    Exists {
        field: String,
    },
    Equals {
        field: String,
        value: Value,
    },
    IsType {
        field: String,
        value_type: ValueType,
    },
}

impl FieldPredicate {
    pub(crate) fn matches_object(&self, object: &Map<String, Value>) -> bool {
        match self {
            Self::Exists { field } => object.contains_key(field),
            Self::Equals { field, value } => object.get(field) == Some(value),
            Self::IsType { field, value_type } => object
                .get(field)
                .is_some_and(|value| value_type.accepts(value)),
        }
    }
}

impl Selector {
    pub(crate) fn apply(&self, value: Value) -> Result<Option<Value>, RuntimeError> {
        policy::selector_apply(self, value)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum IteratorKind {
    Whole,
    Items,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Node {
    pub id: NodeId,
    pub operator: String,
    pub operator_version: String,
    pub inputs: Vec<ArcId>,
    pub output: ArcContract,
    pub input_selector: Selector,
    pub output_selector: Selector,
    pub iterator: IteratorKind,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Graph {
    pub id: String,
    pub version: String,
    pub inputs: Vec<ArcContract>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub outputs: Vec<ArcId>,
}

pub fn parse_graph_json(source: &str) -> Result<Graph, CompileError> {
    serde_json::from_str(source)
        .map_err(|error| CompileError::new(format!("invalid graph JSON: {error}")))
}

/// Small convenience helper for graphs assembled in code.
pub fn edge(from: &str, to: &str, arc_id: &str) -> Edge {
    Edge {
        from: from.into(),
        to: to.into(),
        arc_id: arc_id.into(),
    }
}
