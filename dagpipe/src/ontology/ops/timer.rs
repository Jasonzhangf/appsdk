// @chip:circuit-pure
//! Cooldown, retry backoff, heartbeat timeout, debounce latch, quota, and circuit-breaker primitives.

use super::mux::mux2;

/// Returns true when `cooldown_ms` has elapsed since `last_fired_ms` (or never fired).
#[inline(always)]
pub fn cooldown_gate(now_ms: u64, last_fired_ms: Option<u64>, cooldown_ms: u64) -> bool {
    let has_prev = last_fired_ms.is_some();
    let prev = last_fired_ms.unwrap_or(0);
    [true, now_ms.saturating_sub(prev) >= cooldown_ms][has_prev as usize]
}

/// Declarative backoff band for retry attempt folding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryBackoffRow<A: Copy> {
    pub min_attempt: u32,
    pub max_attempt: Option<u32>,
    pub action: A,
    pub base_delay_ms: u64,
    pub multiplier_num: u64,
    pub multiplier_den: u64,
    pub max_delay_ms: u64,
}

/// Computed retry action and clamped integer delay in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryBackoffOut<A: Copy> {
    pub action: A,
    pub delay_ms: u64,
}

/// Fold an attempt number into `{ action, delay_ms }` via `table_engine::find_rule`.
pub fn retry_backoff_fold<A: Copy>(
    rows: &[RetryBackoffRow<A>],
    attempt: u32,
) -> Result<RetryBackoffOut<A>, &'static str> {
    let row = table_engine::find_rule(rows, |r| {
        attempt >= r.min_attempt && r.max_attempt.is_none_or(|hi| attempt <= hi)
    })?
    .ok_or("RETRY_BACKOFF_NO_MATCH")?;
    let exp = attempt.saturating_sub(row.min_attempt);
    let safe_den = u128::from(row.multiplier_den.max(1));
    let max_delay = u128::from(row.max_delay_ms);
    let delay = (0..exp)
        .try_fold(row.base_delay_ms, |current, _| {
            let next_wide = (u128::from(current) * u128::from(row.multiplier_num)) / safe_den;
            let capped = next_wide >= max_delay;
            let next = mux2(capped, row.max_delay_ms, next_wide as u64);
            let done = capped || next == current;
            mux2(done, Err(next), Ok(next))
        })
        .unwrap_or_else(|stopped| stopped);
    let clamped = delay.min(row.max_delay_ms);
    Ok(RetryBackoffOut {
        action: row.action,
        delay_ms: clamped,
    })
}

/// Heartbeat miss counter and timeout latch: returns `(timed_out, next_miss_streak)`.
#[inline(always)]
pub const fn heartbeat_timeout_gate(
    now_ms: u64,
    last_seen_ms: u64,
    timeout_ms: u64,
    miss_streak: u8,
    max_misses: u8,
) -> (bool, u8) {
    let expired = now_ms.saturating_sub(last_seen_ms) >= timeout_ms;
    let next_streak = [0, miss_streak.saturating_add(1)][expired as usize];
    let threshold = [max_misses, 1][(max_misses == 0) as usize];
    (next_streak >= threshold, next_streak)
}

/// Hold-time debounce latch: returns `(debounced_active, next_since_ms)`.
#[inline(always)]
pub fn debounce_latch(
    now_ms: u64,
    active: bool,
    since_ms: Option<u64>,
    hold_ms: u64,
) -> (bool, Option<u64>) {
    let started = since_ms.unwrap_or(now_ms);
    let debounced = now_ms.saturating_sub(started) >= hold_ms;
    [(false, None), (debounced, Some(started))][active as usize]
}

/// Result of one pure token-bucket step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenBucketOut {
    pub allowed: bool,
    pub next_tokens: u64,
    pub deficit: u64,
}

