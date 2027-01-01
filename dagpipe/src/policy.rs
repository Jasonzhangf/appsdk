// @chip:circuit-pure
//! Pure policy and contract validation rules for DAG compilation and execution.

use crate::ontology::operators::{cmp, logic, mux};
use crate::schema::{FieldPredicate, IteratorKind, Selector, ValueType, ValueTypeKind};
use crate::{EffectReplay, ErrorKind, OperatorEvent, RuntimeError};
use serde_json::Value;
use std::collections::BTreeSet;

pub(crate) const MAX_OPERATOR_EVENT_COUNT: usize = 16;
pub(crate) const MAX_OPERATOR_EVENT_ID_BYTES: usize = 64;

/// @table:decisions
/// Maps each `ValueTypeKind` discriminant to its JSON value acceptance predicate.
const VALUE_ACCEPT_RULES: &[(ValueTypeKind, fn(&Value, Option<&ValueType>) -> bool)] = &[
    (ValueTypeKind::Any, |_, _| true),
    (ValueTypeKind::Null, |v, _| v.is_null()),
    (ValueTypeKind::Boolean, |v, _| v.is_boolean()),
    (ValueTypeKind::Number, |v, _| v.is_number()),
    (ValueTypeKind::String, |v, _| v.is_string()),
    (ValueTypeKind::Array, |v, _| v.is_array()),
    (ValueTypeKind::ArrayOf, |v, item| {
        item.zip(v.as_array())
            .is_some_and(|(it, items)| items.iter().all(|elem| value_type_accepts(it, elem)))
    }),
    (ValueTypeKind::Object, |v, _| v.is_object()),
];

/// Evaluate whether `value` satisfies `schema` via the decision table.
pub(crate) fn value_type_accepts(schema: &ValueType, value: &Value) -> bool {
    let kind = schema.kind();
    let item = schema.item_type();
    table_engine::find_rule(VALUE_ACCEPT_RULES, |(k, _)| *k == kind)
        .ok()
        .flatten()
        .is_some_and(|(_, check)| check(value, item))
}

/// Evaluate directional ARC schema compatibility between `source` and `target`.
pub(crate) fn type_compatible(source: &ValueType, target: &ValueType) -> bool {
    let any = logic::or(
        cmp::eq(source.kind(), ValueTypeKind::Any),
        cmp::eq(target.kind(), ValueTypeKind::Any),
    );
    let arr_widening = logic::and(
        cmp::eq(source.kind(), ValueTypeKind::ArrayOf),
        cmp::eq(target.kind(), ValueTypeKind::Array),
    );
    let nested_arr = source
        .item_type()
        .zip(target.item_type())
        .is_some_and(|(s_item, t_item)| type_compatible(s_item, t_item));
    logic::or4(any, arr_widening, nested_arr, source == target)
}

/// Check output contract compatibility for `Whole` or `Items` iterator modes.
pub(crate) fn output_contract_ok(
    iterator: &IteratorKind,
    op_output: &ValueType,
    arc_output: &ValueType,
) -> bool {
    let whole_ok = type_compatible(op_output, arc_output);
    let items_ok = logic::or(
        logic::or(
            cmp::eq(arc_output.kind(), ValueTypeKind::Any),
            cmp::eq(arc_output.kind(), ValueTypeKind::Array),
        ),
        arc_output
            .item_type()
            .is_some_and(|item_type| type_compatible(op_output, item_type)),
    );
    mux::mux2(cmp::eq(iterator, &IteratorKind::Whole), whole_ok, items_ok)
}

