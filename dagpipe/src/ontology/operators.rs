//! Zero-IO, domain-agnostic L0 base operator library (18 categories, 192 operators).
//!
//! Provides combinational logic gates (`logic`), multiplexers (`mux`),
//! comparators (`cmp`), arithmetic / register primitives (`arith`), PLA
//! truth-table lookup (`lut`) backed by the single shared `appsdk-table-engine`,
//! boolean fact-vector lookup (`flag_lut`), batch lane/collection folds (`fold`),
//! timing/quota/circuit-breaker primitives (`timer`), ring dedup/hysteresis
//! (`ring_dedup`), integer geometry (`geometry`), boundary framing/text gates
//! (`parse_gate`), FSM projection/reduction (`fsm`), contiguous half-open ranges
//! (`range`), canonical identity keys (`identity`), pixel/tier budgets (`budget`),
//! cycle-safe DAG ordering / weighted critical paths (`graph`), linear sealed
//! states/IDs/capability tokens (`sealed`), and SemVer/capability compatibility
//! negotiation (`compat`).
//!
//! Most operators are zero-heap; only explicit `Vec`/`String`-returning
//! operators (`fold::{rank_indices_by, topk_indices_by, coalesce_by_key,
//! prioritize_and_take}`, `parse_gate::truncate_chars`, `fsm::enabled_ops`,
//! `identity::canonical_key`, and `sealed::SealedId::parse`) allocate.
//!
//! Every policy circuit across AppSDK consumers should compose these base
//! operators with `@table:decisions` / `@table:transitions` tables rather than
//! authoring ad-hoc `if` / `match` branching logic.

pub use super::compat_ops as compat;
pub use super::sealed_ops as sealed;

/// Combinational boolean logic gates and fixed-size wire bus.
pub mod logic {
    #[inline(always)]
    pub const fn not(a: bool) -> bool {
        !a
    }

    #[inline(always)]
    pub const fn and(a: bool, b: bool) -> bool {
        a && b
    }

    #[inline(always)]
    pub const fn and3(a: bool, b: bool, c: bool) -> bool {
        a && b && c
    }

    #[inline(always)]
    pub const fn and4(a: bool, b: bool, c: bool, d: bool) -> bool {
        a && b && c && d
    }

    #[inline(always)]
    pub const fn or(a: bool, b: bool) -> bool {
        a || b
    }

    #[inline(always)]
    pub const fn or3(a: bool, b: bool, c: bool) -> bool {
        a || b || c
    }

    #[inline(always)]
    pub const fn or4(a: bool, b: bool, c: bool, d: bool) -> bool {
        a || b || c || d
    }

    #[inline(always)]
    pub const fn nand(a: bool, b: bool) -> bool {
        !(a && b)
    }

    #[inline(always)]
    pub const fn nor(a: bool, b: bool) -> bool {
        !(a || b)
    }

    #[inline(always)]
    pub const fn xor(a: bool, b: bool) -> bool {
        a ^ b
    }

    #[inline(always)]
    pub const fn xnor(a: bool, b: bool) -> bool {
        !(a ^ b)
    }

    #[inline(always)]
    pub const fn implies(a: bool, b: bool) -> bool {
        !a || b
    }

    #[inline(always)]
    pub const fn nand3(a: bool, b: bool, c: bool) -> bool {
        !(a && b && c)
    }

    #[inline(always)]
    pub const fn nor3(a: bool, b: bool, c: bool) -> bool {
        !(a || b || c)
    }

    #[inline(always)]
    pub const fn enable(en: bool, sig: bool) -> bool {
        en && sig
    }

    #[inline(always)]
    pub fn all(wires: &[bool]) -> bool {
        wires.iter().copied().all(|w| w)
    }

    #[inline(always)]
    pub fn any(wires: &[bool]) -> bool {
        wires.iter().copied().any(|w| w)
    }

    #[inline(always)]
    pub fn none(wires: &[bool]) -> bool {
        !any(wires)
    }

    /// Fixed-width combinational boolean wire bus.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SignalBus<const N: usize> {
        wires: [bool; N],
    }

    impl<const N: usize> SignalBus<N> {
        #[inline(always)]
        pub const fn new() -> Self {
            Self { wires: [false; N] }
        }

        #[inline(always)]
        pub const fn from_wires(wires: [bool; N]) -> Self {
            Self { wires }
        }

        #[inline(always)]
        pub fn set(&mut self, index: usize, value: bool) {
            self.wires[index] = value;
        }

        #[inline(always)]
        pub const fn get(&self, index: usize) -> bool {
            self.wires[index]
        }

        #[inline(always)]
        pub fn and_mask(&self, mask: u64) -> bool {
            let bits = self.to_u64();
            (bits & mask) == mask
        }

        #[inline(always)]
        pub fn or_mask(&self, mask: u64) -> bool {
            let bits = self.to_u64();
            (bits & mask) != 0
        }

        #[inline(always)]
        pub fn to_u64(&self) -> u64 {
            let mut out = 0u64;
            let limit = if N < 64 { N } else { 64 };
            let mut i = 0;
            while i < limit {
                if self.wires[i] {
                    out |= 1u64 << i;
                }
                i += 1;
            }
            out
        }
    }

    impl<const N: usize> Default for SignalBus<N> {
        fn default() -> Self {
            Self::new()
        }
    }
}

/// Multiplexers and optional signal gating primitives.
pub mod mux {
    use crate::ontology::chips::gate;

    #[inline(always)]
    pub fn mux2<T: Copy>(sel: bool, when_true: T, when_false: T) -> T {
        if sel {
            when_true
        } else {
            when_false
        }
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
        if sel {
            (None, Some(val))
        } else {
            (Some(val), None)
        }
    }

    #[inline(always)]
    pub fn require(cond: bool, err: &'static str) -> Result<(), &'static str> {
        gate::require(cond, err)
    }

    #[inline(always)]
    pub fn select_result<T, E>(sel: bool, ok_val: T, err_val: E) -> Result<T, E> {
        if sel {
            Ok(ok_val)
        } else {
            Err(err_val)
        }
    }

    #[inline(always)]
    pub fn priority_mux<T: Copy, const N: usize>(entries: [(bool, T); N], default: T) -> T {
        let mut out = default;
        let mut i = N;
        while i > 0 {
            i -= 1;
            let (sel, val) = entries[i];
            out = mux2(sel, val, out);
        }
        out
    }

    /// 2:1 multiplexer for non-`Copy` owned values (`String`, structs, etc.).
    #[inline(always)]
    pub fn mux2_owned<T>(sel: bool, when_true: T, when_false: T) -> T {
        if sel {
            when_true
        } else {
            when_false
        }
    }

    /// Priority-encoded multiplexer for non-`Copy` owned values.
    #[inline(always)]
    pub fn priority_mux_owned<T, const N: usize>(entries: [(bool, T); N], default: T) -> T {
        let mut out = default;
        for (sel, val) in entries.into_iter().rev() {
            out = mux2_owned(sel, val, out);
        }
        out
    }

    /// Lazy priority-encoded multiplexer: invokes only the first selected handler (or `default`).
    #[inline(always)]
    pub fn priority_mux_lazy<I, O, const N: usize>(
        input: I,
        entries: [(bool, fn(I) -> O); N],
        default: fn(I) -> O,
    ) -> O {
        for (sel, handler) in entries {
            if sel {
                return handler(input);
            }
        }
        default(input)
    }

    /// Fixed-width `(SourceKey, Option<T>)` priority selector; returns first `Some` or `PRIORITY_NONE_MATCH`.
    #[inline(always)]
    pub fn priority_some<K: Copy, T: Copy, const N: usize>(
        entries: [(K, Option<T>); N],
    ) -> Result<(K, T), &'static str> {
        for (key, maybe_val) in entries {
            if let Some(val) = maybe_val {
                return Ok((key, val));
            }
        }
        Err("PRIORITY_NONE_MATCH")
    }

    /// Non-`Copy` variant of [`priority_some`]: returns first `Some` `(key, owned_value)`.
    #[inline(always)]
    pub fn priority_some_owned<K: Copy, T, const N: usize>(
        entries: [(K, Option<T>); N],
    ) -> Result<(K, T), &'static str> {
        for (key, maybe_val) in entries {
            if let Some(val) = maybe_val {
                return Ok((key, val));
            }
        }
        Err("PRIORITY_NONE_MATCH")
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
        match opt {
            Some(v) => on_some(v),
            None => on_none(),
        }
    }

    /// Lazy zero-branch `Result` fold for `@chip:circuit-pure` circuits.
    #[inline(always)]
    pub fn mux_result_lazy<T, E, O>(
        res: Result<T, E>,
        on_ok: impl FnOnce(T) -> O,
        on_err: impl FnOnce(E) -> O,
    ) -> O {
        match res {
            Ok(v) => on_ok(v),
            Err(e) => on_err(e),
        }
    }
}

/// Pure comparators returning 1-bit boolean wires.
pub mod cmp {
    #[inline(always)]
    pub fn eq<T: PartialEq>(a: T, b: T) -> bool {
        a == b
    }

    #[inline(always)]
    pub fn ne<T: PartialEq>(a: T, b: T) -> bool {
        a != b
    }

    #[inline(always)]
    pub fn lt<T: PartialOrd>(a: T, b: T) -> bool {
        a < b
    }

    #[inline(always)]
    pub fn le<T: PartialOrd>(a: T, b: T) -> bool {
        a <= b
    }

    #[inline(always)]
    pub fn gt<T: PartialOrd>(a: T, b: T) -> bool {
        a > b
    }

    #[inline(always)]
    pub fn ge<T: PartialOrd>(a: T, b: T) -> bool {
        a >= b
    }

    #[inline(always)]
    pub fn in_range_incl<T: PartialOrd>(v: T, lo: T, hi: T) -> bool {
        v >= lo && v <= hi
    }

    #[inline(always)]
    pub fn in_range_half_open<T: PartialOrd>(v: T, lo: T, hi: T) -> bool {
        v >= lo && v < hi
    }

    #[inline(always)]
    pub const fn elapsed_ge(now: u64, since: u64, threshold: u64) -> bool {
        now.saturating_sub(since) >= threshold
    }

    #[inline(always)]
    pub const fn is_some<T>(opt: &Option<T>) -> bool {
        opt.is_some()
    }

    #[inline(always)]
    pub const fn is_none<T>(opt: &Option<T>) -> bool {
        opt.is_none()
    }

    /// Finite-safe approximate floating-point equality comparator (`eps >= 0.0`).
    #[inline(always)]
    pub fn approx_eq_f64(a: f64, b: f64, eps: f64) -> bool {
        a.is_finite() && b.is_finite() && eps.is_finite() && eps >= 0.0 && (a - b).abs() <= eps
    }
}

/// Pure arithmetic, register latch, EMA, counter, and ladder primitives.
pub mod arith {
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
        let capped = if shifted >= u128::from(hi) {
            hi
        } else {
            shifted as u32
        };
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
        let mut next = current;
        let mut remaining = steps;
        while remaining > 0 {
            remaining -= 1;
            match ladder
                .iter()
                .rev()
                .copied()
                .find(|&rung| rung < next && rung >= floor)
            {
                Some(lower) => next = lower,
                None => break,
            }
        }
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
        if !sample.is_finite() {
            return safe_prev.unwrap_or(0.0);
        }
        let a = if alpha.is_finite() {
            alpha.clamp(0.0, 1.0)
        } else {
            0.0
        };
        safe_prev.map_or(sample, |p| p * (1.0 - a) + sample * a)
    }

    /// Finite-safe minimum-value latch: updates only when `update` is high and `sample` is finite.
    #[inline(always)]
    pub fn min_latch_f64(prev: Option<f64>, sample: f64, update: bool) -> Option<f64> {
        let safe_prev = prev.filter(|p| p.is_finite());
        if !update || !sample.is_finite() {
            return safe_prev;
        }
        Some(safe_prev.map_or(sample, |p| p.min(sample)))
    }

    /// Step downward by `steps` rungs on a sorted ascending `f64` ladder bounded by `floor`.
    #[inline(always)]
    pub fn ladder_step_down_f64(ladder: &[f64], current: f64, steps: usize, floor: f64) -> f64 {
        let safe_floor = if floor.is_finite() { floor } else { 0.0 };
        let mut next = if current.is_finite() {
            current
        } else {
            safe_floor
        };
        let mut remaining = steps;
        while remaining > 0 {
            remaining -= 1;
            match ladder
                .iter()
                .rev()
                .copied()
                .find(|&rung| rung.is_finite() && rung < next && rung >= safe_floor)
            {
                Some(lower) => next = lower,
                None => break,
            }
        }
        next.max(safe_floor)
    }

    /// Compute `(num * scale) / den` using widening `u128` math, returning `0` when `den == 0`
    /// and saturating at `u64::MAX` on overflow.
    #[inline(always)]
    pub fn safe_ratio_u64(num: u64, den: u64, scale: u64) -> u64 {
        let safe_den = u128::from(max_u64(den, 1));
        let product = u128::from(num).saturating_mul(u128::from(scale));
        let quotient = (product / safe_den).min(u128::from(u64::MAX)) as u64;
        mux2(super::cmp::eq(den, 0), 0, quotient)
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
        match mode {
            CounterDeltaMode::Raw => delta,
            CounterDeltaMode::ClampZero => delta.map(|value| value.max(0.0)),
            CounterDeltaMode::DropNegative => delta.filter(|value| *value >= 0.0),
        }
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
        if v.is_finite() {
            v.clamp(safe_lo, safe_hi)
        } else if v == f64::INFINITY {
            safe_hi
        } else {
            safe_lo
        }
    }

    /// Explicit rounding tie-break policy for [`round_decimals_f64`].
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum RoundMode {
        /// Matches Rust `f64::round`: halves round away from zero (`2.5 -> 3.0`, `-2.5 -> -3.0`).
        HalfAwayFromZero,
        /// Matches JS `Math.round`: `(x + 0.5).floor()` (`2.5 -> 3.0`, `-2.5 -> -2.0`).
        HalfTowardPosInf,
    }

    /// Round `value` to `decimals` (clamped to `12`) using `mode`.
    /// Non-finite inputs return `0.0`; `-0.0` is normalized to `0.0`; if scaling overflows, returns `value`.
    #[inline(always)]
    pub fn round_decimals_f64(value: f64, decimals: u8, mode: RoundMode) -> f64 {
        if !value.is_finite() {
            return 0.0;
        }
        let factor = 10f64.powi(i32::from(decimals.min(12)));
        let scaled = value * factor;
        if !scaled.is_finite() {
            return value;
        }
        let rounded = match mode {
            RoundMode::HalfAwayFromZero => scaled.round(),
            RoundMode::HalfTowardPosInf => (scaled + 0.5).floor(),
        };
        let out = rounded / factor;
        if out == 0.0 {
            0.0
        } else {
            out
        }
    }
}