/// Pure integer token-bucket step (`rate_per_sec` refilled over `elapsed_ms`, capped at `burst_cap`).
#[inline(always)]
pub const fn token_bucket_step(
    tokens: u64,
    elapsed_ms: u64,
    rate_per_sec: u64,
    burst_cap: u64,
    cost: u64,
) -> TokenBucketOut {
    let refill_wide = (elapsed_ms as u128 * rate_per_sec as u128) / 1000u128;
    let refill = [refill_wide as u64, u64::MAX][(refill_wide > u64::MAX as u128) as usize];
    let sum = tokens.saturating_add(refill);
    let available = [sum, burst_cap][(sum > burst_cap) as usize];
    let allowed = available >= cost;
    let allow_out = TokenBucketOut {
        allowed: true,
        next_tokens: available.saturating_sub(cost),
        deficit: 0,
    };
    let deny_out = TokenBucketOut {
        allowed: false,
        next_tokens: available,
        deficit: cost.saturating_sub(available),
    };
    [deny_out, allow_out][allowed as usize]
}

/// Check deadline expiration and return `(expired, remaining_ms)` using saturating subtraction.
#[inline(always)]
pub const fn deadline_remaining_ms(now_ms: u64, deadline_ms: u64) -> (bool, u64) {
    (now_ms >= deadline_ms, deadline_ms.saturating_sub(now_ms))
}

/// Result of one pure fixed-window quota step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowQuotaOut {
    pub allowed: bool,
    pub next_window_start_ms: u64,
    pub next_count: u64,
    pub remaining: u64,
}

/// Pure fixed-window rate/quota admission step with automatic rollover when `window_ms` elapses.
#[inline(always)]
pub fn fixed_window_quota_step(
    now_ms: u64,
    window_start_ms: u64,
    window_ms: u64,
    count: u64,
    limit: u64,
    cost: u64,
) -> WindowQuotaOut {
    let rolled = window_ms > 0 && now_ms.saturating_sub(window_start_ms) >= window_ms;
    let active_start = [window_start_ms, now_ms][rolled as usize];
    let active_count = [count, 0][rolled as usize];
    let checked = active_count.checked_add(cost);
    let next_count = checked.unwrap_or(u64::MAX);
    let allowed = cost <= limit && checked.is_some() && next_count <= limit;
    let allow_out = WindowQuotaOut {
        allowed: true,
        next_window_start_ms: active_start,
        next_count,
        remaining: limit.saturating_sub(next_count),
    };
    let deny_out = WindowQuotaOut {
        allowed: false,
        next_window_start_ms: active_start,
        next_count: active_count,
        remaining: limit.saturating_sub(active_count),
    };
    [deny_out, allow_out][allowed as usize]
}

/// Discrete phase of a pure circuit breaker register.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CircuitState {
    Closed,
    Open,
    HalfOpen,
}

/// Stimulus event for [`circuit_breaker_step`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CircuitBreakerEvent {
    Tick,
    Success,
    Failure,
}

/// Cold configuration thresholds for [`circuit_breaker_step`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CircuitBreakerConfig {
    pub failure_threshold: u8,
    pub success_threshold: u8,
    pub open_timeout_ms: u64,
}

/// Register state of a pure circuit breaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CircuitBreakerState {
    pub phase: CircuitState,
    pub failure_streak: u8,
    pub success_streak: u8,
    pub opened_at_ms: Option<u64>,
}

/// Output of one deterministic circuit breaker transition step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CircuitBreakerOut {
    pub allowed: bool,
    pub state: CircuitBreakerState,
}

