//! Zero-IO, zero-heap, domain-agnostic L0 base operator library.
//!
//! Provides standard combinational logic gates (`logic`), multiplexers (`mux`),
//! comparators (`cmp`), arithmetic / register primitives (`arith`), and PLA
//! truth-table lookup (`lut`) backed by the single shared `appsdk-table-engine`.
//!
//! Every policy circuit across AppSDK consumers should compose these base
//! operators with `@table:decisions` / `@table:transitions` tables rather than
//! authoring ad-hoc `if` / `match` branching logic.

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
    pub fn mux_opt<T: Copy>(opt: Option<T>, fallback: T) -> T {
        opt.unwrap_or(fallback)
    }

    #[inline(always)]
    pub fn gate_opt<T: Copy>(enable: bool, value: T) -> Option<T> {
        enable.then_some(value)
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
}

/// Pure arithmetic, register latch, EMA, counter, and ladder primitives.
pub mod arith {
    use super::mux::mux2;

    #[inline(always)]
    pub fn clamp_u32(v: u32, lo: u32, hi: u32) -> u32 {
        v.clamp(lo, hi)
    }

    #[inline(always)]
    pub fn clamp_u64(v: u64, lo: u64, hi: u64) -> u64 {
        v.clamp(lo, hi)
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

    /// Compute `((v * num) / den + add).clamp(lo, hi)` using widening integer math.
    #[inline(always)]
    pub fn scale_ratio_u32(v: u32, num: u64, den: u64, add: u64, lo: u32, hi: u32) -> u32 {
        let safe_den = den.max(1);
        let scaled = (v as u64).saturating_mul(num) / safe_den;
        let shifted = scaled.saturating_add(add);
        let capped = shifted.min(hi as u64) as u32;
        capped.max(lo)
    }

    /// Exponential moving average: `((prev * prev_weight) + sample) / total_weight`.
    #[inline(always)]
    pub fn ema_u64(prev: Option<u64>, sample: u64, prev_weight: u64, total_weight: u64) -> u64 {
        let safe_total = total_weight.max(1);
        prev.map_or(sample, |ema| {
            ema.saturating_mul(prev_weight).saturating_add(sample) / safe_total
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
}