/// Programmable Logic Array (PLA) truth-table lookups backed by the shared `table_engine`.
pub mod lut {
    use table_engine;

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
        rule_cell.is_none_or(|expected| super::cmp::eq(expected, actual))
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
        match table_engine::decide(rows, table_engine::Mode::Ordered, pred, map) {
            Ok(mut out) => {
                out.truncate(1);
                Ok(out.pop().unwrap_or(fallback))
            }
            Err("TABLE_NO_MATCH") => Ok(fallback),
            Err(err) => Err(err),
        }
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
            let idx = if stride == 0 {
                0
            } else {
                ((r as *const R as usize) - base) / stride
            };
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
}

/// Fixed-width boolean fact vector PLA lookup backed by `table_engine::find_rule`.
pub mod flag_lut {
    use table_engine;

    /// A chip value with an opaque pass-through payload, keeping domain payloads out of L0.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Tagged<V, P> {
        pub value: V,
        pub payload: P,
    }

    /// One decision row: each fact slot is `Some(expected)` or `None` (wildcard).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct FlagRow<O, const N: usize> {
        pub when: [Option<bool>; N],
        pub out: O,
    }

    /// Row-literal shorthands: fact must be true / must be false / any value.
    pub const IS: Option<bool> = Some(true);
    pub const NOT: Option<bool> = Some(false);
    pub const ANY: Option<bool> = None;

    /// Cold-slot view consumed by [`decide_flag_row`].
    pub trait FlagRowTable<const N: usize> {
        type Out: Copy;
        fn flag_rows(&self) -> &[FlagRow<Self::Out, N>];
    }

    /// Typed cold policy owning exactly one flag decision table.
    #[derive(Debug, Clone, Copy)]
    pub struct FlagRowPolicy<'a, O, const N: usize> {
        pub rules: &'a [FlagRow<O, N>],
    }

    impl<O: Copy, const N: usize> FlagRowTable<N> for FlagRowPolicy<'_, O, N> {
        type Out = O;
        fn flag_rows(&self) -> &[FlagRow<O, N>] {
            self.rules
        }
    }

    impl<O: Copy, const N: usize> FlagRowPolicy<'_, O, N> {
        /// Single-step evaluation: boolean fact vector -> unique row output.
        #[inline(always)]
        pub fn decide(&self, facts: [bool; N]) -> Result<O, String> {
            decide_flag_row(
                self,
                Tagged {
                    value: facts,
                    payload: (),
                },
            )
            .map(|t| t.value)
        }
    }

    /// L0 `decide_flag_row`: boolean facts -> unique matching row output (`table_engine::find_rule`).
    #[inline(always)]
    pub fn decide_flag_row<C, P, const N: usize>(
        cold: &C,
        facts: Tagged<[bool; N], P>,
    ) -> Result<Tagged<C::Out, P>, String>
    where
        C: FlagRowTable<N>,
    {
        let rows = cold.flag_rows();
        let row = table_engine::find_rule(rows, |row| {
            row.when
                .iter()
                .zip(facts.value.iter())
                .all(|(expected, fact)| expected.is_none_or(|v| v == *fact))
        })
        .map_err(str::to_string)?
        .ok_or_else(|| "FLAG_ROW_NO_MATCH".to_string())?;
        Ok(Tagged {
            value: row.out,
            payload: facts.payload,
        })
    }
}

/// Table-configured batch lane reductions (`Max`, `Min`, `Sum`, `CountTrue`, `AnyTrue`, `AllTrue`).
pub mod fold {
    use table_engine;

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

    #[inline(always)]
    fn seed_lane(fold: LaneFold, value: u32) -> u32 {
        match fold {
            LaneFold::CountTrue | LaneFold::AnyTrue | LaneFold::AllTrue => u32::from(value != 0),
            LaneFold::Max | LaneFold::Min | LaneFold::Sum => value,
        }
    }

    #[inline(always)]
    fn step_lane(fold: LaneFold, acc: u32, value: u32) -> u32 {
        match fold {
            LaneFold::Max => acc.max(value),
            LaneFold::Min => acc.min(value),
            LaneFold::Sum => acc.saturating_add(value),
            LaneFold::CountTrue => acc.saturating_add(u32::from(value != 0)),
            LaneFold::AnyTrue => u32::from((acc != 0) || (value != 0)),
            LaneFold::AllTrue => u32::from((acc != 0) && (value != 0)),
        }
    }

    /// L0 `fold_lanes`: borrowed batch -> per-lane fold (`None` for an empty batch).
    pub fn fold_lanes<C, T, const N: usize>(
        cold: &C,
        items: &[T],
    ) -> Result<Option<[u32; N]>, String>
    where
        C: LaneFoldTable<N>,
        T: Lanes<N>,
    {
        let rows = cold.lane_fold_rows();
        let mut folds = [LaneFold::Max; N];
        for (lane, fold) in folds.iter_mut().enumerate() {
            *fold = table_engine::find_rule(rows, |row| row.lane == lane)
                .map_err(str::to_string)?
                .ok_or_else(|| "LANE_FOLD_NO_MATCH".to_string())?
                .fold;
        }
        let mut iter = items.iter();
        let Some(first) = iter.next() else {
            return Ok(None);
        };
        let mut acc = first.lanes();
        for (slot, fold) in acc.iter_mut().zip(folds) {
            *slot = seed_lane(fold, *slot);
        }
        for item in iter {
            for ((slot, value), fold) in acc.iter_mut().zip(item.lanes()).zip(folds) {
                *slot = step_lane(fold, *slot, value);
            }
        }
        Ok(Some(acc))
    }

    /// Reduce a boolean wire slice using `LaneFold` (`CountTrue`, `AnyTrue`, `AllTrue`, etc.).
    pub fn fold_bools(wires: &[bool], op: LaneFold) -> u32 {
        let mut iter = wires.iter().copied();
        let Some(first) = iter.next() else {
            return match op {
                LaneFold::AllTrue => 1,
                _ => 0,
            };
        };
        let mut acc = seed_lane(op, u32::from(first));
        for w in iter {
            acc = step_lane(op, acc, u32::from(w));
        }
        acc
    }

    /// Deterministic max-score selector ignoring non-finite scores; first index wins ties.
    pub fn argmax_by<T, F>(items: &[T], score: F) -> Option<(usize, &T)>
    where
        F: Fn(&T) -> f64,
    {
        let mut best: Option<(usize, &T, f64)> = None;
        for (idx, item) in items.iter().enumerate() {
            let s = score(item);
            if !s.is_finite() {
                continue;
            }
            if best.is_none_or(|(_, _, bs)| s > bs) {
                best = Some((idx, item, s));
            }
        }
        best.map(|(idx, item, _)| (idx, item))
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
        let mut index_by_key: std::collections::BTreeMap<K, usize> =
            std::collections::BTreeMap::new();
        let mut out: Vec<T> = Vec::new();
        for item in items {
            let key = key_fn(&item);
            let existing_idx = index_by_key.get(&key).copied();
            super::mux::mux2_lazy(
                super::cmp::is_some(&existing_idx),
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
        }
        out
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
        let mut best: Option<(usize, &T, f64)> = None;
        for (idx, item) in items.iter().enumerate() {
            let s = score(item);
            if !s.is_finite() {
                continue;
            }
            if best.is_none_or(|(_, _, bs)| s < bs) {
                best = Some((idx, item, s));
            }
        }
        best.map(|(idx, item, _)| (idx, item))
    }

    /// Finite-safe deterministic Top-K descending index selector; ties broken by smaller index.
    pub fn topk_indices_by<T, F>(items: &[T], k: usize, score: F) -> Vec<usize>
    where
        F: Fn(&T) -> f64,
    {
        if k == 0 {
            return Vec::new();
        }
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
    }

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
        let next_offset = if has_more { Some(end) } else { None };
        PageSlice {
            items: &items[start..end],
            total,
            offset: start,
            limit,
            has_more,
            next_offset,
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
        let raw_limit = super::mux::mux2(
            super::cmp::eq(requested_limit, 0),
            policy.default_limit,
            requested_limit,
        );
        let clamped_limit = super::mux::mux2(
            super::cmp::eq(policy.max_limit, 0),
            0,
            super::arith::clamp_u32(raw_limit, 1, policy.max_limit),
        );
        let clamped_offset = super::arith::min_u64(requested_offset, total_items);
        let end = clamped_offset
            .saturating_add(u64::from(clamped_limit))
            .min(total_items);
        let has_more = super::logic::and(
            super::cmp::gt(clamped_limit, 0),
            super::cmp::lt(end, total_items),
        );
        PageQueryBounds {
            total_items,
            clamped_offset,
            clamped_limit,
            has_more,
            next_offset: super::mux::gate_opt(has_more, end),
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
        let mut before_map: std::collections::BTreeMap<&K, &V> = std::collections::BTreeMap::new();
        for (k, v) in before {
            before_map.insert(k, v);
        }
        let mut after_map: std::collections::BTreeMap<&K, &V> = std::collections::BTreeMap::new();
        for (k, v) in after {
            after_map.insert(k, v);
        }
        let mut keys: std::collections::BTreeSet<&K> = std::collections::BTreeSet::new();
        keys.extend(before_map.keys().copied());
        keys.extend(after_map.keys().copied());
        let mut out = Vec::new();
        for k in keys {
            match (before_map.get(k), after_map.get(k)) {
                (None, Some(_)) => out.push(KeyedDiffEntry {
                    key: k.clone(),
                    kind: KeyedDiffKind::Added,
                }),
                (Some(_), None) => out.push(KeyedDiffEntry {
                    key: k.clone(),
                    kind: KeyedDiffKind::Removed,
                }),
                (Some(bv), Some(av)) if bv != av => out.push(KeyedDiffEntry {
                    key: k.clone(),
                    kind: KeyedDiffKind::Modified,
                }),
                _ => {}
            }
        }
        out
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
}

/// Cooldown, retry backoff, heartbeat timeout, debounce latch, and token bucket timing primitives.
pub mod timer {
    use table_engine;

    /// Returns true when `cooldown_ms` has elapsed since `last_fired_ms` (or never fired).
    #[inline(always)]
    pub const fn cooldown_gate(now_ms: u64, last_fired_ms: Option<u64>, cooldown_ms: u64) -> bool {
        match last_fired_ms {
            None => true,
            Some(prev) => now_ms.saturating_sub(prev) >= cooldown_ms,
        }
    }

    /// Declarative backoff band for retry attempt folding.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct RetryBackoffRow<A: Copy> {
        pub min_attempt: u32,
        pub max_attempt: Option<u32>,
        pub action: A,
        pub base_delay_ms: u64,
        pub multiplier_num: u64,
        pub multiplier_den: u64,
        pub max_delay_ms: u64,
    }

    /// Computed retry action and clamped integer delay in milliseconds.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct RetryBackoffOut<A: Copy> {
        pub action: A,
        pub delay_ms: u64,
    }

    /// Fold an attempt number into `{ action, delay_ms }` via `table_engine::find_rule`.
    pub fn retry_backoff_fold<A: Copy>(
        rows: &[RetryBackoffRow<A>],
        attempt: u32,
    ) -> Result<RetryBackoffOut<A>, &'static str> {
        let row = table_engine::find_rule(rows, |r| {
            attempt >= r.min_attempt && r.max_attempt.is_none_or(|hi| attempt <= hi)
        })?
        .ok_or("RETRY_BACKOFF_NO_MATCH")?;
        let exp = attempt.saturating_sub(row.min_attempt);
        let safe_den = u128::from(row.multiplier_den.max(1));
        let max_delay = u128::from(row.max_delay_ms);
        let mut delay = row.base_delay_ms;
        let mut step = 0u32;
        while step < exp {
            let next_wide = (u128::from(delay) * u128::from(row.multiplier_num)) / safe_den;
            if next_wide >= max_delay {
                delay = row.max_delay_ms;
                break;
            }
            let next = next_wide as u64;
            if next == delay {
                delay = next;
                break;
            }
            delay = next;
            step += 1;
        }
        let clamped = if delay > row.max_delay_ms {
            row.max_delay_ms
        } else {
            delay
        };
        Ok(RetryBackoffOut {
            action: row.action,
            delay_ms: clamped,
        })
    }

    /// Heartbeat miss counter and timeout latch: returns `(timed_out, next_miss_streak)`.
    #[inline(always)]
    pub const fn heartbeat_timeout_gate(
        now_ms: u64,
        last_seen_ms: u64,
        timeout_ms: u64,
        miss_streak: u8,
        max_misses: u8,
    ) -> (bool, u8) {
        let expired = now_ms.saturating_sub(last_seen_ms) >= timeout_ms;
        let next_streak = if expired {
            miss_streak.saturating_add(1)
        } else {
            0
        };
        let threshold = if max_misses == 0 { 1 } else { max_misses };
        (next_streak >= threshold, next_streak)
    }

    /// Hold-time debounce latch: returns `(debounced_active, next_since_ms)`.
    #[inline(always)]
    pub const fn debounce_latch(
        now_ms: u64,
        active: bool,
        since_ms: Option<u64>,
        hold_ms: u64,
    ) -> (bool, Option<u64>) {
        if !active {
            return (false, None);
        }
        let started = match since_ms {
            Some(prev) => prev,
            None => now_ms,
        };
        (now_ms.saturating_sub(started) >= hold_ms, Some(started))
    }

