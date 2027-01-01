//! Guarded single-node execution and output finalization.

use crate::compiler::{CompiledNode, EffectReplay, OperatorContext};
use crate::policy;
use crate::runtime_items::{
    call_user, call_user_value, execute_items, panic_message, select_output,
};
use crate::runtime_types::{ArcValue, ErrorKind, Event, Hook, RuntimeError};
use crate::schema::{Identity, IteratorKind, NodeId};
use serde_json::Value;
use std::collections::BTreeSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct NodeTask {
    pub(crate) node_id: NodeId,
    pub(crate) inputs: Result<Vec<(Value, String)>, RuntimeError>,
}

pub(crate) struct NodeOutcome {
    pub(crate) node_id: NodeId,
    pub(crate) events: Vec<Event>,
    pub(crate) output: Option<ArcValue>,
    pub(crate) error: Option<RuntimeError>,
}

impl NodeOutcome {
    pub(crate) fn failed(node_id: NodeId, events: Vec<Event>, error: RuntimeError) -> Self {
        Self {
            node_id,
            events,
            output: None,
            error: Some(error),
        }
    }
}

pub(crate) fn execute_node_guarded(
    compiled: &CompiledNode,
    task: NodeTask,
    identity: &Identity,
    capabilities: &BTreeSet<String>,
    hooks: &[Arc<dyn Hook>],
) -> NodeOutcome {
    let node_id = task.node_id.clone();
    match catch_unwind(AssertUnwindSafe(|| {
        execute_node(compiled, task, identity, capabilities, hooks)
    })) {
        Ok(outcome) => outcome,
        Err(panic) => NodeOutcome::failed(
            node_id,
            Vec::new(),
            RuntimeError::new(
                ErrorKind::Operator,
                format!(
                    "node execution panicked outside a guarded callback: {}",
                    panic_message(&*panic)
                ),
            ),
        ),
    }
}

fn check_node_capabilities(
    effects: &[String],
    capabilities: &BTreeSet<String>,
) -> Result<(), RuntimeError> {
    for effect in effects {
        if !capabilities.contains(effect) {
            return Err(RuntimeError::new(
                ErrorKind::Effect,
                format!("runtime lacks capability `{effect}`"),
            ));
        }
    }
    Ok(())
}

fn run_hooks(
    node_id: &NodeId,
    hooks: &[Arc<dyn Hook>],
    label: &str,
    invoke: impl Fn(&dyn Hook, &str) -> Result<(), String>,
) -> Result<(), RuntimeError> {
    for hook in hooks {
        call_user(ErrorKind::Hook, label, || invoke(hook.as_ref(), node_id))?;
    }
    Ok(())
}

