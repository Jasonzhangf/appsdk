# cmp · 采样比较器与 Option 检测门

将采样数值或 `Option` 转换为 1-bit 布尔信号，供 `logic::*` 与 `lut::*` 消费。无 IO、无堆分配、无错误返回；`elapsed_ge`、`is_some`、`is_none` 为 `const fn`。

导入路径：

```rust
use pipeline_runtime::cmp::{
    approx_eq_f64, elapsed_ge, eq, ge, gt, in_range_half_open, in_range_incl, is_newer_epoch,
    is_none, is_some, le, lt, ne,
};
```

分类样本：

```rust
use pipeline_runtime::{cmp, logic};

let active = logic::and(
    cmp::in_range_incl(status_code, 200, 299),
    cmp::elapsed_ge(now_ms, last_ms, 500),
);
```

## eq

```rust
pub fn eq<T: PartialEq>(a: T, b: T) -> bool
```

相等比较器，返回 `a == b`。浮点数 `NaN == NaN` 为 `false`。

```rust
assert!(cmp::eq(3u32, 3u32));
assert!(!cmp::eq(3u32, 4u32));
```

## ne

```rust
pub fn ne<T: PartialEq>(a: T, b: T) -> bool
```

不等比较器，返回 `a != b`。

```rust
assert!(cmp::ne(3u32, 4u32));
assert!(!cmp::ne(3u32, 3u32));
```

## lt

```rust
pub fn lt<T: PartialOrd>(a: T, b: T) -> bool
```

小于比较器，返回 `a < b`。

```rust
assert!(cmp::lt(2, 5));
assert!(!cmp::lt(5, 5));
```

## le

```rust
pub fn le<T: PartialOrd>(a: T, b: T) -> bool
```

小于等于比较器，返回 `a <= b`。

```rust
assert!(cmp::le(5, 5));
assert!(!cmp::le(6, 5));
```

## gt

```rust
pub fn gt<T: PartialOrd>(a: T, b: T) -> bool
```

大于比较器，返回 `a > b`。

```rust
assert!(cmp::gt(6, 5));
assert!(!cmp::gt(5, 5));
```

## ge

```rust
pub fn ge<T: PartialOrd>(a: T, b: T) -> bool
```

大于等于比较器，返回 `a >= b`。

```rust
assert!(cmp::ge(5, 5));
assert!(!cmp::ge(4, 5));
```

## in_range_incl

```rust
pub fn in_range_incl<T: PartialOrd>(v: T, lo: T, hi: T) -> bool
```

闭区间检测，返回 `v >= lo && v <= hi`（两端均包含）。若 `lo > hi` 恒返回 `false`。

```rust
assert!(cmp::in_range_incl(10, 10, 20));
assert!(cmp::in_range_incl(20, 10, 20));
assert!(!cmp::in_range_incl(21, 10, 20));
```

## in_range_half_open

```rust
pub fn in_range_half_open<T: PartialOrd>(v: T, lo: T, hi: T) -> bool
```

左闭右开区间检测，返回 `v >= lo && v < hi`（包含 `lo`，不包含 `hi`）。

```rust
assert!(cmp::in_range_half_open(10, 10, 20));
assert!(!cmp::in_range_half_open(20, 10, 20));
```

## elapsed_ge

```rust
pub const fn elapsed_ge(now: u64, since: u64, threshold: u64) -> bool
```

单调时钟耗时阈值检测，返回 `now.saturating_sub(since) >= threshold`。时钟回退（`now < since`）时差值饱和为 `0`，避免下溢 panic。

```rust
assert!(cmp::elapsed_ge(1500, 1000, 500));
assert!(!cmp::elapsed_ge(900, 1000, 1));
```

## is_some

```rust
pub const fn is_some<T>(opt: &Option<T>) -> bool
```

`Option` 存在性检测，借用 `&Option<T>` 不移动所有权，返回 `opt.is_some()`。

```rust
assert!(cmp::is_some(&Some("ok")));
assert!(!cmp::is_some(&None::<&str>));
```

## is_none

```rust
pub const fn is_none<T>(opt: &Option<T>) -> bool
```

`Option` 缺失性检测，借用 `&Option<T>` 不移动所有权，返回 `opt.is_none()`。

```rust
assert!(cmp::is_none(&None::<&str>));
assert!(!cmp::is_none(&Some("ok")));
```

## approx_eq_f64

```rust
pub fn approx_eq_f64(a: f64, b: f64, eps: f64) -> bool
```

有限安全浮点数近似相等比较器。仅当 `a`、`b`、`eps` 均为有限值且 `eps >= 0.0`、`(a - b).abs() <= eps` 时返回 `true`；任意 `NaN`/`±Inf` 或负容差均返回 `false`。

```rust
assert!(cmp::approx_eq_f64(0.1 + 0.2, 0.3, 1e-9));
assert!(!cmp::approx_eq_f64(f64::NAN, 0.0, 1.0));
```

## is_newer_epoch

```rust
pub const fn is_newer_epoch(prev_epoch: u64, incoming_epoch: u64) -> bool
```

严格单调世代号比较器：返回 `incoming_epoch > prev_epoch`，用于拦截乱序/过期回执与重放事件。

```rust
assert!(cmp::is_newer_epoch(4, 5));
assert!(!cmp::is_newer_epoch(5, 5));
```