    /// Result of one pure token-bucket step.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct TokenBucketOut {
        pub allowed: bool,
        pub next_tokens: u64,
        pub deficit: u64,
    }

    /// Pure integer token-bucket step (`rate_per_sec` refilled over `elapsed_ms`, capped at `burst_cap`).
    #[inline(always)]
    pub const fn token_bucket_step(
        tokens: u64,
        elapsed_ms: u64,
        rate_per_sec: u64,
        burst_cap: u64,
        cost: u64,
    ) -> TokenBucketOut {
        let refill_wide = (elapsed_ms as u128 * rate_per_sec as u128) / 1000u128;
        let refill = if refill_wide > u64::MAX as u128 {
            u64::MAX
        } else {
            refill_wide as u64
        };
        let sum = tokens.saturating_add(refill);
        let available = if sum > burst_cap { burst_cap } else { sum };
        if available >= cost {
            TokenBucketOut {
                allowed: true,
                next_tokens: available - cost,
                deficit: 0,
            }
        } else {
            TokenBucketOut {
                allowed: false,
                next_tokens: available,
                deficit: cost - available,
            }
        }
    }

    /// Check deadline expiration and return `(expired, remaining_ms)` using saturating subtraction.
    #[inline(always)]
    pub const fn deadline_remaining_ms(now_ms: u64, deadline_ms: u64) -> (bool, u64) {
        (now_ms >= deadline_ms, deadline_ms.saturating_sub(now_ms))
    }

    /// Result of one pure fixed-window quota step.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct WindowQuotaOut {
        pub allowed: bool,
        pub next_window_start_ms: u64,
        pub next_count: u64,
        pub remaining: u64,
    }

    /// Pure fixed-window rate/quota admission step with automatic rollover when `window_ms` elapses.
    #[inline(always)]
    pub const fn fixed_window_quota_step(
        now_ms: u64,
        window_start_ms: u64,
        window_ms: u64,
        count: u64,
        limit: u64,
        cost: u64,
    ) -> WindowQuotaOut {
        let rolled = window_ms > 0 && now_ms.saturating_sub(window_start_ms) >= window_ms;
        let active_start = if rolled { now_ms } else { window_start_ms };
        let active_count = if rolled { 0 } else { count };
        if cost <= limit {
            if let Some(next) = active_count.checked_add(cost) {
                if next <= limit {
                    return WindowQuotaOut {
                        allowed: true,
                        next_window_start_ms: active_start,
                        next_count: next,
                        remaining: limit - next,
                    };
                }
            }
        }
        WindowQuotaOut {
            allowed: false,
            next_window_start_ms: active_start,
            next_count: active_count,
            remaining: limit.saturating_sub(active_count),
        }
    }

    /// Discrete phase of a pure circuit breaker register.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum CircuitState {
        Closed,
        Open,
        HalfOpen,
    }

    /// Stimulus event for [`circuit_breaker_step`].
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum CircuitBreakerEvent {
        Tick,
        Success,
        Failure,
    }

    /// Cold configuration thresholds for [`circuit_breaker_step`].
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct CircuitBreakerConfig {
        pub failure_threshold: u8,
        pub success_threshold: u8,
        pub open_timeout_ms: u64,
    }

    /// Register state of a pure circuit breaker.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct CircuitBreakerState {
        pub phase: CircuitState,
        pub failure_streak: u8,
        pub success_streak: u8,
        pub opened_at_ms: Option<u64>,
    }

    /// Output of one deterministic circuit breaker transition step.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct CircuitBreakerOut {
        pub allowed: bool,
        pub state: CircuitBreakerState,
    }

    /// Pure deterministic circuit-breaker transition (`Closed <-> Open <-> HalfOpen`).
    #[inline(always)]
    pub const fn circuit_breaker_step(
        state: CircuitBreakerState,
        cfg: CircuitBreakerConfig,
        event: CircuitBreakerEvent,
        now_ms: u64,
    ) -> CircuitBreakerOut {
        let fail_th = if cfg.failure_threshold == 0 {
            1
        } else {
            cfg.failure_threshold
        };
        let succ_th = if cfg.success_threshold == 0 {
            1
        } else {
            cfg.success_threshold
        };

        let next = match state.phase {
            CircuitState::Closed => match event {
                CircuitBreakerEvent::Tick => state,
                CircuitBreakerEvent::Success => CircuitBreakerState {
                    phase: CircuitState::Closed,
                    failure_streak: 0,
                    success_streak: 0,
                    opened_at_ms: None,
                },
                CircuitBreakerEvent::Failure => {
                    let streak = state.failure_streak.saturating_add(1);
                    if streak >= fail_th {
                        CircuitBreakerState {
                            phase: CircuitState::Open,
                            failure_streak: streak,
                            success_streak: 0,
                            opened_at_ms: Some(now_ms),
                        }
                    } else {
                        CircuitBreakerState {
                            phase: CircuitState::Closed,
                            failure_streak: streak,
                            success_streak: 0,
                            opened_at_ms: None,
                        }
                    }
                }
            },
            CircuitState::Open => {
                let elapsed = match state.opened_at_ms {
                    Some(opened_at) => now_ms.saturating_sub(opened_at) >= cfg.open_timeout_ms,
                    // A malformed Open state without an open timestamp must fail closed.
                    None => false,
                };
                if elapsed {
                    CircuitBreakerState {
                        phase: CircuitState::HalfOpen,
                        failure_streak: 0,
                        success_streak: 0,
                        opened_at_ms: None,
                    }
                } else {
                    state
                }
            }
            CircuitState::HalfOpen => match event {
                CircuitBreakerEvent::Tick => state,
                CircuitBreakerEvent::Success => {
                    let streak = state.success_streak.saturating_add(1);
                    if streak >= succ_th {
                        CircuitBreakerState {
                            phase: CircuitState::Closed,
                            failure_streak: 0,
                            success_streak: 0,
                            opened_at_ms: None,
                        }
                    } else {
                        CircuitBreakerState {
                            phase: CircuitState::HalfOpen,
                            failure_streak: 0,
                            success_streak: streak,
                            opened_at_ms: None,
                        }
                    }
                }
                CircuitBreakerEvent::Failure => CircuitBreakerState {
                    phase: CircuitState::Open,
                    failure_streak: fail_th,
                    success_streak: 0,
                    opened_at_ms: Some(now_ms),
                },
            },
        };

        let allowed = !matches!(next.phase, CircuitState::Open);
        CircuitBreakerOut {
            allowed,
            state: next,
        }
    }

    /// Unified elapsed/remaining/expired output for [`time_window`].
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct TimeWindowOut {
        pub elapsed_ms: u64,
        pub remaining_ms: u64,
        pub expired: bool,
    }

    /// Clock-skew-safe time window evaluation (`now_ms.saturating_sub(anchor_ms)`).
    /// Zero-window expiry policy is explicitly controlled by `zero_window_expires`.
    #[inline(always)]
    pub const fn time_window(
        now_ms: u64,
        anchor_ms: u64,
        window_ms: u64,
        zero_window_expires: bool,
    ) -> TimeWindowOut {
        let elapsed_ms = now_ms.saturating_sub(anchor_ms);
        let remaining_ms = window_ms.saturating_sub(elapsed_ms);
        let expired = if window_ms == 0 {
            zero_window_expires
        } else {
            elapsed_ms >= window_ms
        };
        TimeWindowOut {
            elapsed_ms,
            remaining_ms,
            expired,
        }
    }

    /// Pure integer Euclidean time bucket start in milliseconds (zero `chrono` dependency).
    /// Returns `Err("TIMER_BUCKET_INVALID")` if `bucket_ms == 0` or `Err("TIMER_BUCKET_OVERFLOW")`
    /// if the aligned UTC timestamp overflows `i64`.
    #[inline(always)]
    pub const fn bucket_start_ms(
        ts_ms: i64,
        bucket_ms: u64,
        tz_offset_ms: i64,
    ) -> Result<i64, &'static str> {
        if bucket_ms == 0 {
            return Err("TIMER_BUCKET_INVALID");
        }
        let b = bucket_ms as i128;
        let offset = tz_offset_ms as i128;
        let shifted = (ts_ms as i128) + offset;
        let bucket_idx = shifted.div_euclid(b);
        let Some(aligned_local) = bucket_idx.checked_mul(b) else {
            return Err("TIMER_BUCKET_OVERFLOW");
        };
        let aligned_utc = aligned_local - offset;
        if aligned_utc < (i64::MIN as i128) || aligned_utc > (i64::MAX as i128) {
            return Err("TIMER_BUCKET_OVERFLOW");
        }
        Ok(aligned_utc as i64)
    }
}

/// Ring-buffer indexing, idempotent deduplication, and hysteresis flow-control gates.
pub mod ring_dedup {
    /// Returns true if `candidate` is already present in a fixed-size ring slice.
    #[inline(always)]
    pub fn idempotent_seen_check<T: PartialEq>(ring: &[Option<T>], candidate: &T) -> bool {
        ring.iter()
            .any(|slot| slot.as_ref().is_some_and(|item| item == candidate))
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
        if level >= high_watermark {
            true
        } else if level <= low_watermark {
            false
        } else {
            currently_high
        }
    }

    /// Advance a ring buffer cursor modulo `capacity` (returns `0` when `capacity == 0`).
    #[inline(always)]
    pub const fn ring_slot_next(cursor: usize, capacity: usize) -> usize {
        if capacity == 0 {
            0
        } else {
            let slot = cursor % capacity;
            if slot + 1 == capacity {
                0
            } else {
                slot + 1
            }
        }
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
        if marker.is_empty() {
            return MarkerClass::Empty;
        }
        if last_applied_from_hub.is_some_and(|value| value.trim() == marker) {
            return MarkerClass::Echo;
        }
        if last_synced.is_some_and(|value| value.trim() == marker) {
            return MarkerClass::Duplicate;
        }
        MarkerClass::New
    }
}

/// Integer geometry primitives for normalized pointer mapping, clamping, grid packing, and aspect fit.
pub mod geometry {
    /// Integer screen rectangle with top-left origin and unsigned dimensions.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct RectI32 {
        pub x: i32,
        pub y: i32,
        pub w: u32,
        pub h: u32,
    }

    /// Positioned grid cell produced by [`grid_pack_cells`].
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct GridCell {
        pub col: u32,
        pub row: u32,
        pub rect: RectI32,
    }

    #[inline(always)]
    fn origin_plus_offset(origin: i32, offset: u64) -> i32 {
        let sum = i64::from(origin).saturating_add(i64::try_from(offset).unwrap_or(i64::MAX));
        sum.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    }

    /// Map normalized basis points `[0..=10_000]` onto pixel coordinates inside `rect`.
    #[inline(always)]
    pub fn norm_to_rect_px(norm_x_bp: u32, norm_y_bp: u32, rect: RectI32) -> (i32, i32) {
        let nx = norm_x_bp.min(10_000) as u64;
        let ny = norm_y_bp.min(10_000) as u64;
        let dx = (nx * u64::from(rect.w.saturating_sub(1))) / 10_000;
        let dy = (ny * u64::from(rect.h.saturating_sub(1))) / 10_000;
        (
            origin_plus_offset(rect.x, dx),
            origin_plus_offset(rect.y, dy),
        )
    }

    /// Clamp `inner` so its size and origin stay completely inside `bounds`.
    #[inline(always)]
    pub fn clamp_rect_inside(inner: RectI32, bounds: RectI32) -> RectI32 {
        let w = inner.w.min(bounds.w);
        let h = inner.h.min(bounds.h);
        let max_x = i64::from(bounds.x) + i64::from(bounds.w.saturating_sub(w));
        let max_y = i64::from(bounds.y) + i64::from(bounds.h.saturating_sub(h));
        let x = i64::from(inner.x).clamp(i64::from(bounds.x), max_x) as i32;
        let y = i64::from(inner.y).clamp(i64::from(bounds.y), max_y) as i32;
        RectI32 { x, y, w, h }
    }

    /// Pack item `index` into a uniform row-major grid of `cols` columns.
    #[inline(always)]
    pub fn grid_pack_cells(
        index: u32,
        cols: u32,
        cell_w: u32,
        cell_h: u32,
        origin_x: i32,
        origin_y: i32,
    ) -> GridCell {
        let safe_cols = cols.max(1);
        let col = index % safe_cols;
        let row = index / safe_cols;
        let x_offset = u64::from(col).saturating_mul(u64::from(cell_w));
        let y_offset = u64::from(row).saturating_mul(u64::from(cell_h));
        let x = origin_plus_offset(origin_x, x_offset);
        let y = origin_plus_offset(origin_y, y_offset);
        GridCell {
            col,
            row,
            rect: RectI32 {
                x,
                y,
                w: cell_w,
                h: cell_h,
            },
        }
    }

    /// Fit `(src_w, src_h)` centered inside `bounds` while preserving aspect ratio.
    #[inline(always)]
    pub fn aspect_fit_rect(src_w: u32, src_h: u32, bounds: RectI32) -> RectI32 {
        if src_w == 0 || src_h == 0 || bounds.w == 0 || bounds.h == 0 {
            return RectI32 {
                x: bounds.x,
                y: bounds.y,
                w: 0,
                h: 0,
            };
        }
        let lhs = u64::from(src_w).saturating_mul(u64::from(bounds.h));
        let rhs = u64::from(src_h).saturating_mul(u64::from(bounds.w));
        let (fit_w, fit_h) = if lhs >= rhs {
            let h = (u64::from(bounds.w).saturating_mul(u64::from(src_h)) / u64::from(src_w))
                .clamp(1, u64::from(bounds.h)) as u32;
            (bounds.w, h)
        } else {
            let w = (u64::from(bounds.h).saturating_mul(u64::from(src_w)) / u64::from(src_h))
                .clamp(1, u64::from(bounds.w)) as u32;
            (w, bounds.h)
        };
        let x_offset = u64::from(bounds.w.saturating_sub(fit_w) / 2);
        let y_offset = u64::from(bounds.h.saturating_sub(fit_h) / 2);
        let x = origin_plus_offset(bounds.x, x_offset);
        let y = origin_plus_offset(bounds.y, y_offset);
        RectI32 {
            x,
            y,
            w: fit_w,
            h: fit_h,
        }
    }

    /// Align `v` down to an even unsigned dimension, clamped at `min_even & !1`.
    #[inline(always)]
    pub const fn align_even_u32(v: u32, min_even: u32) -> u32 {
        let floor = min_even & !1;
        let floored = if v < floor { floor } else { v };
        floored & !1
    }
}

/// Zero-copy boundary framing gates for binary/wire protocol headers and slices.
pub mod parse_gate {
    use table_engine;

