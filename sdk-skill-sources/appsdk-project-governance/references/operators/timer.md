# timer · 冷却门控、表驱动退避、心跳超时、防抖与令牌桶

无系统时钟依赖的纯函数时序原语：所有时间戳 `now_ms` / `elapsed_ms` 均由薄 I/O 壳采样传入，差值全部使用 `saturating_sub` 防下溢。

导入路径：

```rust
use pipeline_runtime::timer::{
    cooldown_gate, debounce_latch, heartbeat_timeout_gate, retry_backoff_fold, token_bucket_step,
    RetryBackoffOut, RetryBackoffRow, TokenBucketOut,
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

通过 `table_engine::find_rule` 唯一匹配满足 `attempt >= min_attempt && max_attempt.is_none_or(|hi| attempt <= hi)` 的退避档位。零行命中返回 `Err("RETRY_BACKOFF_NO_MATCH")`；多档位重叠返回 `Err("TABLE_RULE_AMBIGUOUS")`。命中后按整数指数步进 `attempt - min_attempt` 次：`delay = delay.saturating_mul(multiplier_num) / multiplier_den.max(1)`，每步与最终值均钳位至 `max_delay_ms`。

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

心跳超时检测与连击寄存器。若 `now_ms.saturating_sub(last_seen_ms) >= timeout_ms`，连击数饱和加 1；否则归零。返回 `(next_streak >= max_misses, next_streak)`。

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

纯整数令牌桶单步运算。参数顺序：当前令牌数 `tokens`、距上次补充毫秒数 `elapsed_ms`、每秒补充速率 `rate_per_sec`、桶容量上限 `burst_cap`、本次消耗 `cost`。补充量 `refill = elapsed_ms.saturating_mul(rate_per_sec) / 1000`；`available = min(tokens.saturating_add(refill), burst_cap)`。若 `available >= cost` 返回 `{ allowed: true, next_tokens: available - cost, deficit: 0 }`；否则不扣减，返回 `{ allowed: false, next_tokens: available, deficit: cost - available }`。

```rust
let deny = timer::token_bucket_step(2, 100, 10, 20, 10);
assert!(!deny.allowed && deny.next_tokens == 3 && deny.deficit == 7);
```
