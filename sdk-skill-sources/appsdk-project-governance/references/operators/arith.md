# arith · 整数与有限安全 f64 算术、锁存器与阶梯步进

覆盖无溢出整数缩放、滑动平均（EMA/EWMA）、连击计数器、时间戳/最小值锁存器、升序阶梯表步进，以及面向 JSON/WASM 边界的有限安全 `f64` 原语（自动屏蔽 `NaN`/`Inf`，含计数器差值策略、限窗速率、正分母比率与计数均值）。全部无 IO、无堆分配、无错误返回。

导入路径：

```rust
use pipeline_runtime::arith::{
    clamp_f64, clamp_u32, clamp_u64, counter_delta_f64, ema_f64, ema_u64, finite_or,
    ladder_step_down, ladder_step_down_f64, ladder_step_up, latch_u64, max_u32, max_u64,
    mean_scaled_f64, min_latch_f64, min_latch_u32, min_u32, min_u64, positive_finite,
    rate_per_sec_f64, ratio_f64, round_decimals_f64, safe_bps_u64, safe_percent_u64,
    safe_ratio_u64, scale_ratio_u32, streak_step, CounterDeltaMode, RoundMode,
};
```

分类样本：

```rust
use pipeline_runtime::arith::{ema_f64, ladder_step_down, scale_ratio_u32, streak_step};

let target_kbps = scale_ratio_u32(1000, 80, 100, 50, 200, 4000); // 850
let rtt_ema = ema_f64(Some(40.0), 60.0, 0.25);                  // 45.0
let streak = streak_step(2, true, false);                       // 3
let lower = ladder_step_down(&[300, 600, 1200, 2400], 1200, 1, 300); // 600
```

## clamp_u32

```rust
pub fn clamp_u32(v: u32, lo: u32, hi: u32) -> u32
```

将 `v` 钳位至 `[lo, hi.max(lo)]`；当 `lo > hi` 时反转边界收敛到 `lo`，不会 panic。

```rust
assert_eq!(arith::clamp_u32(150, 10, 100), 100);
assert_eq!(arith::clamp_u32(5, 10, 3), 10);
```

## clamp_u64

```rust
pub fn clamp_u64(v: u64, lo: u64, hi: u64) -> u64
```

将 `v` 钳位至 `[lo, hi.max(lo)]`；当 `lo > hi` 时反转边界收敛到 `lo`，不会 panic。

```rust
assert_eq!(arith::clamp_u64(5, 10, 100), 10);
assert_eq!(arith::clamp_u64(5, 10, 3), 10);
```

## min_u32

```rust
pub fn min_u32(a: u32, b: u32) -> u32
```

返回两个 `u32` 中的较小值。

```rust
assert_eq!(arith::min_u32(12, 7), 7);
```

## max_u32

```rust
pub fn max_u32(a: u32, b: u32) -> u32
```

返回两个 `u32` 中的较大值。

```rust
assert_eq!(arith::max_u32(12, 7), 12);
```

## min_u64

```rust
pub fn min_u64(a: u64, b: u64) -> u64
```

返回两个 `u64` 中的较小值。

```rust
assert_eq!(arith::min_u64(100, 200), 100);
```

## max_u64

```rust
pub fn max_u64(a: u64, b: u64) -> u64
```

返回两个 `u64` 中的较大值。

```rust
assert_eq!(arith::max_u64(100, 200), 200);
```

## scale_ratio_u32

```rust
pub fn scale_ratio_u32(v: u32, num: u64, den: u64, add: u64, lo: u32, hi: u32) -> u32
```

扩宽整数比例缩放与钳位：使用 `u128` 计算 `((v * num) / den.max(1) + add)`，再先取 `min(hi)` 后取 `max(lo)`。`den == 0` 时按 `1` 安全处理；除法前不会因中间乘法饱和丢失精度，结果超出 `hi` 时饱和至 `hi`。

```rust
assert_eq!(arith::scale_ratio_u32(1000, 3, 4, 50, 100, 900), 800);
assert_eq!(arith::scale_ratio_u32(1000, 2, 0, 0, 100, 900), 900);
```

## ema_u64

```rust
pub fn ema_u64(prev: Option<u64>, sample: u64, prev_weight: u64, total_weight: u64) -> u64
```

