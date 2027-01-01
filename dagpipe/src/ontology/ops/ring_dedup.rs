// @chip:circuit-pure
//! Ring-buffer indexing, idempotent deduplication, and hysteresis flow-control gates.

use super::mux::priority_mux;

/// Returns true if `candidate` is already present in a fixed-size ring slice.
#[inline(always)]
pub fn idempotent_seen_check<T: PartialEq>(ring: &[Option<T>], candidate: &T) -> bool {
    table_engine::ordered(ring, |slot| {
        slot.as_ref().is_some_and(|item| item == candidate)
    })
    .is_some()
}

/// Schmitt-trigger watermark hysteresis gate:
/// rises when `level >= high_watermark`, drops when `level <= low_watermark`, holds in between.
#[inline(always)]
pub const fn watermark_hysteresis_gate(
    currently_high: bool,
    level: u64,
    low_watermark: u64,
    high_watermark: u64,
) -> bool {
    let low_branch = [currently_high, false][(level <= low_watermark) as usize];
    [low_branch, true][(level >= high_watermark) as usize]
}

/// Advance a ring buffer cursor modulo `capacity` (returns `0` when `capacity == 0`).
#[inline(always)]
pub const fn ring_slot_next(cursor: usize, capacity: usize) -> usize {
    let safe_cap = [capacity, 1][(capacity == 0) as usize];
    let slot = cursor % safe_cap;
    let next = [slot + 1, 0][(slot + 1 == safe_cap) as usize];
    [next, 0][(capacity == 0) as usize]
}

/// Classification of an idempotent content marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerClass {
    Empty,
    Echo,
    Duplicate,
    New,
}

/// Trim and classify `content` against optional hub-echo and last-synced hashes.
#[inline(always)]
pub fn idempotent_marker_classify(
    content: &str,
    last_applied_from_hub: Option<&str>,
    last_synced: Option<&str>,
) -> MarkerClass {
    let marker = content.trim();
    priority_mux(
        [
            (marker.is_empty(), MarkerClass::Empty),
            (
                last_applied_from_hub.is_some_and(|value| value.trim() == marker),
                MarkerClass::Echo,
            ),
            (
                last_synced.is_some_and(|value| value.trim() == marker),
                MarkerClass::Duplicate,
            ),
        ],
        MarkerClass::New,
    )
}
