# AppSDK 基础算子手册（L0 · 第一层总览）

`pipeline_runtime::operators` 是 AppSDK 提供的零 IO、领域无关、无私藏状态的 L0 基础算子库（共 18 类、192 个公开算子）。所有项目的纯策略电路（`// @chip:circuit-pure`）直接组合这些算子与声明式规则表，无需手写离散 `if` / `match` 分支，也无需翻阅 `dagpipe/src/ontology/operators.rs` 源码即可准确调用。

## 0. 写代码前先查算子（算子优先）

编写任何比较、过滤、分页、熔断、限流、配额、退避、KV 切分、FSM 转移、区间装配、身份规范化或分支裁决前，先用关键词检索已有算子，确认缺少基础能力后再新增：

- 机器 JSON 检索：`appsdk dagpipe operators --query <关键词>`（如 `--query circuit`、`--query bucket`、`--query paginate`；可配合 `--category` 缩小范围）。
- 人类分层检索：`python3 scripts/operator.py --search <关键词>`（或指定分类 `python3 scripts/operator.py <分类> --search <关键词>`）。

## 1. 它是干什么用的

- 消除重复基础原语：把布尔门、多路选择器、比较器、算术/寄存器、PLA 真值表、布尔向量查表、通道归约、时序/令牌桶、环形去重/滞回、整数几何、边界帧解析收口为唯一共享底座。
- 保障零分支与 Fail-Closed：离散规则统一走共享 `appsdk-table-engine`，歧义或未命中一律显式报错，拒绝静默兜底。
- 统一 Rust 导出路径：crate 根与 `operators` 子模块同源导出，任选其一即可：

```rust
use pipeline_runtime::{
    arith, budget, cmp, compat, flag_lut, fold, fsm, geometry, graph, identity, logic, lut, mux,
    parse_gate, range, ring_dedup, sealed, timer,
};
// 等价路径：use pipeline_runtime::operators::{logic, mux, sealed, compat, ...};
```

标准电路数据流：

```text
采样输入 -> cmp/logic (1-bit 线) -> lut/flag_lut (表裁决) -> mux/arith/timer (控制字与下一寄存器)
```

## 2. 四个高频表化样本（消除手写 if / else if / switch-case / for / while）

### 样本 1：条件与 `if / else if` 阶梯 → `cmp` + `logic` + `lut::pla_unique` / `flag_lut::decide_flag_row`

```rust
// @chip:circuit-pure
use pipeline_runtime::{cmp, flag_lut::{decide_flag_row, FlagRow, FlagRowPolicy, Tagged, ANY, IS, NOT}, logic, lut, mux};

struct GateRow {
    ready: bool,
    has_budget: bool,
    decision: Result<&'static str, &'static str>,
}

const GATE_TABLE: &[GateRow] = &[
    GateRow { ready: true,  has_budget: true,  decision: Ok("ALLOW") },
    GateRow { ready: true,  has_budget: false, decision: Err("BUDGET_EXHAUSTED") },
    GateRow { ready: false, has_budget: true,  decision: Err("NOT_READY") },
    GateRow { ready: false, has_budget: false, decision: Err("DENIED") },
];

pub fn admit(is_open: bool, remaining: u32, min_required: u32) -> Result<&'static str, &'static str> {
    let has_budget = cmp::ge(remaining, min_required);
    let ready = logic::enable(is_open, cmp::gt(min_required, 0));
    let verdict = lut::pla_unique(
        GATE_TABLE,
        |row| logic::and(cmp::eq(row.ready, ready), cmp::eq(row.has_budget, has_budget)),
        |row| row.decision,
    )?;
    Ok(mux::mux2(cmp::eq(remaining, u32::MAX), "UNLIMITED", verdict))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action { FastPath, Fallback, Reject }

const POLICY_ROWS: &[FlagRow<Action, 3>] = &[
    FlagRow { when: [IS,  IS,  ANY], out: Action::FastPath },
    FlagRow { when: [IS,  NOT, ANY], out: Action::Fallback },
    FlagRow { when: [NOT, ANY, IS ], out: Action::Reject },
    FlagRow { when: [NOT, ANY, NOT], out: Action::Fallback },
];

pub fn route_with_ctx<P>(facts: [bool; 3], ctx: P) -> Result<Tagged<Action, P>, String> {
    let policy = FlagRowPolicy { rules: POLICY_ROWS };
    decide_flag_row(&policy, Tagged { value: facts, payload: ctx })
}
```

