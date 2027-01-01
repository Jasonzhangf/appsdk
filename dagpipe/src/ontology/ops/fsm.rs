// @chip:circuit-pure
//! Finite-state-machine enabled-op projection and total transition reduction.

use super::mux::mux2;

/// One operation row allowed in a set of states; disabled reason is a stable code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnabledOpRow<S: 'static, O: 'static> {
    pub op: O,
    pub allowed_states: &'static [S],
    pub disabled_reason: &'static str,
}

/// Projected enabled/disabled state of one operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnabledOp<O> {
    pub op: O,
    pub enabled: bool,
    pub disabled_reason: Option<&'static str>,
}

/// Project an operation catalog against the current state.
#[inline(always)]
pub fn enabled_ops<S: PartialEq, O: Copy>(
    rows: &[EnabledOpRow<S, O>],
    state: &S,
) -> Vec<EnabledOp<O>> {
    rows.iter()
        .map(|row| {
            let enabled = row.allowed_states.contains(state);
            EnabledOp {
                op: row.op,
                enabled,
                disabled_reason: (!enabled).then_some(row.disabled_reason),
            }
        })
        .collect()
}

/// One deterministic `(from, on) -> (to, action)` transition row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransitionRow<S, E, A> {
    pub from: S,
    pub on: E,
    pub to: S,
    pub action: A,
}

/// Total transition result returned by [`transition_reduce`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransitionOut<S, E, A> {
    pub from: S,
    pub on: E,
    pub to: S,
    pub action: A,
}

/// Fail-closed transition lookup: zero rows -> `FSM_TRANSITION_NO_MATCH`, duplicates -> table error.
#[inline(always)]
pub fn transition_reduce<S: Copy + PartialEq, E: Copy + PartialEq, A: Copy>(
    rows: &[TransitionRow<S, E, A>],
    from: S,
    on: E,
) -> Result<TransitionOut<S, E, A>, &'static str> {
    let row = table_engine::find_rule(rows, |row| row.from == from && row.on == on)?
        .ok_or("FSM_TRANSITION_NO_MATCH")?;
    Ok(TransitionOut {
        from,
        on,
        to: row.to,
        action: row.action,
    })
}

/// Evaluate an Ontology-bound `Transitions` table, mapping `ONTOLOGY_TRANSITION_MISSING`
/// to `deny_reason(state, op)` while propagating guard errors verbatim.
#[inline(always)]
pub fn ontology_transition_eval<S, Op, Ctx, F>(
    table: &crate::ontology::Transitions<'_, S, Op, Ctx>,
    state: S,
    op: Op,
    ctx: &Ctx,
    deny_reason: F,
) -> Result<S, &'static str>
where
    S: Copy + Ord,
    Op: Copy + Ord,
    F: Fn(S, Op) -> &'static str,
{
    table.transition(state, op, ctx).map_err(|code| {
        mux2(
            code == "ONTOLOGY_TRANSITION_MISSING",
            deny_reason(state, op),
            code,
        )
    })
}

/// Project an Ontology-bound `Transitions` table into an `EnabledOp` list for `state`.
pub fn ontology_enabled_ops<S, Op, Ctx, F>(
    table: &crate::ontology::Transitions<'_, S, Op, Ctx>,
    state: S,
    all_ops: &[Op],
    ctx: &Ctx,
    deny_reason: F,
) -> Vec<EnabledOp<Op>>
where
    S: Copy + Ord,
    Op: Copy + Ord,
    F: Fn(S, Op) -> &'static str,
{
    all_ops
        .iter()
        .copied()
        .map(|op| {
            ontology_transition_eval(table, state, op, ctx, &deny_reason).map_or_else(
                |reason| EnabledOp {
                    op,
                    enabled: false,
                    disabled_reason: Some(reason),
                },
                |_| EnabledOp {
                    op,
                    enabled: true,
                    disabled_reason: None,
                },
            )
        })
        .collect()
}