/// Check input contract compatibility for `Whole` (single or fan-in) or `Items` iterator modes.
pub(crate) fn input_contract_ok(
    iterator: &IteratorKind,
    source_types: &[ValueType],
    op_input: &ValueType,
) -> bool {
    let whole_single = source_types
        .first()
        .is_some_and(|src| type_compatible(src, op_input));
    let whole_multi = logic::or(
        logic::or(
            cmp::eq(op_input.kind(), ValueTypeKind::Any),
            cmp::eq(op_input.kind(), ValueTypeKind::Array),
        ),
        op_input.item_type().is_some_and(|item_type| {
            source_types
                .iter()
                .all(|src| type_compatible(src, item_type))
        }),
    );
    let whole_ok = mux::mux2(cmp::eq(source_types.len(), 1), whole_single, whole_multi);
    let items_ok = source_types.first().is_some_and(|first| {
        logic::or(
            logic::or(
                cmp::eq(first.kind(), ValueTypeKind::Any),
                cmp::eq(first.kind(), ValueTypeKind::Array),
            ),
            first
                .item_type()
                .is_some_and(|item_type| type_compatible(item_type, op_input)),
        )
    });
    mux::mux2(cmp::eq(iterator, &IteratorKind::Whole), whole_ok, items_ok)
}

/// Validate a single operator event identifier against naming and length rules.
pub(crate) fn valid_operator_event_id(name: &str) -> bool {
    let mut bytes = name.bytes();
    let first_ok = bytes.next().is_some_and(|b| b.is_ascii_lowercase());
    let len_ok = cmp::le(name.len(), MAX_OPERATOR_EVENT_ID_BYTES);
    let rest_ok = bytes.all(|b| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-' || b == b'.'
    });
    logic::and3(first_ok, len_ok, rest_ok)
}

/// Validate emitted operator events against declared set, naming rules, count, and uniqueness.
pub(crate) fn validate_emitted_events(
    emitted: &[OperatorEvent],
    declared: &BTreeSet<String>,
) -> bool {
    let count_ok = cmp::le(emitted.len(), MAX_OPERATOR_EVENT_COUNT);
    let mut seen = BTreeSet::new();
    let all_ok = emitted.iter().all(|event| {
        logic::and3(
            valid_operator_event_id(&event.name),
            declared.contains(&event.name),
            seen.insert(event.name.as_str()),
        )
    });
    logic::and(count_ok, all_ok)
}

/// Default effect replay classification based on whether any effects are declared.
pub(crate) fn default_replay(effects: &[&str]) -> EffectReplay {
    mux::mux2_owned(
        effects.is_empty(),
        EffectReplay::Replayable,
        EffectReplay::RequiresConfirmation,
    )
}

/// Evaluate a selector predicate against a JSON object value.
pub(crate) fn predicate_matches(
    predicate: &FieldPredicate,
    value: &Value,
) -> Result<bool, RuntimeError> {
    let object = value.as_object().ok_or_else(|| {
        RuntimeError::new(ErrorKind::Input, "selector predicate requires an object")
    })?;
    Ok(predicate.matches_object(object))
}

/// Apply a selector predicate and include/exclude key filter to a JSON value.
pub(crate) fn selector_apply(
    selector: &Selector,
    value: Value,
) -> Result<Option<Value>, RuntimeError> {
    let pred_ok = selector
        .predicate
        .as_ref()
        .map_or(Ok(true), |pred| predicate_matches(pred, &value))?;
    mux::mux2_lazy(
        logic::not(pred_ok),
        (selector, value),
        |_| Ok(None),
        |(sel, val)| {
            let passthrough = logic::and(sel.include.is_empty(), sel.exclude.is_empty());
            mux::mux2_lazy(
                passthrough,
                val,
                |v| Ok(Some(v)),
                |v| {
                    let mut object = v.as_object().cloned().ok_or_else(|| {
                        RuntimeError::new(ErrorKind::Input, "selector requires an object value")
                    })?;
                    object.retain(|key, _| {
                        logic::and(
                            logic::or(sel.include.is_empty(), sel.include.contains(key)),
                            logic::not(sel.exclude.contains(key)),
                        )
                    });
                    Ok(Some(Value::Object(object)))
                },
            )
        },
    )
}
