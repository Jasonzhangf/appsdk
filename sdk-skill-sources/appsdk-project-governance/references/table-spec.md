# AppSDK 统一表声明规范（Table Taxonomy & Canonical Row Standard v1）

本规范是所有 AppSDK 消费者项目声明 `@table:*` 的唯一封闭标准（Closed Whitelist & Canonical Row Standard）。目标是终结「什么都塞进 `@table:decisions`」「14 个别名混用」「到处手写同构 `*Row`/`*Rule` 包装壳」与「同一语义重复声明」。

> 先判「该不该建表」（§1），再选唯一正名类别与标准泛型 Row 并确定两级归属（§2–§2.1），最后按统一声明头编写（§3–§4）并通过 `appsdk verify`（`check_reuse`）与 `table_tool.py check-standard` 验收（§5）。

---

## 1. 准出红线（Anti-Table：禁止标 `@table:*`，禁止造包装壳）

以下 3 类不属于工程表，一律禁止贴 `@table:*` 标签、禁止新建 `*Row` / `*Rule` 包装结构体：

1. 静态常量列表 / 默认主机地址 / 静态白名单：
   - 反例：`TraversalStunHostRule { url: &'static str }`、`TraversalPathRule { path: &'static str }`、全 `true` 的 `QUERY_PRESET_RANGES: &[(&str, bool)]`。
   - 正例：普通 `const` 切片 + `lut::contains_key`（需要查成员时）。
2. 局部一次性简单键值映射（无跨模块或外部协议契约）：
   - 反例：2 字段 `struct FooMapRow { key: &'static str, val: Foo }`。
   - 正例：`const FOO_MAP: &[(&str, Foo)] = &[...];` 配 `lut::lookup_value` / `lut::map_key_or`。
3. 连续数学算法参数、内部临时 DTO、一次性函数局部变量：
   - 正例：普通 `const` / `struct`，不贴 `@table:*`。

```rust
// 错误：单字段包装壳 + 误标 @table:decisions
// @table:decisions object=TraversalStunHostRule module=zterm_network
struct TraversalStunHostRule { url: &'static str }
const STUN_HOSTS: &[TraversalStunHostRule] = &[
    TraversalStunHostRule { url: "stun:stun.example.com:3478" },
];

// 正确：普通常量列表，无 @table:*、无包装壳
const STUN_HOSTS: &[&str] = &["stun:stun.example.com:3478"];

// 错误：全 true 白名单误标 @table:decisions
// @table:decisions object=QueryPresetRanges module=query
const QUERY_PRESET_RANGES: &[(&str, bool)] = &[("today", true), ("week", true)];

// 正确：普通切片 + contains_key
const QUERY_PRESET_RANGES: &[&str] = &["today", "week"];
```

---

## 2. 唯一允许的 10 类正名表总表（Closed Whitelist）

仅允许以下 10 个正名（复数形式）。全部 14 个历史别名一律禁用，发现即报错：

- 禁用别名 → 对应正名：
  - `object` → `objects`
  - `relation` → `relations`
  - `chip` → `chips`
  - `transition` / `fsm` → `transitions`
  - `decision` / `policy` → `decisions`
  - `permission` → `permissions`
  - `protocol` / `route` / `routes` / `ui` → `protocols`
  - `event` → `events`
  - `resource` → `resources`

