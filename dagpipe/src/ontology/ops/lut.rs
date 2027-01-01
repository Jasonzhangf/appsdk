// @chip:circuit-pure
//! Programmable Logic Array (PLA) truth-table lookups backed by the shared `table_engine`.

use super::{cmp, mux};

/// Evaluate a complete, disjoint truth table via `Mode::Unique`.
/// Fails closed on `TABLE_RULE_AMBIGUOUS` or `TABLE_RULE_NOT_FOUND`.
#[inline(always)]
pub fn pla_unique<R, P, F, O>(rows: &[R], pred: P, map: F) -> Result<O, &'static str>
where
    P: Fn(&R) -> bool,
    F: Fn(&R) -> Result<O, &'static str>,
{
    let mut out = table_engine::decide(rows, table_engine::Mode::Unique, pred, map)?;
    out.pop().ok_or("TABLE_NO_MATCH")
}

/// Evaluate a priority-ordered truth table via `Mode::Ordered`.
/// Fails closed on `TABLE_NO_MATCH`.
#[inline(always)]
pub fn pla_ordered<R, P, F, O>(rows: &[R], pred: P, map: F) -> Result<O, &'static str>
where
    P: Fn(&R) -> bool,
    F: Fn(&R) -> Result<O, &'static str>,
{
    let mut out = table_engine::decide(rows, table_engine::Mode::Ordered, pred, map)?;
    out.truncate(1);
    out.pop().ok_or("TABLE_NO_MATCH")
}

/// Look up a single unique row reference backed by `table_engine::find_rule`.
/// Fails closed on `TABLE_RULE_AMBIGUOUS` or `TABLE_NO_MATCH`.
#[inline(always)]
pub fn lookup_unique<'a, R, P>(rows: &'a [R], pred: P) -> Result<&'a R, &'static str>
where
    P: Fn(&R) -> bool,
{
    table_engine::find_rule(rows, pred)?.ok_or("TABLE_NO_MATCH")
}

/// Priority-ordered source fallback: returns the first `(key, value)` where `value(row)` is `Some`.
/// Fails closed on `TABLE_NO_MATCH` without allocating a temporary `Vec` in callers.
#[inline(always)]
pub fn source_fallback<R, K, T, FK, FV>(
    rows: &[R],
    key: FK,
    value: FV,
) -> Result<(K, T), &'static str>
where
    FK: Fn(&R) -> K,
    FV: Fn(&R) -> Option<T>,
{
    let mut out = table_engine::decide(
        rows,
        table_engine::Mode::Ordered,
        |r| value(r).is_some(),
        |r| value(r).map(|v| (key(r), v)).ok_or("TABLE_NO_MATCH"),
    )?;
    out.truncate(1);
    out.pop().ok_or("TABLE_NO_MATCH")
}

/// Unique key-to-value lookup returning `default` on miss and `Err("TABLE_RULE_AMBIGUOUS")` on duplicates.
#[inline(always)]
pub fn map_key_or<K: PartialEq, V: Copy>(
    rows: &[(K, V)],
    key: &K,
    default: V,
) -> Result<V, &'static str> {
    Ok(table_engine::find_rule(rows, |(k, _)| k == key)?.map_or(default, |(_, v)| *v))
}

/// Ordered dispatch pairing predicate and reducer function pointer inside one table row.
#[inline(always)]
pub fn dispatch_ordered<R, I, O, P, H>(
    rows: &[R],
    pred: P,
    pick_handler: H,
    input: I,
) -> Result<O, &'static str>
where
    P: Fn(&R) -> bool,
    H: Fn(&R) -> fn(I) -> O,
{
    let mut handlers = table_engine::decide(rows, table_engine::Mode::Ordered, pred, |r| {
        Ok(pick_handler(r))
    })?;
    handlers.truncate(1);
    let handler = handlers.pop().ok_or("TABLE_NO_MATCH")?;
    Ok(handler(input))
}

/// Match an optional PLA rule cell (`None` = wildcard, `Some(expected)` = exact match).
#[inline(always)]
pub fn cell_eq<T: PartialEq>(rule_cell: Option<T>, actual: T) -> bool {
    rule_cell.is_none_or(|expected| cmp::eq(expected, actual))
}

