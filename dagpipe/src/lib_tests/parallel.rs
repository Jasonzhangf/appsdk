use super::*;

struct BarrierCopyOp {
    barrier: Arc<Barrier>,
    active: Arc<AtomicUsize>,
    max_active: Arc<AtomicUsize>,
}
impl Operator for BarrierCopyOp {
    fn name(&self) -> &'static str {
        "barrier_copy"
    }
    fn version(&self) -> &'static str {
        "1"
    }
    fn execute(&self, input: Value, _: &OperatorContext) -> Result<Value, String> {
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_active.fetch_max(active, Ordering::SeqCst);
        self.barrier.wait();
        self.active.fetch_sub(1, Ordering::SeqCst);
        Ok(input)
    }
}

struct BarrierFailOp {
    barrier: Arc<Barrier>,
    calls: Arc<AtomicUsize>,
}

struct CountedDelayOp {
    active: Arc<AtomicUsize>,
    max_active: Arc<AtomicUsize>,
}

impl Operator for CountedDelayOp {
    fn name(&self) -> &'static str {
        "counted_delay"
    }
    fn version(&self) -> &'static str {
        "1"
    }
    fn execute(&self, input: Value, _: &OperatorContext) -> Result<Value, String> {
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_active.fetch_max(active, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(40));
        self.active.fetch_sub(1, Ordering::SeqCst);
        Ok(input)
    }
}
impl Operator for BarrierFailOp {
    fn name(&self) -> &'static str {
        "barrier_fail"
    }
    fn version(&self) -> &'static str {
        "1"
    }
    fn execute(&self, _: Value, context: &OperatorContext) -> Result<Value, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.barrier.wait();
        Err(format!("{} failure", context.node_id))
    }
}

#[test]
fn runtime_respects_max_parallelism_for_larger_ready_waves() {
    let active = Arc::new(AtomicUsize::new(0));
    let max_active = Arc::new(AtomicUsize::new(0));
    let mut operators = Registry::default();
    operators
        .register(CountedDelayOp {
            active,
            max_active: max_active.clone(),
        })
        .unwrap();
    let nodes: Vec<_> = (0..3)
        .map(|index| Node {
            id: format!("node-{index}"),
            operator: "counted_delay".into(),
            operator_version: "1".into(),
            inputs: vec!["source".into()],
            output: ArcContract {
                id: format!("output-{index}"),
                schema: ValueType::Object,
            },
            input_selector: Selector::default(),
            output_selector: Selector::default(),
            iterator: IteratorKind::Whole,
        })
        .collect();
    let mut nodes = nodes;
    nodes.push(Node {
        id: "join".into(),
        operator: "copy".into(),
        operator_version: "1".into(),
        inputs: vec!["output-0".into(), "output-1".into(), "output-2".into()],
        output: ArcContract {
            id: "result".into(),
            schema: ValueType::Array,
        },
        input_selector: Selector::default(),
        output_selector: Selector::default(),
        iterator: IteratorKind::Whole,
    });
    let graph = Graph {
        id: "bounded-parallelism".into(),
        version: "1".into(),
        inputs: vec![ArcContract {
            id: "source".into(),
            schema: ValueType::Object,
        }],
        nodes,
        edges: vec![
            edge("node-0", "join", "output-0"),
            edge("node-1", "join", "output-1"),
            edge("node-2", "join", "output-2"),
        ],
        outputs: vec!["result".into()],
    };
    operators.register(CopyOp).unwrap();
    let compiled = compile(graph.clone(), &operators, &BTreeSet::new()).unwrap();
    Runtime::new(BTreeSet::new())
        .with_max_parallelism(NonZeroUsize::new(2).unwrap())
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"value":1}))]),
            &Cancellation::default(),
        )
        .unwrap();

    assert_eq!(max_active.load(Ordering::SeqCst), 2);
    max_active.store(0, Ordering::SeqCst);
    Runtime::new(BTreeSet::new())
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"value":1}))]),
            &Cancellation::default(),
        )
        .unwrap();
    assert_eq!(max_active.load(Ordering::SeqCst), 1);
}