| 层级 | 唯一正名 | 只允许存什么 | 固定列 | 标准 Row 类型（Rust 优先复用） | 唯一求值算子 | 严禁塞入的反例 |
|---|---|---|---|---|---|---|
| 结构层 | `@table:objects` | 领域对象、主键与 `Single-Writer` 唯一存储 | `object, id_field, authority_store, derived_views, owner, stateful` | `pipeline_runtime::ontology::ObjectRule` | `Ontology::load` | 常量清单、临时 DTO |
| 结构层 | `@table:relations` | 对象间单向关系与基数 | `from, relation, to, cardinality, direction` | `pipeline_runtime::ontology::RelationRule` | `Ontology::load` | 运行态路由表 |
| 结构层 | `@table:chips` | 全仓唯一芯片注册表（L0/L1/L2） | `chip_id, tier, cold_policy, in_port, out_port, effect, owner, sealed_ref` | 项目唯一注册表切片 | `chip-netlist` | 重复的分模块芯片清单 |
| 裁决层 | `@table:transitions` | 状态机迁移与合法操作投影（`enabled_ops`） | `from, op/on, to/allowed_states, guard/disabled_reason, action` | 静态无 guard：`fsm::TransitionRow<S, E, A>`；带 guard：`table_engine::TransitionRule<S, Op, Facts>`；可操作投影：`fsm::EnabledOpRow<S, O>` | `fsm::{transition_reduce, enabled_ops}` / `table_engine::transition` | 贴成 `@table:decisions` 或手写 `FooTransitionRule` / `FooEnabledOpRule` |
| 裁决层 | `@table:decisions` | 多条件组合决策、区间分桶、重试退避策略 | `when/range/attempt, out/action` | 布尔真值：`flag_lut::FlagRow<O, N>`（配 `IS`/`NOT`/`ANY`）；区间分桶：`lut::RangeBucketRow<K, V>`；重试退避：`timer::RetryBackoffRow<A>` | `flag_lut::decide_flag_row` / `lut::{pla_unique, pla_ordered, range_bucket_lut}` / `timer::retry_backoff_fold` | 常量列表、全 `true` 白名单、KV 映射、状态迁移 |
| 裁决层 | `@table:permissions` | 主体 × 通道 × 目标 × 动作鉴权矩阵 | `actor, channel, target, effect, guard` | 固定 5 列 `PermissionRow`（或 `table_engine::authorize` 消费行） | `table_engine::authorize` | 业务状态迁移、普通路由 |
| 边界层 | `@table:protocols` | wire / HTTP / CLI / UI 键映射、前缀路由、错误码映射、别名归一 | `direction, protocol, wire_key, canonical, target_op` | 前缀路由：`parse_gate::PrefixRouteRow<A>`；别名归一：`identity::AliasRow`；简单映射：`&[(&str, V)]` | `lut::{lookup_unique, lookup_value, map_key_or}` / `parse_gate::prefix_route_lut` / `identity::canonical_key` | 贴成 `@table:ui`、`@table:route` 或 `@table:decisions` |
| 运行层 | `@table:events` | 跨对象异步事件与失败策略 | `event, mode, producer, consumer, target_op, coalesce, on_failure` | 固定 7 列（仅跨边界事件总线启用） | 事件分发执行器 | 局部函数回调 |
| 运行层 | `@table:resources` | 锁、独占资源获取/释放与恢复 | `resource, owner, concurrency_rule, acquire_at, release_at, recovery` | 固定 6 列（仅并发/外部资源启用） | 资源生命周期执行器 | 普通文件路径常量 |
| 运行层 | `@table:config` | 具备多源优先级（CLI > env > file > default）或热载/脱敏治理的运行配置 | `key, type, source_priority, default, hot_reload, sensitive` | 固定 6 列（普通默认值不标表） | 配置装载器 | 硬编码单源默认地址 |

### 2.1 两级表归属（Two-Tier Table Ownership）

表声明按实际复用范围采用两级归属，避免过度集中或静默重复：

- 跨模块共享表：由 2 个及以上模块消费的规则、协议、权限、路由与全局注册表，必须落在 `config/`。
- 单点局部表：仅在单一算子内部使用且无跨模块契约的表，允许就近保留在所属 `operators/` 模块内。
- 全仓重叠拦截：两级归属均纳入全仓小表键值重叠检测（Jaccard `>= 0.60`，或子集 `>= 3` 项且占比 `>= 0.85`），防止 `config/` 与 `operators/` 之间或不同算子之间出现意外重复表。

---

## 3. 统一声明头语法与自定义 Row 准入例外

### 3.1 声明头语法

```text
// @table:<正名> id=<module.name> [object=<Object>] [hit=unique|ordered|all] [direction=<dir>] [initial=<S>] [terminal=<S1,S2>]
```

