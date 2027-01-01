// @chip:circuit-pure
//! Pixel-budget scaling and ordered metric tier selection.

use super::mux::mux2;

/// One metric tier row: inclusive bounds and opaque tier payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TierRow<T: Copy> {
    pub min_metric: u64,
    pub max_metric: Option<u64>,
    pub tier: T,
}

fn shrink_to_pixel_cap(long: u32, short: u32, max_pixels: u64) -> (u32, u32) {
    let capped_long = (max_pixels / u64::from(short.max(1)))
        .max(1)
        .min(u64::from(long)) as u32;
    let still_over = u64::from(capped_long) * u64::from(short) > max_pixels;
    let capped_short = (max_pixels / u64::from(capped_long.max(1)))
        .max(1)
        .min(u64::from(short)) as u32;
    (capped_long, mux2(still_over, capped_short, short))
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
    let max_side = width.max(height).max(1);
    let dim_scale = mux2(
        max_dimension > 0,
        f64::from(max_dimension) / f64::from(max_side),
        1.0,
    );
    let pixels = u64::from(width) * u64::from(height);
    let over_pixels = max_pixels > 0 && pixels > max_pixels;
    let px_scale = mux2(
        over_pixels,
        (max_pixels as f64 / pixels.max(1) as f64).sqrt(),
        1.0,
    );
    let scale = 1.0_f64.min(dim_scale).min(px_scale);
    let cap = mux2(max_dimension > 0, max_dimension, u32::MAX);
    let w0 = ((f64::from(width) * scale).floor() as u32)
        .max(1)
        .min(width)
        .min(cap);
    let h0 = ((f64::from(height) * scale).floor() as u32)
        .max(1)
        .min(height)
        .min(cap);
    let (w_wide, h_wide) = shrink_to_pixel_cap(w0, h0, max_pixels);
    let (h_tall, w_tall) = shrink_to_pixel_cap(h0, w0, max_pixels);
    let capped = mux2(w0 >= h0, (w_wide, h_wide), (w_tall, h_tall));
    let needs_cap = max_pixels > 0 && u64::from(w0) * u64::from(h0) > max_pixels;
    let scaled = mux2(needs_cap, capped, (w0, h0));
    let noop = width == 0 || height == 0 || (scale >= 1.0 && !over_pixels);
    mux2(noop, (width, height), scaled)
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