fn apply_whole_selectors(
    compiled: &CompiledNode,
    values: &mut [Value],
) -> Result<(), RuntimeError> {
    if compiled.node.iterator != IteratorKind::Whole {
        return Ok(());
    }
    for value in values {
        match compiled.node.input_selector.apply(value.clone()) {
            Ok(Some(selected)) => *value = selected,
            Ok(None) => {
                return Err(RuntimeError::new(
                    ErrorKind::Input,
                    "input selector predicate rejected node input",
                ));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn prepare_node_input(
    compiled: &CompiledNode,
    task_inputs: Result<Vec<(Value, String)>, RuntimeError>,
    node_id: &NodeId,
    events: &mut Vec<Event>,
) -> Result<Value, RuntimeError> {
    let (mut input_values, input_refs): (Vec<Value>, Vec<String>) =
        task_inputs?.into_iter().unzip();
    events.push(Event::NodeStarted {
        node_id: node_id.clone(),
        input_arc_refs: input_refs.clone(),
    });
    for arc_ref in input_refs {
        events.push(Event::ArcRead {
            node_id: node_id.clone(),
            arc_ref,
        });
    }
    apply_whole_selectors(compiled, &mut input_values)?;
    if input_values.len() == 1 {
        Ok(input_values.remove(0))
    } else {
        Ok(Value::Array(input_values))
    }
}

fn validate_and_select_output(
    compiled: &CompiledNode,
    value: Value,
) -> Result<Value, RuntimeError> {
    if !compiled.node.output.schema.accepts(&value) {
        return Err(RuntimeError::new(
            ErrorKind::Output,
            format!(
                "operator `{}` output violates ARC `{}` schema",
                compiled.node.operator, compiled.node.output.id
            ),
        ));
    }
    let value = select_output(
        value,
        &compiled.node.output_selector,
        &compiled.node.iterator,
    )?;
    if !compiled.node.output.schema.accepts(&value) {
        return Err(RuntimeError::new(
            ErrorKind::Output,
            format!(
                "output selector result violates ARC `{}` schema",
                compiled.node.output.id
            ),
        ));
    }
    Ok(value)
}

fn run_node_body(
    compiled: &CompiledNode,
    task: NodeTask,
    identity: &Identity,
    capabilities: &BTreeSet<String>,
    hooks: &[Arc<dyn Hook>],
    events: &mut Vec<Event>,
) -> Result<Value, RuntimeError> {
    let node_id = &task.node_id;
    check_node_capabilities(&compiled.effects, capabilities)?;
    run_hooks(node_id, hooks, "before_node hook", |h, id| {
        h.before_node(id)
    })?;
    let input = prepare_node_input(compiled, task.inputs, node_id, events)?;
    let replay = call_user_value(ErrorKind::Operator, "operator replay declaration", || {
        compiled.operator.replay()
    })?;
    let context = OperatorContext {
        identity: identity.clone(),
        node_id: node_id.clone(),
    };
    let value = match compiled.node.iterator {
        IteratorKind::Whole => execute_whole(compiled, input, &context, &replay, events),
        IteratorKind::Items => execute_items(
            compiled,
            input,
            &context,
            &compiled.node.input_selector,
            &replay,
            events,
        ),
    }?;
    validate_and_select_output(compiled, value)
}

fn execute_node(
    compiled: &CompiledNode,
    task: NodeTask,
    identity: &Identity,
    capabilities: &BTreeSet<String>,
    hooks: &[Arc<dyn Hook>],
) -> NodeOutcome {
    let node_id = task.node_id.clone();
    let mut events = Vec::new();
    match run_node_body(compiled, task, identity, capabilities, hooks, &mut events) {
        Ok(value) => finalize_node_output(compiled, node_id, identity, value, events, hooks),
        Err(error) => NodeOutcome::failed(node_id, events, error),
    }
}

fn execute_whole(
    compiled: &CompiledNode,
    input: Value,
    context: &OperatorContext,
    replay: &EffectReplay,
    events: &mut Vec<Event>,
) -> Result<Value, RuntimeError> {
    let operator_input_type =
        call_user_value(ErrorKind::Operator, "operator input contract", || {
            compiled.operator.input_type()
        })?;
    if !operator_input_type.accepts(&input) {
        return Err(RuntimeError::new(
            ErrorKind::Input,
            format!(
                "selected input violates operator `{}` input contract",
                compiled.node.operator
            ),
        ));
    }
    events.push(Event::OperatorStarted {
        node_id: context.node_id.clone(),
        invocation_index: None,
        operator: compiled.node.operator.clone(),
        operator_version: compiled.node.operator_version.clone(),
        effects: compiled.effects.clone(),
        replay: replay.clone(),
    });
    let value = call_user(ErrorKind::Operator, "operator execute", || {
        compiled.operator.execute(input, context)
    })?;
    events.push(Event::OperatorCompleted {
        node_id: context.node_id.clone(),
        invocation_index: None,
    });
    let operator_output_type =
        call_user_value(ErrorKind::Operator, "operator output contract", || {
            compiled.operator.output_type()
        })?;
    if !operator_output_type.accepts(&value) {
        return Err(RuntimeError::new(
            ErrorKind::Output,
            format!(
                "operator `{}` output violates its declared output contract",
                compiled.node.operator
            ),
        ));
    }
    Ok(value)
}

fn emit_operator_events(
    compiled: &CompiledNode,
    payload: &Value,
) -> Result<Vec<crate::compiler::OperatorEvent>, RuntimeError> {
    catch_unwind(AssertUnwindSafe(|| {
        compiled.operator.emitted_events(payload)
    }))
    .map_err(|panic| {
        RuntimeError::new(
            ErrorKind::Operator,
            format!(
                "operator event emission panicked: {}",
                panic_message(&*panic)
            ),
        )
    })
}

fn record_output_events(
    node_id: &NodeId,
    output_ref: &str,
    emitted: Vec<crate::compiler::OperatorEvent>,
    events: &mut Vec<Event>,
) {
    events.push(Event::ArcWritten {
        node_id: node_id.clone(),
        arc_ref: output_ref.to_owned(),
    });
    for event in emitted {
        events.push(Event::OperatorEventEmitted {
            node_id: node_id.clone(),
            name: event.name,
            arc_refs: vec![output_ref.to_owned()],
        });
    }
}

fn finalize_node_output(
    compiled: &CompiledNode,
    node_id: NodeId,
    identity: &Identity,
    value: Value,
    mut events: Vec<Event>,
    hooks: &[Arc<dyn Hook>],
) -> NodeOutcome {
    let output = ArcValue {
        id: compiled.node.output.id.clone(),
        version: 1,
        schema: compiled.node.output.schema.clone(),
        payload: value,
    };
    let output_ref = format!(
        "arc://{}/{}@{}",
        identity.execution_id, output.id, output.version
    );
    let emitted = match emit_operator_events(compiled, &output.payload) {
        Ok(emitted) => emitted,
        Err(error) => {
            return NodeOutcome {
                node_id,
                events,
                output: Some(output),
                error: Some(error),
            };
        }
    };
    if !policy::validate_emitted_events(&emitted, &compiled.declared_events) {
        let msg = "operator emitted an undeclared or invalid event identifier";
        return NodeOutcome::failed(node_id, events, RuntimeError::new(ErrorKind::Operator, msg));
    }
    record_output_events(&node_id, &output_ref, emitted, &mut events);
    let error = run_hooks(&node_id, hooks, "after_node hook", |h, id| h.after_node(id)).err();
    if error.is_none() {
        events.push(Event::NodeCompleted {
            node_id: node_id.clone(),
            output_arc_ref: output_ref,
        });
    }
    NodeOutcome {
        node_id,
        events,
        output: Some(output),
        error,
    }
}