### 样本 2：`switch / case` 与枚举/状态分发 → `lut::dispatch_ordered` + `fsm::transition_reduce`

```rust
// @chip:circuit-pure
use pipeline_runtime::{fsm, lut};

struct OpRow { op: &'static str, run: fn(u32) -> u32 }
fn double(x: u32) -> u32 { x * 2 }
fn inc(x: u32) -> u32 { x + 1 }

const OP_TABLE: &[OpRow] = &[
    OpRow { op: "double", run: double },
    OpRow { op: "inc",    run: inc },
];

pub fn dispatch_op(op: &str, value: u32) -> Result<u32, &'static str> {
    lut::dispatch_ordered(OP_TABLE, |r| r.op == op, |r| r.run, value)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobState { Idle, Running, Done }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobEvent { Start, Finish }

const JOB_FSM: &[fsm::TransitionRow<JobState, JobEvent, &'static str>] = &[
    fsm::TransitionRow { from: JobState::Idle,    on: JobEvent::Start,  to: JobState::Running, action: "spawn" },
    fsm::TransitionRow { from: JobState::Running, on: JobEvent::Finish, to: JobState::Done,    action: "notify" },
];

pub fn step_job(from: JobState, on: JobEvent) -> Result<fsm::TransitionOut<JobState, JobEvent, &'static str>, &'static str> {
    fsm::transition_reduce(JOB_FSM, from, on)
}
```

### 样本 3：集合聚合、去重、优先分区与分页循环（消除手写 `for`）→ `fold`

```rust
// @chip:circuit-pure
use pipeline_runtime::fold::{
    self, LaneFold, LaneFoldRule, LaneFoldTable, Lanes, PageSlice,
};

struct SummaryFolds;
impl LaneFoldTable<2> for SummaryFolds {
    fn lane_fold_rows(&self) -> &[LaneFoldRule] {
        &[
            LaneFoldRule { lane: 0, fold: LaneFold::Sum },
            LaneFoldRule { lane: 1, fold: LaneFold::Max },
        ]
    }
}
struct Metric { count: u32, peak_ms: u32 }
impl Lanes<2> for Metric {
    fn lanes(&self) -> [u32; 2] { [self.count, self.peak_ms] }
}

pub fn summarize_and_page<'a>(
    metrics: &[Metric],
    events: Vec<(&'a str, u32)>,
    offset: usize,
    limit: usize,
) -> (Result<Option<[u32; 2]>, String>, Vec<(&'a str, u32)>) {
    let agg = fold::fold_lanes(&SummaryFolds, metrics);
    let dedup = fold::coalesce_by_key(
        events,
        |(key, _)| *key,
        |&(key, prev), (_, next)| (key, prev.saturating_add(next)),
    );
    let prioritized = fold::prioritize_and_take(dedup, |(_, score)| *score >= 10, limit.saturating_add(offset));
    let _page: PageSlice<'_, (&'a str, u32)> = fold::paginate_slice(&prioritized, offset, limit);
    (agg, prioritized)
}
```

### 样本 4：重试/熔断/来源回落状态循环（消除手写 `while`）→ `lut` + `mux` + `timer`

