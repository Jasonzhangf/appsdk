// @chip:circuit-pure
//! Table-configured batch lane reductions, argmax/argmin, ranking, and coalescing.

use super::cmp;
use super::mux;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaneFold {
    Max,
    Min,
    Sum,
    CountTrue,
    AnyTrue,
    AllTrue,
}

/// One fold row binding a lane index to its reduction operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaneFoldRule {
    pub lane: usize,
    pub fold: LaneFold,
}

/// Cold-slot view consumed by [`fold_lanes`].
pub trait LaneFoldTable<const N: usize> {
    fn lane_fold_rows(&self) -> &[LaneFoldRule];
}

/// Batch item view consumed by [`fold_lanes`].
pub trait Lanes<const N: usize> {
    fn lanes(&self) -> [u32; N];
}

const LANE_FOLD_TABLE: &[(LaneFold, fn(Option<u32>, u32) -> u32)] = &[
    (LaneFold::Max, |acc, v| acc.map_or(v, |a| a.max(v))),
    (LaneFold::Min, |acc, v| acc.map_or(v, |a| a.min(v))),
    (LaneFold::Sum, |acc, v| {
        acc.map_or(v, |a| a.saturating_add(v))
    }),
    (LaneFold::CountTrue, |acc, v| {
        acc.unwrap_or(0).saturating_add(u32::from(v != 0))
    }),
    (LaneFold::AnyTrue, |acc, v| {
        u32::from(acc.is_some_and(|a| a != 0) || (v != 0))
    }),
    (LaneFold::AllTrue, |acc, v| {
        u32::from(acc.is_none_or(|a| a != 0) && (v != 0))
    }),
];

#[inline(always)]
fn advance_lane(fold: LaneFold, acc: Option<u32>, value: u32) -> u32 {
    table_engine::find_rule(LANE_FOLD_TABLE, |(f, _)| *f == fold)
        .ok()
        .flatten()
        .map_or_else(|| acc.unwrap_or(value), |(_, apply)| apply(acc, value))
}

/// L0 `fold_lanes`: borrowed batch -> per-lane fold (`None` for an empty batch).
pub fn fold_lanes<C, T, const N: usize>(cold: &C, items: &[T]) -> Result<Option<[u32; N]>, String>
where
    C: LaneFoldTable<N>,
    T: Lanes<N>,
{
    let rows = cold.lane_fold_rows();
    let mut folds = [LaneFold::Max; N];
    folds.iter_mut().enumerate().try_for_each(|(lane, slot)| {
        *slot = table_engine::find_rule(rows, |row| row.lane == lane)
            .map_err(str::to_string)?
            .ok_or_else(|| "LANE_FOLD_NO_MATCH".to_string())?
            .fold;
        Ok::<(), String>(())
    })?;
    let mut iter = items.iter();
    Ok(iter.next().map(|first| {
        let mut init = first.lanes();
        init.iter_mut()
            .zip(folds)
            .for_each(|(slot, fold)| *slot = advance_lane(fold, None, *slot));
        iter.fold(init, |mut acc, item| {
            acc.iter_mut()
                .zip(item.lanes())
                .zip(folds)
                .for_each(|((slot, value), fold)| *slot = advance_lane(fold, Some(*slot), value));
            acc
        })
    }))
}

/// Reduce a boolean wire slice using `LaneFold` (`CountTrue`, `AnyTrue`, `AllTrue`, etc.).
pub fn fold_bools(wires: &[bool], op: LaneFold) -> u32 {
    let mut iter = wires.iter().copied();
    let empty_val = mux::mux2(op == LaneFold::AllTrue, 1, 0);
    iter.next().map_or(empty_val, |first| {
        let seed = advance_lane(op, None, u32::from(first));
        iter.fold(seed, |acc, w| advance_lane(op, Some(acc), u32::from(w)))
    })
}

fn extrema_by<T, F>(items: &[T], score: F, prefer_higher: bool) -> Option<(usize, &T)>
where
    F: Fn(&T) -> f64,
{
    items
        .iter()
        .enumerate()
        .fold(None::<(usize, &T, f64)>, |best, (idx, item)| {
            let s = score(item);
            let better = s.is_finite()
                && best.is_none_or(|(_, _, bs)| mux::mux2(prefer_higher, s > bs, s < bs));
            mux::mux2(better, Some((idx, item, s)), best)
        })
        .map(|(idx, item, _)| (idx, item))
}

