// @chip:circuit-pure
//! Pure arithmetic, register latch, EMA, counter, and ladder primitives.

use super::cmp;
use super::mux::mux2;

/// Clamp `v` into `[lo, hi.max(lo)]` (inverted bounds collapse to `lo`).
#[inline(always)]
pub fn clamp_u32(v: u32, lo: u32, hi: u32) -> u32 {
    v.clamp(lo, hi.max(lo))
}

/// Clamp `v` into `[lo, hi.max(lo)]` (inverted bounds collapse to `lo`).
#[inline(always)]
pub fn clamp_u64(v: u64, lo: u64, hi: u64) -> u64 {
    v.clamp(lo, hi.max(lo))
}

#[inline(always)]
pub fn min_u32(a: u32, b: u32) -> u32 {
    a.min(b)
}

#[inline(always)]
pub fn max_u32(a: u32, b: u32) -> u32 {
    a.max(b)
}

#[inline(always)]
pub fn min_u64(a: u64, b: u64) -> u64 {
    a.min(b)
}

#[inline(always)]
pub fn max_u64(a: u64, b: u64) -> u64 {
    a.max(b)
}

/// Compute `((v * num) / den + add).clamp(lo, hi)` using `u128` widening math
/// (`den == 0` is treated as `1`; the final result saturates at `hi` before `max(lo)`).
#[inline(always)]
pub fn scale_ratio_u32(v: u32, num: u64, den: u64, add: u64, lo: u32, hi: u32) -> u32 {
    let safe_den = u128::from(den.max(1));
    let scaled = (u128::from(v) * u128::from(num)) / safe_den;
    let shifted = scaled.saturating_add(u128::from(add));
    let capped = mux2(shifted >= u128::from(hi), hi, shifted as u32);
    capped.max(lo)
}

/// Exponential moving average: `((prev * prev_weight) + sample) / max(total_weight, 1)`.
/// The numerator is computed in `u128` (saturating on add) and saturates at `u64::MAX` after division.
#[inline(always)]
pub fn ema_u64(prev: Option<u64>, sample: u64, prev_weight: u64, total_weight: u64) -> u64 {
    let safe_total = u128::from(total_weight.max(1));
    prev.map_or(sample, |ema| {
        let numerator =
            (u128::from(ema) * u128::from(prev_weight)).saturating_add(u128::from(sample));
        (numerator / safe_total).min(u128::from(u64::MAX)) as u64
    })
}

/// Synchronous streak counter register update (`reset` dominates `inc`).
#[inline(always)]
pub fn streak_step(current: u8, inc: bool, reset: bool) -> u8 {
    let next = mux2(inc, current.saturating_add(1), current);
    mux2(reset, 0, next)
}

/// Hold an optional timestamp latch while `keep` is high; initialize with `now` on rising edge.
#[inline(always)]
pub fn latch_u64(prev: Option<u64>, now: u64, keep: bool) -> Option<u64> {
    let held = Some(prev.unwrap_or(now));
    mux2(keep, held, None)
}

/// Latch the minimum of `prev` and `candidate` when `update` is high.
#[inline(always)]
pub fn min_latch_u32(prev: Option<u32>, candidate: u32, update: bool) -> Option<u32> {
    let next_val = Some(prev.map_or(candidate, |p| p.min(candidate)));
    mux2(update, next_val, prev)
}

/// Step upward by one rung on a sorted ascending ladder, bounded by `ceiling`.
#[inline(always)]
pub fn ladder_step_up(ladder: &[u32], current: u32, ceiling: u32) -> u32 {
    ladder
        .iter()
        .copied()
        .find(|&rung| rung > current && rung <= ceiling)
        .unwrap_or_else(|| current.min(ceiling))
}

/// Step downward by `steps` rungs on a sorted ascending ladder, bounded by `floor`.
#[inline(always)]
pub fn ladder_step_down(ladder: &[u32], current: u32, steps: usize, floor: u32) -> u32 {
    let next = (0..steps).fold(current, |acc, _| {
        ladder
            .iter()
            .rev()
            .copied()
            .find(|&rung| rung < acc && rung >= floor)
            .unwrap_or(acc)
    });
    next.max(floor)
}

