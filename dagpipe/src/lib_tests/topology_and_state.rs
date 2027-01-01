use super::*;

#[test]
fn compile_rejects_missing_operator_and_cycle() {
    let mut graph = simple_graph();
    graph.nodes[0].operator = "missing".into();
    assert!(compile(graph, &registry(), &BTreeSet::new())
        .unwrap_err()
        .message
        .contains("missing operator"));
    let mut graph = simple_graph();
    graph.nodes.push(Node {
        id: "second".into(),
        operator: "copy".into(),
        operator_version: "1".into(),
        inputs: vec!["result".into()],
        output: ArcContract {
            id: "result-2".into(),
            schema: ValueType::Object,
        },
        input_selector: Selector::default(),
        output_selector: Selector::default(),
        iterator: IteratorKind::Whole,
    });
    graph.nodes[0].inputs = vec!["result-2".into()];
    graph.edges = vec![
        edge("copy-node", "second", "result"),
        edge("second", "copy-node", "result-2"),
    ];
    graph.outputs = vec!["result-2".into()];
    assert!(compile(graph, &registry(), &BTreeSet::new())
        .unwrap_err()
        .message
        .contains("cycle"));
}

#[test]
fn graph_topology_returns_waves_and_rejects_cycles_or_dead_nodes() {
    let graph = simple_graph();
    let plan = graph_topology(&graph).unwrap();
    assert_eq!(plan.order, ["copy-node"]);
    assert_eq!(plan.waves, [vec!["copy-node".to_owned()]]);

    let mut cyclic = graph.clone();
    cyclic.nodes.push(Node {
        id: "second".into(),
        operator: "copy".into(),
        operator_version: "1".into(),
        inputs: vec!["result".into()],
        output: ArcContract {
            id: "result-2".into(),
            schema: ValueType::Object,
        },
        input_selector: Selector::default(),
        output_selector: Selector::default(),
        iterator: IteratorKind::Whole,
    });
    cyclic.nodes[0].inputs = vec!["result-2".into()];
    cyclic.edges = vec![
        edge("copy-node", "second", "result"),
        edge("second", "copy-node", "result-2"),
    ];
    cyclic.outputs = vec!["result-2".into()];
    assert!(graph_topology(&cyclic)
        .unwrap_err()
        .message
        .contains("cycle"));

    let mut dead = graph;
    dead.nodes.push(Node {
        id: "dead".into(),
        operator: "not-resolved-by-topology".into(),
        operator_version: "1".into(),
        inputs: vec!["source".into()],
        output: ArcContract {
            id: "dead-output".into(),
            schema: ValueType::Any,
        },
        input_selector: Selector::default(),
        output_selector: Selector::default(),
        iterator: IteratorKind::Whole,
    });
    assert!(graph_topology(&dead)
        .unwrap_err()
        .message
        .contains("cannot reach a declared graph output"));
}

#[test]
fn graph_topology_requires_a_sese_graph_per_object_source() {
    assert!(graph_topology(&simple_graph()).is_ok());

    let mut scalar_payload = simple_graph();
    scalar_payload.inputs[0].schema = ValueType::String;
    assert!(graph_topology(&scalar_payload).is_ok());

    let mut multiple_sources = simple_graph();
    multiple_sources.inputs.push(ArcContract {
        id: "object-b".into(),
        schema: ValueType::Object,
    });
    assert!(graph_topology(&multiple_sources)
        .unwrap_err()
        .message
        .contains("exactly one input ARC; validate each object flow as a separate Graph"));

    let mut multiple_sinks = simple_graph();
    let mut extra_sink = multiple_sinks.nodes[0].clone();
    extra_sink.id = "extra-sink".into();
    extra_sink.inputs = vec!["result".into()];
    extra_sink.output.id = "extra-result".into();
    multiple_sinks.nodes.push(extra_sink);
    multiple_sinks
        .edges
        .push(edge("copy-node", "extra-sink", "result"));
    multiple_sinks.outputs.push("extra-result".into());
    assert!(graph_topology(&multiple_sinks)
        .unwrap_err()
        .message
        .contains("exactly one output ARC; validate each object flow as a separate Graph"));
}