- Python / Ruby 使用 `# @table:...`。
- `id=<module.name>` 在全仓必须唯一（存量迁移期兼容 `object=<Object> module=<module>` 组合键，但同 `(kind, object, module, kind_attr)` 重复仍判 `TABLE_DUPLICATE_ID`）。
- 离散决策表默认 `hit=unique`（完备且两两互斥）；只有显式存在优先级时才允许标 `hit=ordered`；多行动作计划标 `hit=all`。

### 3.2 自定义 `DecisionRow` 的唯一窄例外

仅在 `@table:decisions` 下，同时满足以下 3 个条件时才允许定义领域专用 `*Row`：

1. 存在 >= 2 个异构非纯布尔条件字段（无法直接用 `FlagRow<O, N>` 的 `[Option<bool>; N]` 或 `RangeBucketRow<K, V>` 表达）。
2. 存在 >= 1 个明确输出/动作字段。
3. 显式声明 `hit=unique|ordered` 并经 `lut::pla_unique` / `lut::pla_ordered`（底层唯一调用 `appsdk-table-engine`）求值。

以下情况一律禁止自定义 `*Row` / `*Rule`：
- 仅 1 个字段的包装 struct（`TABLE_SINGLE_FIELD_WRAPPER`）。
- 纯 2 字段 `(key, value)` 映射 struct（`TABLE_KV_WRAPPER_STRUCT`）。
- 含 `[Option<bool>; N]` 的布尔真值 struct（必须复用 `FlagRow<O, N>`，`TABLE_BESPOKE_FLAG_ROW`）。
- 含 `allowed_states` + `op`、`states` + `op` + `action`，或命名为 `*TransitionRule` / `*EnabledOpRule` / `*TransitionRow` / `*EnabledOpRow` 且挂在 `@table:decisions` 下的 struct（必须迁回 `@table:transitions` 并复用标准类型，`TABLE_BESPOKE_FSM_ROW`）。

---

## 4. 十类标准表写法模板（Rust + TypeScript）

### 4.1 Rust 标准写法

