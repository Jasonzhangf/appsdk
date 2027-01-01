use super::*;

struct CancelWaveOp {
    barrier: Arc<Barrier>,
    cancellation: Arc<Cancellation>,
}
impl Operator for CancelWaveOp {
    fn name(&self) -> &'static str {
        "cancel_wave"
    }
    fn version(&self) -> &'static str {
        "1"
    }
    fn execute(&self, input: Value, _: &OperatorContext) -> Result<Value, String> {
        self.barrier.wait();
        self.cancellation.cancel();
        Ok(input)
    }
}

#[derive(Clone, Copy)]
enum HookFailurePoint {
    Before,
    After,
    OnError,
}
struct FailingHook(HookFailurePoint);
impl Hook for FailingHook {
    fn before_node(&self, _: &str) -> Result<(), String> {
        if matches!(self.0, HookFailurePoint::Before) {
            Err("before failed".into())
        } else {
            Ok(())
        }
    }
    fn after_node(&self, _: &str) -> Result<(), String> {
        if matches!(self.0, HookFailurePoint::After) {
            Err("after failed".into())
        } else {
            Ok(())
        }
    }
    fn on_error(&self, _: &str, _: &RuntimeError) -> Result<(), String> {
        if matches!(self.0, HookFailurePoint::OnError) {
            Err("on_error failed".into())
        } else {
            Ok(())
        }
    }
}

#[test]
fn hook_failures_are_classified_and_journaled() {
    let graph = simple_graph();
    let compiled = compile(graph.clone(), &registry(), &BTreeSet::new()).unwrap();
    let mut before_runtime = Runtime::new(BTreeSet::new());
    before_runtime.add_hook(FailingHook(HookFailurePoint::Before));
    let before_failure = before_runtime
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"value":1}))]),
            &Cancellation::default(),
        )
        .unwrap_err();
    assert_eq!(before_failure.error.kind, ErrorKind::Hook);
    assert!(!before_failure
        .journal
        .iter()
        .any(|event| matches!(event, Event::OperatorStarted { .. })));

    let mut after_runtime = Runtime::new(BTreeSet::new());
    after_runtime.add_hook(FailingHook(HookFailurePoint::After));
    let after_failure = after_runtime
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"value":1}))]),
            &Cancellation::default(),
        )
        .unwrap_err();
    assert_eq!(after_failure.error.kind, ErrorKind::Hook);
    assert!(after_failure
        .journal
        .iter()
        .any(|event| matches!(event, Event::ArcWritten { .. })));
    assert!(!after_failure
        .journal
        .iter()
        .any(|event| matches!(event, Event::NodeCompleted { .. })));

    let mut fail_registry = Registry::default();
    fail_registry.register(FailOp).unwrap();
    let mut fail_graph = simple_graph();
    fail_graph.nodes[0].operator = "fail".into();
    let fail_compiled = compile(fail_graph.clone(), &fail_registry, &BTreeSet::new()).unwrap();
    let mut error_runtime = Runtime::new(BTreeSet::new());
    error_runtime.add_hook(FailingHook(HookFailurePoint::OnError));
    let error_failure = error_runtime
        .run(
            &fail_compiled,
            identity(&fail_graph),
            HashMap::from([("source".into(), json!({"value":1}))]),
            &Cancellation::default(),
        )
        .unwrap_err();
    assert_eq!(error_failure.error.kind, ErrorKind::Hook);
    assert!(matches!(
        error_failure.journal.last(),
        Some(Event::ExecutionFailed {
            error_kind: ErrorKind::Hook
        })
    ));
}

struct PanickingHook;
impl Hook for PanickingHook {
    fn before_node(&self, _: &str) -> Result<(), String> {
        panic!("controlled hook panic");
    }
}

struct PanickingOperator;
impl Operator for PanickingOperator {
    fn name(&self) -> &'static str {
        "panicking"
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
    fn execute(&self, _: Value, _: &OperatorContext) -> Result<Value, String> {
        panic!("controlled operator panic");
    }
}

