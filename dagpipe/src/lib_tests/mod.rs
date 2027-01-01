mod contracts;
mod hooks_and_cancel;
mod parallel;
mod topology_and_state;

use super::*;
use serde_json::json;
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::sync::Barrier;
use std::time::Duration;

struct CopyOp;
impl Operator for CopyOp {
    fn name(&self) -> &'static str {
        "copy"
    }
    fn version(&self) -> &'static str {
        "1"
    }
    fn execute(&self, input: Value, _: &OperatorContext) -> Result<Value, String> {
        Ok(input)
    }
}

struct CopyV2;
impl Operator for CopyV2 {
    fn name(&self) -> &'static str {
        "copy"
    }
    fn version(&self) -> &'static str {
        "2"
    }
    fn execute(&self, input: Value, _: &OperatorContext) -> Result<Value, String> {
        Ok(input)
    }
}

struct EventOp {
    declaration: &'static [&'static str],
    event_name: &'static str,
}
impl Operator for EventOp {
    fn name(&self) -> &'static str {
        "event"
    }
    fn version(&self) -> &'static str {
        "1"
    }
    fn declared_events(&self) -> &'static [&'static str] {
        self.declaration
    }
    fn emitted_events(&self, _: &Value) -> Vec<OperatorEvent> {
        vec![OperatorEvent {
            name: self.event_name.into(),
        }]
    }
    fn execute(&self, input: Value, _: &OperatorContext) -> Result<Value, String> {
        Ok(input)
    }
}

fn identity(graph: &Graph) -> Identity {
    Identity {
        project_id: "demo".into(),
        graph_id: graph.id.clone(),
        graph_version: graph.version.clone(),
        execution_id: "e1".into(),
        attempt_id: "a1".into(),
    }
}
fn simple_graph() -> Graph {
    Graph {
        id: "g".into(),
        version: "1".into(),
        inputs: vec![ArcContract {
            id: "source".into(),
            schema: ValueType::Object,
        }],
        nodes: vec![Node {
            id: "copy-node".into(),
            operator: "copy".into(),
            operator_version: "1".into(),
            inputs: vec!["source".into()],
            output: ArcContract {
                id: "result".into(),
                schema: ValueType::Object,
            },
            input_selector: Selector::default(),
            output_selector: Selector::default(),
            iterator: IteratorKind::Whole,
        }],
        edges: vec![],
        outputs: vec!["result".into()],
    }
}
fn registry() -> Registry {
    let mut r = Registry::default();
    r.register(CopyOp).unwrap();
    r
}

#[test]
fn graph_binds_exact_operator_version() {
    let mut operators = Registry::default();
    operators.register(CopyOp).unwrap();
    operators.register(CopyV2).unwrap();
    let mut graph = simple_graph();
    graph.nodes[0].operator_version = "2".into();
    compile(graph.clone(), &operators, &BTreeSet::new()).unwrap();

    graph.nodes[0].operator_version = "3".into();
    let error = compile(graph, &operators, &BTreeSet::new()).unwrap_err();
    assert!(error.message.contains("missing operator `copy@3`"));

    assert!(operators
        .register(CopyOp)
        .unwrap_err()
        .message
        .contains("copy@1"));
}

#[test]
fn operator_cannot_emit_undeclared_event_or_write_its_arc() {
    let mut operators = Registry::default();
    operators
        .register(EventOp {
            declaration: &["approved"],
            event_name: "secret-payload-value",
        })
        .unwrap();
    let mut graph = simple_graph();
    graph.nodes[0].operator = "event".into();
    let compiled = compile(graph.clone(), &operators, &BTreeSet::new()).unwrap();
    let error = Runtime::new(BTreeSet::new())
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"value":1}))]),
            &Cancellation::default(),
        )
        .unwrap_err();

    assert_eq!(error.error.kind, ErrorKind::Operator);
    assert!(!error.journal.iter().any(|event| matches!(
        event,
        Event::OperatorEventEmitted { .. } | Event::ArcWritten { .. }
    )));
}

#[test]
fn compiler_rejects_invalid_or_duplicate_operator_event_declarations() {
    for declaration in [&["Bad" as &str][..], &["same", "same"][..]] {
        let mut operators = Registry::default();
        operators
            .register(EventOp {
                declaration,
                event_name: "same",
            })
            .unwrap();
        let mut graph = simple_graph();
        graph.nodes[0].operator = "event".into();
        let error = compile(graph, &operators, &BTreeSet::new()).unwrap_err();
        assert!(error
            .message
            .contains("invalid or duplicate operator event"));
    }
}

fn parallel_graph(first_operator: &str, second_operator: &str) -> Graph {
    Graph {
        id: "parallel".into(),
        version: "1".into(),
        inputs: vec![ArcContract {
            id: "source".into(),
            schema: ValueType::Object,
        }],
        nodes: vec![
            Node {
                id: "z-sibling".into(),
                operator: second_operator.into(),
                operator_version: "1".into(),
                inputs: vec!["source".into()],
                output: ArcContract {
                    id: "z-output".into(),
                    schema: ValueType::Object,
                },
                input_selector: Selector::default(),
                output_selector: Selector::default(),
                iterator: IteratorKind::Whole,
            },
            Node {
                id: "a-sibling".into(),
                operator: first_operator.into(),
                operator_version: "1".into(),
                inputs: vec!["source".into()],
                output: ArcContract {
                    id: "a-output".into(),
                    schema: ValueType::Object,
                },
                input_selector: Selector::default(),
                output_selector: Selector::default(),
                iterator: IteratorKind::Whole,
            },
            Node {
                id: "join".into(),
                operator: "copy".into(),
                operator_version: "1".into(),
                inputs: vec!["a-output".into(), "z-output".into()],
                output: ArcContract {
                    id: "result".into(),
                    schema: ValueType::Array,
                },
                input_selector: Selector::default(),
                output_selector: Selector::default(),
                iterator: IteratorKind::Whole,
            },
        ],
        edges: vec![
            edge("a-sibling", "join", "a-output"),
            edge("z-sibling", "join", "z-output"),
        ],
        outputs: vec!["result".into()],
    }
}

struct FailOp;
impl Operator for FailOp {
    fn name(&self) -> &'static str {
        "fail"
    }
    fn version(&self) -> &'static str {
        "1"
    }
    fn execute(&self, _: Value, _: &OperatorContext) -> Result<Value, String> {
        Err("expected failure".into())
    }
}
