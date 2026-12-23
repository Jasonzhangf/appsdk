# timer · 冷却门控、表驱动退避、心跳超时、防抖与令牌桶

无系统时钟依赖的纯函数时序原语：所有时间戳 `now_ms` / `elapsed_ms` 均由薄 I/O 壳采样传入，差值全部使用 `saturating_sub` 防下溢。

导入路径：

```rust
use pipeline_runtime::timer::{
    bucket_start_ms, circuit_breaker_step, cooldown_gate, deadline_remaining_ms, debounce_latch,
    fixed_window_quota_step, heartbeat_timeout_gate, retry_backoff_fold, time_window,
    token_bucket_step, CircuitBreakerConfig, CircuitBreakerEvent, CircuitBreakerOut,
    CircuitBreakerState, CircuitState, RetryBackoffOut, RetryBackoffRow, TimeWindowOut,
    TokenBucketOut, WindowQuotaOut,
};
```

完整类型定义：

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryBackoffRow<A: Copy> {
    pub min_attempt: u32,
    pub max_attempt: Option<u32>, // None 表示无上界
    pub action: A,
    pub base_delay_ms: u64,
    pub multiplier_num: u64,
    pub multiplier_den: u64,      // 0 会安全视为 1
    pub max_delay_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryBackoffOut<A: Copy> {
    pub action: A,
    pub delay_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenBucketOut {
    pub allowed: bool,
    pub next_tokens: u64,
    pub deficit: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowQuotaOut {
    pub allowed: bool,
    pub next_window_start_ms: u64,
    pub next_count: u64,
    pub remaining: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CircuitState { Closed, Open, HalfOpen }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CircuitBreakerEvent { Tick, Success, Failure }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CircuitBreakerConfig {
    pub failure_threshold: u8,
    pub success_threshold: u8,
    pub open_timeout_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CircuitBreakerState {
    pub phase: CircuitState,
    pub failure_streak: u8,
    pub success_streak: u8,
    pub opened_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CircuitBreakerOut {
    pub allowed: bool,
    pub state: CircuitBreakerState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeWindowOut {
    pub elapsed_ms: u64,
    pub remaining_ms: u64,
    pub expired: bool,
}
```

分类样本：

```rust
use pipeline_runtime::timer::{cooldown_gate, token_bucket_step};

assert!(cooldown_gate(1_000, None, 200));
let out = token_bucket_step(10, 500, 20, 25, 15);
assert!(out.allowed && out.next_tokens == 5 && out.deficit == 0);
```

## cooldown_gate

```rust
pub const fn cooldown_gate(now_ms: u64, last_fired_ms: Option<u64>, cooldown_ms: u64) -> bool
```

冷却准入门控。`last_fired_ms == None`（从未触发）时立即返回 `true`；否则返回 `now_ms.saturating_sub(prev) >= cooldown_ms`。

```rust
assert!(timer::cooldown_gate(100, None, 50));
assert!(!timer::cooldown_gate(120, Some(100), 50));
assert!(timer::cooldown_gate(150, Some(100), 50));
```

## retry_backoff_fold

```rust
pub fn retry_backoff_fold<A: Copy>(
    rows: &[RetryBackoffRow<A>],
    attempt: u32,
) -> Result<RetryBackoffOut<A>, &'static str>
```

通过 `table_engine::find_rule` 唯一匹配满足 `attempt >= min_attempt && max_attempt.is_none_or(|hi| attempt <= hi)` 的退避档位。零行命中返回 `Err("RETRY_BACKOFF_NO_MATCH")`；多档位重叠返回 `Err("TABLE_RULE_AMBIGUOUS")`。命中后按整数指数步进至多 `attempt - min_attempt` 次：每步使用 `u128` 计算 `delay * multiplier_num / multiplier_den.max(1)`，结果达到 `max_delay_ms` 时提前钳位并终止；当某步结果不再变化时也提前终止（避免大 attempt 无进展循环），最终值再次钳位至 `max_delay_ms`。

```rust
let bands = [RetryBackoffRow {
    min_attempt: 1, max_attempt: Some(3), action: "retry",
    base_delay_ms: 100, multiplier_num: 2, multiplier_den: 1, max_delay_ms: 350,
}];
assert_eq!(timer::retry_backoff_fold(&bands, 3), Ok(RetryBackoffOut { action: "retry", delay_ms: 350 }));
assert_eq!(timer::retry_backoff_fold(&bands, 0), Err("RETRY_BACKOFF_NO_MATCH"));
```

## heartbeat_timeout_gate

```rust
pub const fn heartbeat_timeout_gate(
    now_ms: u64,
    last_seen_ms: u64,
    timeout_ms: u64,
    miss_streak: u8,
    max_misses: u8,
) -> (bool, u8)
```

心跳超时检测与连击寄存器。若 `now_ms.saturating_sub(last_seen_ms) >= timeout_ms`，连击数饱和加 1；否则归零。`max_misses == 0` 会钳位为 `1`，避免健康心跳误报超时。返回 `(next_streak >= max_misses.max(1), next_streak)`。

```rust
assert_eq!(timer::heartbeat_timeout_gate(1_000, 900, 500, 2, 3), (false, 0));
assert_eq!(timer::heartbeat_timeout_gate(2_000, 900, 500, 2, 3), (true, 3));
```

## debounce_latch

```rust
pub const fn debounce_latch(
    now_ms: u64,
    active: bool,
    since_ms: Option<u64>,
    hold_ms: u64,
) -> (bool, Option<u64>)
```

持续时长防抖锁存器。`active == false` 时立即复位并返回 `(false, None)`；`active == true` 时若 `since_ms == None` 则记录当前 `now_ms` 作为起始时刻 `started`，返回 `(now_ms.saturating_sub(started) >= hold_ms, Some(started))`。

```rust
assert_eq!(timer::debounce_latch(100, true, None, 200), (false, Some(100)));
assert_eq!(timer::debounce_latch(300, true, Some(100), 200), (true, Some(100)));
assert_eq!(timer::debounce_latch(350, false, Some(100), 200), (false, None));
```

## token_bucket_step

```rust
pub const fn token_bucket_step(
    tokens: u64,
    elapsed_ms: u64,
    rate_per_sec: u64,
    burst_cap: u64,
    cost: u64,
) -> TokenBucketOut
```

纯整数令牌桶单步运算。参数顺序：当前令牌数 `tokens`、距上次补充毫秒数 `elapsed_ms`、每秒补充速率 `rate_per_sec`、桶容量上限 `burst_cap`、本次消耗 `cost`。补充量使用 `u128` 计算 `refill = min((elapsed_ms * rate_per_sec) / 1000, u64::MAX)`，避免乘法提前饱和导致补充量偏小；`available = min(tokens.saturating_add(refill), burst_cap)`。若 `available >= cost` 返回 `{ allowed: true, next_tokens: available - cost, deficit: 0 }`；否则不扣减，返回 `{ allowed: false, next_tokens: available, deficit: cost - available }`。

```rust
let deny = timer::token_bucket_step(2, 100, 10, 20, 10);
assert!(!deny.allowed && deny.next_tokens == 3 && deny.deficit == 7);
```

## deadline_remaining_ms

```rust
pub const fn deadline_remaining_ms(now_ms: u64, deadline_ms: u64) -> (bool, u64)
```

饱和截止时间判断：返回 `(expired, remaining_ms)`，其中 `expired = now_ms >= deadline_ms`、`remaining_ms = deadline_ms.saturating_sub(now_ms)`。

```rust
assert_eq!(timer::deadline_remaining_ms(750, 1_000), (false, 250));
assert_eq!(timer::deadline_remaining_ms(1_200, 1_000), (true, 0));
```

## fixed_window_quota_step

```rust
pub const fn fixed_window_quota_step(
    now_ms: u64,
    window_start_ms: u64,
    window_ms: u64,
    count: u64,
    limit: u64,
    cost: u64,
) -> WindowQuotaOut
```

纯整数固定窗口配额步进（自动跨窗重置）。当 `window_ms > 0` 且已过时长 `>= window_ms` 时切换新窗口并清零计数；随后检查 `cost <= limit` 且 `active_count + cost` 无溢出并 `<= limit`，超限（含加法溢出）拒绝且不扣减。

```rust
let q = timer::fixed_window_quota_step(1_000, 0, 1_000, 5, 5, 2);
assert!(q.allowed && q.next_window_start_ms == 1_000 && q.next_count == 2 && q.remaining == 3);
```

## circuit_breaker_step

```rust
pub const fn circuit_breaker_step(
    state: CircuitBreakerState,
    cfg: CircuitBreakerConfig,
    event: CircuitBreakerEvent,
    now_ms: u64,
) -> CircuitBreakerOut
```

纯确定性熔断器状态转移寄存器（`Closed <-> Open <-> HalfOpen`）。`failure_threshold` 与 `success_threshold` 均按 `.max(1)` 处理：`Closed` 连败达阈值熔断至 `Open`（`allowed = false`）；`Open` 经过 `open_timeout_ms` 转入 `HalfOpen`（`allowed = true`，缺少 `opened_at_ms` 的畸形 `Open` 状态保持 `Open` 并 Fail-Closed 拒绝）；`HalfOpen` 遇失败立即重开，连胜达阈值恢复 `Closed`。

```rust
let cfg = CircuitBreakerConfig { failure_threshold: 2, success_threshold: 1, open_timeout_ms: 500 };
let s0 = CircuitBreakerState { phase: CircuitState::Closed, failure_streak: 0, success_streak: 0, opened_at_ms: None };
let r1 = timer::circuit_breaker_step(s0, cfg, CircuitBreakerEvent::Failure, 100);
let r2 = timer::circuit_breaker_step(r1.state, cfg, CircuitBreakerEvent::Failure, 200);
assert!(!r2.allowed && r2.state.phase == CircuitState::Open);
```

## time_window

```rust
pub const fn time_window(
    now_ms: u64,
    anchor_ms: u64,
    window_ms: u64,
    zero_window_expires: bool,
) -> TimeWindowOut
```

时钟回退安全的统一时间窗口计算：`elapsed_ms = now_ms.saturating_sub(anchor_ms)`、`remaining_ms = window_ms.saturating_sub(elapsed_ms)`。当 `window_ms == 0` 时由 `zero_window_expires` 显式决定 `expired`，否则为 `elapsed_ms >= window_ms`。

```rust
let w = timer::time_window(1_200, 1_000, 500, true);
assert_eq!((w.elapsed_ms, w.remaining_ms, w.expired), (200, 300, false));
```

## bucket_start_ms

```rust
pub const fn bucket_start_ms(
    ts_ms: i64,
    bucket_ms: u64,
    tz_offset_ms: i64,
) -> Result<i64, &'static str>
```

纯整数欧几里得时间桶起点对齐（零 `chrono` 依赖，内部扩宽至 `i128`）：`shifted = ts_ms + tz_offset_ms`，`aligned_utc = shifted.div_euclid(bucket_ms) * bucket_ms - tz_offset_ms`。`bucket_ms == 0` 返回 `Err("TIMER_BUCKET_INVALID")`，超出 `i64` 返回 `Err("TIMER_BUCKET_OVERFLOW")`。

```rust
assert_eq!(timer::bucket_start_ms(3_720_000, 3_600_000, 0), Ok(3_600_000));
assert_eq!(timer::bucket_start_ms(-100, 1_000, 0), Ok(-1_000));
assert_eq!(timer::bucket_start_ms(0, 0, 0), Err("TIMER_BUCKET_INVALID"));
```