整数指数移动平均：若 `prev == None` 直接返回 `sample`；若为 `Some(ema)` 则使用 `u128` 计算 `(ema * prev_weight + sample) / total_weight.max(1)`（分子加法溢出时饱和），仅在最终商超过 `u64::MAX` 时饱和。注意 `sample` 隐式权重固定为 `1`（无偏平滑请传 `total_weight = prev_weight + 1`）；`total_weight == 0` 时按 `1` 安全处理。

```rust
assert_eq!(arith::ema_u64(None, 100, 3, 4), 100);
assert_eq!(arith::ema_u64(Some(100), 200, 3, 4), 125);
```

## streak_step

```rust
pub fn streak_step(current: u8, inc: bool, reset: bool) -> u8
```

同步连击计数寄存器步进。`inc == true` 时饱和加 1（上限 `255`）；`reset == true` 优先级高于 `inc`，强制清零返回 `0`。

```rust
assert_eq!(arith::streak_step(2, true, false), 3);
assert_eq!(arith::streak_step(2, true, true), 0);
assert_eq!(arith::streak_step(255, true, false), 255);
```

## latch_u64

```rust
pub fn latch_u64(prev: Option<u64>, now: u64, keep: bool) -> Option<u64>
```

可选时间戳锁存器：`keep == true` 时保持原值 `prev`（若 `prev == None` 则在上升沿锁存 `now`）；`keep == false` 时清零返回 `None`。

```rust
assert_eq!(arith::latch_u64(None, 1000, true), Some(1000));
assert_eq!(arith::latch_u64(Some(1000), 2000, true), Some(1000));
assert_eq!(arith::latch_u64(Some(1000), 2000, false), None);
```

## min_latch_u32

```rust
pub fn min_latch_u32(prev: Option<u32>, candidate: u32, update: bool) -> Option<u32>
```

最小值锁存器：`update == true` 时更新为 `Some(prev.min(candidate))`（`prev == None` 则取 `Some(candidate)`）；`update == false` 时原样保持 `prev`。

```rust
assert_eq!(arith::min_latch_u32(Some(50), 30, true), Some(30));
assert_eq!(arith::min_latch_u32(Some(50), 30, false), Some(50));
```

## ladder_step_up

```rust
pub fn ladder_step_up(ladder: &[u32], current: u32, ceiling: u32) -> u32
```

在升序排列的 `ladder` 阶梯表上向上步进一档：返回首个满足 `rung > current && rung <= ceiling` 的档位；不存在时返回 `current.min(ceiling)`。

```rust
assert_eq!(arith::ladder_step_up(&[300, 600, 1200], 600, 1200), 1200);
assert_eq!(arith::ladder_step_up(&[300, 600, 1200], 600, 1000), 600);
```

## ladder_step_down

```rust
pub fn ladder_step_down(ladder: &[u32], current: u32, steps: usize, floor: u32) -> u32
```

在升序排列的 `ladder` 阶梯表上向下最多步进 `steps` 档（每步取严格小于当前值且 `>= floor` 的最大档位），结果最终保证 `>= floor`。

```rust
assert_eq!(arith::ladder_step_down(&[300, 600, 1200, 2400], 2400, 2, 300), 600);
assert_eq!(arith::ladder_step_down(&[300, 600, 1200], 600, 5, 400), 600);
```

## finite_or

```rust
pub fn finite_or(val: Option<f64>, fallback: f64) -> f64
```

有限安全 `f64` 回落选择器：仅当 `val` 为 `Some(v)` 且 `v.is_finite()`（非 `NaN`、非 `±Inf`）时返回 `v`，否则返回 `fallback`。

```rust
assert_eq!(arith::finite_or(Some(f64::NAN), 1.5), 1.5);
assert_eq!(arith::finite_or(Some(3.0), 1.5), 3.0);
```

## positive_finite

```rust
pub fn positive_finite(val: Option<f64>) -> Option<f64>
```

严格正有限 `f64` 过滤器：仅当 `val` 为 `Some(v)`、`v.is_finite()` 且 `v > 0.0` 时返回 `Some(v)`，否则（`0.0`、负数、`NaN`、`Inf`）返回 `None`。

```rust
assert_eq!(arith::positive_finite(Some(0.0)), None);
assert_eq!(arith::positive_finite(Some(f64::INFINITY)), None);
assert_eq!(arith::positive_finite(Some(2.5)), Some(2.5));
```

## ema_f64

```rust
pub fn ema_f64(prev: Option<f64>, sample: f64, alpha: f64) -> f64
```

