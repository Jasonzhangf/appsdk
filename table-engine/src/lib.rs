//! Generic zero-IO table-driven FSM engine shared across V3 pipeline and policy state machines.
//!
//! Single source of truth for:
//! - Operation enablement (`TableFsmSpec::enabled_operations`)
//! - Zero-side-effect transition evaluation (`TableFsmSpec::evaluate`)
//! - Deterministic state folding (`TableFsmSpec::apply`)
//! - Declarative guard-list evaluation (`eval_deny_guards`).

use serde::{Deserialize, Serialize};
use std::fmt::Debug;

pub mod l0_chips;
mod table;
pub use table::{authorize, execute, find_rule, transition, Step, TransitionRule};
/// Const registries cannot use a closure in a const fn. Apply the same
/// single-valued contract to their enum discriminants.
pub const fn select_id<T: Copy>(rows: &[(usize, T)], id: usize) -> Option<T> {
    let mut selected = None;
    let mut i = 0;
    while i < rows.len() {
        if rows[i].0 == id {
            if selected.is_some() {
                return None;
            }
            selected = Some(rows[i].1);
        }
        i += 1;
    }
    selected
}

/// All table consumers declare the cardinality of a decision. Multi-row
/// projections preserve declaration order without materializing a new table.
pub fn matching<'a, R>(
    rows: &'a [R],
    mut accepts: impl FnMut(&R) -> bool + 'a,
) -> impl DoubleEndedIterator<Item = &'a R> + 'a {
    rows.iter().filter(move |row| accepts(row))
}

pub fn matching_map<'a, R, T: 'a>(
    rows: &'a [R],
    project: impl FnMut(&'a R) -> Option<T> + 'a,
) -> impl DoubleEndedIterator<Item = T> + 'a {
    rows.iter().filter_map(project)
}

/// Only priority tables may resolve overlapping rows by declaration order.
pub fn ordered<R>(rows: &[R], mut accepts: impl FnMut(&R) -> bool) -> Option<&R> {
    rows.iter().find(|row| accepts(row))
}

pub fn position<R>(rows: &[R], accepts: impl FnMut(&R) -> bool) -> Option<usize> {
    rows.iter().position(accepts)
}

/// Indexed membership for compiled policy sets. Preserve logarithmic access.
pub fn member<T, Q: ?Sized + Ord>(rows: &std::collections::BTreeSet<T>, key: &Q) -> bool
where
    T: std::borrow::Borrow<Q> + Ord,
{
    rows.contains(key)
}

