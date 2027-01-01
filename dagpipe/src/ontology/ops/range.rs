// @chip:circuit-pure
//! Half-open u32 range assembly, gap planning, and frame revision expiry.

use super::mux::require;

/// Half-open sequence range `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeU32 {
    pub start: u32,
    pub end: u32,
}

impl RangeU32 {
    #[inline(always)]
    pub const fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }
    #[inline(always)]
    pub const fn is_valid(&self) -> bool {
        self.start < self.end
    }
}

/// Verify that valid chunks stay within `expected` and cover it without gaps (overlap allowed).
#[inline(always)]
pub fn assemble_contiguous(
    chunks: &[RangeU32],
    expected: RangeU32,
) -> Result<RangeU32, &'static str> {
    require(expected.is_valid(), "RANGE_INVALID")?;
    let covered = chunks.iter().copied().fold(expected.start, |cursor, _| {
        chunks
            .iter()
            .filter(|chunk| {
                chunk.is_valid()
                    && chunk.start >= expected.start
                    && chunk.start <= cursor
                    && chunk.end > cursor
                    && chunk.end <= expected.end
            })
            .map(|chunk| chunk.end)
            .max()
            .unwrap_or(cursor)
    });
    require(covered >= expected.end, "RANGE_GAP").map(|()| expected)
}

/// Return the first uncovered half-open gap in `window` given covered ranges.
#[inline(always)]
pub fn first_gap(covered: &[RangeU32], window: RangeU32) -> Option<RangeU32> {
    window.is_valid().then(|| {
        let mut clipped = clip_ranges(covered, window);
        clipped.sort_by_key(|range| (range.start, range.end));
        let (cursor, gap) =
            clipped
                .into_iter()
                .fold((window.start, None), |(cursor, found), range| {
                    let new_gap = found.or_else(|| {
                        (range.start > cursor).then_some(RangeU32::new(cursor, range.start))
                    });
                    let next_cursor = new_gap.map_or_else(|| cursor.max(range.end), |_| cursor);
                    (next_cursor, new_gap)
                });
        gap.or_else(|| (cursor < window.end).then_some(RangeU32::new(cursor, window.end)))
    })?
}

/// True when an incoming frame revision is stale or duplicate relative to applied.
#[inline(always)]
pub const fn revision_expired(applied_revision: u64, incoming_revision: u64) -> bool {
    incoming_revision <= applied_revision
}

/// Normalize, sort, and merge overlapping or adjacent half-open ranges (`start < end`).
pub fn merge_ranges(ranges: &[RangeU32]) -> Vec<RangeU32> {
    let mut valid: Vec<RangeU32> = ranges.iter().copied().filter(|r| r.is_valid()).collect();
    valid.sort_by_key(|r| (r.start, r.end));
    let cap = valid.len();
    valid
        .into_iter()
        .fold(Vec::with_capacity(cap), |mut merged, range| {
            let extended = merged
                .last_mut()
                .filter(|last| range.start <= last.end)
                .map(|last| last.end = last.end.max(range.end))
                .is_some();
            (!extended).then(|| merged.push(range));
            merged
        })
}

/// Clip valid ranges to half-open `window`, dropping empty intersections while preserving input order.
pub fn clip_ranges(ranges: &[RangeU32], window: RangeU32) -> Vec<RangeU32> {
    window
        .is_valid()
        .then(|| {
            ranges
                .iter()
                .filter(|r| r.is_valid())
                .filter_map(|r| {
                    let start = r.start.max(window.start);
                    let end = r.end.min(window.end);
                    (start < end).then_some(RangeU32::new(start, end))
                })
                .collect()
        })
        .unwrap_or_default()
}
