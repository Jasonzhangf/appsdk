# geometry · 整数几何、归一化坐标映射、网格分格与偶数对齐

用于远程窗口触控坐标映射、窗口边界约束、均匀网格布局、等比居中适配和视频/画布偶数像素对齐。全部零浮点、零 IO、零堆分配、饱和运算无溢出。

导入路径：

```rust
use pipeline_runtime::geometry::{
    align_even_u32, aspect_fit_rect, clamp_rect_inside, grid_pack_cells, norm_to_rect_px,
    GridCell, RectI32,
};
```

完整类型定义：

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RectI32 {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridCell {
    pub col: u32,
    pub row: u32,
    pub rect: RectI32,
}
```

分类样本：

```rust
use pipeline_runtime::geometry::{align_even_u32, aspect_fit_rect, norm_to_rect_px, RectI32};

let bounds = RectI32 { x: 100, y: 50, w: 800, h: 600 };
assert_eq!(norm_to_rect_px(0, 10_000, bounds), (100, 649));
assert_eq!(aspect_fit_rect(1920, 1080, RectI32 { x: 0, y: 0, w: 800, h: 600 }), RectI32 { x: 0, y: 75, w: 800, h: 450 });
assert_eq!(align_even_u32(1081, 2), 1080);
```

## norm_to_rect_px

```rust
pub fn norm_to_rect_px(norm_x_bp: u32, norm_y_bp: u32, rect: RectI32) -> (i32, i32)
```

将万分比归一化坐标 `[0..=10_000]`（basis points，超出 `10_000` 自动钳位）映射为 `rect` 内的像素坐标。偏移使用 `rect.w.saturating_sub(1)` 与 `rect.h.saturating_sub(1)`，因此 `10_000` 精确落在最右下像素 `(x + w - 1, y + h - 1)`；坐标加法在 `i64` 中计算并饱和到 `i32` 范围，避免超大矩形转换回绕。

```rust
let bounds = RectI32 { x: 100, y: 50, w: 800, h: 600 };
assert_eq!(geometry::norm_to_rect_px(0, 10_000, bounds), (100, 649));
assert_eq!(geometry::norm_to_rect_px(5_000, 5_000, bounds), (499, 349));
```

## clamp_rect_inside

```rust
pub fn clamp_rect_inside(inner: RectI32, bounds: RectI32) -> RectI32
```

将 `inner` 的尺寸和原点完全约束在 `bounds` 内：先将 `w/h` 分别钳位至 `bounds.w/bounds.h`，再把 `x/y` 钳位至 `[bounds.x, bounds.x + bounds.w - w]` 与 `[bounds.y, bounds.y + bounds.h - h]`；上限在 `i64` 中计算，避免超大宽度转 `i32` 时回绕。

```rust
let bounds = RectI32 { x: 100, y: 50, w: 800, h: 600 };
assert_eq!(
    geometry::clamp_rect_inside(RectI32 { x: 900, y: 10, w: 200, h: 700 }, bounds),
    RectI32 { x: 700, y: 50, w: 200, h: 600 },
);
```

## grid_pack_cells

```rust
pub fn grid_pack_cells(
    index: u32,
    cols: u32,
    cell_w: u32,
    cell_h: u32,
    origin_x: i32,
    origin_y: i32,
) -> GridCell
```

按行优先（row-major）将第 `index` 项排入每行 `cols` 列的均匀网格（`cols == 0` 安全视为 `1`）。返回 `{ col, row, rect: { x: origin_x + col * cell_w, y: origin_y + row * cell_h, w: cell_w, h: cell_h } }`；偏移以 `u64` 计算并对最终 `i32` 坐标饱和，避免极大网格坐标回绕。

```rust
let cell = geometry::grid_pack_cells(5, 3, 320, 180, 10, 20);
assert_eq!((cell.col, cell.row, cell.rect.x, cell.rect.y), (2, 1, 650, 200));
```

## aspect_fit_rect

```rust
pub fn aspect_fit_rect(src_w: u32, src_h: u32, bounds: RectI32) -> RectI32
```

保持宽高比将 `(src_w, src_h)` 居中适配进 `bounds`。任一维度为 `0` 时返回 `{ x: bounds.x, y: bounds.y, w: 0, h: 0 }`；否则缩放后每边至少为 `1`（不超过 `bounds` 对应边），并按整除居中计算 `x`/`y`；居中坐标加法饱和到 `i32` 范围。

```rust
assert_eq!(
    geometry::aspect_fit_rect(1920, 1080, RectI32 { x: 0, y: 0, w: 800, h: 600 }),
    RectI32 { x: 0, y: 75, w: 800, h: 450 },
);
```

## align_even_u32

```rust
pub const fn align_even_u32(v: u32, min_even: u32) -> u32
```

向下偶数对齐（供视频编码器或画布尺寸约束使用）。先将下限 `floor = min_even & !1`（奇数下限同样向下取偶），若 `v < floor` 则取 `floor`，最终返回 `floored & !1`。

```rust
assert_eq!(geometry::align_even_u32(1081, 2), 1080);
assert_eq!(geometry::align_even_u32(1, 3), 2);
```