/// Compiled key-to-rule tables keep their existing index.
pub fn indexed<'a, K, Q: ?Sized + Ord, V>(
    rows: &'a std::collections::BTreeMap<K, V>,
    key: &Q,
) -> Option<&'a V>
where
    K: std::borrow::Borrow<Q> + Ord,
{
    rows.get(key)
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum DecisionError {
    NoMatch,
    Ambiguous,
}

/// Produce a plan only after checking the full set of matching rows.
pub fn decide_one<'a, R, P>(
    rows: &'a [R],
    accepts: impl FnMut(&R) -> bool,
    plan: impl FnOnce(&'a R) -> P,
) -> Result<P, DecisionError> {
    find_rule(rows, accepts)
        .map_err(|_| DecisionError::Ambiguous)?
        .map(plan)
        .ok_or(DecisionError::NoMatch)
}

/// Optional projections that decline both missing and conflicting keys.
pub fn select<R>(rows: &[R], accepts: impl FnMut(&R) -> bool) -> Option<&R> {
    find_rule(rows, accepts).ok().flatten()
}

/// Membership query for declaration tables keyed by a string first column.
pub fn contains_key<T>(table: &[(&str, T)], value: &str) -> bool {
    select(table, |&(row, _)| row == value).is_some()
}

/// Optional-key form of [`contains_key`] for absent wire fields.
pub fn contains_key_opt<T>(table: &[(&str, T)], value: Option<&str>) -> bool {
    value.is_some_and(|value| contains_key(table, value))
}

/// Membership query for `(&str, bool)` tables where the boolean column enables the row.
pub fn enabled_key(table: &[(&str, bool)], value: &str) -> bool {
    select(table, |&(row, enabled)| row == value && enabled).is_some()
}

/// Lookup a string key in a two-column declaration table and copy its value.
pub fn lookup_value<T: Copy>(table: &[(&str, T)], value: &str) -> Option<T> {
    select(table, |&(row, _)| row == value).map(|&(_, mapped)| mapped)
}

/// Trim and ASCII-lowercase a wire key before looking it up in a declaration table.
pub fn lookup_ascii_lowercase<T: Copy>(table: &[(&str, T)], value: &str) -> Option<T> {
    let normalized = value.trim().to_ascii_lowercase();
    lookup_value(table, &normalized)
}

/// Trim and ASCII-lowercase a wire key before checking an enabled-row table.
pub fn enabled_key_ascii_lowercase(table: &[(&str, bool)], value: &str) -> bool {
    let normalized = value.trim().to_ascii_lowercase();
    enabled_key(table, &normalized)
}

/// Lookup a string key and return `default` when the key is absent.
pub fn lookup_value_or<T: Copy>(table: &[(&str, T)], value: &str, default: T) -> T {
    lookup_value(table, value).unwrap_or(default)
}

/// Reverse lookup: find the string key whose copied value equals `target`.
pub fn lookup_key<'a, T: PartialEq + Copy>(
    table: &'a [(&'a str, T)],
    target: T,
) -> Option<&'a str> {
    select(table, |(_, value)| *value == target).map(|(key, _)| *key)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableFsmEnabledOp<O> {
    pub op: O,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl<O> TableFsmEnabledOp<O> {
    pub fn allow(op: O) -> Self {
        Self {
            op,
            enabled: true,
            reason: None,
        }
    }

    pub fn deny(op: O, reason: impl Into<String>) -> Self {
        Self {
            op,
            enabled: false,
            reason: Some(reason.into()),
        }
    }
}

pub type DenyGuard<C> = (fn(&C) -> bool, &'static str);

/// Evaluate a declarative ordered list of `(disallow_predicate, reason)` guards.
pub fn eval_deny_guards<C>(ctx: &C, guards: &[DenyGuard<C>]) -> Result<(), String> {
    for &(deny_if, reason) in guards {
        if deny_if(ctx) {
            return Err(reason.to_string());
        }
    }
    Ok(())
}

pub struct TableFsmOpRule<S, O, C, P> {
    pub op: O,
    pub guard: fn(S, &C) -> Result<(), String>,
    pub plan: fn(S, &C) -> P,
}

pub struct TableFsmSpec<S: 'static, O: 'static, C: 'static, P: 'static> {
    pub is_terminal: fn(S) -> bool,
    pub terminal_reason: &'static str,
    pub rules: &'static [TableFsmOpRule<S, O, C, P>],
    pub apply: fn(S, &P) -> S,
}

impl<S: Copy, O: Copy + PartialEq + Debug, C, P> TableFsmSpec<S, O, C, P> {
    pub fn enabled_operations(&self, state: S, ctx: &C) -> Vec<TableFsmEnabledOp<O>> {
        if (self.is_terminal)(state) {
            return self
                .rules
                .iter()
                .map(|r| TableFsmEnabledOp::deny(r.op, self.terminal_reason))
                .collect();
        }
        self.rules
            .iter()
            .map(|r| match self.allowed_rule(state, r.op, ctx) {
                Ok(_) => TableFsmEnabledOp::allow(r.op),
                Err(reason) => TableFsmEnabledOp::deny(r.op, reason),
            })
            .collect()
    }

    fn allowed_rule(
        &self,
        state: S,
        op: O,
        ctx: &C,
    ) -> Result<&TableFsmOpRule<S, O, C, P>, String> {
        if (self.is_terminal)(state) {
            return Err(self.terminal_reason.to_string());
        }
        let rule = find_rule(self.rules, |r| r.op == op)?
            .ok_or_else(|| format!("operation {op:?} is not declared in FSM table"))?;
        (rule.guard)(state, ctx)?;
        Ok(rule)
    }

    pub fn evaluate(&self, state: S, op: O, ctx: &C) -> Result<P, String> {
        let rule = self.allowed_rule(state, op, ctx)?;
        Ok((rule.plan)(state, ctx))
    }

    pub fn apply(&self, state: S, plan: &P) -> S {
        (self.apply)(state, plan)
    }

    pub fn first_enabled_plan(&self, state: S, ctx: &C) -> Option<P> {
        if (self.is_terminal)(state) {
            return None;
        }
        ordered(self.rules, |rule| (rule.guard)(state, ctx).is_ok())
            .map(|rule| (rule.plan)(state, ctx))
    }
}

mod decision;
pub use decision::{decide, decide_json, Mode};
/// Return the unique eligible row with the lowest numeric rank. A missing
/// rank excludes the row. Report every tied winner in declaration order.
pub fn precedence<R>(
    rows: impl IntoIterator<Item = R>,
    mut rank: impl FnMut(&R) -> Option<i32>,
) -> Result<Option<R>, Vec<R>> {
    let mut winner = None;
    let mut ties = Vec::new();
    for row in rows {
        let Some(value) = rank(&row) else { continue };
        match winner {
            Some((best, _)) if value > best => {}
            Some((best, _)) if value == best => ties.push(row),
            _ => {
                winner = Some((value, row));
                ties.clear();
            }
        }
    }
    let Some((_, first)) = winner else {
        return Ok(None);
    };
    if ties.is_empty() {
        Ok(Some(first))
    } else {
        ties.insert(0, first);
        Err(ties)
    }
}

#[cfg(test)]
#[test]
fn precedence_reports_only_the_final_tied_minimum_in_input_order() {
    let rows = [('a', 4), ('b', 4), ('c', -1), ('d', 0), ('e', -1)];
    assert_eq!(precedence(rows, |_| None), Ok(None));
    assert_eq!(
        precedence(&rows[..3], |row| Some(row.1)),
        Ok(Some(&rows[2]))
    );
    assert_eq!(
        precedence(rows, |row| Some(row.1)),
        Err(vec![rows[2], rows[4]])
    );
}

/// Highest rank wins. Equal ranks retain the first declared row.
pub fn highest<R, K: Ord>(rows: &[R], mut rank: impl FnMut(&R) -> K) -> Option<&R> {
    rows.iter().min_by_key(|row| std::cmp::Reverse(rank(row)))
}

#[cfg(test)]
#[test]
fn highest_preserves_the_first_row_on_an_exact_tie() {
    let rows = [('a', 1), ('b', 2), ('c', 2)];
    assert_eq!(highest(&rows, |row| row.1), Some(&rows[1]));
    assert_eq!(highest(&rows[..0], |row| row.1), None);
}

#[cfg(test)]
#[test]
fn shared_decision_queries_preserve_membership_enabled_and_lookup_semantics() {
    let flags = [("enabled", true), ("disabled", false)];
    assert!(contains_key(&flags, "enabled"));
    assert!(contains_key(&flags, "disabled"));
    assert!(!contains_key(&flags, "missing"));
    assert!(enabled_key(&flags, "enabled"));
    assert!(!enabled_key(&flags, "disabled"));
    assert!(!enabled_key(&flags, "missing"));

    let aliases = [("openai", "openai_chat"), ("responses", "responses")];
    assert_eq!(lookup_value(&aliases, "openai"), Some("openai_chat"));
    assert_eq!(lookup_value(&aliases, "missing"), None);
    assert_eq!(lookup_value_or(&aliases, "missing", "fallback"), "fallback");
    assert_eq!(lookup_key(&aliases, "openai_chat"), Some("openai"));
    assert_eq!(lookup_key(&aliases, "missing"), None);
}
