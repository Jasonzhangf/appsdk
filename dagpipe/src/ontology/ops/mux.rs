// @chip:circuit-pure
//! Multiplexers and optional signal gating primitives.

use crate::ontology::chips::gate;

#[inline(always)]
pub fn mux2<T: Copy>(sel: bool, when_true: T, when_false: T) -> T {
    [when_false, when_true][sel as usize]
}

#[inline(always)]
pub fn mux2_lazy<I, O>(
    sel: bool,
    input: I,
    yes: impl FnOnce(I) -> O,
    no: impl FnOnce(I) -> O,
) -> O {
    gate::select(sel, input, yes, no)
}

#[inline(always)]
pub fn mux4<T: Copy>(s1: bool, s0: bool, v00: T, v01: T, v10: T, v11: T) -> T {
    let low = mux2(s0, v01, v00);
    let high = mux2(s0, v11, v10);
    mux2(s1, high, low)
}

#[inline(always)]
pub fn mux_opt<T>(opt: Option<T>, fallback: T) -> T {
    opt.unwrap_or(fallback)
}

#[inline(always)]
pub fn gate_opt<T>(enable: bool, value: T) -> Option<T> {
    enable.then_some(value)
}

#[inline(always)]
pub fn demux2<T>(sel: bool, val: T) -> (Option<T>, Option<T>) {
    let mut slot = Some(val);
    let high = sel.then(|| slot.take()).flatten();
    (slot, high)
}

#[inline(always)]
pub fn require(cond: bool, err: &'static str) -> Result<(), &'static str> {
    gate::require(cond, err)
}

#[inline(always)]
pub fn select_result<T, E>(sel: bool, ok_val: T, err_val: E) -> Result<T, E> {
    sel.then_some(ok_val).ok_or(err_val)
}

#[inline(always)]
pub fn priority_mux<T: Copy, const N: usize>(entries: [(bool, T); N], default: T) -> T {
    entries
        .into_iter()
        .rev()
        .fold(default, |acc, (sel, val)| mux2(sel, val, acc))
}

/// 2:1 multiplexer for non-`Copy` owned values (`String`, structs, etc.).
#[inline(always)]
pub fn mux2_owned<T>(sel: bool, when_true: T, when_false: T) -> T {
    let mut pair = [Some(when_false), Some(when_true)];
    pair[sel as usize].take().expect("selected slot populated")
}

/// Priority-encoded multiplexer for non-`Copy` owned values.
#[inline(always)]
pub fn priority_mux_owned<T, const N: usize>(entries: [(bool, T); N], default: T) -> T {
    entries
        .into_iter()
        .rev()
        .fold(default, |acc, (sel, val)| mux2_owned(sel, val, acc))
}

/// Lazy priority-encoded multiplexer: invokes only the first selected handler (or `default`).
#[inline(always)]
pub fn priority_mux_lazy<I, O, const N: usize>(
    input: I,
    entries: [(bool, fn(I) -> O); N],
    default: fn(I) -> O,
) -> O {
    let handler = entries
        .into_iter()
        .find_map(|(sel, h)| sel.then_some(h))
        .unwrap_or(default);
    handler(input)
}

/// Fixed-width `(SourceKey, Option<T>)` priority selector; returns first `Some` or `PRIORITY_NONE_MATCH`.
#[inline(always)]
pub fn priority_some<K: Copy, T: Copy, const N: usize>(
    entries: [(K, Option<T>); N],
) -> Result<(K, T), &'static str> {
    entries
        .into_iter()
        .find_map(|(key, maybe_val)| maybe_val.map(|val| (key, val)))
        .ok_or("PRIORITY_NONE_MATCH")
}

/// Non-`Copy` variant of [`priority_some`]: returns first `Some` `(key, owned_value)`.
#[inline(always)]
pub fn priority_some_owned<K: Copy, T, const N: usize>(
    entries: [(K, Option<T>); N],
) -> Result<(K, T), &'static str> {
    entries
        .into_iter()
        .find_map(|(key, maybe_val)| maybe_val.map(|val| (key, val)))
        .ok_or("PRIORITY_NONE_MATCH")
}

/// Fail-closed `Option` guard gate: returns `Ok(val)` or `Err(err)`.
#[inline(always)]
pub fn require_some<T>(opt: Option<T>, err: &'static str) -> Result<T, &'static str> {
    opt.ok_or(err)
}

/// Lazy zero-branch `Option` fold for `@chip:circuit-pure` circuits.
#[inline(always)]
pub fn mux_opt_lazy<T, O>(
    opt: Option<T>,
    on_some: impl FnOnce(T) -> O,
    on_none: impl FnOnce() -> O,
) -> O {
    opt.map_or_else(on_none, on_some)
}

/// Lazy zero-branch `Result` fold for `@chip:circuit-pure` circuits.
#[inline(always)]
pub fn mux_result_lazy<T, E, O>(
    res: Result<T, E>,
    on_ok: impl FnOnce(T) -> O,
    on_err: impl FnOnce(E) -> O,
) -> O {
    res.map_or_else(on_err, on_ok)
}
