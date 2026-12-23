# range · 半开区间装配、缺口规划与帧修订过期判断

用于终端 buffer 帧分片完整性验证、可见范围缺口修复规划和旧/重复帧修订拒绝。统一使用半开区间 `[start, end)`，零 IO，输出确定。

导入路径与值对象定义：

```rust
use pipeline_runtime::range::{
    assemble_contiguous, clip_ranges, first_gap, merge_ranges, revision_expired, RangeU32,
};

pub struct RangeU32 { pub start: u32, pub end: u32 }
```

半开区间值对象由 `RangeU32::new(start, end)` 构造；`is_valid()` 仅当 `start < end` 时为真。

```rust
let r = range::RangeU32::new(2, 5);
assert_eq!((r.start, r.end), (2, 5));
assert!(r.is_valid());
assert!(!range::RangeU32::new(5, 5).is_valid());
```

## assemble_contiguous

```rust
pub fn assemble_contiguous(chunks: &[RangeU32], expected: RangeU32) -> Result<RangeU32, &'static str>
```

验证 `chunks` 中的有效分片是否全部位于 `expected` 内且无缺口覆盖 `expected`（允许重叠分片，越界分片不参与覆盖判断）。期望区间非法返回 `Err("RANGE_INVALID")`；无法连续推进返回 `Err("RANGE_GAP")`；完整覆盖返回 `Ok(expected)`。

```rust
let chunks = [range::RangeU32::new(0, 2), range::RangeU32::new(2, 5)];
assert_eq!(range::assemble_contiguous(&chunks, range::RangeU32::new(0, 5)), Ok(range::RangeU32::new(0, 5)));
let gap = [range::RangeU32::new(0, 2), range::RangeU32::new(3, 5)];
assert_eq!(range::assemble_contiguous(&gap, range::RangeU32::new(0, 5)), Err("RANGE_GAP"));
```

## first_gap

```rust
pub fn first_gap(covered: &[RangeU32], window: RangeU32) -> Option<RangeU32>
```

将覆盖区间裁剪到 `window` 后按起点排序，返回第一个未覆盖的半开缺口；完整覆盖或非法窗口返回 `None`。用于 gap repair 选择最小待补区间。

```rust
let covered = [range::RangeU32::new(0, 2), range::RangeU32::new(4, 6)];
assert_eq!(range::first_gap(&covered, range::RangeU32::new(0, 6)), Some(range::RangeU32::new(2, 4)));
assert_eq!(range::first_gap(&[range::RangeU32::new(0, 6)], range::RangeU32::new(0, 6)), None);
```

## revision_expired

```rust
pub const fn revision_expired(applied_revision: u64, incoming_revision: u64) -> bool
```

判断 incoming 修订是否已过期或重复：`incoming_revision <= applied_revision` 返回 `true`；只有严格更大的修订才允许推进已发布真相。

```rust
assert!(range::revision_expired(3, 3));
assert!(range::revision_expired(4, 3));
assert!(!range::revision_expired(3, 4));
```

## merge_ranges

```rust
pub fn merge_ranges(ranges: &[RangeU32]) -> Vec<RangeU32>
```

丢弃非法/空区间（`start >= end`），按 `(start, end)` 排序后合并所有重叠及相邻（`next.start <= cur.end`）区间，返回最小规范化不相交集合。

```rust
let merged = range::merge_ranges(&[range::RangeU32::new(6, 9), range::RangeU32::new(0, 3), range::RangeU32::new(3, 5)]);
assert_eq!(merged, vec![range::RangeU32::new(0, 5), range::RangeU32::new(6, 9)]);
```

## clip_ranges

```rust
pub fn clip_ranges(ranges: &[RangeU32], window: RangeU32) -> Vec<RangeU32>
```

将有效区间裁剪到半开窗口 `window` 内并丢弃空交集，保留输入顺序。`window` 非法（`start >= end`）时返回空 `Vec`。

```rust
let clipped = range::clip_ranges(&[range::RangeU32::new(0, 4), range::RangeU32::new(8, 12)], range::RangeU32::new(3, 10));
assert_eq!(clipped, vec![range::RangeU32::new(3, 4), range::RangeU32::new(8, 10)]);
```
