//! Item-iterator execution, output selection, and panic-contained callback helpers.

use crate::compiler::{CompiledNode, EffectReplay, OperatorContext};
use crate::runtime_types::{ErrorKind, Event, ExecutionFailure, RuntimeError};
use crate::schema::{IteratorKind, Selector};
use serde_json::Value;
use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};

pub(crate) fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string panic payload".into()
    }
}

pub(crate) fn call_user<T>(
    kind: ErrorKind,
    label: &str,
    call: impl FnOnce() -> Result<T, String>,
) -> Result<T, RuntimeError> {
    catch_unwind(AssertUnwindSafe(call))
        .map_err(|panic| {
            RuntimeError::new(
                kind,
                format!("{label} panicked: {}", panic_message(&*panic)),
            )
        })?
        .map_err(|message| RuntimeError::new(kind, message))
}

pub(crate) fn call_user_value<T>(
    kind: ErrorKind,
    label: &str,
    call: impl FnOnce() -> T,
) -> Result<T, RuntimeError> {
    catch_unwind(AssertUnwindSafe(call)).map_err(|panic| {
        RuntimeError::new(
            kind,
            format!("{label} panicked: {}", panic_message(&*panic)),
        )
    })
}

pub(crate) fn fail_execution(error: RuntimeError, mut journal: Vec<Event>) -> ExecutionFailure {
    journal.push(Event::ExecutionFailed {
        error_kind: error.kind,
    });
    ExecutionFailure::new(error, journal)
}

fn execute_single_item(
    compiled: &CompiledNode,
    index: usize,
    selected: Value,
    types: (&crate::schema::ValueType, &crate::schema::ValueType),
    context: &OperatorContext,
    replay: &EffectReplay,
    events: &mut Vec<Event>,
) -> Result<Value, RuntimeError> {
    let operator_name = compiled.node.operator.as_str();
    if !types.0.accepts(&selected) {
        return Err(RuntimeError::new(
            ErrorKind::Input,
            format!("selected item violates operator `{operator_name}` input contract"),
        ));
    }
    events.push(Event::OperatorStarted {
        node_id: compiled.node.id.clone(),
        invocation_index: Some(index),
        operator: operator_name.into(),
        operator_version: compiled.node.operator_version.clone(),
        effects: compiled.effects.clone(),
        replay: replay.clone(),
    });
    let result = call_user(ErrorKind::Operator, "operator execute", || {
        compiled.operator.execute(selected, context)
    })?;
    events.push(Event::OperatorCompleted {
        node_id: compiled.node.id.clone(),
        invocation_index: Some(index),
    });
    if !types.1.accepts(&result) {
        return Err(RuntimeError::new(
            ErrorKind::Output,
            format!("operator `{operator_name}` item output violates its declared output contract"),
        ));
    }
    Ok(result)
}

pub(crate) fn execute_items(
    compiled: &CompiledNode,
    input: Value,
    context: &OperatorContext,
    selector: &Selector,
    replay: &EffectReplay,
    events: &mut Vec<Event>,
) -> Result<Value, RuntimeError> {
    let input_type = call_user_value(ErrorKind::Operator, "operator input contract", || {
        compiled.operator.input_type()
    })?;
    let output_type = call_user_value(ErrorKind::Operator, "operator output contract", || {
        compiled.operator.output_type()
    })?;
    let items = input.as_array().ok_or_else(|| {
        RuntimeError::new(ErrorKind::Input, "items iterator requires an array input")
    })?;
    let mut output = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let Some(selected) = selector.apply(item.clone())? else {
            continue;
        };
        output.push(execute_single_item(
            compiled,
            index,
            selected,
            (&input_type, &output_type),
            context,
            replay,
            events,
        )?);
    }
    Ok(Value::Array(output))
}

pub(crate) fn select_output(
    value: Value,
    selector: &Selector,
    iterator: &IteratorKind,
) -> Result<Value, RuntimeError> {
    let to_output_err = |error: RuntimeError| RuntimeError::new(ErrorKind::Output, error.message);
    if *iterator == IteratorKind::Items {
        let values = value.as_array().ok_or_else(|| {
            RuntimeError::new(
                ErrorKind::Output,
                "items iterator returned a non-array output",
            )
        })?;
        values
            .iter()
            .cloned()
            .map(|item| selector.apply(item).map_err(to_output_err))
            .collect::<Result<Vec<_>, _>>()
            .map(|selected| Value::Array(selected.into_iter().flatten().collect()))
    } else {
        selector
            .apply(value)
            .map_err(to_output_err)?
            .ok_or_else(|| {
                RuntimeError::new(
                    ErrorKind::Output,
                    "output selector predicate rejected node output",
                )
            })
    }
}