```rust
// @chip:circuit-pure
use pipeline_runtime::{
    lut, mux,
    timer::{
        circuit_breaker_step, retry_backoff_fold, CircuitBreakerConfig, CircuitBreakerEvent,
        CircuitBreakerOut, CircuitBreakerState, RetryBackoffOut, RetryBackoffRow,
    },
};

struct Source<'a> { id: &'static str, value: Option<&'a str> }

pub fn resolve_endpoint(primary: Option<&str>, backup: Option<&str>) -> Result<(&'static str, String), &'static str> {
    let sources = [
        Source { id: "primary", value: primary },
        Source { id: "backup",  value: backup },
    ];
    let (src, raw) = lut::source_fallback(&sources, |s| s.id, |s| s.value)?;
    let chosen = mux::priority_mux_owned(
        [(src == "primary", format!("wss://{raw}")), (src == "backup", format!("https://{raw}"))],
        String::new(),
    );
    Ok((src, chosen))
}

const BACKOFF: &[RetryBackoffRow<&'static str>] = &[
    RetryBackoffRow {
        min_attempt: 1, max_attempt: Some(3), action: "retry",
        base_delay_ms: 100, multiplier_num: 2, multiplier_den: 1, max_delay_ms: 350,
    },
    RetryBackoffRow {
        min_attempt: 4, max_attempt: None, action: "give_up",
        base_delay_ms: 0, multiplier_num: 1, multiplier_den: 1, max_delay_ms: 0,
    },
];

// 单步纯电路：外层 IO 壳只负责按返回的 action / delay_ms / allowed 机械驱动循环，不在 while 内二次判断
pub fn tick_retry(
    state: CircuitBreakerState,
    cfg: CircuitBreakerConfig,
    event: CircuitBreakerEvent,
    attempt: u32,
    now_ms: u64,
) -> Result<(CircuitBreakerOut, RetryBackoffOut<&'static str>), &'static str> {
    let cb = circuit_breaker_step(state, cfg, event, now_ms);
    let backoff = retry_backoff_fold(BACKOFF, attempt)?;
    Ok((cb, backoff))
}
```

## 3. 第二层详细手册（按分类查阅签名、结构体、边界与错误码）

按需查询（避免一次性加载全量手册）：

- 在 Skill 目录运行 `python3 scripts/operator.py`：输出本第一层总览。
- `python3 scripts/operator.py --search <关键词>`：跨全部分类按关键词检索算子名与语义。
- `python3 scripts/operator.py <分类>`：输出该分类导入路径、全部结构体/Trait 定义、完整样本与算子清单。
- `python3 scripts/operator.py <分类> <算子名>`：只输出单个算子的带参数名签名、参数含义、边界语义、错误码和最小示例。
- `python3 scripts/operator.py <分类> --full`：输出该分类整份第二层手册。
- CLI 机器自省：`appsdk dagpipe operators [--category <分类>] [--name <算子名>] [--query <关键词>]`。