有限安全 `f64` 指数加权移动平均（EWMA）。规则：
- 若 `prev` 非有限则视同 `None`。
- 若 `sample` 非有限（`NaN`/`Inf`），忽略本次样本，返回安全的 `prev` 或 `0.0`。
- 若 `alpha` 非有限则按 `0.0` 处理，否则钳位至 `[0.0, 1.0]`。
- 无有效 `prev` 时返回 `sample`，否则返回 `prev * (1.0 - alpha) + sample * alpha`。

```rust
assert_eq!(arith::ema_f64(Some(10.0), 20.0, 0.25), 12.5);
assert_eq!(arith::ema_f64(Some(10.0), f64::NAN, 0.5), 10.0);
```

## min_latch_f64

```rust
pub fn min_latch_f64(prev: Option<f64>, sample: f64, update: bool) -> Option<f64>
```

有限安全 `f64` 最小值锁存器。先清洗非有限 `prev` 为 `None`；当 `update == false` 或 `sample` 非有限时直接返回清洗后的 `prev`；否则返回 `Some(prev.min(sample))`。

```rust
assert_eq!(arith::min_latch_f64(Some(5.0), f64::NAN, true), Some(5.0));
assert_eq!(arith::min_latch_f64(Some(5.0), 3.0, true), Some(3.0));
```

## ladder_step_down_f64

```rust
pub fn ladder_step_down_f64(ladder: &[f64], current: f64, steps: usize, floor: f64) -> f64
```

有限安全升序 `f64` 阶梯表向下步进 `steps` 档。`floor` 非有限时按 `0.0` 处理；`current` 非有限时按 `safe_floor` 处理；忽略表中非有限档位，最终结果保证 `>= safe_floor`。

```rust
assert_eq!(arith::ladder_step_down_f64(&[0.5, 0.75, 1.0], 1.0, 1, 0.5), 0.75);
```

## safe_ratio_u64

```rust
pub fn safe_ratio_u64(num: u64, den: u64, scale: u64) -> u64
```

除零安全扩宽整数比例计算：使用 `u128` 饱和乘法计算 `(num * scale) / den`。`den == 0` 时直接返回 `0`；商超出 `u64::MAX` 时饱和为 `u64::MAX`。

```rust
assert_eq!(arith::safe_ratio_u64(50, 0, 100), 0);
assert_eq!(arith::safe_ratio_u64(25, 200, 1_000), 125);
assert_eq!(arith::safe_ratio_u64(u64::MAX, 1, u64::MAX), u64::MAX);
```

## safe_percent_u64

```rust
pub fn safe_percent_u64(num: u64, den: u64) -> u64
```

除零安全整数百分比计算：等价于 `safe_ratio_u64(num, den, 100)` 并钳位至 `[0..=100]`。`den == 0` 时返回 `0`。

```rust
assert_eq!(arith::safe_percent_u64(3, 4), 75);
assert_eq!(arith::safe_percent_u64(10, 0), 0);
assert_eq!(arith::safe_percent_u64(500, 100), 100);
```

## safe_bps_u64

```rust
pub fn safe_bps_u64(num: u64, den: u64) -> u64
```

除零安全万分比（basis points）计算：等价于 `safe_ratio_u64(num, den, 10_000)` 并钳位至 `[0..=10_000]`。`den == 0` 时返回 `0`。

```rust
assert_eq!(arith::safe_bps_u64(1, 4), 2_500);
assert_eq!(arith::safe_bps_u64(10, 0), 0);
assert_eq!(arith::safe_bps_u64(999, 10), 10_000);
```

## CounterDeltaMode

```rust
pub enum CounterDeltaMode { Raw, ClampZero, DropNegative }
```

有限安全可选 `f64` 计数器差值的负差值策略：`Raw` 保留原始差值，`ClampZero` 将负差值钳位为 `0.0`，`DropNegative` 在差值为负时返回 `None`。

## counter_delta_f64

```rust
pub fn counter_delta_f64(current: Option<f64>, previous: Option<f64>, mode: CounterDeltaMode) -> Option<f64>
```

计算计数器差值 `current - previous`。任一输入缺失或非有限、或差值溢出为非有限时返回 `None`；随后按 `CounterDeltaMode` 处理负差值。

```rust
assert_eq!(arith::counter_delta_f64(Some(15.0), Some(10.0), CounterDeltaMode::Raw), Some(5.0));
assert_eq!(arith::counter_delta_f64(Some(8.0), Some(10.0), CounterDeltaMode::ClampZero), Some(0.0));
assert_eq!(arith::counter_delta_f64(Some(8.0), Some(10.0), CounterDeltaMode::DropNegative), None);
```

