// @chip:circuit-pure
//! Integer geometry primitives for normalized pointer mapping, clamping, grid packing, and aspect fit.

use super::mux::mux2;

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
    let empty = src_w == 0 || src_h == 0 || bounds.w == 0 || bounds.h == 0;
    let safe_sw = u64::from(src_w.max(1));
    let safe_sh = u64::from(src_h.max(1));
    let bw = u64::from(bounds.w.max(1));
    let bh = u64::from(bounds.h.max(1));
    let lhs = u64::from(src_w).saturating_mul(u64::from(bounds.h));
    let rhs = u64::from(src_h).saturating_mul(u64::from(bounds.w));
    let wide_h = (bw.saturating_mul(safe_sh) / safe_sw).clamp(1, bh) as u32;
    let tall_w = (bh.saturating_mul(safe_sw) / safe_sh).clamp(1, bw) as u32;
    let (fit_w, fit_h) = mux2(lhs >= rhs, (bounds.w, wide_h), (tall_w, bounds.h));
    let x_offset = u64::from(bounds.w.saturating_sub(fit_w) / 2);
    let y_offset = u64::from(bounds.h.saturating_sub(fit_h) / 2);
    let fitted = RectI32 {
        x: origin_plus_offset(bounds.x, x_offset),
        y: origin_plus_offset(bounds.y, y_offset),
        w: fit_w,
        h: fit_h,
    };
    let zero = RectI32 {
        x: bounds.x,
        y: bounds.y,
        w: 0,
        h: 0,
    };
    mux2(empty, zero, fitted)
}

/// Align `v` down to an even unsigned dimension, clamped at `min_even & !1`.
#[inline(always)]
pub const fn align_even_u32(v: u32, min_even: u32) -> u32 {
    let floor = min_even & !1;
    let floored = [v, floor][(v < floor) as usize];
    floored & !1
}