#[test]
fn json_parse_rejects_invalid_graph_shape() {
    assert!(parse_graph_json("{\"nodes\": [}")
        .unwrap_err()
        .message
        .contains("invalid graph JSON"));
    let graph = simple_graph();
    let encoded = serde_json::to_string(&graph).unwrap();
    assert_eq!(parse_graph_json(&encoded).unwrap(), graph);
}

struct NeedsNetwork;
impl Operator for NeedsNetwork {
    fn name(&self) -> &'static str {
        "needs_network"
    }
    fn version(&self) -> &'static str {
        "1"
    }
    fn effects(&self) -> &'static [&'static str] {
        &["network.http"]
    }
    fn execute(&self, input: Value, _: &OperatorContext) -> Result<Value, String> {
        Ok(input)
    }
}

#[test]
fn effectful_operator_defaults_to_confirmation_for_replay() {
    let mut graph = simple_graph();
    graph.nodes[0].operator = "needs_network".into();
    let mut registry = Registry::default();
    registry.register(NeedsNetwork).unwrap();
    let capabilities = BTreeSet::from(["network.http".to_owned()]);
    let compiled = compile(graph.clone(), &registry, &capabilities).unwrap();
    let result = Runtime::new(capabilities)
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"request": true}))]),
            &Cancellation::default(),
        )
        .unwrap();
    assert!(result.journal.iter().any(|event| matches!(
        event,
        Event::OperatorStarted {
            replay: EffectReplay::RequiresConfirmation,
            ..
        }
    )));
}

#[test]
fn compiler_rejects_missing_arc_and_ungranted_effect() {
    let mut graph = simple_graph();
    graph.nodes[0].inputs = vec!["unknown".into()];
    assert!(compile(graph, &registry(), &BTreeSet::new())
        .unwrap_err()
        .message
        .contains("undeclared ARC"));

    let mut registry = Registry::default();
    registry.register(NeedsNetwork).unwrap();
    let graph = Graph {
        id: "effect".into(),
        version: "1".into(),
        inputs: vec![ArcContract {
            id: "source".into(),
            schema: ValueType::Object,
        }],
        nodes: vec![Node {
            id: "call".into(),
            operator: "needs_network".into(),
            operator_version: "1".into(),
            inputs: vec!["source".into()],
            output: ArcContract {
                id: "result".into(),
                schema: ValueType::Any,
            },
            input_selector: Selector::default(),
            output_selector: Selector::default(),
            iterator: IteratorKind::Whole,
        }],
        edges: vec![],
        outputs: vec!["result".into()],
    };
    assert!(compile(graph, &registry, &BTreeSet::new())
        .unwrap_err()
        .message
        .contains("network.http"));
}

#[test]
fn failed_execution_returns_journal_facts() {
    let mut graph = simple_graph();
    graph.nodes[0].operator = "fail".into();
    let mut registry = Registry::default();
    registry.register(FailOp).unwrap();
    let compiled = compile(graph.clone(), &registry, &BTreeSet::new()).unwrap();
    let failure = Runtime::new(BTreeSet::new())
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"ok":true}))]),
            &Cancellation::default(),
        )
        .unwrap_err();
    assert_eq!(failure.error.kind, ErrorKind::Operator);
    assert!(failure
        .journal
        .iter()
        .any(|event| matches!(event, Event::OperatorStarted { .. })));
    assert!(failure
        .journal
        .iter()
        .any(|event| matches!(event, Event::NodeFailed { .. })));
    assert!(matches!(
        failure.journal.last(),
        Some(Event::ExecutionFailed {
            error_kind: ErrorKind::Operator
        })
    ));
}

#[test]
fn state_machine_rejects_undeclared_transition_and_allows_retry_event() {
    let machine = StateMachine::new(
        ["ready".into(), "running".into(), "failed".into()],
        vec![
            Transition {
                from: "ready".into(),
                event: "start".into(),
                to: "running".into(),
            },
            Transition {
                from: "failed".into(),
                event: "retry".into(),
                to: "ready".into(),
            },
        ],
    )
    .unwrap();
    let mut journal = vec![];
    assert_eq!(
        machine.apply("ready", "start", &mut journal).unwrap(),
        "running"
    );
    assert!(
        machine
            .apply("running", "retry", &mut journal)
            .unwrap_err()
            .kind
            == ErrorKind::Transition
    );
    assert_eq!(
        machine.apply("failed", "retry", &mut journal).unwrap(),
        "ready"
    );
}