## rate_per_sec_f64

```rust
pub fn rate_per_sec_f64(delta: Option<f64>, elapsed_ms: f64, min_window_ms: f64, scale: f64) -> Option<f64>
```

计算每秒变化速率：`delta * 1000.0 * scale / max(elapsed_ms, min_window_ms)`。`delta` 必须有限；`elapsed_ms` 必须有限且 `> 0`；`min_window_ms` 必须有限且 `>= 0`；`scale` 必须有限，否则返回 `None`。`scale` 用于单位换算（例如字节转比特传 `8.0`）。

```rust
assert_eq!(arith::rate_per_sec_f64(Some(100.0), 500.0, 200.0, 8.0), Some(1600.0));
assert_eq!(arith::rate_per_sec_f64(Some(100.0), 100.0, 200.0, 8.0), Some(4000.0));
assert_eq!(arith::rate_per_sec_f64(Some(100.0), 0.0, 200.0, 8.0), None);
```

## ratio_f64

```rust
pub fn ratio_f64(numerator: Option<f64>, denominator: Option<f64>) -> Option<f64>
```

有限安全可选比率 `numerator / denominator`。仅当分子与分母都有限、分母严格大于 `0.0` 且结果有限时返回 `Some`，否则返回 `None`。

```rust
assert_eq!(arith::ratio_f64(Some(25.0), Some(100.0)), Some(0.25));
assert_eq!(arith::ratio_f64(Some(25.0), Some(0.0)), None);
```

## mean_scaled_f64

```rust
pub fn mean_scaled_f64(total: Option<f64>, count: Option<f64>, scale: f64) -> Option<f64>
```

有限安全可选单计数均值缩放：`(total / count) * scale`。`total`、`count`、`scale` 必须有限，且 `count > 0.0`，否则返回 `None`。

```rust
assert_eq!(arith::mean_scaled_f64(Some(250.0), Some(4.0), 1000.0), Some(62_500.0));
assert_eq!(arith::mean_scaled_f64(Some(250.0), Some(0.0), 1.0), None);
```

## clamp_f64

```rust
pub fn clamp_f64(v: f64, lo: f64, hi: f64) -> f64
```

有限安全 `f64` 钳位。`lo` 非有限时回落为 `0.0`，`hi` 非有限时回落为 `safe_lo`，并保证 `safe_hi = safe_hi.max(safe_lo)`。`+Inf` 钳位到 `safe_hi`，`NaN` 与 `-Inf` 钳位到 `safe_lo`。

```rust
assert_eq!(arith::clamp_f64(5.0, 0.0, 10.0), 5.0);
assert_eq!(arith::clamp_f64(f64::NAN, 2.0, 10.0), 2.0);
assert_eq!(arith::clamp_f64(f64::INFINITY, 2.0, 10.0), 10.0);
```

## RoundMode

```rust
pub enum RoundMode {
    HalfAwayFromZero,
    HalfTowardPosInf,
}
```

小数取整的半值决胜策略枚举：`HalfAwayFromZero` 等价于 Rust `f64::round`（`2.5 -> 3.0`、`-2.5 -> -3.0`）；`HalfTowardPosInf` 等价于 JS `Math.round` 即 `(x + 0.5).floor()`（`2.5 -> 3.0`、`-2.5 -> -2.0`）。

```rust
assert_eq!(arith::round_decimals_f64(-2.5, 0, arith::RoundMode::HalfAwayFromZero), -3.0);
assert_eq!(arith::round_decimals_f64(-2.5, 0, arith::RoundMode::HalfTowardPosInf), -2.0);
```

## round_decimals_f64

```rust
pub fn round_decimals_f64(value: f64, decimals: u8, mode: RoundMode) -> f64
```

按显式舍入模式将 `value` 保留 `decimals` 位小数（上限钳位为 `12`）。非有限输入返回 `0.0`；`-0.0` 归一化为 `0.0`；放大倍率溢出时原样返回 `value`。

```rust
assert_eq!(arith::round_decimals_f64(1.235, 2, arith::RoundMode::HalfAwayFromZero), 1.24);
assert_eq!(arith::round_decimals_f64(f64::NAN, 2, arith::RoundMode::HalfTowardPosInf), 0.0);
```