    /// One prefix-to-route entry for binary or wire frame dispatching.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct PrefixRouteRow<A: Copy> {
        pub prefix: &'static [u8],
        pub action: A,
    }

    /// Dispatch a frame by matching its leading byte prefix uniquely via `table_engine::find_rule`.
    #[inline(always)]
    pub fn prefix_route_lut<A: Copy>(
        rows: &[PrefixRouteRow<A>],
        frame: &[u8],
    ) -> Result<A, &'static str> {
        let row = table_engine::find_rule(rows, |r| frame.starts_with(r.prefix))?
            .ok_or("PARSE_PREFIX_NO_MATCH")?;
        Ok(row.action)
    }

    /// Return `&buf[offset..offset + len]` without panicking on overflow or short buffers.
    #[inline(always)]
    pub fn bounds_slice_gate(buf: &[u8], offset: usize, len: usize) -> Result<&[u8], &'static str> {
        let end = offset.checked_add(len).ok_or("PARSE_BOUNDS_EXCEEDED")?;
        buf.get(offset..end).ok_or("PARSE_BOUNDS_EXCEEDED")
    }

    /// Verify that `buf` starts with the exact expected `magic` header bytes.
    #[inline(always)]
    pub fn magic_header_check(buf: &[u8], magic: &[u8]) -> Result<(), &'static str> {
        buf.starts_with(magic)
            .then_some(())
            .ok_or("PARSE_MAGIC_MISMATCH")
    }

    /// Pure bitwise IPv4 CIDR membership check (`prefix_len == 0` matches all; `>= 32` requires exact match).
    #[inline(always)]
    pub const fn ipv4_in_cidr(ip: [u8; 4], network: [u8; 4], prefix_len: u8) -> bool {
        if prefix_len == 0 {
            return true;
        }
        let ip_u32 = u32::from_be_bytes(ip);
        let net_u32 = u32::from_be_bytes(network);
        if prefix_len >= 32 {
            return ip_u32 == net_u32;
        }
        let mask = u32::MAX << (32 - prefix_len);
        (ip_u32 & mask) == (net_u32 & mask)
    }

    /// Zero-regex, zero-heap boundary-checked token search using caller-supplied delimiter predicate.
    #[inline(always)]
    pub fn has_delimited_token(haystack: &str, token: &str, is_delim: fn(u8) -> bool) -> bool {
        if token.is_empty() {
            return false;
        }
        let h = haystack.as_bytes();
        let t = token.as_bytes();
        if t.len() > h.len() {
            return false;
        }
        let last = h.len() - t.len();
        let mut i = 0;
        while i <= last {
            if &h[i..i + t.len()] == t {
                let left_ok = i == 0 || is_delim(h[i - 1]);
                let right_ok = i + t.len() == h.len() || is_delim(h[i + t.len()]);
                if left_ok && right_ok {
                    return true;
                }
            }
            i += 1;
        }
        false
    }

    /// Return the first trimmed non-empty string slice from an ordered fallback chain.
    #[inline(always)]
    pub fn first_non_empty<'a>(candidates: &[Option<&'a str>]) -> Option<&'a str> {
        candidates
            .iter()
            .copied()
            .flatten()
            .map(str::trim)
            .find(|s| super::logic::not(s.is_empty()))
    }

    /// Return the first trimmed non-empty string slice from `candidates`, or `fallback`.
    #[inline(always)]
    pub fn first_non_empty_or<'a>(candidates: &[Option<&'a str>], fallback: &'a str) -> &'a str {
        super::mux::mux_opt(first_non_empty(candidates), fallback)
    }

    /// Truncate `text` at `max_chars` Unicode scalar values in a single char-boundary pass,
    /// appending `suffix` only when truncation occurred. Returns `(output, was_truncated)`.
    #[inline(always)]
    pub fn truncate_chars(text: &str, max_chars: usize, suffix: &str) -> (String, bool) {
        text.char_indices()
            .nth(max_chars)
            .map(|(byte_idx, _)| {
                let mut out = String::with_capacity(byte_idx.saturating_add(suffix.len()));
                out.push_str(&text[..byte_idx]);
                out.push_str(suffix);
                (out, true)
            })
            .unwrap_or_else(|| (text.to_string(), false))
    }

    /// Return true when `haystack` contains at least one non-empty needle from `needles`.
    #[inline(always)]
    pub fn contains_any(haystack: &str, needles: &[&str]) -> bool {
        needles.iter().copied().any(|needle| {
            super::logic::and(
                super::logic::not(needle.is_empty()),
                haystack.contains(needle),
            )
        })
    }

    /// Fail-closed string prefix stripper returning `Err("PARSE_PREFIX_MISMATCH")` on miss.
    #[inline(always)]
    pub fn strip_prefix_gate<'a>(text: &'a str, prefix: &str) -> Result<&'a str, &'static str> {
        text.strip_prefix(prefix).ok_or("PARSE_PREFIX_MISMATCH")
    }

    /// Split a line at the first `sep`, trimming both sides. Rejects missing `sep` or empty key.
    #[inline(always)]
    pub fn split_kv_pair<'a>(line: &'a str, sep: char) -> Result<(&'a str, &'a str), &'static str> {
        let (k, v) = line.split_once(sep).ok_or("PARSE_KV_INVALID")?;
        let key = k.trim();
        super::mux::require(super::logic::not(key.is_empty()), "PARSE_KV_INVALID")?;
        Ok((key, v.trim()))
    }

    /// Parse a trimmed pure-ASCII-digit `u64` and verify inclusive bounds `[lo..=hi]`.
    #[inline(always)]
    pub fn parse_bounded_u64(raw: &str, lo: u64, hi: u64) -> Result<u64, &'static str> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
            return Err("PARSE_INT_INVALID");
        }
        let v = trimmed.parse::<u64>().map_err(|_| "PARSE_INT_INVALID")?;
        super::mux::require(super::cmp::in_range_incl(v, lo, hi), "PARSE_RANGE_EXCEEDED")?;
        Ok(v)
    }

    /// Strict zero-heap dotted-quad IPv4 parser: exactly 4 segments, each 1..=3 ASCII digits in `0..=255`.
    #[inline(always)]
    pub fn parse_ipv4_octets(raw: &str) -> Option<[u8; 4]> {
        if raw.is_empty() || raw.bytes().any(|b| b.is_ascii_whitespace()) {
            return None;
        }
        let mut out = [0u8; 4];
        let mut parts = raw.split('.');
        for slot in &mut out {
            let part = parts.next()?;
            if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let val = part.parse::<u16>().ok()?;
            if val > 255 {
                return None;
            }
            *slot = val as u8;
        }
        if parts.next().is_some() {
            return None;
        }
        Some(out)
    }

    /// Validate a decimal TCP/UDP port string as pure ASCII digits in `1..=65535`.
    #[inline(always)]
    fn parse_endpoint_port(digits: &str) -> Option<u16> {
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let port = digits.parse::<u16>().ok()?;
        (port >= 1).then_some(port)
    }

    /// Extract normalized lowercase host from a URL or bare authority.
    /// Supports `scheme://`, `userinfo@`, path/query/fragment, `[IPv6]`, and optional valid `:port`.
    pub fn extract_url_host(raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        let valid_scheme = |scheme: &str| {
            let mut bytes = scheme.bytes();
            let Some(first) = bytes.next() else {
                return false;
            };
            first.is_ascii_alphabetic()
                && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        };
        let after_scheme = match trimmed.split_once("://") {
            Some((scheme, rest)) if valid_scheme(scheme) => rest,
            _ => trimmed,
        };
        let authority = after_scheme
            .split(|c| c == '/' || c == '?' || c == '#')
            .next()
            .unwrap_or("");
        let userless = authority.rsplit('@').next().unwrap_or(authority);
        let host = if let Some(rest) = userless.strip_prefix('[') {
            let (inside, tail) = rest.split_once(']')?;
            if inside.is_empty() {
                return None;
            }
            if !tail.is_empty() {
                let port = tail.strip_prefix(':')?;
                parse_endpoint_port(port)?;
            }
            inside
        } else {
            let colon_count = userless.bytes().filter(|&b| b == b':').count();
            if colon_count > 1 {
                return None;
            }
            match userless.split_once(':') {
                Some((host, port)) => {
                    parse_endpoint_port(port)?;
                    host
                }
                None => userless,
            }
        };
        if host.is_empty()
            || host.contains(char::is_whitespace)
            || host.contains('[')
            || host.contains(']')
        {
            return None;
        }
        Some(host.to_ascii_lowercase())
    }

    /// Zero-copy split of a bare endpoint (`host`, `host:port`, `[IPv6]`, `[IPv6]:port`, or bare IPv6).
    /// Bracketed IPv6 keeps its brackets in the returned host slice. Ports must be pure ASCII digits in `1..=65535`.
    pub fn split_host_port(raw: &str) -> Option<(&str, Option<u16>)> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
            return None;
        }
        if let Some(rest) = trimmed.strip_prefix('[') {
            let end = rest.find(']')?;
            let inside = &rest[..end];
            if inside.is_empty() || inside.contains('[') {
                return None;
            }
            let host = &trimmed[..end + 2];
            let tail = &rest[end + 1..];
            if tail.is_empty() {
                return Some((host, None));
            }
            let port_str = tail.strip_prefix(':')?;
            return Some((host, Some(parse_endpoint_port(port_str)?)));
        }
        if trimmed.contains('[') || trimmed.contains(']') {
            return None;
        }
        let colon_count = trimmed.bytes().filter(|&b| b == b':').count();
        if colon_count == 1 {
            let (host, port_str) = trimmed.rsplit_once(':')?;
            if host.is_empty() {
                return None;
            }
            return Some((host, Some(parse_endpoint_port(port_str)?)));
        }
        Some((trimmed, None))
    }

    /// Parse `<digits><ms|s|m|h|d>` (or bare digits multiplied by `default_unit_ms`) into milliseconds.
    /// ASCII case-insensitive after `trim()`. Business tokens like `"0"`/`"none"`/`"never"` stay in callers.
    pub fn parse_duration_ms(raw: &str, default_unit_ms: u64) -> Result<u64, &'static str> {
        const UNITS: &[(&str, u64)] = &[
            ("ms", 1),
            ("s", 1_000),
            ("m", 60_000),
            ("h", 3_600_000),
            ("d", 86_400_000),
        ];
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("PARSE_DURATION_EMPTY");
        }
        let lower = trimmed.to_ascii_lowercase();
        let (digits, unit_ms) = match UNITS
            .iter()
            .find_map(|&(suffix, ms)| lower.strip_suffix(suffix).map(|prefix| (prefix, ms)))
        {
            Some(found) => found,
            None => {
                if default_unit_ms == 0 {
                    return Err("PARSE_DURATION_INVALID_UNIT");
                }
                (lower.as_str(), default_unit_ms)
            }
        };
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err("PARSE_DURATION_INVALID");
        }
        let amount = digits
            .parse::<u64>()
            .map_err(|_| "PARSE_DURATION_OVERFLOW")?;
        amount.checked_mul(unit_ms).ok_or("PARSE_DURATION_OVERFLOW")
    }

    /// Normalize a relative slash-style path: trim, convert `\` to `/`, collapse repeated `/`,
    /// strip leading `./` segments, and drop trailing `/` (except for bare root `"/"`).
    pub fn normalize_rel_path(path: &str) -> String {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let mut collapsed = String::with_capacity(trimmed.len());
        let mut prev_slash = false;
        for ch in trimmed.chars() {
            let mapped = if ch == '\\' { '/' } else { ch };
            if mapped == '/' {
                if !prev_slash {
                    collapsed.push('/');
                    prev_slash = true;
                }
            } else {
                collapsed.push(mapped);
                prev_slash = false;
            }
        }
        let mut cur = collapsed.as_str();
        while let Some(rest) = cur.strip_prefix("./") {
            cur = rest;
        }
        if cur != "/" {
            cur = cur.trim_end_matches('/');
        }
        if cur == "." {
            return String::new();
        }
        cur.to_string()
    }

    /// Check whether normalized `path` equals or sits beneath any normalized prefix in `prefixes`.
    /// Empty prefix list behavior is explicitly controlled by `empty_matches_all`.
    pub fn path_within_prefixes<P: AsRef<str>>(
        path: &str,
        prefixes: &[P],
        empty_matches_all: bool,
    ) -> bool {
        if prefixes.is_empty() {
            return empty_matches_all;
        }
        let norm = normalize_rel_path(path);
        prefixes.iter().any(|raw| {
            let p = normalize_rel_path(raw.as_ref());
            if p.is_empty() {
                return false;
            }
            if p == "/" {
                return norm.starts_with('/');
            }
            norm == p || (norm.starts_with(&p) && norm.as_bytes().get(p.len()) == Some(&b'/'))
        })
    }

    /// Strict SemVer core `(major, minor, patch)` parser.
    /// Accepts optional leading `v`/`V`, strips optional non-empty `+build` then `-prerelease`.
    /// Rejects missing segments, empty suffixes, extra `+` in build, non-digit components, or
    /// numeric components with leading zeroes with `Err("PARSE_SEMVER_INVALID")`, and integer
    /// overflow with `Err("PARSE_SEMVER_OVERFLOW")`.
    pub fn parse_semver_core(raw: &str) -> Result<(u64, u64, u64), &'static str> {
        let trimmed = raw.trim();
        let without_v = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        let without_build = match without_v.split_once('+') {
            Some((core, build)) if !build.is_empty() && !build.contains('+') => core,
            Some(_) => return Err("PARSE_SEMVER_INVALID"),
            None => without_v,
        };
        let core = match without_build.split_once('-') {
            Some((core, prerelease)) if !prerelease.is_empty() => core,
            Some(_) => return Err("PARSE_SEMVER_INVALID"),
            None => without_build,
        };
        let mut parts = core.split('.');
        let parse_part = |part: Option<&str>| -> Result<u64, &'static str> {
            let s = part.ok_or("PARSE_SEMVER_INVALID")?;
            if s.is_empty()
                || !s.bytes().all(|b| b.is_ascii_digit())
                || (s.len() > 1 && s.starts_with('0'))
            {
                return Err("PARSE_SEMVER_INVALID");
            }
            s.parse::<u64>().map_err(|_| "PARSE_SEMVER_OVERFLOW")
        };
        let major = parse_part(parts.next())?;
        let minor = parse_part(parts.next())?;
        let patch = parse_part(parts.next())?;
        if parts.next().is_some() {
            return Err("PARSE_SEMVER_INVALID");
        }
        Ok((major, minor, patch))
    }

    /// Split `data` into contiguous borrowed slices of at most `chunk_size` bytes.
    /// Rejects `chunk_size == 0` with `Err("PARSE_CHUNK_SIZE_INVALID")`.
    #[inline(always)]
    pub fn split_chunks(data: &[u8], chunk_size: usize) -> Result<Vec<&[u8]>, &'static str> {
        if chunk_size == 0 {
            return Err("PARSE_CHUNK_SIZE_INVALID");
        }
        Ok(data.chunks(chunk_size).collect())
    }

    /// Fail-closed byte chunk reassembly: returns `Err("PARSE_CHUNK_MISSING")` if any slot is `None`.
    pub fn reassemble_chunks<T: AsRef<[u8]>>(
        chunks: &[Option<T>],
    ) -> Result<Vec<u8>, &'static str> {
        let mut total = 0usize;
        for slot in chunks {
            let bytes = slot.as_ref().ok_or("PARSE_CHUNK_MISSING")?.as_ref();
            total = total.saturating_add(bytes.len());
        }
        let mut out = Vec::with_capacity(total);
        for slot in chunks {
            if let Some(chunk) = slot {
                out.extend_from_slice(chunk.as_ref());
            }
        }
        Ok(out)
    }

    /// One extension-to-MIME mapping row for common raster image formats.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ImageMimeRule {
        pub ext: &'static str,
        pub mime: &'static str,
    }

    /// Normalize an extension (trim, strip one leading dot, ASCII lowercase) and resolve the
    /// image MIME type for common raster image formats via `table_engine`.
    #[inline(always)]
    pub fn image_mime_for_ext(raw: &str) -> Option<&'static str> {
        const ROWS: &[ImageMimeRule] = &[
            ImageMimeRule {
                ext: "png",
                mime: "image/png",
            },
            ImageMimeRule {
                ext: "jpg",
                mime: "image/jpeg",
            },
            ImageMimeRule {
                ext: "jpeg",
                mime: "image/jpeg",
            },
            ImageMimeRule {
                ext: "webp",
                mime: "image/webp",
            },
            ImageMimeRule {
                ext: "gif",
                mime: "image/gif",
            },
        ];
        let trimmed = raw.trim();
        let normalized = trimmed
            .strip_prefix('.')
            .unwrap_or(trimmed)
            .to_ascii_lowercase();
        table_engine::find_rule(ROWS, |row| row.ext == normalized)
            .ok()
            .flatten()
            .map(|row| row.mime)
    }

    /// Render `{name}` placeholders in a template with a single pass over the template text.
    /// Placeholder values are inserted verbatim and never re-scanned; unknown tokens and stray
    /// braces remain literal. Duplicate placeholder keys fail closed.
    pub fn render_template(
        template: &str,
        placeholders: &[(&str, &str)],
    ) -> Result<String, &'static str> {
        for (idx, (key, _)) in placeholders.iter().enumerate() {
            if placeholders[..idx].iter().any(|(other, _)| other == key) {
                return Err("PARSE_TEMPLATE_DUPLICATE_KEY");
            }
        }
        let mut out = String::with_capacity(template.len());
        let mut rest = template;
        while let Some(open) = rest.find('{') {
            out.push_str(&rest[..open]);
            let after_open = &rest[open + 1..];
            if let Some(close) = after_open.find('}') {
                let key = &after_open[..close];
                if let Some((_, value)) = placeholders.iter().find(|(name, _)| *name == key) {
                    out.push_str(value);
                    rest = &after_open[close + 1..];
                    continue;
                }
            }
            out.push('{');
            rest = after_open;
        }
        out.push_str(rest);
        Ok(out)
    }
}