#[test]
fn independent_nodes_overlap_and_journal_order_is_stable() {
    let barrier = Arc::new(Barrier::new(2));
    let active = Arc::new(AtomicUsize::new(0));
    let max_active = Arc::new(AtomicUsize::new(0));
    let mut operators = Registry::default();
    operators
        .register(BarrierCopyOp {
            barrier,
            active,
            max_active: max_active.clone(),
        })
        .unwrap();
    operators.register(CopyOp).unwrap();
    let graph = parallel_graph("barrier_copy", "barrier_copy");
    let compiled = compile(graph.clone(), &operators, &BTreeSet::new()).unwrap();
    let runtime = Runtime::new(BTreeSet::new()).with_max_parallelism(NonZeroUsize::new(2).unwrap());
    let result = runtime
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"value":1}))]),
            &Cancellation::default(),
        )
        .unwrap();

    assert_eq!(max_active.load(Ordering::SeqCst), 2);
    assert_eq!(
        result.outputs["result"].payload,
        json!([{"value":1},{"value":1}])
    );
    let scheduled: Vec<_> = result
        .journal
        .iter()
        .filter_map(|event| match event {
            Event::NodeScheduled { node_id } => Some(node_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(scheduled, ["a-sibling", "z-sibling", "join"]);
    let started: Vec<_> = result
        .journal
        .iter()
        .filter_map(|event| match event {
            Event::NodeStarted { node_id, .. } => Some(node_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(started, ["a-sibling", "z-sibling", "join"]);
}

#[test]
fn failed_wave_drains_siblings_and_does_not_start_dependents() {
    let barrier = Arc::new(Barrier::new(2));
    let calls = Arc::new(AtomicUsize::new(0));
    let mut operators = Registry::default();
    operators
        .register(BarrierFailOp {
            barrier: barrier.clone(),
            calls: calls.clone(),
        })
        .unwrap();
    operators
        .register(BarrierCopyOp {
            barrier,
            active: Arc::new(AtomicUsize::new(0)),
            max_active: Arc::new(AtomicUsize::new(0)),
        })
        .unwrap();
    operators.register(CopyOp).unwrap();
    let graph = parallel_graph("barrier_fail", "barrier_copy");
    let compiled = compile(graph.clone(), &operators, &BTreeSet::new()).unwrap();
    let failure = Runtime::new(BTreeSet::new())
        .with_max_parallelism(NonZeroUsize::new(2).unwrap())
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"value":1}))]),
            &Cancellation::default(),
        )
        .unwrap_err();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(failure.error.kind, ErrorKind::Operator);
    assert!(failure.journal.iter().any(|event| matches!(
        event,
        Event::NodeCompleted { node_id, .. } if node_id == "z-sibling"
    )));
    assert!(!failure.journal.iter().any(|event| matches!(
        event,
        Event::NodeStarted { node_id, .. } if node_id == "join"
    )));
    let failed: Vec<_> = failure
        .journal
        .iter()
        .filter_map(|event| match event {
            Event::NodeFailed { node_id, .. } => Some(node_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(failed, ["a-sibling"]);
}

#[test]
fn concurrent_failure_selection_and_journal_are_node_id_ordered() {
    let barrier = Arc::new(Barrier::new(2));
    let calls = Arc::new(AtomicUsize::new(0));
    let mut operators = Registry::default();
    operators
        .register(BarrierFailOp {
            barrier,
            calls: calls.clone(),
        })
        .unwrap();
    operators.register(CopyOp).unwrap();
    let graph = parallel_graph("barrier_fail", "barrier_fail");
    let compiled = compile(graph.clone(), &operators, &BTreeSet::new()).unwrap();
    let failure = Runtime::new(BTreeSet::new())
        .with_max_parallelism(NonZeroUsize::new(2).unwrap())
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"value":1}))]),
            &Cancellation::default(),
        )
        .unwrap_err();

    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(failure.error.message, "a-sibling failure");
    let failed: Vec<_> = failure
        .journal
        .iter()
        .filter_map(|event| match event {
            Event::NodeFailed { node_id, .. } => Some(node_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(failed, ["a-sibling", "z-sibling"]);
    assert!(!failure.journal.iter().any(|event| matches!(
        event,
        Event::NodeStarted { node_id, .. } if node_id == "join"
    )));
}