/// Pure deterministic circuit-breaker transition (`Closed <-> Open <-> HalfOpen`).
#[inline(always)]
pub fn circuit_breaker_step(
    state: CircuitBreakerState,
    cfg: CircuitBreakerConfig,
    event: CircuitBreakerEvent,
    now_ms: u64,
) -> CircuitBreakerOut {
    let fail_th = [cfg.failure_threshold, 1][(cfg.failure_threshold == 0) as usize];
    let succ_th = [cfg.success_threshold, 1][(cfg.success_threshold == 0) as usize];
    let reset_closed = CircuitBreakerState {
        phase: CircuitState::Closed,
        failure_streak: 0,
        success_streak: 0,
        opened_at_ms: None,
    };
    let reopen = CircuitBreakerState {
        phase: CircuitState::Open,
        failure_streak: fail_th,
        success_streak: 0,
        opened_at_ms: Some(now_ms),
    };
    let fail_streak = state.failure_streak.saturating_add(1);
    let closed_on_fail = [
        CircuitBreakerState {
            phase: CircuitState::Closed,
            failure_streak: fail_streak,
            success_streak: 0,
            opened_at_ms: None,
        },
        CircuitBreakerState {
            phase: CircuitState::Open,
            failure_streak: fail_streak,
            success_streak: 0,
            opened_at_ms: Some(now_ms),
        },
    ][(fail_streak >= fail_th) as usize];

    let has_open_ts = state.opened_at_ms.is_some();
    let opened_at = state.opened_at_ms.unwrap_or(0);
    // A malformed Open state without an open timestamp must fail closed.
    let elapsed = has_open_ts && now_ms.saturating_sub(opened_at) >= cfg.open_timeout_ms;
    let open_next = [
        state,
        CircuitBreakerState {
            phase: CircuitState::HalfOpen,
            failure_streak: 0,
            success_streak: 0,
            opened_at_ms: None,
        },
    ][elapsed as usize];

    let succ_streak = state.success_streak.saturating_add(1);
    let half_on_succ = [
        CircuitBreakerState {
            phase: CircuitState::HalfOpen,
            failure_streak: 0,
            success_streak: succ_streak,
            opened_at_ms: None,
        },
        reset_closed,
    ][(succ_streak >= succ_th) as usize];

    let table = [
        [state, reset_closed, closed_on_fail],
        [open_next, open_next, open_next],
        [state, half_on_succ, reopen],
    ];
    let next = table[state.phase as usize][event as usize];
    let allowed = (next.phase as usize) != (CircuitState::Open as usize);
    CircuitBreakerOut {
        allowed,
        state: next,
    }
}

/// Unified elapsed/remaining/expired output for [`time_window`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeWindowOut {
    pub elapsed_ms: u64,
    pub remaining_ms: u64,
    pub expired: bool,
}

/// Clock-skew-safe time window evaluation (`now_ms.saturating_sub(anchor_ms)`).
/// Zero-window expiry policy is explicitly controlled by `zero_window_expires`.
#[inline(always)]
pub const fn time_window(
    now_ms: u64,
    anchor_ms: u64,
    window_ms: u64,
    zero_window_expires: bool,
) -> TimeWindowOut {
    let elapsed_ms = now_ms.saturating_sub(anchor_ms);
    let remaining_ms = window_ms.saturating_sub(elapsed_ms);
    let expired = [elapsed_ms >= window_ms, zero_window_expires][(window_ms == 0) as usize];
    TimeWindowOut {
        elapsed_ms,
        remaining_ms,
        expired,
    }
}

/// Pure integer Euclidean time bucket start in milliseconds (zero `chrono` dependency).
/// Returns `Err("TIMER_BUCKET_INVALID")` if `bucket_ms == 0` or `Err("TIMER_BUCKET_OVERFLOW")`
/// if the aligned UTC timestamp overflows `i64`.
#[inline(always)]
pub fn bucket_start_ms(ts_ms: i64, bucket_ms: u64, tz_offset_ms: i64) -> Result<i64, &'static str> {
    let zero_bucket = bucket_ms == 0;
    let safe_b = [bucket_ms as i128, 1][zero_bucket as usize];
    let offset = tz_offset_ms as i128;
    let shifted = (ts_ms as i128) + offset;
    let bucket_idx = shifted.div_euclid(safe_b);
    let aligned_opt = bucket_idx.checked_mul(safe_b);
    let aligned_local = aligned_opt.unwrap_or(0);
    let aligned_utc = aligned_local - offset;
    let in_i64 = aligned_utc >= (i64::MIN as i128) && aligned_utc <= (i64::MAX as i128);
    let overflow_res = [Err("TIMER_BUCKET_OVERFLOW"), Ok(aligned_utc as i64)]
        [(aligned_opt.is_some() && in_i64) as usize];
    [overflow_res, Err("TIMER_BUCKET_INVALID")][zero_bucket as usize]
}