| 分类 | 数量 | 核心能力与典型场景 | 第二层详细手册 | 按需查询命令 |
|---|---|---|---|---|
| `logic` | 19 | 组合逻辑门与固定宽度布尔线束 `SignalBus<N>` | [logic](operators/logic.md) | `python3 scripts/operator.py logic` |
| `mux` | 17 | 2:1 / 4:1 选择器、无需 `Copy` 的 `mux_opt`/`gate_opt`/`demux2`/`select_result`、惰性 `Option`/`Result` 折叠、守卫门与优先级回落 | [mux](operators/mux.md) | `python3 scripts/operator.py mux` |
| `cmp` | 12 | 泛型比较器、闭/半开区间判断、耗时阈值、有限安全 `approx_eq_f64` 与 `Option` 存在性检测 | [cmp](operators/cmp.md) | `python3 scripts/operator.py cmp` |
| `arith` | 29 | 整数与有限安全 `f64` 钳位/取整、计数器差值与速率、比率/均值、除零安全比例/百分比/万分比、EMA、同步锁存器、连击寄存器与阶梯步进 | [arith](operators/arith.md) | `python3 scripts/operator.py arith` |
| `lut` | 14 | 共享 `table_engine` PLA 查表、Fail-Closed 键值查询（`contains_key`、`enabled_key`、`lookup_value`、`lookup_key`、`map_key_or`）、有序规则兜底裁决、有序行引用查找、左闭右开区间分桶 `range_bucket_lut`、通配符单元格、有序来源回落与成对分发 | [lut](operators/lut.md) | `python3 scripts/operator.py lut` |
| `flag_lut` | 4 | 固定宽度布尔事实向量 PLA 查表与透明载荷透传（替代业务私有 `l0_chips.rs`） | [flag_lut](operators/flag_lut.md) | `python3 scripts/operator.py flag_lut` |
| `fold` | 18 | 表配置多通道归约、布尔线束归约、保序按键合并去重、双层优先截取、极值选择、过滤稳定排序、快照差异与 Git 风格状态字母映射、Top-K、分页切片、策略钳位分页（`PageLimitPolicy`/`PageQueryBounds`/`clamp_page_query`/`paginate_clamped`）与索引排序 | [fold](operators/fold.md) | `python3 scripts/operator.py fold` |
| `timer` | 10 | 冷却门控、统一时间窗口、欧几里得时间桶起点、截止剩余时长、固定窗口配额、三态熔断器、表驱动指数退避、心跳超时连击、防抖锁存与整数令牌桶 | [timer](operators/timer.md) | `python3 scripts/operator.py timer` |
| `ring_dedup` | 4 | 环形切片去重、高低水位施密特滞回流控、取模游标推进与幂等内容标记分类 | [ring_dedup](operators/ring_dedup.md) | `python3 scripts/operator.py ring_dedup` |
| `geometry` | 5 | 万分比归一化坐标映射、矩形边界约束、均匀网格分格、等比居中适配与偶数像素对齐 | [geometry](operators/geometry.md) | `python3 scripts/operator.py geometry` |
| `parse_gate` | 24 | 字节前缀路由、零拷贝切分/分块重组、魔数校验、IPv4 解析/CIDR、URL 主机/端口拆分、时长/SemVer 解析、相对路径规范化/前缀作用域、图片扩展名 MIME 解析、单遍模板占位符渲染、词元检测、非空文本回落与 UTF-8 截断 | [parse_gate](operators/parse_gate.md) | `python3 scripts/operator.py parse_gate` |
| `fsm` | 4 | 状态机启用算子投影、Ontology `Transitions` 评估与投影、确定性转移表归约 | [fsm](operators/fsm.md) | `python3 scripts/operator.py fsm` |
| `range` | 5 | 半开区间连续覆盖装配、首个缺口规划、区间合并/裁剪与帧修订过期判断 | [range](operators/range.md) | `python3 scripts/operator.py range` |
| `identity` | 6 | 规范身份键别名解析、去空白大小写折叠匹配、索引查找、非空去空白校验（`validate_non_empty_trimmed`）、外部后缀边界守卫（`check_external_suffix_boundary`）与作用域键拆分（`split_scoped_key`） | [identity](operators/identity.md) | `python3 scripts/operator.py identity` |
| `budget` | 2 | 像素/尺寸预算等比缩放与唯一闭区间指标档位选择 | [budget](operators/budget.md) | `python3 scripts/operator.py budget` |
| `graph` | 2 | 环安全确定性 Kahn 拓扑排序与 `u128` 饱和加权最长路径 DP | [graph](operators/graph.md) | `python3 scripts/operator.py graph` |
| `sealed` | 9 | 线性不可复制状态容器（`ObjectStateSpec`/`SealedState`）、冷策略 FSM/Flag PLA 入口（`FsmTransitionPolicy`/`sealed_fsm_transition`/`FlagPlaPolicy`/`decide_flag_pla`）、校验型强类型 ID（`IdTag`/`SealedId`）与线性能力令牌（`CapabilityToken`） | [sealed](operators/sealed.md) | `python3 scripts/operator.py sealed` |
| `compat` | 8 | 严格 SemVer（`SemVer`/`parse_semver_strict`）、`u64` 能力位掩码（`encode_capability_mask`/`missing_capabilities_mask`）与 Fail-Closed 协议/内核/能力 PLA 协商（`CompatPolicy`/`CompatRequest`/`CompatVerdict`/`negotiate_compat`） | [compat](operators/compat.md) | `python3 scripts/operator.py compat` |
