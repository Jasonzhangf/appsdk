// @chip:circuit-pure
//! Pagination slices, policy clamping, and keyed snapshot diffs.

use super::{arith, cmp, logic, mux};
use std::collections::{BTreeMap, BTreeSet};

/// Borrowed pagination slice with deterministic continuation metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageSlice<'a, T> {
    pub items: &'a [T],
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub has_more: bool,
    pub next_offset: Option<usize>,
}

/// Overflow-safe deterministic pagination slice selector.
#[inline(always)]
pub fn paginate_slice<T>(items: &[T], offset: usize, limit: usize) -> PageSlice<'_, T> {
    let total = items.len();
    let start = offset.min(total);
    let end = start.saturating_add(limit).min(total);
    let has_more = limit > 0 && end < total;
    PageSlice {
        items: &items[start..end],
        total,
        offset: start,
        limit,
        has_more,
        next_offset: mux::gate_opt(has_more, end),
    }
}

/// Cold policy bounding requested page limits with a default and hard maximum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageLimitPolicy {
    pub default_limit: u32,
    pub max_limit: u32,
}

/// Clamped pagination query bounds with overflow-safe continuation metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageQueryBounds {
    pub total_items: u64,
    pub clamped_offset: u64,
    pub clamped_limit: u32,
    pub has_more: bool,
    pub next_offset: Option<u64>,
}

/// Clamp requested offset/limit against `policy` and `total_items`.
/// `requested_limit == 0` selects `policy.default_limit`; `policy.max_limit == 0` yields limit `0`.
#[inline(always)]
pub fn clamp_page_query(
    policy: &PageLimitPolicy,
    total_items: u64,
    requested_offset: u64,
    requested_limit: u32,
) -> PageQueryBounds {
    let raw_limit = mux::mux2(
        cmp::eq(requested_limit, 0),
        policy.default_limit,
        requested_limit,
    );
    let clamped_limit = mux::mux2(
        cmp::eq(policy.max_limit, 0),
        0,
        arith::clamp_u32(raw_limit, 1, policy.max_limit),
    );
    let clamped_offset = arith::min_u64(requested_offset, total_items);
    let end = clamped_offset
        .saturating_add(u64::from(clamped_limit))
        .min(total_items);
    let has_more = logic::and(cmp::gt(clamped_limit, 0), cmp::lt(end, total_items));
    PageQueryBounds {
        total_items,
        clamped_offset,
        clamped_limit,
        has_more,
        next_offset: mux::gate_opt(has_more, end),
    }
}

/// Clamp `offset`/`limit` with [`clamp_page_query`] and slice `items` via [`paginate_slice`].
#[inline(always)]
pub fn paginate_clamped<'a, T>(
    policy: &PageLimitPolicy,
    items: &'a [T],
    offset: usize,
    limit: usize,
) -> PageSlice<'a, T> {
    let requested_limit = u32::try_from(limit).unwrap_or(u32::MAX);
    let bounds = clamp_page_query(policy, items.len() as u64, offset as u64, requested_limit);
    paginate_slice(
        items,
        bounds.clamped_offset as usize,
        bounds.clamped_limit as usize,
    )
}

/// Diff category produced by [`diff_keyed_snapshots`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyedDiffKind {
    Added,
    Modified,
    Removed,
}

/// One sorted key diff entry produced by [`diff_keyed_snapshots`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyedDiffEntry<K> {
    pub key: K,
    pub kind: KeyedDiffKind,
}

/// Compute sorted Added/Modified/Removed diff between two keyed snapshots.
/// Duplicate keys within a slice resolve last-entry-wins; unchanged entries are omitted.
pub fn diff_keyed_snapshots<K: Clone + Ord, V: PartialEq>(
    before: &[(K, V)],
    after: &[(K, V)],
) -> Vec<KeyedDiffEntry<K>> {
    let before_map: BTreeMap<&K, &V> = before.iter().map(|(k, v)| (k, v)).collect();
    let after_map: BTreeMap<&K, &V> = after.iter().map(|(k, v)| (k, v)).collect();
    let keys: BTreeSet<&K> = before_map
        .keys()
        .copied()
        .chain(after_map.keys().copied())
        .collect();
    keys.into_iter()
        .filter_map(|k| {
            let b = before_map.get(k);
            let a = after_map.get(k);
            let kind = mux::priority_mux(
                [
                    (b.is_none() && a.is_some(), Some(KeyedDiffKind::Added)),
                    (b.is_some() && a.is_none(), Some(KeyedDiffKind::Removed)),
                    (
                        b.zip(a).is_some_and(|(bv, av)| bv != av),
                        Some(KeyedDiffKind::Modified),
                    ),
                ],
                None,
            );
            kind.map(|kind| KeyedDiffEntry {
                key: k.clone(),
                kind,
            })
        })
        .collect()
}

/// One row mapping a keyed snapshot diff kind plus current deletion state to a Git-style
/// workspace status letter (`A`/`M`/`D`/`R`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyedDiffStatusRow {
    pub kind: KeyedDiffKind,
    pub current_deleted: bool,
    pub status: &'static str,
}

/// Map a keyed snapshot diff to its Git-style workspace status letter via `table_engine`.
pub fn keyed_diff_status_letter(
    kind: KeyedDiffKind,
    current_deleted: bool,
) -> Result<&'static str, &'static str> {
    const ROWS: &[KeyedDiffStatusRow] = &[
        KeyedDiffStatusRow {
            kind: KeyedDiffKind::Removed,
            current_deleted: false,
            status: "R",
        },
        KeyedDiffStatusRow {
            kind: KeyedDiffKind::Removed,
            current_deleted: true,
            status: "R",
        },
        KeyedDiffStatusRow {
            kind: KeyedDiffKind::Added,
            current_deleted: false,
            status: "A",
        },
        KeyedDiffStatusRow {
            kind: KeyedDiffKind::Added,
            current_deleted: true,
            status: "D",
        },
        KeyedDiffStatusRow {
            kind: KeyedDiffKind::Modified,
            current_deleted: false,
            status: "M",
        },
        KeyedDiffStatusRow {
            kind: KeyedDiffKind::Modified,
            current_deleted: true,
            status: "D",
        },
    ];
    let row = table_engine::find_rule(ROWS, |row| {
        row.kind == kind && row.current_deleted == current_deleted
    })?
    .ok_or("FOLD_DIFF_STATUS_MISSING")?;
    Ok(row.status)
}