```rust
use pipeline_runtime::ontology::{ObjectRule, RelationRule};
use pipeline_runtime::operators::{
    flag_lut::{decide_flag_row, FlagRow, ANY, IS, NOT},
    fsm::{enabled_ops, transition_reduce, EnabledOpRow, TransitionRow},
    identity::{canonical_key, AliasRow},
    lut::{range_bucket_lut, RangeBucketRow},
    parse_gate::{prefix_route_lut, PrefixRouteRow},
    timer::{retry_backoff_fold, RetryBackoffRow},
};
use table_engine::{authorize, transition, TransitionRule};

// 1. objects
// @table:objects id=app.objects
const OBJECTS: &[ObjectRule] = &[
    ObjectRule::new("Order", "order_id", "orders.db", "order show", "order", true),
];

// 2. relations
// @table:relations id=app.relations
const RELATIONS: &[RelationRule] = &[
    RelationRule::new("Order", "contains", "LineItem", "1..*", "downward"),
];

// 4a. transitions（静态无 guard）
// @table:transitions id=order.fsm initial=Draft terminal=Closed
const ORDER_TRANSITIONS: &[TransitionRow<OrderState, OrderEvent, OrderAction>] = &[
    TransitionRow { from: OrderState::Draft, on: OrderEvent::Submit, to: OrderState::Submitted, action: OrderAction::Persist },
];

// 4b. transitions（带 guard 函数指针）
// @table:transitions id=req.fsm initial=Missing terminal=Revoked
const REQ_TRANSITIONS: &[TransitionRule<State, Operation, Facts>] = &[
    TransitionRule { from: State::Missing, op: Operation::Create, to: State::Active, guard: guard_create },
];

// 4c. transitions（可操作投影 enabled_ops）
// @table:transitions id=order.enabled_ops
const ORDER_ENABLED_OPS: &[EnabledOpRow<OrderState, OrderOp>] = &[
    EnabledOpRow { op: OrderOp::Submit, allowed_states: &[OrderState::Draft], disabled_reason: "NOT_DRAFT" },
];

// 5a. decisions（布尔真值表：强制复用 FlagRow）
// @table:decisions id=verify.empirical hit=unique object=VerificationSkill
const EMPIRICAL_FLAGS: &[FlagRow<EmpiricalVerdict, 6>] = &[
    FlagRow { when: [NOT, NOT, ANY, ANY, ANY, ANY], out: EmpiricalVerdict::Unconfigured },
    FlagRow { when: [IS, NOT, ANY, ANY, ANY, ANY], out: EmpiricalVerdict::RejectMissing },
];

// 5b. decisions（区间分桶：强制复用 RangeBucketRow）
// @table:decisions id=latency.tier hit=unique
const LATENCY_TIERS: &[RangeBucketRow<u64, Tier>] = &[
    RangeBucketRow { min_incl: Some(0), max_excl: Some(100), out: Tier::Fast },
    RangeBucketRow { min_incl: Some(100), max_excl: None, out: Tier::Slow },
];

// 5c. decisions（重试退避：强制复用 RetryBackoffRow）
// @table:decisions id=http.retry hit=unique
const HTTP_RETRY: &[RetryBackoffRow<RetryAction>] = &[
    RetryBackoffRow {
        min_attempt: 1, max_attempt: Some(3), action: RetryAction::Retry,
        base_delay_ms: 200, multiplier_num: 2, multiplier_den: 1, max_delay_ms: 2_000,
    },
];

// 7a. protocols（前缀路由：强制复用 PrefixRouteRow）
// @table:protocols id=wire.prefix direction=req_in
const WIRE_PREFIXES: &[PrefixRouteRow<FrameKind>] = &[
    PrefixRouteRow { prefix: b"PING", action: FrameKind::Ping },
];

// 7b. protocols（别名归一：强制复用 AliasRow）
// @table:protocols id=provider.aliases direction=req_in
const PROVIDER_ALIASES: &[AliasRow] = &[
    AliasRow { alias: "gpt4", canonical: "gpt-4" },
];

// 7c. protocols（简单键值/参数/错误码映射：直接用 tuple 切片，禁止 2 字段包装壳）
// @table:protocols id=query.params direction=req_in
const QUERY_PARAMS: &[(&str, QueryParamKind)] = &[
    ("page", QueryParamKind::Page),
    ("page_size", QueryParamKind::PageSize),
];
```

### 4.2 TypeScript / JavaScript 标准写法

```ts
// @table:transitions id=design.fsm initial=draft terminal=approved
export const DESIGN_TRANSITIONS = Object.freeze([
  { from: "draft", on: "start_round", to: "discussing", action: "open_round" },
  { from: "discussing", on: "approve", to: "approved", action: "lock_design" },
] as const);

// @table:permissions id=auth.matrix
export const AUTH_PERMISSIONS = [
  { actor: "admin", channel: "http", target: "design.approve", effect: "allow", guard: "mfa" },
] as const;

// @table:protocols id=design.status_meta direction=ui
export const DESIGN_STATUS_META = {
  draft: { label: "草稿", tone: "muted" },
  approved: { label: "已批准", tone: "success" },
} as const;
```