/// Ordered rule table evaluation with explicit fallback when no row matches.
/// Uses `table_engine::decide(Mode::Ordered)` and keeps the first matching row.
#[inline(always)]
pub fn ordered_rule_decide<R, P, F, T>(
    rows: &[R],
    pred: P,
    map: F,
    fallback: T,
) -> Result<T, &'static str>
where
    P: Fn(&R) -> bool,
    F: Fn(&R) -> Result<T, &'static str>,
{
    let res = table_engine::decide(rows, table_engine::Mode::Ordered, pred, map);
    let mapped: Result<Option<T>, &'static str> = res
        .map(|mut out| {
            out.truncate(1);
            out.pop()
        })
        .or_else(|err| mux::select_result(cmp::eq(err, "TABLE_NO_MATCH"), None, err));
    mapped.map(|opt| opt.unwrap_or(fallback))
}

/// Priority-ordered row reference lookup backed by `table_engine::Mode::Ordered`.
/// Fails closed on `TABLE_NO_MATCH`.
#[inline(always)]
pub fn lookup_ordered<'a, R, P>(rows: &'a [R], pred: P) -> Result<&'a R, &'static str>
where
    P: Fn(&R) -> bool,
{
    let stride = std::mem::size_of::<R>();
    let base = rows.as_ptr() as usize;
    let mut out = table_engine::decide(rows, table_engine::Mode::Ordered, pred, |r| {
        let delta = (r as *const R as usize) - base;
        let idx = mux::mux2(cmp::eq(stride, 0), 0, delta / stride.max(1));
        Ok(idx)
    })?;
    out.truncate(1);
    let idx = out.pop().ok_or("TABLE_NO_MATCH")?;
    rows.get(idx).ok_or("TABLE_NO_MATCH")
}

/// Half-open range band `[min_incl, max_excl)` mapping a comparable value to a copyable output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeBucketRow<K, V: Copy> {
    pub min_incl: Option<K>,
    pub max_excl: Option<K>,
    pub out: V,
}

/// Look up the unique `[min_incl, max_excl)` bucket containing `value` via `table_engine::find_rule`.
/// Fails closed on `TABLE_RULE_AMBIGUOUS` or `RANGE_BUCKET_NO_MATCH`.
#[inline(always)]
pub fn range_bucket_lut<K: PartialOrd, V: Copy>(
    rows: &[RangeBucketRow<K, V>],
    value: K,
) -> Result<V, &'static str> {
    table_engine::find_rule(rows, |r| {
        r.min_incl.as_ref().is_none_or(|lo| &value >= lo)
            && r.max_excl.as_ref().is_none_or(|hi| &value < hi)
    })?
    .map(|r| r.out)
    .ok_or("RANGE_BUCKET_NO_MATCH")
}

/// Unique membership query returning `Err("TABLE_RULE_AMBIGUOUS")` on duplicate keys.
#[inline(always)]
pub fn contains_key<K: PartialEq, V>(rows: &[(K, V)], key: &K) -> Result<bool, &'static str> {
    Ok(table_engine::find_rule(rows, |(k, _)| k == key)?.is_some())
}

/// Unique boolean-enablement lookup failing closed on duplicate keys (including conflicting flags).
#[inline(always)]
pub fn enabled_key<K: PartialEq>(rows: &[(K, bool)], key: &K) -> Result<bool, &'static str> {
    Ok(table_engine::find_rule(rows, |(k, _)| k == key)?.is_some_and(|(_, enabled)| *enabled))
}

/// Unique key-to-value lookup returning `Ok(None)` on miss and `Err("TABLE_RULE_AMBIGUOUS")` on duplicates.
#[inline(always)]
pub fn lookup_value<K: PartialEq, V: Copy>(
    rows: &[(K, V)],
    key: &K,
) -> Result<Option<V>, &'static str> {
    Ok(table_engine::find_rule(rows, |(k, _)| k == key)?.map(|(_, v)| *v))
}

/// Unique reverse lookup returning the key reference matching `target`, failing closed on duplicate targets.
#[inline(always)]
pub fn lookup_key<'a, K, V: PartialEq>(
    rows: &'a [(K, V)],
    target: &V,
) -> Result<Option<&'a K>, &'static str> {
    Ok(table_engine::find_rule(rows, |(_, v)| v == target)?.map(|(k, _)| k))
}
