//! Runtime event journal, error, hook, cancellation, and state-machine types.

use crate::compiler::{CompileError, EffectReplay};
use crate::schema::{ArcId, Identity, NodeId, ValueType};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ArcValue {
    pub id: ArcId,
    pub version: u64,
    pub schema: ValueType,
    pub payload: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    ExecutionStarted {
        identity: Identity,
        graph_id: String,
        graph_version: String,
    },
    NodeScheduled {
        node_id: NodeId,
    },
    NodeStarted {
        node_id: NodeId,
        input_arc_refs: Vec<String>,
    },
    ArcRead {
        node_id: NodeId,
        arc_ref: String,
    },
    OperatorStarted {
        node_id: NodeId,
        invocation_index: Option<usize>,
        operator: String,
        operator_version: String,
        effects: Vec<String>,
        replay: EffectReplay,
    },
    OperatorEventEmitted {
        node_id: NodeId,
        name: String,
        arc_refs: Vec<String>,
    },
    OperatorCompleted {
        node_id: NodeId,
        invocation_index: Option<usize>,
    },
    ArcWritten {
        node_id: NodeId,
        arc_ref: String,
    },
    NodeCompleted {
        node_id: NodeId,
        output_arc_ref: String,
    },
    NodeFailed {
        node_id: NodeId,
        error_kind: ErrorKind,
    },
    StateChanged {
        from: String,
        event: String,
        to: String,
    },
    Cancelled,
    ExecutionCompleted,
    ExecutionFailed {
        error_kind: ErrorKind,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    Graph,
    Input,
    Operator,
    Output,
    Transition,
    Effect,
    Cancelled,
    Hook,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeError {
    pub kind: ErrorKind,
    pub message: String,
}

impl RuntimeError {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RuntimeError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutionFailure {
    pub error: RuntimeError,
    pub journal: Vec<Event>,
}

impl ExecutionFailure {
    pub(crate) fn new(error: RuntimeError, journal: Vec<Event>) -> Self {
        Self { error, journal }
    }
}

impl fmt::Display for ExecutionFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(f)
    }
}

impl std::error::Error for ExecutionFailure {}

pub trait Hook: Send + Sync {
    fn before_node(&self, _node: &str) -> Result<(), String> {
        Ok(())
    }
    fn after_node(&self, _node: &str) -> Result<(), String> {
        Ok(())
    }
    fn on_error(&self, _node: &str, _error: &RuntimeError) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Default)]
pub struct Cancellation {
    cancelled: AtomicBool,
}

impl Cancellation {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

#[derive(Clone, Debug)]
pub struct Transition {
    pub from: String,
    pub event: String,
    pub to: String,
}

#[derive(Clone, Debug)]
pub struct StateMachine {
    states: BTreeSet<String>,
    transitions: BTreeMap<(String, String), String>,
}

impl StateMachine {
    pub fn new(
        states: impl IntoIterator<Item = String>,
        transitions: Vec<Transition>,
    ) -> Result<Self, CompileError> {
        let states: BTreeSet<_> = states.into_iter().collect();
        if states.is_empty() {
            return Err(CompileError::new(
                "state machine must declare states".into(),
            ));
        }
        let mut table = BTreeMap::new();
        for transition in transitions {
            if !states.contains(&transition.from) || !states.contains(&transition.to) {
                return Err(CompileError::new(format!(
                    "transition `{}` -> `{}` references undeclared state",
                    transition.from, transition.to
                )));
            }
            let key = (transition.from, transition.event);
            if table.insert(key.clone(), transition.to).is_some() {
                return Err(CompileError::new(format!(
                    "duplicate transition for `{}` + `{}`",
                    key.0, key.1
                )));
            }
        }
        Ok(Self {
            states,
            transitions: table,
        })
    }

    pub fn apply(
        &self,
        current: &str,
        event: &str,
        journal: &mut Vec<Event>,
    ) -> Result<String, RuntimeError> {
        if !self.states.contains(current) {
            return Err(RuntimeError::new(
                ErrorKind::Transition,
                format!("unknown current state `{current}`"),
            ));
        }
        let next = self
            .transitions
            .get(&(current.to_owned(), event.to_owned()))
            .ok_or_else(|| {
                RuntimeError::new(
                    ErrorKind::Transition,
                    format!("event `{event}` is invalid from state `{current}`"),
                )
            })?;
        journal.push(Event::StateChanged {
            from: current.into(),
            event: event.into(),
            to: next.clone(),
        });
        Ok(next.clone())
    }
}

#[derive(Clone, Debug)]
pub struct ExecutionResult {
    pub identity: Identity,
    pub outputs: HashMap<ArcId, ArcValue>,
    pub journal: Vec<Event>,
}