/// Return `val` if present and finite, otherwise `fallback`.
#[inline(always)]
pub fn finite_or(val: Option<f64>, fallback: f64) -> f64 {
    val.filter(|v| v.is_finite()).unwrap_or(fallback)
}

/// Return `Some(v)` only when `v` is finite and strictly greater than `0.0`.
#[inline(always)]
pub fn positive_finite(val: Option<f64>) -> Option<f64> {
    val.filter(|v| v.is_finite() && *v > 0.0)
}

/// Finite-safe EWMA: clamps `alpha` to `[0.0, 1.0]`, ignores non-finite samples.
#[inline(always)]
pub fn ema_f64(prev: Option<f64>, sample: f64, alpha: f64) -> f64 {
    let safe_prev = prev.filter(|p| p.is_finite());
    let a = mux2(alpha.is_finite(), alpha.clamp(0.0, 1.0), 0.0);
    let updated = safe_prev.map_or(sample, |p| p * (1.0 - a) + sample * a);
    mux2(sample.is_finite(), updated, safe_prev.unwrap_or(0.0))
}

/// Finite-safe minimum-value latch: updates only when `update` is high and `sample` is finite.
#[inline(always)]
pub fn min_latch_f64(prev: Option<f64>, sample: f64, update: bool) -> Option<f64> {
    let safe_prev = prev.filter(|p| p.is_finite());
    let next = Some(safe_prev.map_or(sample, |p| p.min(sample)));
    mux2(update && sample.is_finite(), next, safe_prev)
}

/// Step downward by `steps` rungs on a sorted ascending `f64` ladder bounded by `floor`.
#[inline(always)]
pub fn ladder_step_down_f64(ladder: &[f64], current: f64, steps: usize, floor: f64) -> f64 {
    let safe_floor = mux2(floor.is_finite(), floor, 0.0);
    let start = mux2(current.is_finite(), current, safe_floor);
    let next = (0..steps).fold(start, |acc, _| {
        ladder
            .iter()
            .rev()
            .copied()
            .find(|&rung| rung.is_finite() && rung < acc && rung >= safe_floor)
            .unwrap_or(acc)
    });
    next.max(safe_floor)
}

/// Compute `(num * scale) / den` using widening `u128` math, returning `0` when `den == 0`
/// and saturating at `u64::MAX` on overflow.
#[inline(always)]
pub fn safe_ratio_u64(num: u64, den: u64, scale: u64) -> u64 {
    let safe_den = u128::from(max_u64(den, 1));
    let product = u128::from(num).saturating_mul(u128::from(scale));
    let quotient = (product / safe_den).min(u128::from(u64::MAX)) as u64;
    mux2(cmp::eq(den, 0), 0, quotient)
}

/// Compute a clamped integer percentage in `[0..=100]`, returning `0` when `den == 0`.
#[inline(always)]
pub fn safe_percent_u64(num: u64, den: u64) -> u64 {
    clamp_u64(safe_ratio_u64(num, den, 100), 0, 100)
}

/// Compute clamped basis points in `[0..=10_000]`, returning `0` when `den == 0`.
#[inline(always)]
pub fn safe_bps_u64(num: u64, den: u64) -> u64 {
    clamp_u64(safe_ratio_u64(num, den, 10_000), 0, 10_000)
}

/// Policy for finite-safe optional f64 counter deltas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CounterDeltaMode {
    Raw,
    ClampZero,
    DropNegative,
}

const COUNTER_DELTA_TABLE: &[(CounterDeltaMode, fn(Option<f64>) -> Option<f64>)] = &[
    (CounterDeltaMode::Raw, |delta| delta),
    (CounterDeltaMode::ClampZero, |delta| {
        delta.map(|value| value.max(0.0))
    }),
    (CounterDeltaMode::DropNegative, |delta| {
        delta.filter(|value| *value >= 0.0)
    }),
];

/// Finite-safe optional counter delta with explicit negative-delta policy.
#[inline(always)]
pub fn counter_delta_f64(
    current: Option<f64>,
    previous: Option<f64>,
    mode: CounterDeltaMode,
) -> Option<f64> {
    let delta = current
        .zip(previous)
        .filter(|(cur, prev)| cur.is_finite() && prev.is_finite())
        .map(|(cur, prev)| cur - prev)
        .filter(|delta| delta.is_finite());
    table_engine::find_rule(COUNTER_DELTA_TABLE, |(m, _)| *m == mode)
        .ok()
        .flatten()
        .and_then(|(_, apply)| apply(delta))
}