/// Finite-state-machine enabled-op projection and total transition reduction.
pub mod fsm {
    use table_engine;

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
            if code == "ONTOLOGY_TRANSITION_MISSING" {
                deny_reason(state, op)
            } else {
                code
            }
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
            .map(
                |op| match ontology_transition_eval(table, state, op, ctx, &deny_reason) {
                    Ok(_) => EnabledOp {
                        op,
                        enabled: true,
                        disabled_reason: None,
                    },
                    Err(reason) => EnabledOp {
                        op,
                        enabled: false,
                        disabled_reason: Some(reason),
                    },
                },
            )
            .collect()
    }
}

/// Half-open u32 range assembly, gap planning, and frame revision expiry.
pub mod range {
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
        if !expected.is_valid() {
            return Err("RANGE_INVALID");
        }
        let mut cursor = expected.start;
        while cursor < expected.end {
            let next = chunks
                .iter()
                .filter(|chunk| {
                    chunk.is_valid()
                        && chunk.start >= expected.start
                        && chunk.start <= cursor
                        && chunk.end > cursor
                        && chunk.end <= expected.end
                })
                .map(|chunk| chunk.end)
                .max();
            match next {
                Some(end) => cursor = end,
                None => return Err("RANGE_GAP"),
            }
        }
        Ok(expected)
    }

    /// Return the first uncovered half-open gap in `window` given covered ranges.
    #[inline(always)]
    pub fn first_gap(covered: &[RangeU32], window: RangeU32) -> Option<RangeU32> {
        if !window.is_valid() {
            return None;
        }
        let mut clipped: Vec<RangeU32> = covered
            .iter()
            .filter_map(|range| {
                let start = range.start.max(window.start);
                let end = range.end.min(window.end);
                (start < end).then_some(RangeU32::new(start, end))
            })
            .collect();
        clipped.sort_by_key(|range| (range.start, range.end));
        let mut cursor = window.start;
        for range in clipped {
            if range.start > cursor {
                return Some(RangeU32::new(cursor, range.start));
            }
            cursor = cursor.max(range.end);
            if cursor >= window.end {
                return None;
            }
        }
        (cursor < window.end).then_some(RangeU32::new(cursor, window.end))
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
        let mut merged: Vec<RangeU32> = Vec::with_capacity(valid.len());
        for range in valid {
            if let Some(last) = merged.last_mut() {
                if range.start <= last.end {
                    last.end = last.end.max(range.end);
                    continue;
                }
            }
            merged.push(range);
        }
        merged
    }

    /// Clip valid ranges to half-open `window`, dropping empty intersections while preserving input order.
    pub fn clip_ranges(ranges: &[RangeU32], window: RangeU32) -> Vec<RangeU32> {
        if !window.is_valid() {
            return Vec::new();
        }
        ranges
            .iter()
            .filter(|r| r.is_valid())
            .filter_map(|r| {
                let start = r.start.max(window.start);
                let end = r.end.min(window.end);
                (start < end).then_some(RangeU32::new(start, end))
            })
            .collect()
    }
}

/// Canonical identity keys, case-folded matching, and ordered alias resolution.
pub mod identity {
    use table_engine;

    /// Static alias row normalizing a legacy/display alias to a canonical app key.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct AliasRow {
        pub alias: &'static str,
        pub canonical: &'static str,
    }

    /// Trim, ASCII case-fold, and resolve optional alias rows (duplicates fail closed).
    #[inline(always)]
    pub fn canonical_key(input: &str, aliases: &[AliasRow]) -> Result<String, &'static str> {
        let trimmed = input.trim();
        let key = table_engine::find_rule(aliases, |row| row.alias.eq_ignore_ascii_case(trimmed))?
            .map(|row| row.canonical)
            .unwrap_or(trimmed);
        Ok(key.to_ascii_lowercase())
    }

    /// Case-insensitive trimmed identity key equality.
    #[inline(always)]
    pub fn key_eq(left: &str, right: &str) -> bool {
        left.trim().eq_ignore_ascii_case(right.trim())
    }

    /// First index whose trimmed key matches `wanted` case-insensitively.
    #[inline(always)]
    pub fn find_key_index(items: &[&str], wanted: &str) -> Option<usize> {
        items.iter().position(|item| key_eq(item, wanted))
    }

    /// Trim `raw` and reject empty or whitespace-only values with `err`.
    #[inline(always)]
    pub fn validate_non_empty_trimmed<'a>(
        raw: &'a str,
        err: &'static str,
    ) -> Result<&'a str, &'static str> {
        let trimmed = raw.trim();
        super::mux::select_result(super::logic::not(trimmed.is_empty()), trimmed, err)
    }

    /// Reject external actors whose trimmed identifier ends with a non-empty `forbidden_suffix`.
    #[inline(always)]
    pub fn check_external_suffix_boundary(
        actor: &str,
        forbidden_suffix: &str,
        is_external: bool,
        err: &'static str,
    ) -> Result<(), &'static str> {
        let has_forbidden = super::logic::and(
            super::logic::not(forbidden_suffix.is_empty()),
            actor.trim().ends_with(forbidden_suffix),
        );
        let blocked = super::logic::and(is_external, has_forbidden);
        super::mux::require(super::logic::not(blocked), err)
    }

    /// Deterministically split `<scope><sep><name>` on the first `sep`, trimming both sides
    /// and rejecting missing separators or empty/whitespace-only parts.
    #[inline(always)]
    pub fn split_scoped_key<'a>(
        raw: &'a str,
        sep: char,
    ) -> Result<(&'a str, &'a str), &'static str> {
        let (scope_raw, name_raw) = raw.split_once(sep).ok_or("IDENTITY_SCOPED_KEY_INVALID")?;
        let scope = validate_non_empty_trimmed(scope_raw, "IDENTITY_SCOPED_KEY_INVALID")?;
        let name = validate_non_empty_trimmed(name_raw, "IDENTITY_SCOPED_KEY_INVALID")?;
        Ok((scope, name))
    }
}

/// Pixel-budget scaling and ordered metric tier selection.
pub mod budget {
    use table_engine;

    /// One metric tier row: inclusive bounds and opaque tier payload.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct TierRow<T: Copy> {
        pub min_metric: u64,
        pub max_metric: Option<u64>,
        pub tier: T,
    }

    /// Scale `(width, height)` down preserving aspect to satisfy pixel/dimension budgets.
    /// Zero `max_pixels` / `max_dimension` disables that respective constraint; scaled dimensions floor at 1.
    #[inline(always)]
    pub fn fit_pixel_budget(
        width: u32,
        height: u32,
        max_pixels: u64,
        max_dimension: u32,
    ) -> (u32, u32) {
        if width == 0 || height == 0 {
            return (width, height);
        }
        let mut scale = 1.0_f64;
        if max_dimension > 0 {
            scale = scale.min(f64::from(max_dimension) / f64::from(width.max(height)));
        }
        let pixels = u64::from(width) * u64::from(height);
        let over_pixels = max_pixels > 0 && pixels > max_pixels;
        if over_pixels {
            scale = scale.min((max_pixels as f64 / pixels as f64).sqrt());
        }
        if scale >= 1.0 && !over_pixels {
            return (width, height);
        }
        let cap = if max_dimension > 0 {
            max_dimension
        } else {
            u32::MAX
        };
        let mut w = ((f64::from(width) * scale).floor() as u32)
            .max(1)
            .min(width)
            .min(cap);
        let mut h = ((f64::from(height) * scale).floor() as u32)
            .max(1)
            .min(height)
            .min(cap);
        if max_pixels > 0 && u64::from(w) * u64::from(h) > max_pixels {
            // The 1px floor can keep the short side above the scaled aspect ratio;
            // shrink the longer side (and then the other if still over budget).
            if w >= h {
                w = (max_pixels / u64::from(h)).max(1).min(u64::from(w)) as u32;
                if u64::from(w) * u64::from(h) > max_pixels {
                    h = (max_pixels / u64::from(w)).max(1).min(u64::from(h)) as u32;
                }
            } else {
                h = (max_pixels / u64::from(w)).max(1).min(u64::from(h)) as u32;
                if u64::from(w) * u64::from(h) > max_pixels {
                    w = (max_pixels / u64::from(h)).max(1).min(u64::from(w)) as u32;
                }
            }
        }
        (w, h)
    }

    /// Select unique tier whose inclusive metric range contains `metric`.
    #[inline(always)]
    pub fn select_tier<T: Copy>(rows: &[TierRow<T>], metric: u64) -> Result<T, &'static str> {
        let row = table_engine::find_rule(rows, |row| {
            metric >= row.min_metric && row.max_metric.is_none_or(|hi| metric <= hi)
        })?
        .ok_or("BUDGET_TIER_NO_MATCH")?;
        Ok(row.tier)
    }
}

/// Cycle-safe deterministic DAG topological ordering and weighted longest-path DP.
pub mod graph {
    use std::collections::{BTreeMap, BTreeSet};

    /// Result of cycle-safe Kahn topological ordering.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct TopoOrder<Id> {
        pub order: Vec<Id>,
        pub cycle_node_ids: Vec<Id>,
    }

    /// Result of deterministic longest weighted path relaxation over a graph.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct WeightedPathResult<Id> {
        pub node_ids: Vec<Id>,
        pub edges: Vec<(Id, Id)>,
        pub total_weight: u128,
        pub cycle_node_ids: Vec<Id>,
    }

    /// Cycle-safe deterministic Kahn topological sort.
    /// Deduplicates nodes/edges, ignores self-loops and unknown endpoints, pops smallest ready `Id`
    /// first, and appends remaining cycle/downstream nodes sorted ascending in `cycle_node_ids`.
    pub fn topo_order_cycle_safe<Id: Clone + Ord>(
        nodes: &[Id],
        edges: &[(Id, Id)],
    ) -> TopoOrder<Id> {
        let node_set: BTreeSet<Id> = nodes.iter().cloned().collect();
        let mut adj: BTreeMap<Id, BTreeSet<Id>> = BTreeMap::new();
        let mut indegree: BTreeMap<Id, usize> = BTreeMap::new();
        for id in &node_set {
            adj.insert(id.clone(), BTreeSet::new());
            indegree.insert(id.clone(), 0);
        }
        for (from, to) in edges {
            if from == to || !node_set.contains(from) || !node_set.contains(to) {
                continue;
            }
            if adj
                .get_mut(from)
                .is_some_and(|targets| targets.insert(to.clone()))
            {
                if let Some(deg) = indegree.get_mut(to) {
                    *deg = deg.saturating_add(1);
                }
            }
        }
        let mut ready: BTreeSet<Id> = indegree
            .iter()
            .filter_map(|(id, &deg)| (deg == 0).then(|| id.clone()))
            .collect();
        let mut order: Vec<Id> = Vec::with_capacity(node_set.len());
        let mut placed: BTreeSet<Id> = BTreeSet::new();
        while let Some(u) = ready.pop_first() {
            placed.insert(u.clone());
            order.push(u.clone());
            if let Some(targets) = adj.get(&u) {
                for v in targets {
                    if let Some(deg) = indegree.get_mut(v) {
                        *deg = deg.saturating_sub(1);
                        if *deg == 0 {
                            ready.insert(v.clone());
                        }
                    }
                }
            }
        }
        let mut cycle_node_ids = Vec::new();
        for id in node_set {
            if !placed.contains(&id) {
                cycle_node_ids.push(id.clone());
                order.push(id);
            }
        }
        TopoOrder {
            order,
            cycle_node_ids,
        }
    }

    /// Deterministic longest weighted path DP using `u128` saturating addition over
    /// [`topo_order_cycle_safe`]. Ties prefer earlier topological predecessor during relaxation
    /// and smallest end `Id` when selecting the winning path.
    pub fn longest_weighted_path<Id: Clone + Ord>(
        nodes: &[(Id, u64)],
        edges: &[(Id, Id)],
    ) -> WeightedPathResult<Id> {
        if nodes.is_empty() {
            return WeightedPathResult {
                node_ids: Vec::new(),
                edges: Vec::new(),
                total_weight: 0,
                cycle_node_ids: Vec::new(),
            };
        }
        let mut weight_by_id: BTreeMap<Id, u64> = BTreeMap::new();
        for (id, weight) in nodes {
            weight_by_id.insert(id.clone(), *weight);
        }
        let unique_nodes: Vec<Id> = weight_by_id.keys().cloned().collect();
        let topo = topo_order_cycle_safe(&unique_nodes, edges);
        let mut adj: BTreeMap<Id, BTreeSet<Id>> = BTreeMap::new();
        for id in &unique_nodes {
            adj.insert(id.clone(), BTreeSet::new());
        }
        for (from, to) in edges {
            if from != to && weight_by_id.contains_key(from) && weight_by_id.contains_key(to) {
                if let Some(targets) = adj.get_mut(from) {
                    targets.insert(to.clone());
                }
            }
        }
        let mut pos: BTreeMap<Id, usize> = BTreeMap::new();
        let mut dp: BTreeMap<Id, u128> = BTreeMap::new();
        let mut prev: BTreeMap<Id, Option<Id>> = BTreeMap::new();
        for (idx, id) in topo.order.iter().enumerate() {
            pos.insert(id.clone(), idx);
            dp.insert(id.clone(), u128::from(weight_by_id[id]));
            prev.insert(id.clone(), None);
        }
        for u in &topo.order {
            let base = dp[u];
            let u_pos = pos[u];
            if let Some(targets) = adj.get(u) {
                for v in targets {
                    if pos[v] <= u_pos {
                        continue;
                    }
                    let cand = base.saturating_add(u128::from(weight_by_id[v]));
                    if cand > dp[v] {
                        dp.insert(v.clone(), cand);
                        prev.insert(v.clone(), Some(u.clone()));
                    }
                }
            }
        }
        let Some(end_id) = topo
            .order
            .iter()
            .max_by(|a, b| dp[*a].cmp(&dp[*b]).then_with(|| b.cmp(a)))
            .cloned()
        else {
            return WeightedPathResult {
                node_ids: Vec::new(),
                edges: Vec::new(),
                total_weight: 0,
                cycle_node_ids: topo.cycle_node_ids,
            };
        };
        let total_weight = dp[&end_id];
        let mut rev_nodes = Vec::new();
        let mut rev_edges = Vec::new();
        let mut cur = Some(end_id);
        for _ in 0..=unique_nodes.len() {
            let Some(u) = cur else {
                break;
            };
            rev_nodes.push(u.clone());
            let parent = prev.get(&u).cloned().flatten();
            if let Some(ref p) = parent {
                rev_edges.push((p.clone(), u.clone()));
            }
            cur = parent;
        }
        rev_nodes.reverse();
        rev_edges.reverse();
        WeightedPathResult {
            node_ids: rev_nodes,
            edges: rev_edges,
            total_weight,
            cycle_node_ids: topo.cycle_node_ids,
        }
    }
}

