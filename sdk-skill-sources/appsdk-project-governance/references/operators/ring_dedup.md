# ring_dedup · 环形去重、高低水位滞回与游标推进

用于剪贴板/事件回环去重、背压流控施密特滞回门控和固定容量环形缓冲区索引推进。全部零 IO、零堆分配、无错误返回。

导入路径：

```rust
use pipeline_runtime::ring_dedup::{
    idempotent_seen_check, ring_slot_next, watermark_hysteresis_gate,
};
```

分类样本：

```rust
use pipeline_runtime::ring_dedup::{
    idempotent_seen_check, ring_slot_next, watermark_hysteresis_gate,
};

let ring = [Some(10u32), None, Some(25u32)];
assert!(idempotent_seen_check(&ring, &25));
assert!(watermark_hysteresis_gate(false, 80, 30, 80));
assert_eq!(ring_slot_next(2, 3), 0);
```

## idempotent_seen_check

```rust
pub fn idempotent_seen_check<T: PartialEq>(ring: &[Option<T>], candidate: &T) -> bool
```

检查固定容量环形切片 `ring` 中是否已存在等于 `candidate` 的 `Some` 槽位。空切片或全 `None` 返回 `false`。

```rust
assert!(ring_dedup::idempotent_seen_check(&[Some(1u32), None, Some(2)], &2));
assert!(!ring_dedup::idempotent_seen_check(&[Some(1u32), None], &9));
```

## watermark_hysteresis_gate

```rust
pub const fn watermark_hysteresis_gate(
    currently_high: bool,
    level: u64,
    low_watermark: u64,
    high_watermark: u64,
) -> bool
```

高低水位施密特触发器（防止水位在单阈值附近抖动）。规则顺序：`level >= high_watermark` 时升为 `true`（高水位优先）；否则若 `level <= low_watermark` 时降为 `false`；处于两者之间时保持原状态 `currently_high`。

```rust
assert!(ring_dedup::watermark_hysteresis_gate(false, 80, 30, 80));
assert!(ring_dedup::watermark_hysteresis_gate(true, 50, 30, 80));
assert!(!ring_dedup::watermark_hysteresis_gate(true, 30, 30, 80));
assert!(!ring_dedup::watermark_hysteresis_gate(false, 50, 30, 80));
```

## ring_slot_next

```rust
pub const fn ring_slot_next(cursor: usize, capacity: usize) -> usize
```

环形游标取模推进：返回 `(cursor + 1) % capacity`；`capacity == 0` 时安全返回 `0`（避免除零 panic）。

```rust
assert_eq!(ring_dedup::ring_slot_next(2, 3), 0);
assert_eq!(ring_dedup::ring_slot_next(0, 0), 0);
```
