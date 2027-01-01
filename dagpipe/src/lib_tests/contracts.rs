use super::*;

struct ObjectOnly;
impl Operator for ObjectOnly {
    fn name(&self) -> &'static str {
        "object_only"
    }
    fn version(&self) -> &'static str {
        "1"
    }
    fn input_type(&self) -> ValueType {
        ValueType::Object
    }
    fn output_type(&self) -> ValueType {
        ValueType::Object
    }
    fn execute(&self, input: Value, _: &OperatorContext) -> Result<Value, String> {
        Ok(input)
    }
}

struct WrongStringOutput;
impl Operator for WrongStringOutput {
    fn name(&self) -> &'static str {
        "wrong_string_output"
    }
    fn version(&self) -> &'static str {
        "1"
    }
    fn input_type(&self) -> ValueType {
        ValueType::Object
    }
    fn output_type(&self) -> ValueType {
        ValueType::String
    }
    fn execute(&self, _: Value, _: &OperatorContext) -> Result<Value, String> {
        Ok(json!({"not": "a string"}))
    }
}

#[test]
fn runtime_enforces_operator_contracts_when_arc_schema_is_any() {
    let mut graph = simple_graph();
    graph.inputs[0].schema = ValueType::Any;
    graph.nodes[0].operator = "object_only".into();
    let mut object_registry = Registry::default();
    object_registry.register(ObjectOnly).unwrap();
    let compiled = compile(graph.clone(), &object_registry, &BTreeSet::new()).unwrap();
    let failure = Runtime::new(BTreeSet::new())
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!(42))]),
            &Cancellation::default(),
        )
        .unwrap_err();
    assert_eq!(failure.error.kind, ErrorKind::Input);

    let mut graph = simple_graph();
    graph.nodes[0].operator = "wrong_string_output".into();
    graph.nodes[0].output.schema = ValueType::Any;
    let mut registry = Registry::default();
    registry.register(WrongStringOutput).unwrap();
    let compiled = compile(graph.clone(), &registry, &BTreeSet::new()).unwrap();
    let failure = Runtime::new(BTreeSet::new())
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"valid": "input"}))]),
            &Cancellation::default(),
        )
        .unwrap_err();
    assert_eq!(failure.error.kind, ErrorKind::Output);
}

#[test]
fn items_iterator_enforces_each_operator_output_contract() {
    let mut graph = simple_graph();
    graph.inputs[0].schema = ValueType::ArrayOf(Box::new(ValueType::Object));
    graph.nodes[0].operator = "wrong_string_output".into();
    graph.nodes[0].iterator = IteratorKind::Items;
    graph.nodes[0].output.schema = ValueType::Array;
    let mut registry = Registry::default();
    registry.register(WrongStringOutput).unwrap();
    let compiled = compile(graph.clone(), &registry, &BTreeSet::new()).unwrap();
    let failure = Runtime::new(BTreeSet::new())
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!([{"valid": "input"}]))]),
            &Cancellation::default(),
        )
        .unwrap_err();
    assert_eq!(failure.error.kind, ErrorKind::Output);
}

struct NumberOutput;
impl Operator for NumberOutput {
    fn name(&self) -> &'static str {
        "number_output"
    }
    fn version(&self) -> &'static str {
        "1"
    }
    fn input_type(&self) -> ValueType {
        ValueType::Object
    }
    fn output_type(&self) -> ValueType {
        ValueType::Number
    }
    fn execute(&self, _: Value, _: &OperatorContext) -> Result<Value, String> {
        Ok(json!(5))
    }
}

#[test]
fn output_selector_failures_are_classified_as_output_errors() {
    let mut graph = simple_graph();
    graph.nodes[0].operator = "number_output".into();
    graph.nodes[0].output.schema = ValueType::Number;
    graph.nodes[0]
        .output_selector
        .include
        .insert("value".into());
    let mut registry = Registry::default();
    registry.register(NumberOutput).unwrap();
    let compiled = compile(graph.clone(), &registry, &BTreeSet::new()).unwrap();
    let failure = Runtime::new(BTreeSet::new())
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"input": true}))]),
            &Cancellation::default(),
        )
        .unwrap_err();
    assert_eq!(failure.error.kind, ErrorKind::Output);
}

