# 怎样选择与连接 Chip

查业务事实先读[流水线索引](chips.md)。只需一个门时读第一节。新增固定链读第二节，状态与持久化再读第三节。Chip 的标准封装、表输入优先、指针/共享内存数据面与吸收规则读[Chip 算子规格](chip-spec.md)。示例基于 Rust 包 `pipeline_runtime`。

## 1. 一个决定用哪个门

| 原语 | 输入与输出 | 失败边界与验证 |
|---|---|---|
| `gate::require` | 布尔条件和静态错误码 → `Result<(), &str>` | 条件为假时原样返回错误码。用 `?` 传播后验证未调用写入函数。条件来自已裁决的事实。 |
| `gate::select` | 选择信号、一个可移动的输入和两个 `FnOnce` → 所选分支的同类型结果 | 只有选中函数消费输入。把 IO 放进闭包，传参前执行的表达式不会延迟。反例让未选分支触发 panic。 |
| `gate::compose` | `I → Result<M,E>` 和 `M → Result<O,E>` → 可嵌套的 `Fn(I) → Result<O,E>` | 第一步失败直接传出 E。两端类型不匹配会编译失败。适合算子内转换，跨阶段必经写入保留独立节点。 |
| Rust 的 `&&`、`||`、`!` | 布尔输入 → 布尔输出 | 与和或短路。不要在条件里二次解释表引擎已选定的操作。 |

### 1.1 全局基础算子库（`pipeline_runtime::operators`）

所有项目的纯策略电路必须优先复用 `pipeline_runtime::operators`（亦可在 crate 根直接导入 `pipeline_runtime::{logic, mux, cmp, arith, lut, gate, flag_lut, fold, timer, ring_dedup, geometry, parse_gate, fsm, range, identity, budget, graph}`；零 IO、领域无关），严禁在业务 crate 内手写重复逻辑或散落的 `if` / `match` 分支。无需查看源码即可调用：先读[基础算子手册（分层参考与样本）](operators.md)（第一层总览与三大样本），再用 `python3 scripts/operator.py --search <关键词>`、`python3 scripts/operator.py <分类> [算子名]` 或 `appsdk dagpipe operators [--category <分类>] [--name <算子名>] [--query <关键词>]` 查阅第二层带参数名签名、结构体定义、边界规则与错误码。试点样板：`zterm/rust/crates/zterm-network`、AppSDK `rust/src/operators/requirements/tables.rs` 与 `rust/src/operators/communication/bug_update.rs`。

