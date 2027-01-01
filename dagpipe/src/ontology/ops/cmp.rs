// @chip:circuit-pure
//! Pure comparators returning 1-bit boolean wires.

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