#[test]
fn output_selector_result_is_the_value_written_to_the_declared_arc() {
    let mut graph = simple_graph();
    graph.nodes[0]
        .output_selector
        .include
        .insert("value".into());
    let compiled = compile(graph.clone(), &registry(), &BTreeSet::new()).unwrap();
    let result = Runtime::new(BTreeSet::new())
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"value":1,"ignored":true}))]),
            &Cancellation::default(),
        )
        .unwrap();

    let output = result.outputs.get("result").unwrap();
    assert_eq!(output.payload, json!({"value":1}));
    assert!(output.schema.accepts(&output.payload));
}

#[test]
fn compiler_rejects_invalid_edge_incompatible_schema_and_dead_node() {
    let mut graph = simple_graph();
    graph.outputs.push("result".into());
    assert!(compile(graph, &registry(), &BTreeSet::new())
        .unwrap_err()
        .message
        .contains("duplicate output ARC"));

    let mut graph = simple_graph();
    graph.edges = vec![edge("missing", "copy-node", "source")];
    assert!(compile(graph, &registry(), &BTreeSet::new())
        .unwrap_err()
        .message
        .contains("missing source node"));

    let mut graph = simple_graph();
    graph.inputs[0].schema = ValueType::String;
    graph.nodes[0].operator = "object_only".into();
    let mut object_registry = Registry::default();
    object_registry.register(ObjectOnly).unwrap();
    assert!(compile(graph, &object_registry, &BTreeSet::new())
        .unwrap_err()
        .message
        .contains("incompatible with operator"));

    let mut graph = simple_graph();
    graph.nodes.push(Node {
        id: "dead".into(),
        operator: "copy".into(),
        operator_version: "1".into(),
        inputs: vec!["source".into()],
        output: ArcContract {
            id: "dead-output".into(),
            schema: ValueType::Object,
        },
        input_selector: Selector::default(),
        output_selector: Selector::default(),
        iterator: IteratorKind::Whole,
    });
    assert!(compile(graph, &registry(), &BTreeSet::new())
        .unwrap_err()
        .message
        .contains("cannot reach a declared graph output"));
}

struct ArrayOnly;
impl Operator for ArrayOnly {
    fn name(&self) -> &'static str {
        "array_only"
    }
    fn version(&self) -> &'static str {
        "1"
    }
    fn input_type(&self) -> ValueType {
        ValueType::Array
    }
    fn output_type(&self) -> ValueType {
        ValueType::Array
    }
    fn execute(&self, input: Value, _: &OperatorContext) -> Result<Value, String> {
        Ok(input)
    }
}

#[test]
fn whole_node_multi_arc_contract_matches_runtime_array_bundle() {
    let mut graph = simple_graph();
    let mut left = graph.nodes[0].clone();
    left.id = "left".into();
    left.output.id = "left-output".into();
    let mut right = left.clone();
    right.id = "right".into();
    right.output.id = "right-output".into();
    let mut join = left.clone();
    join.id = "join".into();
    join.operator = "object_only".into();
    join.inputs = vec!["left-output".into(), "right-output".into()];
    join.output.id = "result".into();
    join.output.schema = ValueType::Object;
    graph.nodes = vec![left, right, join];
    graph.edges = vec![
        edge("left", "join", "left-output"),
        edge("right", "join", "right-output"),
    ];
    let mut object_registry = Registry::default();
    object_registry.register(CopyOp).unwrap();
    object_registry.register(ObjectOnly).unwrap();
    let error = compile(graph.clone(), &object_registry, &BTreeSet::new()).unwrap_err();
    assert!(
        error.message.contains("input binding is incompatible"),
        "{error}"
    );

    graph.nodes[2].operator = "array_only".into();
    graph.nodes[2].output.schema = ValueType::Array;
    let mut array_registry = Registry::default();
    array_registry.register(CopyOp).unwrap();
    array_registry.register(ArrayOnly).unwrap();
    let compiled = compile(graph.clone(), &array_registry, &BTreeSet::new()).unwrap();
    let result = Runtime::new(BTreeSet::new())
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"v":1}))]),
            &Cancellation::default(),
        )
        .unwrap();
    assert_eq!(result.outputs["result"].payload, json!([{"v":1},{"v":1}]));
}