| 子模块 | 原语 | 职责与门级等价语义 |
|---|---|---|
| `logic` | `not`、`and`、`and3`、`and4`、`or`、`or3`、`or4`、`nand`、`nand3`、`nor`、`nor3`、`xor`、`xnor`、`implies`、`enable`、`all`、`any`、`none`、`SignalBus<N>` | 组合逻辑门与固定宽度布尔信号总线 |
| `mux` | `mux2`、`mux2_owned`、`mux2_lazy`、`mux4`、`mux_opt`、`gate_opt`、`demux2`、`require`、`select_result`、`priority_mux`、`priority_mux_owned`、`priority_mux_lazy`、`priority_some`、`priority_some_owned`、`require_some`、`mux_opt_lazy`、`mux_result_lazy` | 无分支多路选择器、无需 `Copy` 的 `Option`/`Result` 选择与惰性折叠、带来源键优先级回落、分路器与守卫门 |
| `cmp` | `eq`、`ne`、`lt`、`le`、`gt`、`ge`、`in_range_incl`、`in_range_half_open`、`elapsed_ge`、`is_some`、`is_none`、`approx_eq_f64` | 采样比较器与有限浮点近似相等检测 |
| `arith` | `clamp_u32`/`u64`、`min`/`max`、`scale_ratio_u32`、`ema_u64`、`streak_step`、`latch_u64`、`min_latch_u32`、`ladder_step_up`/`down`、`finite_or`、`positive_finite`、`ema_f64`、`min_latch_f64`、`ladder_step_down_f64`、`safe_ratio_u64`、`safe_percent_u64`、`safe_bps_u64`、`CounterDeltaMode`、`counter_delta_f64`、`rate_per_sec_f64`、`ratio_f64`、`mean_scaled_f64`、`clamp_f64`、`RoundMode`、`round_decimals_f64` | 整数与有限安全 `f64` 钳位/取整、计数器差值/速率/比率/均值、除零安全比例/百分比/基点、EMA、同步锁存器、计数寄存器与阶梯步进 |
| `lut` | `pla_unique`、`pla_ordered`、`lookup_unique`、`source_fallback`、`map_key_or`、`dispatch_ordered`、`cell_eq`、`ordered_rule_decide`、`lookup_ordered`、`range_bucket_lut` | 基于共享 `table_engine` 的 PLA 真值表、有序规则兜底裁决、有序行引用、左闭右开区间分桶、通配符单元格匹配、有序来源回落与成对动作分发（歧义或未命中一律 Fail-Closed） |
| `flag_lut` | `FlagRow`、`FlagRowPolicy`、`FlagRowTable`、`Tagged`、`IS`/`NOT`/`ANY`、`decide_flag_row` | 固定宽度布尔事实向量 PLA 查表与透明载荷透传（替代业务局部 `l0_chips.rs`） |
| `fold` | `LaneFold`（`Max`/`Min`/`Sum`/`CountTrue`/`AnyTrue`/`AllTrue`）、`LaneFoldRule`、`fold_lanes`、`fold_bools`、`argmax_by`、`rank_indices_by`、`coalesce_by_key`、`prioritize_and_take`、`argmin_by`、`topk_indices_by`、`paginate_slice`、`filter_rank_indices`、`KeyedDiffKind`、`diff_keyed_snapshots` | 表配置批量通道归约、布尔线束归约、保序按键去重合并、双层优先截取、确定性极值选择、过滤稳定排序、快照差异、Top-K、分页切片与保序索引排序 |
| `timer` | `cooldown_gate`、`retry_backoff_fold`、`heartbeat_timeout_gate`、`debounce_latch`、`token_bucket_step`、`deadline_remaining_ms`、`fixed_window_quota_step`、`circuit_breaker_step`、`time_window`、`bucket_start_ms` | 冷却门控、统一时间窗口、欧几里得时间桶起点、表驱动指数退避、心跳超时连击、防抖锁存、整数令牌桶、截止时间、固定窗口配额与三态熔断器 |
| `ring_dedup` | `idempotent_seen_check`、`watermark_hysteresis_gate`、`ring_slot_next`、`idempotent_marker_classify` | 环形去重、高低水位施密特滞回流控、游标推进与幂等内容标记分类 |
| `geometry` | `RectI32`、`GridCell`、`norm_to_rect_px`、`clamp_rect_inside`、`grid_pack_cells`、`aspect_fit_rect`、`align_even_u32` | 归一化触控坐标映射、边界约束、网格分格、等比居中适配与偶数像素对齐 |
| `fsm` | `EnabledOpRow`、`EnabledOp`、`enabled_ops`、`TransitionRow`、`TransitionOut`、`transition_reduce`、`ontology_transition_eval`、`ontology_enabled_ops` | 状态机启用算子投影、Ontology `Transitions` 评估与投影、Fail-Closed 转移归约 |
| `range` | `RangeU32`、`assemble_contiguous`、`first_gap`、`revision_expired`、`merge_ranges`、`clip_ranges` | 半开区间连续覆盖验证、缺口规划、区间合并/裁剪与旧帧修订过期 |
| `identity` | `AliasRow`、`canonical_key`、`key_eq`、`find_key_index` | 规范身份键别名解析与大小写折叠匹配 |
| `budget` | `TierRow`、`fit_pixel_budget`、`select_tier` | 像素预算等比缩放与唯一指标档位选择 |
| `graph` | `TopoOrder`、`WeightedPathResult`、`topo_order_cycle_safe`、`longest_weighted_path` | 环安全确定性 Kahn 拓扑排序与 `u128` 饱和加权最长路径 DP |
| `parse_gate` | `PrefixRouteRow`、`prefix_route_lut`、`bounds_slice_gate`、`magic_header_check`、`ipv4_in_cidr`、`has_delimited_token`、`first_non_empty`、`first_non_empty_or`、`truncate_chars`、`contains_any`、`strip_prefix_gate`、`split_kv_pair`、`parse_bounded_u64`、`parse_ipv4_octets`、`extract_url_host`、`split_host_port`、`parse_duration_ms`、`normalize_rel_path`、`path_within_prefixes`、`parse_semver_core`、`split_chunks`、`reassemble_chunks` | 字节前缀唯一路由、防溢出零拷贝切分/分块重组、魔数帧头校验、IPv4 解析/CIDR、URL 主机/端口拆分、时长/SemVer 解析、相对路径规范化/前缀作用域、词元检测、非空文本回落与单遍 UTF-8 截断 |

推荐形态（门级组合信号 + PLA 真值表 + 同步寄存器）：

```text
采样输入 -> cmp/logic (SignalBus) -> lut::pla_unique / @table:transitions -> mux/arith -> (下一寄存器, 控制字)
```