/// Finite-safe scaled rate per second over a floored elapsed-time window.
/// `scale` converts delta units (for example `8.0` for bytes to bits).
#[inline(always)]
pub fn rate_per_sec_f64(
    delta: Option<f64>,
    elapsed_ms: f64,
    min_window_ms: f64,
    scale: f64,
) -> Option<f64> {
    let valid_window = elapsed_ms.is_finite()
        && elapsed_ms > 0.0
        && min_window_ms.is_finite()
        && min_window_ms >= 0.0
        && scale.is_finite();
    let window = elapsed_ms.max(min_window_ms);
    delta
        .filter(|value| value.is_finite())
        .zip(valid_window.then_some(window))
        .map(|(value, window)| value * 1000.0 * scale / window)
        .filter(|rate| rate.is_finite())
}

/// Finite-safe optional ratio: returns `None` unless both inputs are finite and denominator is positive.
#[inline(always)]
pub fn ratio_f64(numerator: Option<f64>, denominator: Option<f64>) -> Option<f64> {
    numerator
        .filter(|value| value.is_finite())
        .zip(denominator.filter(|value| value.is_finite() && *value > 0.0))
        .map(|(num, den)| num / den)
        .filter(|ratio| ratio.is_finite())
}

/// Finite-safe optional per-count mean scaled by a finite factor.
#[inline(always)]
pub fn mean_scaled_f64(total: Option<f64>, count: Option<f64>, scale: f64) -> Option<f64> {
    scale
        .is_finite()
        .then(|| ratio_f64(total, count).map(|mean| mean * scale))
        .flatten()
        .filter(|value| value.is_finite())
}

/// Finite-safe `f64` clamp. Non-finite `lo` defaults to `0.0`; non-finite `hi` falls back to
/// `safe_lo` (and `safe_hi = safe_hi.max(safe_lo)`). `+Inf` clamps to `safe_hi`; `NaN` and
/// `-Inf` clamp to `safe_lo`.
#[inline(always)]
pub fn clamp_f64(v: f64, lo: f64, hi: f64) -> f64 {
    let safe_lo = finite_or(Some(lo), 0.0);
    let safe_hi = finite_or(Some(hi), safe_lo).max(safe_lo);
    let non_finite = mux2(v == f64::INFINITY, safe_hi, safe_lo);
    mux2(v.is_finite(), v.clamp(safe_lo, safe_hi), non_finite)
}

/// Explicit rounding tie-break policy for [`round_decimals_f64`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundMode {
    /// Matches Rust `f64::round`: halves round away from zero (`2.5 -> 3.0`, `-2.5 -> -3.0`).
    HalfAwayFromZero,
    /// Matches JS `Math.round`: `(x + 0.5).floor()` (`2.5 -> 3.0`, `-2.5 -> -2.0`).
    HalfTowardPosInf,
}

const ROUND_MODE_TABLE: &[(RoundMode, fn(f64) -> f64)] = &[
    (RoundMode::HalfAwayFromZero, |scaled| scaled.round()),
    (RoundMode::HalfTowardPosInf, |scaled| (scaled + 0.5).floor()),
];

/// Round `value` to `decimals` (clamped to `12`) using `mode`.
/// Non-finite inputs return `0.0`; `-0.0` is normalized to `0.0`; overflow returns `value`.
#[inline(always)]
pub fn round_decimals_f64(value: f64, decimals: u8, mode: RoundMode) -> f64 {
    let factor = 10f64.powi(i32::from(decimals.min(12)));
    let scaled = value * factor;
    let rounded = table_engine::find_rule(ROUND_MODE_TABLE, |(m, _)| *m == mode)
        .ok()
        .flatten()
        .map_or(scaled, |(_, f)| f(scaled));
    let raw_out = rounded / factor;
    let normalized = mux2(raw_out == 0.0, 0.0, raw_out);
    let scaled_out = mux2(scaled.is_finite(), normalized, value);
    mux2(value.is_finite(), scaled_out, 0.0)
}