#[test]
fn runtime_executes_compiled_graph_and_records_arc_refs() {
    let graph = simple_graph();
    let compiled = compile(graph.clone(), &registry(), &BTreeSet::new()).unwrap();
    let runtime = Runtime::new(BTreeSet::new());
    let result = runtime
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"ok":true}))]),
            &Cancellation::default(),
        )
        .unwrap();
    assert_eq!(result.outputs["result"].payload, json!({"ok":true}));
    assert!(result.journal.iter().any(
        |event| matches!(event, Event::ArcRead { arc_ref, .. } if arc_ref.contains("source@1"))
    ));
    assert!(matches!(
        result.journal.last(),
        Some(Event::ExecutionCompleted)
    ));
}

#[test]
fn items_iterator_selects_each_record_and_enforces_nested_schema() {
    let mut graph = simple_graph();
    graph.inputs[0].schema = ValueType::ArrayOf(Box::new(ValueType::Object));
    graph.nodes[0].iterator = IteratorKind::Items;
    graph.nodes[0].input_selector = Selector {
        include: BTreeSet::from(["keep".into()]),
        exclude: BTreeSet::new(),
        predicate: Some(FieldPredicate::Equals {
            field: "keep".into(),
            value: json!(1),
        }),
    };
    graph.nodes[0].output.schema = ValueType::ArrayOf(Box::new(ValueType::Object));
    let compiled = compile(graph.clone(), &registry(), &BTreeSet::new()).unwrap();
    let result = Runtime::new(BTreeSet::new())
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([(
                "source".into(),
                json!([{"keep":1,"drop":2},{"keep":3,"drop":4}]),
            )]),
            &Cancellation::default(),
        )
        .unwrap();
    assert_eq!(result.outputs["result"].payload, json!([{"keep":1}]));
}

#[test]
fn items_journal_records_only_actual_operator_calls() {
    let mut graph = simple_graph();
    graph.inputs[0].schema = ValueType::ArrayOf(Box::new(ValueType::Object));
    graph.nodes[0].iterator = IteratorKind::Items;
    graph.nodes[0].input_selector.predicate = Some(FieldPredicate::Equals {
        field: "keep".into(),
        value: json!(true),
    });
    graph.nodes[0].output.schema = ValueType::ArrayOf(Box::new(ValueType::Object));
    let compiled = compile(graph.clone(), &registry(), &BTreeSet::new()).unwrap();
    let runtime = Runtime::new(BTreeSet::new());

    for input in [json!([]), json!([{"keep": false}])] {
        let result = runtime
            .run(
                &compiled,
                identity(&graph),
                HashMap::from([("source".into(), input)]),
                &Cancellation::default(),
            )
            .unwrap();
        assert_eq!(result.outputs["result"].payload, json!([]));
        assert!(!result.journal.iter().any(|event| matches!(
            event,
            Event::OperatorStarted { .. } | Event::OperatorCompleted { .. }
        )));
    }

    let result = runtime
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([(
                "source".into(),
                json!([{"keep": false}, {"keep": true}, {"keep": true}]),
            )]),
            &Cancellation::default(),
        )
        .unwrap();
    let started: Vec<_> = result
        .journal
        .iter()
        .filter_map(|event| match event {
            Event::OperatorStarted {
                invocation_index, ..
            } => Some(*invocation_index),
            _ => None,
        })
        .collect();
    let completed: Vec<_> = result
        .journal
        .iter()
        .filter_map(|event| match event {
            Event::OperatorCompleted {
                invocation_index, ..
            } => Some(*invocation_index),
            _ => None,
        })
        .collect();
    assert_eq!(started, [Some(1), Some(2)]);
    assert_eq!(completed, [Some(1), Some(2)]);
}