/// Deterministic max-score selector ignoring non-finite scores; first index wins ties.
pub fn argmax_by<T, F>(items: &[T], score: F) -> Option<(usize, &T)>
where
    F: Fn(&T) -> f64,
{
    extrema_by(items, score, true)
}

/// Stable ascending index ranking preserving caller-side object fields across WASM/JSON.
pub fn rank_indices_by<T, K, F>(items: &[T], key: F) -> Vec<usize>
where
    K: Ord,
    F: Fn(&T) -> K,
{
    let mut indices: Vec<usize> = (0..items.len()).collect();
    indices.sort_by(|&a, &b| key(&items[a]).cmp(&key(&items[b])));
    indices
}

/// Deduplicate items by key while preserving first-seen key order, folding duplicate
/// keys deterministically with `merge_fn(existing, incoming) -> merged`.
pub fn coalesce_by_key<T, K, KeyFn, MergeFn>(
    items: impl IntoIterator<Item = T>,
    mut key_fn: KeyFn,
    mut merge_fn: MergeFn,
) -> Vec<T>
where
    K: Ord,
    KeyFn: FnMut(&T) -> K,
    MergeFn: FnMut(&T, T) -> T,
{
    let init = (
        std::collections::BTreeMap::<K, usize>::new(),
        Vec::<T>::new(),
    );
    items
        .into_iter()
        .fold(init, |(mut index_by_key, mut out), item| {
            let key = key_fn(&item);
            let existing_idx = index_by_key.get(&key).copied();
            mux::mux2_lazy(
                cmp::is_some(&existing_idx),
                (
                    existing_idx,
                    key,
                    item,
                    &mut index_by_key,
                    &mut out,
                    &mut merge_fn,
                ),
                |(idx_opt, _key, incoming, _map, vec, merge)| {
                    let idx = idx_opt.unwrap_or(0);
                    let merged = merge(&vec[idx], incoming);
                    vec[idx] = merged;
                },
                |(_idx_opt, key, incoming, map, vec, _merge)| {
                    let next_idx = vec.len();
                    vec.push(incoming);
                    map.insert(key, next_idx);
                },
            );
            (index_by_key, out)
        })
        .1
}

/// Stable two-tier priority partition followed by bounded truncation to `limit`:
/// primary items (`is_primary(&item) == true`) appear first in original order,
/// followed by secondary items in original order.
pub fn prioritize_and_take<T, PredFn>(
    items: impl IntoIterator<Item = T>,
    mut is_primary: PredFn,
    limit: usize,
) -> Vec<T>
where
    PredFn: FnMut(&T) -> bool,
{
    let (primary, secondary): (Vec<T>, Vec<T>) =
        items.into_iter().partition(|item| is_primary(item));
    primary.into_iter().chain(secondary).take(limit).collect()
}

/// Deterministic min-score selector ignoring non-finite scores; first index wins ties.
pub fn argmin_by<T, F>(items: &[T], score: F) -> Option<(usize, &T)>
where
    F: Fn(&T) -> f64,
{
    extrema_by(items, score, false)
}

/// Finite-safe deterministic Top-K descending index selector; ties broken by smaller index.
pub fn topk_indices_by<T, F>(items: &[T], k: usize, score: F) -> Vec<usize>
where
    F: Fn(&T) -> f64,
{
    (k > 0)
        .then(|| {
            let mut scored: Vec<(usize, f64)> = items
                .iter()
                .enumerate()
                .filter_map(|(idx, item)| {
                    let s = score(item);
                    s.is_finite().then_some((idx, s))
                })
                .collect();
            scored.sort_by(|&(a_idx, a_score), &(b_idx, b_score)| {
                b_score
                    .partial_cmp(&a_score)
                    .unwrap_or_else(|| b_score.total_cmp(&a_score))
                    .then_with(|| a_idx.cmp(&b_idx))
            });
            scored.truncate(k);
            scored.into_iter().map(|(idx, _)| idx).collect()
        })
        .unwrap_or_default()
}

/// Filter indices by `keep` and sort stably ascending by `key`.
pub fn filter_rank_indices<T, P, K, F>(items: &[T], mut keep: P, mut key: F) -> Vec<usize>
where
    P: FnMut(&T) -> bool,
    K: Ord,
    F: FnMut(&T) -> K,
{
    let mut keyed: Vec<(usize, K)> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| keep(item).then(|| (idx, key(item))))
        .collect();
    keyed.sort_by(|a, b| a.1.cmp(&b.1));
    keyed.into_iter().map(|(idx, _)| idx).collect()
}