（`@table:chips`、`@table:permissions`、`@table:events`、`@table:resources`、`@table:config` 沿 §2 固定列声明；其中 `@table:chips` 规格详表见 [chip-spec.md §10.1](chip-spec.md#101-唯一权威注册表tablechips)。）

---

## 5. 存量项目整改门禁与四波次顺序

### 5.1 原生复用门禁、只读目录检索与机器诊断码

`appsdk verify` 内置 `check_reuse` 步骤（见 [verify.md](chips/verify.md#check_reuse)），原生执行 Table Standard v1（8 条规则）、小表键值重叠检测、Token 骨架相似度检测（Rust + TS/JS）与反行内豁免校验；无需落盘索引即可通过 `appsdk catalog` 实时查询与建基线：

```sh
appsdk catalog search <query>                  # 零落盘实时检索已有表、Chip 与基础算子
appsdk catalog baseline [project] --write      # 为存量项目生成只降不升基线 .appsdk/reuse-baseline.json
appsdk verify [project]                        # 原生运行 check_reuse 门禁并输出复用计数回执

TABLE_TOOL=~/.agents/skills/table-driven-architecture/scripts/table_tool.py
python3 "$TABLE_TOOL" check-standard --root .           # 审计基线（退出码 0，输出分类统计与样本）
python3 "$TABLE_TOOL" check-standard --root . --strict  # 门禁阻断（任意违规退出码 1）
python3 "$TABLE_TOOL" check-standard --root . --json    # 结构化输出供 CI/脚本消费
```

豁免与基线治理：

- 禁止行内豁免：源码注释中严禁写入 `// @reuse:waiver`；`check_reuse` 直接拦截。
- 集中豁免登记：极少数合理例外写入 `.appsdk/reuse-waivers.json`，必填 `fingerprint`、`owner`、`reason`（长度 `>= 12` 字符）。
- 只降不升棘轮基线：`.appsdk/reuse-baseline.json` 仅用于承接存量项目历史债务；缺失时默认零债基线，后续变更只允许基线缩减、禁止新增发现项。

| 诊断码 | 触发条件 | 整改动作 |
|---|---|---|
| `TABLE_ALIAS_DEPRECATED` | 使用了 14 个禁用别名之一 | 替换为唯一正名（复数形式） |
| `TABLE_UNKNOWN_KIND` | 使用了 10 类之外的未知表名 | 归入 10 类正名或去掉 `@table:*` |
| `TABLE_DUPLICATE_ID` | 同仓存在重复的 `id` 或 `(kind, object, module, kind_attr)` | 合并重复声明或赋予唯一 `id=<module.name>` |
| `TABLE_SINGLE_FIELD_WRAPPER` | `@table:*` 指向单字段 `*Row`/`*Rule` 结构体 | 删除包装壳，退回 `const &[T]` |
| `TABLE_KV_WRAPPER_STRUCT` | `@table:*` 指向非标准 2 字段 `(key, value)` 包装结构体 | 退回 `&[(K, V)]` 或复用 `AliasRow` / `PrefixRouteRow` |
| `TABLE_BESPOKE_FLAG_ROW` | `@table:decisions` 使用了含 `[Option<bool>; N]` 的自定义结构体 | 改用 `pipeline_runtime::operators::flag_lut::FlagRow<O, N>` |
| `TABLE_BESPOKE_FSM_ROW` | `@table:decisions` 下声明了状态迁移或 `enabled_ops` 结构体 | 迁回 `@table:transitions` 并复用 `TransitionRow` / `EnabledOpRow` / `TransitionRule` |
| `TABLE_MISCLASSIFIED_CONSTANT_LIST` | `@table:decisions` 标注了 `&[&str]` 或全 `true` 的 `&[(&str, bool)]` | 移除 `@table:decisions`，退回普通 `const` 切片 |

### 5.2 四波次整改顺序

1. Wave 1 — 清理非表：修掉 `TABLE_SINGLE_FIELD_WRAPPER` 和 `TABLE_MISCLASSIFIED_CONSTANT_LIST`，退回普通 `const`。
2. Wave 2 — 纠错分类与别名：修掉 `TABLE_ALIAS_DEPRECATED`、`TABLE_UNKNOWN_KIND` 与 `TABLE_BESPOKE_FSM_ROW`，把 FSM 迁回 `@table:transitions`、协议/UI/键映射迁回 `@table:protocols`。
3. Wave 3 — 合并重复包装壳：修掉 `TABLE_BESPOKE_FLAG_ROW` 和 `TABLE_KV_WRAPPER_STRUCT`，收编进 `FlagRow` / `AliasRow` / `PrefixRouteRow` / `&[(K, V)]`。
4. Wave 4 — 去重锁定：修掉 `TABLE_DUPLICATE_ID`，在 CI 接入 `table_tool.py check-standard --root . --strict`。