/// Self-describing metadata for one public base operator in `pipeline_runtime::operators`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct BaseOperatorSpec {
    pub category: &'static str,
    pub name: &'static str,
    pub signature: &'static str,
    pub role: &'static str,
}

/// Authoritative public catalog of zero-IO, domain-agnostic base gate and table operators.
pub const BASE_OPERATORS: &[BaseOperatorSpec] = &[
    // logic (19)
    BaseOperatorSpec { category: "logic", name: "not", signature: "(a: bool) -> bool", role: "Boolean inverter gate" },
    BaseOperatorSpec { category: "logic", name: "and", signature: "(a: bool, b: bool) -> bool", role: "2-input AND gate" },
    BaseOperatorSpec { category: "logic", name: "and3", signature: "(a: bool, b: bool, c: bool) -> bool", role: "3-input AND gate" },
    BaseOperatorSpec { category: "logic", name: "and4", signature: "(a: bool, b: bool, c: bool, d: bool) -> bool", role: "4-input AND gate" },
    BaseOperatorSpec { category: "logic", name: "or", signature: "(a: bool, b: bool) -> bool", role: "2-input OR gate" },
    BaseOperatorSpec { category: "logic", name: "or3", signature: "(a: bool, b: bool, c: bool) -> bool", role: "3-input OR gate" },
    BaseOperatorSpec { category: "logic", name: "or4", signature: "(a: bool, b: bool, c: bool, d: bool) -> bool", role: "4-input OR gate" },
    BaseOperatorSpec { category: "logic", name: "nand", signature: "(a: bool, b: bool) -> bool", role: "2-input NAND gate" },
    BaseOperatorSpec { category: "logic", name: "nand3", signature: "(a: bool, b: bool, c: bool) -> bool", role: "3-input NAND gate" },
    BaseOperatorSpec { category: "logic", name: "nor", signature: "(a: bool, b: bool) -> bool", role: "2-input NOR gate" },
    BaseOperatorSpec { category: "logic", name: "nor3", signature: "(a: bool, b: bool, c: bool) -> bool", role: "3-input NOR gate" },
    BaseOperatorSpec { category: "logic", name: "xor", signature: "(a: bool, b: bool) -> bool", role: "Exclusive-OR gate" },
    BaseOperatorSpec { category: "logic", name: "xnor", signature: "(a: bool, b: bool) -> bool", role: "Exclusive-NOR equivalence gate" },
    BaseOperatorSpec { category: "logic", name: "implies", signature: "(a: bool, b: bool) -> bool", role: "Implication gate (!a || b)" },
    BaseOperatorSpec { category: "logic", name: "enable", signature: "(en: bool, sig: bool) -> bool", role: "Signal enable gate (en && sig)" },
    BaseOperatorSpec { category: "logic", name: "all", signature: "(wires: &[bool]) -> bool", role: "Wide AND reduction over wire slice" },
    BaseOperatorSpec { category: "logic", name: "any", signature: "(wires: &[bool]) -> bool", role: "Wide OR reduction over wire slice" },
    BaseOperatorSpec { category: "logic", name: "none", signature: "(wires: &[bool]) -> bool", role: "Wide NOR reduction over wire slice" },
    BaseOperatorSpec { category: "logic", name: "SignalBus", signature: "struct SignalBus<const N: usize>", role: "Fixed-width boolean wire bus" },
    // mux (17)
    BaseOperatorSpec { category: "mux", name: "mux2", signature: "(sel: bool, when_true: T, when_false: T) -> T", role: "2:1 branchless multiplexer" },
    BaseOperatorSpec { category: "mux", name: "mux2_owned", signature: "(sel: bool, when_true: T, when_false: T) -> T", role: "Non-Copy 2:1 multiplexer" },
    BaseOperatorSpec { category: "mux", name: "mux2_lazy", signature: "(sel: bool, input: I, yes: impl FnOnce(I) -> O, no: impl FnOnce(I) -> O) -> O", role: "Lazy 2:1 multiplexer" },
    BaseOperatorSpec { category: "mux", name: "mux4", signature: "(s1: bool, s0: bool, v00: T, v01: T, v10: T, v11: T) -> T", role: "4:1 multiplexer" },
    BaseOperatorSpec { category: "mux", name: "mux_opt", signature: "(opt: Option<T>, fallback: T) -> T", role: "Option fallback selector (Copy-free)" },
    BaseOperatorSpec { category: "mux", name: "gate_opt", signature: "(enable: bool, value: T) -> Option<T>", role: "Enable-gated optional output (Copy-free)" },
    BaseOperatorSpec { category: "mux", name: "demux2", signature: "(sel: bool, val: T) -> (Option<T>, Option<T>)", role: "1:2 demultiplexer (Copy-free)" },
    BaseOperatorSpec { category: "mux", name: "require", signature: "(cond: bool, err: &'static str) -> Result<(), &'static str>", role: "Fail-closed guard gate" },
    BaseOperatorSpec { category: "mux", name: "select_result", signature: "(sel: bool, ok_val: T, err_val: E) -> Result<T, E>", role: "Result selector gate (Copy-free)" },
    BaseOperatorSpec { category: "mux", name: "priority_mux", signature: "(entries: [(bool, T); N], default: T) -> T", role: "Priority-encoded multiplexer" },
    BaseOperatorSpec { category: "mux", name: "priority_mux_owned", signature: "(entries: [(bool, T); N], default: T) -> T", role: "Non-Copy priority-encoded multiplexer" },
    BaseOperatorSpec { category: "mux", name: "priority_mux_lazy", signature: "(input: I, entries: [(bool, fn(I) -> O); N], default: fn(I) -> O) -> O", role: "Lazy priority-encoded dispatcher" },
    BaseOperatorSpec { category: "mux", name: "priority_some", signature: "(entries: [(K, Option<T>); N]) -> Result<(K, T), &'static str>", role: "Fail-closed priority Option selector" },
    BaseOperatorSpec { category: "mux", name: "priority_some_owned", signature: "(entries: [(K, Option<T>); N]) -> Result<(K, T), &'static str>", role: "Non-Copy fail-closed priority Option selector" },
    BaseOperatorSpec { category: "mux", name: "require_some", signature: "(opt: Option<T>, err: &'static str) -> Result<T, &'static str>", role: "Fail-closed Option unwrap guard gate" },
    BaseOperatorSpec { category: "mux", name: "mux_opt_lazy", signature: "(opt: Option<T>, on_some: impl FnOnce(T) -> O, on_none: impl FnOnce() -> O) -> O", role: "Lazy zero-branch Option fold" },
    BaseOperatorSpec { category: "mux", name: "mux_result_lazy", signature: "(res: Result<T, E>, on_ok: impl FnOnce(T) -> O, on_err: impl FnOnce(E) -> O) -> O", role: "Lazy zero-branch Result fold" },
    // cmp (12)
    BaseOperatorSpec { category: "cmp", name: "eq", signature: "(a: T, b: T) -> bool", role: "Equality comparator" },
    BaseOperatorSpec { category: "cmp", name: "ne", signature: "(a: T, b: T) -> bool", role: "Inequality comparator" },
    BaseOperatorSpec { category: "cmp", name: "lt", signature: "(a: T, b: T) -> bool", role: "Less-than comparator" },
    BaseOperatorSpec { category: "cmp", name: "le", signature: "(a: T, b: T) -> bool", role: "Less-or-equal comparator" },
    BaseOperatorSpec { category: "cmp", name: "gt", signature: "(a: T, b: T) -> bool", role: "Greater-than comparator" },
    BaseOperatorSpec { category: "cmp", name: "ge", signature: "(a: T, b: T) -> bool", role: "Greater-or-equal comparator" },
    BaseOperatorSpec { category: "cmp", name: "in_range_incl", signature: "(v: T, lo: T, hi: T) -> bool", role: "Closed interval comparator" },
    BaseOperatorSpec { category: "cmp", name: "in_range_half_open", signature: "(v: T, lo: T, hi: T) -> bool", role: "Half-open interval comparator" },
    BaseOperatorSpec { category: "cmp", name: "elapsed_ge", signature: "(now: u64, since: u64, threshold: u64) -> bool", role: "Elapsed-time threshold comparator" },
    BaseOperatorSpec { category: "cmp", name: "is_some", signature: "(opt: &Option<T>) -> bool", role: "Option presence detector" },
    BaseOperatorSpec { category: "cmp", name: "is_none", signature: "(opt: &Option<T>) -> bool", role: "Option absence detector" },
    BaseOperatorSpec { category: "cmp", name: "approx_eq_f64", signature: "(a: f64, b: f64, eps: f64) -> bool", role: "Finite-safe approximate f64 equality comparator" },
    // arith (29)
    BaseOperatorSpec { category: "arith", name: "clamp_u32", signature: "(v: u32, lo: u32, hi: u32) -> u32", role: "u32 clamp primitive" },
    BaseOperatorSpec { category: "arith", name: "clamp_u64", signature: "(v: u64, lo: u64, hi: u64) -> u64", role: "u64 clamp primitive" },
    BaseOperatorSpec { category: "arith", name: "min_u32", signature: "(a: u32, b: u32) -> u32", role: "u32 minimum" },
    BaseOperatorSpec { category: "arith", name: "max_u32", signature: "(a: u32, b: u32) -> u32", role: "u32 maximum" },
    BaseOperatorSpec { category: "arith", name: "min_u64", signature: "(a: u64, b: u64) -> u64", role: "u64 minimum" },
    BaseOperatorSpec { category: "arith", name: "max_u64", signature: "(a: u64, b: u64) -> u64", role: "u64 maximum" },
    BaseOperatorSpec { category: "arith", name: "scale_ratio_u32", signature: "(v: u32, num: u64, den: u64, add: u64, lo: u32, hi: u32) -> u32", role: "Widening rational scaler" },
    BaseOperatorSpec { category: "arith", name: "ema_u64", signature: "(prev: Option<u64>, sample: u64, prev_weight: u64, total_weight: u64) -> u64", role: "Exponential moving average" },
    BaseOperatorSpec { category: "arith", name: "streak_step", signature: "(current: u8, inc: bool, reset: bool) -> u8", role: "Synchronous streak counter register" },
    BaseOperatorSpec { category: "arith", name: "latch_u64", signature: "(prev: Option<u64>, now: u64, keep: bool) -> Option<u64>", role: "Timestamp hold latch" },
    BaseOperatorSpec { category: "arith", name: "min_latch_u32", signature: "(prev: Option<u32>, candidate: u32, update: bool) -> Option<u32>", role: "Minimum-value latch" },
    BaseOperatorSpec { category: "arith", name: "ladder_step_up", signature: "(ladder: &[u32], current: u32, ceiling: u32) -> u32", role: "Sorted ladder upward step" },
    BaseOperatorSpec { category: "arith", name: "ladder_step_down", signature: "(ladder: &[u32], current: u32, steps: usize, floor: u32) -> u32", role: "Sorted ladder downward step" },
    BaseOperatorSpec { category: "arith", name: "finite_or", signature: "(val: Option<f64>, fallback: f64) -> f64", role: "Finite-safe f64 fallback selector" },
    BaseOperatorSpec { category: "arith", name: "positive_finite", signature: "(val: Option<f64>) -> Option<f64>", role: "Strict positive finite f64 filter" },
    BaseOperatorSpec { category: "arith", name: "ema_f64", signature: "(prev: Option<f64>, sample: f64, alpha: f64) -> f64", role: "Finite-safe f64 exponential moving average" },
    BaseOperatorSpec { category: "arith", name: "min_latch_f64", signature: "(prev: Option<f64>, sample: f64, update: bool) -> Option<f64>", role: "Finite-safe f64 minimum latch" },
    BaseOperatorSpec { category: "arith", name: "ladder_step_down_f64", signature: "(ladder: &[f64], current: f64, steps: usize, floor: f64) -> f64", role: "Finite-safe sorted f64 ladder downward step" },
    BaseOperatorSpec { category: "arith", name: "safe_ratio_u64", signature: "(num: u64, den: u64, scale: u64) -> u64", role: "Zero-denominator-safe u128 widening ratio with u64::MAX saturation" },
    BaseOperatorSpec { category: "arith", name: "safe_percent_u64", signature: "(num: u64, den: u64) -> u64", role: "Zero-denominator-safe clamped integer percentage [0..=100]" },
    BaseOperatorSpec { category: "arith", name: "safe_bps_u64", signature: "(num: u64, den: u64) -> u64", role: "Zero-denominator-safe clamped basis points [0..=10_000]" },
    BaseOperatorSpec { category: "arith", name: "CounterDeltaMode", signature: "enum CounterDeltaMode { Raw, ClampZero, DropNegative }", role: "Negative-delta policy for finite-safe f64 counters" },
    BaseOperatorSpec { category: "arith", name: "counter_delta_f64", signature: "(current: Option<f64>, previous: Option<f64>, mode: CounterDeltaMode) -> Option<f64>", role: "Finite-safe optional counter delta with explicit negative policy" },
    BaseOperatorSpec { category: "arith", name: "rate_per_sec_f64", signature: "(delta: Option<f64>, elapsed_ms: f64, min_window_ms: f64, scale: f64) -> Option<f64>", role: "Finite-safe scaled rate per second over a floored elapsed window" },
    BaseOperatorSpec { category: "arith", name: "ratio_f64", signature: "(numerator: Option<f64>, denominator: Option<f64>) -> Option<f64>", role: "Finite-safe optional ratio with positive denominator guard" },
    BaseOperatorSpec { category: "arith", name: "mean_scaled_f64", signature: "(total: Option<f64>, count: Option<f64>, scale: f64) -> Option<f64>", role: "Finite-safe optional per-count mean scaled by a finite factor" },
    BaseOperatorSpec { category: "arith", name: "clamp_f64", signature: "(v: f64, lo: f64, hi: f64) -> f64", role: "Finite-safe f64 clamp primitive" },
    BaseOperatorSpec { category: "arith", name: "RoundMode", signature: "enum RoundMode { HalfAwayFromZero, HalfTowardPosInf }", role: "Explicit tie-break rounding mode for f64" },
    BaseOperatorSpec { category: "arith", name: "round_decimals_f64", signature: "(value: f64, decimals: u8, mode: RoundMode) -> f64", role: "Finite-safe decimal rounding with explicit mode" },
    // lut (14)
    BaseOperatorSpec { category: "lut", name: "pla_unique", signature: "(rows: &[R], pred: P, map: F) -> Result<O, &'static str>", role: "Disjoint PLA truth-table lookup via table_engine" },
    BaseOperatorSpec { category: "lut", name: "pla_ordered", signature: "(rows: &[R], pred: P, map: F) -> Result<O, &'static str>", role: "Priority-ordered PLA lookup via table_engine" },
    BaseOperatorSpec { category: "lut", name: "lookup_unique", signature: "(rows: &'a [R], pred: P) -> Result<&'a R, &'static str>", role: "Unique row reference lookup via table_engine" },
    BaseOperatorSpec { category: "lut", name: "source_fallback", signature: "(rows: &[R], key: FK, value: FV) -> Result<(K, T), &'static str>", role: "Priority-ordered source fallback via table_engine" },
    BaseOperatorSpec { category: "lut", name: "map_key_or", signature: "(rows: &[(K, V)], key: &K, default: V) -> Result<V, &'static str>", role: "Unique key-to-value lookup with default via table_engine" },
    BaseOperatorSpec { category: "lut", name: "dispatch_ordered", signature: "(rows: &[R], pred: P, pick_handler: H, input: I) -> Result<O, &'static str>", role: "Paired predicate+handler ordered dispatch via table_engine" },
    BaseOperatorSpec { category: "lut", name: "cell_eq", signature: "(rule_cell: Option<T>, actual: T) -> bool", role: "Optional PLA cell wildcard/exact equality gate" },
    BaseOperatorSpec { category: "lut", name: "ordered_rule_decide", signature: "(rows: &[R], pred: P, map: F, fallback: T) -> Result<T, &'static str>", role: "Ordered rule evaluation with explicit fallback" },
    BaseOperatorSpec { category: "lut", name: "lookup_ordered", signature: "(rows: &'a [R], pred: P) -> Result<&'a R, &'static str>", role: "Priority-ordered row reference lookup via table_engine" },
    BaseOperatorSpec { category: "lut", name: "range_bucket_lut", signature: "(rows: &[RangeBucketRow<K, V>], value: K) -> Result<V, &'static str>", role: "Unique half-open [min_incl, max_excl) range bucket lookup via table_engine" },
    BaseOperatorSpec { category: "lut", name: "contains_key", signature: "(rows: &[(K, V)], key: &K) -> Result<bool, &'static str>", role: "Fail-closed unique key membership query via table_engine" },
    BaseOperatorSpec { category: "lut", name: "enabled_key", signature: "(rows: &[(K, bool)], key: &K) -> Result<bool, &'static str>", role: "Fail-closed unique boolean enablement query via table_engine" },
    BaseOperatorSpec { category: "lut", name: "lookup_value", signature: "(rows: &[(K, V)], key: &K) -> Result<Option<V>, &'static str>", role: "Fail-closed unique key-to-value lookup via table_engine" },
    BaseOperatorSpec { category: "lut", name: "lookup_key", signature: "(rows: &'a [(K, V)], target: &V) -> Result<Option<&'a K>, &'static str>", role: "Fail-closed reverse value-to-key lookup via table_engine" },
    // flag_lut (4)
    BaseOperatorSpec { category: "flag_lut", name: "FlagRow", signature: "struct FlagRow<O, const N: usize> { when: [Option<bool>; N], out: O }", role: "Boolean fact-vector truth table row" },
    BaseOperatorSpec { category: "flag_lut", name: "FlagRowPolicy", signature: "struct FlagRowPolicy<'a, O, const N: usize> { rules: &'a [FlagRow<O, N>] }", role: "Typed cold policy owning one flag table" },
    BaseOperatorSpec { category: "flag_lut", name: "Tagged", signature: "struct Tagged<V, P> { value: V, payload: P }", role: "Value with opaque pass-through payload" },
    BaseOperatorSpec { category: "flag_lut", name: "decide_flag_row", signature: "(cold: &C, facts: Tagged<[bool; N], P>) -> Result<Tagged<C::Out, P>, String>", role: "Unique flag-vector PLA lookup via table_engine" },
    // fold (18)
    BaseOperatorSpec { category: "fold", name: "LaneFold", signature: "enum LaneFold { Max, Min, Sum, CountTrue, AnyTrue, AllTrue }", role: "Per-lane batch reduction selector" },
    BaseOperatorSpec { category: "fold", name: "fold_lanes", signature: "(cold: &C, items: &[T]) -> Result<Option<[u32; N]>, String>", role: "Table-driven batch lane reduction" },
    BaseOperatorSpec { category: "fold", name: "fold_bools", signature: "(wires: &[bool], op: LaneFold) -> u32", role: "Boolean wire slice reduction" },
    BaseOperatorSpec { category: "fold", name: "argmax_by", signature: "(items: &[T], score: F) -> Option<(usize, &T)>", role: "Finite-safe deterministic max-score selector" },
    BaseOperatorSpec { category: "fold", name: "rank_indices_by", signature: "(items: &[T], key: F) -> Vec<usize>", role: "Stable ascending index ranking" },
    BaseOperatorSpec { category: "fold", name: "coalesce_by_key", signature: "(items: impl IntoIterator<Item = T>, key_fn: KeyFn, merge_fn: MergeFn) -> Vec<T>", role: "First-seen order-preserving key deduplication and merge fold" },
    BaseOperatorSpec { category: "fold", name: "prioritize_and_take", signature: "(items: impl IntoIterator<Item = T>, is_primary: PredFn, limit: usize) -> Vec<T>", role: "Stable two-tier priority partition with bounded take" },
    BaseOperatorSpec { category: "fold", name: "argmin_by", signature: "(items: &[T], score: F) -> Option<(usize, &T)>", role: "Finite-safe deterministic min-score selector" },
    BaseOperatorSpec { category: "fold", name: "topk_indices_by", signature: "(items: &[T], k: usize, score: F) -> Vec<usize>", role: "Finite-safe deterministic Top-K descending index selector" },
    BaseOperatorSpec { category: "fold", name: "paginate_slice", signature: "(items: &[T], offset: usize, limit: usize) -> PageSlice<'_, T>", role: "Overflow-safe deterministic slice pagination with next_offset" },
    BaseOperatorSpec { category: "fold", name: "PageLimitPolicy", signature: "struct PageLimitPolicy { default_limit: u32, max_limit: u32 }", role: "Default and hard-max pagination limit policy" },
    BaseOperatorSpec { category: "fold", name: "PageQueryBounds", signature: "struct PageQueryBounds { total_items: u64, clamped_offset: u64, clamped_limit: u32, has_more: bool, next_offset: Option<u64> }", role: "Clamped pagination query bounds with continuation metadata" },
    BaseOperatorSpec { category: "fold", name: "clamp_page_query", signature: "(policy: &PageLimitPolicy, total_items: u64, requested_offset: u64, requested_limit: u32) -> PageQueryBounds", role: "Clamp requested offset/limit against policy and total item count" },
    BaseOperatorSpec { category: "fold", name: "paginate_clamped", signature: "(policy: &PageLimitPolicy, items: &'a [T], offset: usize, limit: usize) -> PageSlice<'a, T>", role: "Policy-clamped deterministic slice pagination" },
    BaseOperatorSpec { category: "fold", name: "filter_rank_indices", signature: "(items: &[T], keep: P, key: F) -> Vec<usize>", role: "Filter indices and sort stably ascending by key" },
    BaseOperatorSpec { category: "fold", name: "KeyedDiffKind", signature: "enum KeyedDiffKind { Added, Modified, Removed }", role: "Keyed snapshot diff entry classification" },
    BaseOperatorSpec { category: "fold", name: "diff_keyed_snapshots", signature: "(before: &[(K, V)], after: &[(K, V)]) -> Vec<KeyedDiffEntry<K>>", role: "Sorted Added/Modified/Removed diff across two keyed snapshots" },
    BaseOperatorSpec { category: "fold", name: "keyed_diff_status_letter", signature: "(kind: KeyedDiffKind, current_deleted: bool) -> Result<&'static str, &'static str>", role: "Table-driven Git-style workspace diff status letter lookup" },
    // timer (10)
    BaseOperatorSpec { category: "timer", name: "cooldown_gate", signature: "(now_ms: u64, last_fired_ms: Option<u64>, cooldown_ms: u64) -> bool", role: "Elapsed cooldown admission gate" },
    BaseOperatorSpec { category: "timer", name: "retry_backoff_fold", signature: "(rows: &[RetryBackoffRow<A>], attempt: u32) -> Result<RetryBackoffOut<A>, &'static str>", role: "Table-driven retry backoff calculator" },
    BaseOperatorSpec { category: "timer", name: "heartbeat_timeout_gate", signature: "(now_ms: u64, last_seen_ms: u64, timeout_ms: u64, miss_streak: u8, max_misses: u8) -> (bool, u8)", role: "Heartbeat miss streak and timeout detector" },
    BaseOperatorSpec { category: "timer", name: "debounce_latch", signature: "(now_ms: u64, active: bool, since_ms: Option<u64>, hold_ms: u64) -> (bool, Option<u64>)", role: "Hold-time debounce state latch" },
    BaseOperatorSpec { category: "timer", name: "token_bucket_step", signature: "(tokens: u64, elapsed_ms: u64, rate_per_sec: u64, burst_cap: u64, cost: u64) -> TokenBucketOut", role: "Pure integer token bucket step" },
    BaseOperatorSpec { category: "timer", name: "deadline_remaining_ms", signature: "(now_ms: u64, deadline_ms: u64) -> (bool, u64)", role: "Saturating deadline expiry check and remaining ms" },
    BaseOperatorSpec { category: "timer", name: "fixed_window_quota_step", signature: "(now_ms: u64, window_start_ms: u64, window_ms: u64, count: u64, limit: u64, cost: u64) -> WindowQuotaOut", role: "Pure fixed-window quota admission step with rollover" },
    BaseOperatorSpec { category: "timer", name: "circuit_breaker_step", signature: "(state: CircuitBreakerState, cfg: CircuitBreakerConfig, event: CircuitBreakerEvent, now_ms: u64) -> CircuitBreakerOut", role: "Pure deterministic Closed/Open/HalfOpen circuit breaker step" },
    BaseOperatorSpec { category: "timer", name: "time_window", signature: "(now_ms: u64, anchor_ms: u64, window_ms: u64, zero_window_expires: bool) -> TimeWindowOut", role: "Clock-skew-safe elapsed/remaining/expired time window" },
    BaseOperatorSpec { category: "timer", name: "bucket_start_ms", signature: "(ts_ms: i64, bucket_ms: u64, tz_offset_ms: i64) -> Result<i64, &'static str>", role: "Pure integer Euclidean time bucket start alignment" },
    // ring_dedup (4)
    BaseOperatorSpec { category: "ring_dedup", name: "idempotent_seen_check", signature: "(ring: &[Option<T>], candidate: &T) -> bool", role: "Ring-buffer duplicate detector" },
    BaseOperatorSpec { category: "ring_dedup", name: "watermark_hysteresis_gate", signature: "(currently_high: bool, level: u64, low_watermark: u64, high_watermark: u64) -> bool", role: "High/low watermark Schmitt trigger" },
    BaseOperatorSpec { category: "ring_dedup", name: "ring_slot_next", signature: "(cursor: usize, capacity: usize) -> usize", role: "Modulo ring-buffer cursor advance" },
    BaseOperatorSpec { category: "ring_dedup", name: "idempotent_marker_classify", signature: "(content: &str, last_applied_from_hub: Option<&str>, last_synced: Option<&str>) -> MarkerClass", role: "Trimmed idempotent marker classifier (empty/echo/duplicate/new)" },
    // geometry (5)
    BaseOperatorSpec { category: "geometry", name: "norm_to_rect_px", signature: "(norm_x_bp: u32, norm_y_bp: u32, rect: RectI32) -> (i32, i32)", role: "Normalized basis-point to rectangle pixel mapping" },
    BaseOperatorSpec { category: "geometry", name: "clamp_rect_inside", signature: "(inner: RectI32, bounds: RectI32) -> RectI32", role: "Clamp inner rectangle inside bounds" },
    BaseOperatorSpec { category: "geometry", name: "grid_pack_cells", signature: "(index: u32, cols: u32, cell_w: u32, cell_h: u32, origin_x: i32, origin_y: i32) -> GridCell", role: "Row-major uniform grid cell packer" },
    BaseOperatorSpec { category: "geometry", name: "aspect_fit_rect", signature: "(src_w: u32, src_h: u32, bounds: RectI32) -> RectI32", role: "Centered aspect-ratio fit rectangle" },
    BaseOperatorSpec { category: "geometry", name: "align_even_u32", signature: "(v: u32, min_even: u32) -> u32", role: "Even pixel dimension floor alignment" },
    // parse_gate (24)
    BaseOperatorSpec { category: "parse_gate", name: "prefix_route_lut", signature: "(rows: &[PrefixRouteRow<A>], frame: &[u8]) -> Result<A, &'static str>", role: "Byte-prefix unique frame router via table_engine" },
    BaseOperatorSpec { category: "parse_gate", name: "bounds_slice_gate", signature: "(buf: &[u8], offset: usize, len: usize) -> Result<&[u8], &'static str>", role: "Overflow-safe zero-copy slice gate" },
    BaseOperatorSpec { category: "parse_gate", name: "magic_header_check", signature: "(buf: &[u8], magic: &[u8]) -> Result<(), &'static str>", role: "Exact magic header prefix verifier" },
    BaseOperatorSpec { category: "parse_gate", name: "ipv4_in_cidr", signature: "(ip: [u8; 4], network: [u8; 4], prefix_len: u8) -> bool", role: "Bitwise IPv4 CIDR membership gate" },
    BaseOperatorSpec { category: "parse_gate", name: "has_delimited_token", signature: "(haystack: &str, token: &str, is_delim: fn(u8) -> bool) -> bool", role: "Zero-regex delimited token detector" },
    BaseOperatorSpec { category: "parse_gate", name: "first_non_empty", signature: "(candidates: &[Option<&'a str>]) -> Option<&'a str>", role: "Trimmed non-empty string fallback chain selector" },
    BaseOperatorSpec { category: "parse_gate", name: "first_non_empty_or", signature: "(candidates: &[Option<&'a str>], fallback: &'a str) -> &'a str", role: "Trimmed non-empty string fallback selector with default" },
    BaseOperatorSpec { category: "parse_gate", name: "truncate_chars", signature: "(text: &str, max_chars: usize, suffix: &str) -> (String, bool)", role: "Single-pass UTF-8 scalar truncation with suffix" },
    BaseOperatorSpec { category: "parse_gate", name: "contains_any", signature: "(haystack: &str, needles: &[&str]) -> bool", role: "Non-empty multi-needle substring membership gate" },
    BaseOperatorSpec { category: "parse_gate", name: "strip_prefix_gate", signature: "(text: &'a str, prefix: &str) -> Result<&'a str, &'static str>", role: "Fail-closed string prefix stripper" },
    BaseOperatorSpec { category: "parse_gate", name: "split_kv_pair", signature: "(line: &'a str, sep: char) -> Result<(&'a str, &'a str), &'static str>", role: "First-separator trimmed key/value pair splitter" },
    BaseOperatorSpec { category: "parse_gate", name: "parse_bounded_u64", signature: "(raw: &str, lo: u64, hi: u64) -> Result<u64, &'static str>", role: "Trimmed decimal u64 parser with inclusive bounds check" },
    BaseOperatorSpec { category: "parse_gate", name: "parse_ipv4_octets", signature: "(raw: &str) -> Option<[u8; 4]>", role: "Strict dotted-quad IPv4 parser" },
    BaseOperatorSpec { category: "parse_gate", name: "extract_url_host", signature: "(raw: &str) -> Option<String>", role: "Lowercase host extractor for URL or authority" },
    BaseOperatorSpec { category: "parse_gate", name: "split_host_port", signature: "(raw: &str) -> Option<(&str, Option<u16>)>", role: "Zero-copy host and validated port splitter" },
    BaseOperatorSpec { category: "parse_gate", name: "parse_duration_ms", signature: "(raw: &str, default_unit_ms: u64) -> Result<u64, &'static str>", role: "Duration token parser (<digits><ms|s|m|h|d>) to ms" },
    BaseOperatorSpec { category: "parse_gate", name: "normalize_rel_path", signature: "(path: &str) -> String", role: "Relative slash-style path normalizer" },
    BaseOperatorSpec { category: "parse_gate", name: "path_within_prefixes", signature: "(path: &str, prefixes: &[P], empty_matches_all: bool) -> bool", role: "Segment-safe normalized path prefix scope check" },
    BaseOperatorSpec { category: "parse_gate", name: "parse_semver_core", signature: "(raw: &str) -> Result<(u64, u64, u64), &'static str>", role: "Fail-closed SemVer core (major, minor, patch) parser" },
    BaseOperatorSpec { category: "parse_gate", name: "split_chunks", signature: "(data: &[u8], chunk_size: usize) -> Result<Vec<&[u8]>, &'static str>", role: "Borrowed byte slice chunker rejecting chunk_size == 0" },
    BaseOperatorSpec { category: "parse_gate", name: "reassemble_chunks", signature: "(chunks: &[Option<T>]) -> Result<Vec<u8>, &'static str>", role: "Fail-closed byte chunk reassembler rejecting missing slots" },
    BaseOperatorSpec { category: "parse_gate", name: "ImageMimeRule", signature: "struct ImageMimeRule { ext: &'static str, mime: &'static str }", role: "Extension-to-MIME mapping row for common raster image formats" },
    BaseOperatorSpec { category: "parse_gate", name: "image_mime_for_ext", signature: "(raw: &str) -> Option<&'static str>", role: "Normalize extension and resolve common image MIME type via table_engine" },
    BaseOperatorSpec { category: "parse_gate", name: "render_template", signature: "(template: &str, placeholders: &[(&str, &str)]) -> Result<String, &'static str>", role: "Single-pass {name} template placeholder renderer preserving braces in values" },
    // fsm (4)
    BaseOperatorSpec { category: "fsm", name: "enabled_ops", signature: "(rows: &[EnabledOpRow<S, O>], state: &S) -> Vec<EnabledOp<O>>", role: "Project enabled operations and disabled reasons for current FSM state" },
    BaseOperatorSpec { category: "fsm", name: "transition_reduce", signature: "(rows: &[TransitionRow<S, E, A>], from: S, on: E) -> Result<TransitionOut<S, E, A>, &'static str>", role: "Fail-closed deterministic FSM transition reduction" },
    BaseOperatorSpec { category: "fsm", name: "ontology_transition_eval", signature: "(table: &Transitions<'_, S, Op, Ctx>, state: S, op: Op, ctx: &Ctx, deny_reason: F) -> Result<S, &'static str>", role: "Evaluate Ontology Transitions table mapping missing edges to deny_reason" },
    BaseOperatorSpec { category: "fsm", name: "ontology_enabled_ops", signature: "(table: &Transitions<'_, S, Op, Ctx>, state: S, all_ops: &[Op], ctx: &Ctx, deny_reason: F) -> Vec<EnabledOp<Op>>", role: "Project Ontology Transitions table into EnabledOp list" },
    // range (5)
    BaseOperatorSpec { category: "range", name: "assemble_contiguous", signature: "(chunks: &[RangeU32], expected: RangeU32) -> Result<RangeU32, &'static str>", role: "Verify chunk ranges exactly cover expected half-open range" },
    BaseOperatorSpec { category: "range", name: "first_gap", signature: "(covered: &[RangeU32], window: RangeU32) -> Option<RangeU32>", role: "Return first uncovered half-open gap in window" },
    BaseOperatorSpec { category: "range", name: "revision_expired", signature: "(applied_revision: u64, incoming_revision: u64) -> bool", role: "Stale or duplicate frame revision detector" },
    BaseOperatorSpec { category: "range", name: "merge_ranges", signature: "(ranges: &[RangeU32]) -> Vec<RangeU32>", role: "Normalize, sort, and merge overlapping or adjacent ranges" },
    BaseOperatorSpec { category: "range", name: "clip_ranges", signature: "(ranges: &[RangeU32], window: RangeU32) -> Vec<RangeU32>", role: "Clip ranges to half-open window dropping empty intersections" },
    // identity (6)
    BaseOperatorSpec { category: "identity", name: "canonical_key", signature: "(input: &str, aliases: &[AliasRow]) -> Result<String, &'static str>", role: "Trim/case-fold canonical identity key with alias table" },
    BaseOperatorSpec { category: "identity", name: "key_eq", signature: "(left: &str, right: &str) -> bool", role: "Trimmed case-insensitive identity equality" },
    BaseOperatorSpec { category: "identity", name: "find_key_index", signature: "(items: &[&str], wanted: &str) -> Option<usize>", role: "First case-insensitive identity key index" },
    BaseOperatorSpec { category: "identity", name: "validate_non_empty_trimmed", signature: "(raw: &'a str, err: &'static str) -> Result<&'a str, &'static str>", role: "Fail-closed trim and non-empty identifier gate" },
    BaseOperatorSpec { category: "identity", name: "check_external_suffix_boundary", signature: "(actor: &str, forbidden_suffix: &str, is_external: bool, err: &'static str) -> Result<(), &'static str>", role: "Reject external actors carrying a forbidden suffix" },
    BaseOperatorSpec { category: "identity", name: "split_scoped_key", signature: "(raw: &'a str, sep: char) -> Result<(&'a str, &'a str), &'static str>", role: "Split trimmed <scope><sep><name> rejecting missing separator or empty parts" },
    // budget (2)
    BaseOperatorSpec { category: "budget", name: "fit_pixel_budget", signature: "(width: u32, height: u32, max_pixels: u64, max_dimension: u32) -> (u32, u32)", role: "Aspect-preserving dimension scaling under pixel and dimension budgets" },
    BaseOperatorSpec { category: "budget", name: "select_tier", signature: "(rows: &[TierRow<T>], metric: u64) -> Result<T, &'static str>", role: "Fail-closed unique inclusive metric tier lookup" },
    // graph (2)
    BaseOperatorSpec { category: "graph", name: "topo_order_cycle_safe", signature: "(nodes: &[Id], edges: &[(Id, Id)]) -> TopoOrder<Id>", role: "Cycle-safe deterministic Kahn topological ordering" },
    BaseOperatorSpec { category: "graph", name: "longest_weighted_path", signature: "(nodes: &[(Id, u64)], edges: &[(Id, Id)]) -> WeightedPathResult<Id>", role: "Deterministic longest weighted path DP with cycle safety" },
    // sealed (9)
    BaseOperatorSpec { category: "sealed", name: "ObjectStateSpec", signature: "trait ObjectStateSpec: Copy + PartialEq + Eq + 'static { const INITIAL: Self; }", role: "Static initial-state specification for SealedState" },
    BaseOperatorSpec { category: "sealed", name: "SealedState", signature: "struct SealedState<S: ObjectStateSpec>", role: "Linear move-only state container advanced only via FSM table reduction" },
    BaseOperatorSpec { category: "sealed", name: "FsmTransitionPolicy", signature: "trait FsmTransitionPolicy<S, E, A> { fn transitions(&self) -> &'static [TransitionRow<S, E, A>]; }", role: "Cold policy trait supplying static FSM transition rows" },
    BaseOperatorSpec { category: "sealed", name: "sealed_fsm_transition", signature: "(cold: &C, state: SealedState<S>, event: E) -> Result<(SealedState<S>, A), String>", role: "Advance a linear SealedState via FsmTransitionPolicy" },
    BaseOperatorSpec { category: "sealed", name: "FlagPlaPolicy", signature: "trait FlagPlaPolicy<const N: usize> { type Decision: Copy + 'static; fn pla_rows(&self) -> &'static [FlagRow<Self::Decision, N>]; }", role: "Cold policy trait supplying static FlagRow PLA rules" },
    BaseOperatorSpec { category: "sealed", name: "decide_flag_pla", signature: "(cold: &C, input: Tagged<[bool; N], P>) -> Result<Tagged<C::Decision, P>, String>", role: "Evaluate boolean fact vector against FlagPlaPolicy via flag_lut" },
    BaseOperatorSpec { category: "sealed", name: "IdTag", signature: "trait IdTag { const ERR_CODE: &'static str; }", role: "Error-code marker trait for validated SealedId" },
    BaseOperatorSpec { category: "sealed", name: "SealedId", signature: "struct SealedId<Tag>", role: "Validated identifier rejecting empty, whitespace, path separators, '.', '..', and NUL" },
    BaseOperatorSpec { category: "sealed", name: "CapabilityToken", signature: "struct CapabilityToken<Tag, Payload>", role: "Linear #[must_use] move-only authorization capability token" },
    // compat (8)
    BaseOperatorSpec { category: "compat", name: "SemVer", signature: "struct SemVer { major: u32, minor: u32, patch: u32 }", role: "Comparable (major, minor, patch) semantic version value" },
    BaseOperatorSpec { category: "compat", name: "parse_semver_strict", signature: "(raw: &str) -> Result<SemVer, &'static str>", role: "Strict SemVer parser reusing parse_semver_core with u32 overflow checks" },
    BaseOperatorSpec { category: "compat", name: "encode_capability_mask", signature: "(caps: &[String], catalog: &[&str]) -> u64", role: "Encode capability names into a u64 bitmask by catalog index" },
    BaseOperatorSpec { category: "compat", name: "missing_capabilities_mask", signature: "(required_mask: u64, provided_mask: u64) -> u64", role: "Bitmask of required capabilities missing from provided mask" },
    BaseOperatorSpec { category: "compat", name: "CompatPolicy", signature: "struct CompatPolicy { protocol_major: u32, min_protocol_minor: u32, max_protocol_minor: u32, min_kernel: SemVer, max_kernel: SemVer, required_capabilities: u64 }", role: "Cold compatibility bounds and required capability policy" },
    BaseOperatorSpec { category: "compat", name: "CompatRequest", signature: "struct CompatRequest { protocol_major: u32, protocol_minor: u32, kernel: SemVer, provided_capabilities: u64 }", role: "Incoming peer version and capability negotiation facts" },
    BaseOperatorSpec { category: "compat", name: "CompatVerdict", signature: "enum CompatVerdict { Compatible, ProtocolMajorMismatch, ProtocolMinorUnsupported, KernelOutOfRange, MissingCapabilities }", role: "Deterministic compatibility negotiation verdict" },
    BaseOperatorSpec { category: "compat", name: "negotiate_compat", signature: "(policy: &CompatPolicy, req: &CompatRequest) -> Result<CompatVerdict, &'static str>", role: "Fail-closed protocol/kernel/capability compatibility PLA negotiation" },
];