#[test]
fn operator_panics_are_classified_and_journaled_in_all_parallel_modes() {
    let mut graph = simple_graph();
    graph.nodes[0].operator = "panicking".into();
    let mut registry = Registry::default();
    registry.register(PanickingOperator).unwrap();
    let compiled = compile(graph.clone(), &registry, &BTreeSet::new()).unwrap();

    for parallelism in [1, 2] {
        let runtime = Runtime::new(BTreeSet::new())
            .with_max_parallelism(NonZeroUsize::new(parallelism).unwrap());
        let failure = runtime
            .run(
                &compiled,
                identity(&graph),
                HashMap::from([("source".into(), json!({"value": 1}))]),
                &Cancellation::default(),
            )
            .unwrap_err();
        assert_eq!(failure.error.kind, ErrorKind::Operator);
        assert!(failure.journal.iter().any(|event| matches!(
            event,
            Event::OperatorStarted {
                node_id,
                ..
            } if node_id == "copy-node"
        )));
        assert!(matches!(
            failure.journal.last(),
            Some(Event::ExecutionFailed {
                error_kind: ErrorKind::Operator
            })
        ));
    }
}

#[test]
fn panicking_hook_returns_a_classified_execution_failure() {
    let graph = simple_graph();
    let compiled = compile(graph.clone(), &registry(), &BTreeSet::new()).unwrap();
    let mut runtime = Runtime::new(BTreeSet::new());
    runtime.add_hook(PanickingHook);
    let failure = runtime
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"value": 1}))]),
            &Cancellation::default(),
        )
        .unwrap_err();
    assert_eq!(failure.error.kind, ErrorKind::Hook);
    assert!(matches!(
        failure.journal.last(),
        Some(Event::ExecutionFailed {
            error_kind: ErrorKind::Hook
        })
    ));
}

#[test]
fn cancellation_is_checked_before_execution_and_between_parallel_waves() {
    let graph = simple_graph();
    let compiled = compile(graph.clone(), &registry(), &BTreeSet::new()).unwrap();
    let pre_cancelled = Cancellation::default();
    pre_cancelled.cancel();
    let failure = Runtime::new(BTreeSet::new())
        .run(
            &compiled,
            identity(&graph),
            HashMap::from([("source".into(), json!({"value":1}))]),
            &pre_cancelled,
        )
        .unwrap_err();
    assert_eq!(failure.error.kind, ErrorKind::Cancelled);
    assert!(!failure
        .journal
        .iter()
        .any(|event| matches!(event, Event::NodeScheduled { .. })));

    let barrier = Arc::new(Barrier::new(2));
    let cancellation = Arc::new(Cancellation::default());
    let mut operators = Registry::default();
    operators
        .register(CancelWaveOp {
            barrier,
            cancellation: cancellation.clone(),
        })
        .unwrap();
    operators.register(CopyOp).unwrap();
    let wave_graph = parallel_graph("cancel_wave", "cancel_wave");
    let wave_compiled = compile(wave_graph.clone(), &operators, &BTreeSet::new()).unwrap();
    let wave_failure = Runtime::new(BTreeSet::new())
        .with_max_parallelism(NonZeroUsize::new(2).unwrap())
        .run(
            &wave_compiled,
            identity(&wave_graph),
            HashMap::from([("source".into(), json!({"value":1}))]),
            &cancellation,
        )
        .unwrap_err();
    assert_eq!(wave_failure.error.kind, ErrorKind::Cancelled);
    assert!(wave_failure.journal.iter().any(|event| matches!(
        event,
        Event::NodeCompleted { node_id, .. } if node_id == "a-sibling"
    )));
    assert!(wave_failure.journal.iter().any(|event| matches!(
        event,
        Event::NodeCompleted { node_id, .. } if node_id == "z-sibling"
    )));
    assert!(!wave_failure.journal.iter().any(|event| matches!(
        event,
        Event::NodeStarted { node_id, .. } if node_id == "join"
    )));

    let final_cancellation = Arc::new(Cancellation::default());
    let mut final_operators = Registry::default();
    final_operators
        .register(CancelWaveOp {
            barrier: Arc::new(Barrier::new(1)),
            cancellation: final_cancellation.clone(),
        })
        .unwrap();
    let mut final_graph = simple_graph();
    final_graph.nodes[0].operator = "cancel_wave".into();
    let final_compiled = compile(final_graph.clone(), &final_operators, &BTreeSet::new()).unwrap();
    let final_failure = Runtime::new(BTreeSet::new())
        .run(
            &final_compiled,
            identity(&final_graph),
            HashMap::from([("source".into(), json!({"value":1}))]),
            &final_cancellation,
        )
        .unwrap_err();
    assert_eq!(final_failure.error.kind, ErrorKind::Cancelled);
    assert!(matches!(
        final_failure.journal.last(),
        Some(Event::ExecutionFailed {
            error_kind: ErrorKind::Cancelled
        })
    ));
}