纯策略电路文件在顶部标注 `// @chip:circuit-pure`，并通过 `chip-netlist build --root . --strict --enforce-zero-branch` 与 `chip-change-gate ... --enforce-zero-branch` 静态拦截非测试 `if` / `match` 分支。完整新写与重构规范见[Chip 算子规格 §12](chip-spec.md#12-零手写电路原则0-手写全-table--算子驱动芯片本身--电路图)。

## 2. 什么时候编表

固定线性链若每步只产生一个下一步输入或返回错误，优先用[类型化端口与复合 Chip](composite.md)。中途需要通过 `Break` 成功返回的链继续用下方显式状态接口。

| 接线何时确定 | 调用方式 | 可复用的结果 |
|---|---|---|
| 构建时已确定 | `#[appsdk_chip_compiler::compile_chips]` 和 `StaticChain::bind_chips` | 宏把接线交给 DAGPipe 校验，按端口排序并由 Rust 常量求值固化。运行时传递请求与上下文。 |
| 进程内第一次加载时确定 | 每个固定声明一个 `FixedChips<N>`，调用 `bind_chips` | 同一槽保存拓扑或首次编译错误。再次绑定时核对声明。请求和锁只随当前调用传递。 |
| 输入决定接线且会变化 | 独立函数 `ontology::bind_chips` | 每个版本编译一次，持有 `CompiledChain` 供同版重复运行。分支汇合用通用 Graph 与 Runtime。 |

本机 SDK 根目录可通过 `dagpipe` 的安装输出确认。将 `pipeline_runtime` 的 Cargo 路径设为该根目录，`appsdk-chip-compiler` 路径设为其下的 `src/chip-compiler`。两者使用同一份 SDK。给工厂函数加属性，末尾直接返回绑定调用或 `Ok(绑定调用)`。图名、节点名和端口用字符串字面量。输入数组写成字面量，每行用 `Chip::new(名称, 输入端口, 输出端口, 效果, 函数)`。声明顺序可打乱。

```rust
use appsdk_chip_compiler::compile_chips;
use pipeline_runtime::ontology::{Chip, Effect, StaticChain};
use std::ops::ControlFlow::{Break, Continue};

#[compile_chips]
fn measure<'a>() -> StaticChain<(), &'a str, usize, 2> {
    StaticChain::bind_chips("measure", "text", "count", [
        Chip::new("length", "trimmed", "count", Effect::Pure,
                  |_, s: &str| Ok(Break(s.len()))),
        Chip::new("trim", "text", "trimmed", Effect::Pure,
                  |_, s| Ok(Continue(s.trim()))),
    ])
}
fn main() {
    assert_eq!(measure().run(&(), " abc "), Ok(3));
}
```

`StaticChain<C,S,O,N>` 的参数依次为上下文、移动的状态、终点结果和节点数。每步读取 `&C` 并消费 S。返回 `Ok(Continue(S))` 推进，`Ok(Break(O))` 立即结束，`Err(String)` 原样中止。示例计算字节数。将 trimmed 改为一个未生产的端口，构建必须失败。执行顺序和声明效果可用 `inspect()` 核对。它不记录某次请求是否提前返回。

## 3. 怎样接入 Ontology

命令词与剩余参数的拆分复用 `catalog::bind_command`。传入字符串迭代器和一次查表函数，返回原命令词、命中结果与未消费的尾部迭代器。无词时不查表。空字符串、未知命令和别名保留给各业务入口按自己的规则处理。

| API | 输入、产物与核验 |
|---|---|
| `Ontology::load` | 对象表和关系表生成索引。重名、悬空对象或非法基数在加载时拒绝。 |
| `Catalog::bind` | 将整张 Operation 表与模型绑定。主命令与别名共用绑定，任一无效关系或歧义都会阻止整表启用。`resolve` 未命中返回 None。 |
| `Operation::bind` | 单个操作与模型绑定产生 BoundOperation。只有绑定结果可通过 `invoke` 调用。执行端不重新选择函数。 |
| `relation(...).bind(direction)` | 源、关系、目标和方向得到 BoundRelation。写入方持锁后按变更后的独立对象数调用 `check_count`。若 `needs_count()` 为假可跳过无上限扫描。 |
| `Ownership::load` / `keys` | 解析向下的 owns 关系和父子 ID 字段，按字段取两个非空字符串。字段取值不证明实例数量合规。 |
| `actions` / `transitions` | 有状态对象按键选择动作，或按当前状态和操作选迁移。前者返回操作，后者用本次事实检查 guard 并返回目标状态。检查缺键、同键冲突与拒绝时无业务写入。 |

效果标注按实际边界选。Pure 只计算，Read 读取外部事实，Write 改变持久状态或获取写锁，External 触及外部系统或进程。声明仅供检查。验证写入链时分别观察拒绝前、提交后及投影失败时的真实数据。
