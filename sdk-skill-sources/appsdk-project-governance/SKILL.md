---
name: appsdk-project-governance
description: "AppSDK 项目初始化、配置校验、实证验证环境（appsdk-empirical-verification / verify-<app>）、电路原理网表（chip-netlist）与缺陷修复、合法拆分及新增功能门禁（chip-change-gate）治理审查。查找、组合或调试 Ontology、Chip、基础门与 DAGPipe 固定流水线时，按任务分步加载。"
---

# AppSDK 项目治理

> 治理定义：AppSDK 治理是一个面向多仓库与多 Agent 的可验证治理控制面（Verifiable Control Plane），由两条同等核心的支柱构成：（1）单权威与唯一归属——通过 Single PDP / PEP Separation、Policy-as-Data 与 Functional Core, Imperative Shell 将策略裁决收敛到唯一声明式表引擎（满足 Unique Hit Policy 的完备互斥表），每个功能按 Bounded Context 与 Single-Writer Principle（SSOT）仅在唯一 Aggregate Root 持有并修改状态（防 God-Object），有状态依赖在唯一 Composition Root 装配一次，跨层只穿过唯一 Canonical Port / Narrow Waist 以 Unidirectional Data Flow 交互，关键执行链用 Typestate Pattern 与 Effect System 锁死步骤与副作用边界，红线以 Architectural Fitness Function 固化在 CI 中并用 Mutation Testing 反向检验盲区；（2）实证与形式化验证——每次 Feature 新增与升级必须在 Hermetic Testing 隔离环境中完成 Launch -> Doctor -> Drive -> Evidence -> Cleanup 黑盒实证（更新 features/ 与实测证据、回收资源并验证证据存活，高风险状态机与并发补 Explicit-State Model Checking），最终输出统一的 Software Attestation 供晋级和发布门禁消费。

## 先选任务，只加载需要的层

1. 只做项目初始化或校验时，直接读下方任务表。查询 Chip 时，先按[流水线索引](references/chips.md)选一个业务入口。已知图名与步骤名可以直接查单步。
2. 运行 `appsdk catalog chip requirements.apply` 查看该链的步骤。追加 `recheck_candidate` 只读这一节。无参数只显示索引。无需预读其他文件。
3. 对照 `appsdk dagpipe inspect` 的 `execution` 和 `graphs`。输入有误才回查前一步，输出正确但下游有误才追下一步。涉及跨链调用时再打开被调用链。
4. 选门和编表方式读[基础原语](references/primitives.md)；声明新表或整改存量表前必读[统一表声明规范](references/table-spec.md)（封闭 10 类正名表、禁别名、禁包装壳、强制复用标准泛型 Row）；写代码前先查 18 类 192 个公开基础算子（避免重复开发）——先读[基础算子手册](references/operators.md)（第一层总览+样本），再用 `appsdk catalog operator --search <关键词>` 或 `appsdk catalog operator <分类> [算子名]` 查阅第二层详细手册。要限制相邻输入类型、复用一组步骤或封装子图时，直接读[类型化端口与复合 Chip](references/composite.md)。设计、封装、优化、吸收或进行 WASM 标准封测发布时读[Chip 算子规格](references/chip-spec.md)。调试与审查以真实入口的结果、错误和写入为准。

治理、测试与 CI 使用 AppSDK Table Engine（`appsdk-table-engine`）。Rust 引用同一 Git 修订，其他语言调用同名 CLI。按[全局唯一化](../table-driven-architecture/SKILL.md#全局唯一化)核对来源。提交完整事实和规则，执行返回的计划。验收须证明改表改变公开结果，移除引擎后无法走本地替代路径。拒绝时不得变更业务状态或发送业务通知，只允许合同明确声明的错误审计记录。

骨架（`skeleton`）承担 `Composition Root`、哑 `PEP` 与 `Single-Writer` 状态归属，算子（`operators`）承担零 I/O `Functional Core` 业务行为，配置（`config`）声明 `Policy-as-Data` 规则表与 `Narrow Waist` 端口绑定。用公开入口的真实结果、副作用与隔离实证验收；`appsdk verify` 校验布局、合同及 `verification_skill` 实证门禁，配置通过不替代运行时实证。

| 当前任务 | 第一步 | 完成条件 |
|---|---|---|
| 新建项目 / 引入 AppSDK | §1 建立最小配置 + 按 [appsdk-empirical-verification](../appsdk-empirical-verification/SKILL.md) 生成 `.agents/skills/verify-<app>/` | `appsdk verify .` 通过，且验证 Skill 完成端到端 Launch → Doctor → Drive → Evidence → Cleanup（确认证据跨清理存活） |
| 建立/维护实证验证环境与 Feature 升级更新证据 | 读 [appsdk-empirical-verification](../appsdk-empirical-verification/SKILL.md) | 隔离环境启动（worktree 必走 `--checkout` 隔离）、`Doctor` 体检通过、真实用户路径驱动、更新 `features/`（大项目含 `multi-surface-journeys.md`）与新证据、清理环境并确认证据存活；高风险 FSM/并发补 [formal-verification.md](../appsdk-empirical-verification/references/formal-verification.md) 与 `sync commit` |
| 高风险/跨边界变更评审与性能核验 | 查 grep 盲区（wire format / DB / 时序 / 三跳下游）+ 性能 7 问硬检 | 爆炸半径沿 5 级阶梯跑真代码证明核心安全前提；性能结论含限速器、错误率与 ≥5 次交替复现区间（缺失一律判 `inconclusive`）；重大节点用跨模型盲审 |
| 声明新表 / 整改重复表与包装壳 | 先跑 `appsdk catalog search <query>` 查重，再读 [统一表声明规范](references/table-spec.md) | 仅使用 10 类正名表（禁别名）、遵循两级归属（共享在 `config/`、单点在算子）、复用标准泛型 Row、零行内 `@reuse:waiver`（例外集中到 `.appsdk/reuse-waivers.json`），存量基线走 `.appsdk/reuse-baseline.json`（只降不升），通过 `appsdk verify`（`check_reuse`）与 `appsdk table check-standard` |
| 修改治理路径 | §2 核对表行和实际调用 | 审计覆盖闭合，允许和拒绝都经入口验证 |
| 接入/排查提交前 AST/值流门禁或死代码消融 | 读 [references/commit-gate.md](references/commit-gate.md) | 仓内 `.nncode/checks.toml`（子目录场景含双路径 `allowed_scopes`）就绪，暂存态通过 `nn-code check --repo . --staged ...`（`RC=0`），删除疑似死代码前通过 `nn-code unused --repo . --symbol <sym> --ignore-tests --compact`（仅 `RC=0` 且 `allUnused: true` 可删） |
| 治理代码膨胀 / 配预算 / 锁 Shell 白名单 | 读 [references/anti-bloat.md](references/anti-bloat.md) | 配置 `.appsdk/project.json` 顶层 `zero_debt` 与 `bloat_budget`（新/重写项目设 `"zero_debt": true`）及 `.appsdk/shell-manifest.json`，用 `appsdk verify --emit-shell-rules` 同步 `allowed_scopes`，通过 `appsdk verify`、`chip-netlist build --strict` 三项反膨胀开关、`nn-code check` 与 `nn-code unused` |
| 修改 Chip / 规则表 / 接线 | [chip-spec §8](references/chip-spec.md#8-静态-gate-与动态问题复现--bug-闭环绑定) | 缺陷修复走 `chip-change-gate` 双路红测 → `bind-bug` → `verify-fix --require-registry --enforce-reuse` → `check`；[新增功能](references/chip-spec.md#84-新增功能feature)走 `appsdk requirements apply` → `appsdk requirements verify` → `appsdk requirements show` 确认 `active` → 暂存账本、实现和验收输入的变更 → 按主线共同基点到索引树的净差异核对 Chip 覆盖 → 全部命中项 `record-feature` → 同树逐项 `verify-feature` → `check --staged --commit-msg-file MSG_FILE`（消息列全 ID；`pass_non_chip` 不代表 Feature 已验收）；合法拆分走拆分流程（`record-split` → `verify-split` → `check`，免伪造 `BUG-xxx`）；`chip-netlist build --strict` 零错误 |
| 注册 Chip 与自底向上拆分（L0→L1→L2） | [chip-spec §10–§11](references/chip-spec.md#10-芯片注册制与四道机器检查门禁) | 唯一 `@table:chips` 注册闭合、无 `1-chip` 空壳、`L0` 扇入 ≥ 2 且具备冷策略表，通过 `--require-registry --enforce-reuse` |
| 新写/重构零手写电路（0 手写，全 Table + 算子） | [chip-spec §12](references/chip-spec.md#12-零手写电路原则0-手写全-table--算子驱动芯片本身--电路图) | 使用 `pipeline_runtime::operators` + `@table:*`，标记 `// @chip:circuit-pure`，通过 `--enforce-zero-branch` 零手写 `if`/`match` |
| 生成电路表与四维全局图 | [chip-spec §9](references/chip-spec.md#9-schematic-circuit-netlist-与四维全局自动生成图) | `chip-netlist table` 与 `chip-netlist render --view all` 输出原理电路表、复用指标及 FSM/执行/流程/权限四维 Mermaid 图 |
| 审查交付 | §3 检查目录、内部合同、边界解析和黑盒证据 | 任一红线违反即阻断 |
| 已授权的存量迁移 | §4 先确认替换范围和现有验收 | 新入口通过后才能移除对应旧实现 |

仅维护一份 `.appsdk/project.json`。已废除的四分区、生命周期回执合同、三轴本体审批与填表式 Review 不再启用。

## 0. 禁手写控制流：条件 / 选择 / switch-case / 循环如何写成表

业务分支膨胀几乎都源于手写 `if / else`、`if / else if`、`switch / case`、`for` 与 `while`。纯策略与治理逻辑一律禁止手写下列 5 类控制流，必须收编为声明式静态表 + `pipeline_runtime::operators`（完整签名、边界与四份可复制样本见[基础算子手册](references/operators.md)）：

| 禁止手写的控制流 | 必改的表形态 | 必用 `pipeline_runtime::operators` |
|---|---|---|
| 二元条件与 `Option` / `Result` 分支（`if / else`） | 1-bit 布尔信号 + 选择门 | `cmp::*` + `logic::*` → `mux::{mux2, mux2_owned, mux2_lazy, mux_opt, mux_opt_lazy, mux_result_lazy, gate_opt, demux2, require, require_some, select_result}` |
| 多路阶梯、区间分档与来源回落（`if / else if / else`） | 互斥真值表 / 区间表 / 来源顺序表 | `flag_lut::{FlagRow, FlagRowPolicy, decide_flag_row}`、`lut::{pla_unique, pla_ordered, ordered_rule_decide, cell_eq, range_bucket_lut, source_fallback}`、`mux::{priority_mux*, priority_some*}`、`budget::select_tier_band`、`parse_gate::{first_non_empty, first_non_empty_or}` |
| 枚举、键值、前缀分发与状态切换（`switch / case`、`match`） | 键值表 / 前缀表 / `@table:transitions` | `lut::{map_key_or, lookup_unique, lookup_ordered, dispatch_ordered}`、`parse_gate::prefix_route_lut`、`identity::resolve_canonical_alias`、`fsm::{transition_reduce, enabled_ops, ontology_transition_eval, ontology_enabled_ops}` |
| 集合聚合、去重、分区、排序、分页与区间/图扫描（手写 `for` / `while`） | 通道归约规则表 + 纯集合/图算子 | `fold::{fold_lanes, fold_bools, coalesce_by_key, prioritize_and_take, argmax_by, argmin_by, topk_indices_by, rank_indices_by, filter_rank_indices, diff_keyed_snapshots, paginate_slice}`、`logic::{all, any, none}`、`range::{assemble_contiguous, first_gap, merge_ranges, clip_ranges}`、`graph::{topo_order_cycle_safe, longest_weighted_path}`、`ring_dedup::{idempotent_seen_check, ring_slot_next}` |
| 重试、退避、限流、熔断、心跳、防抖、滞回与阶梯状态循环（手写 `while retry` / 计数器循环） | 退避/阈值表 + 单步纯电路 `(next_reg, control_word)` | `timer::{retry_backoff_fold, cooldown_gate, deadline_remaining_ms, time_window, bucket_start_ms, token_bucket_step, fixed_window_quota_step, circuit_breaker_step, heartbeat_timeout_gate, debounce_latch}`、`ring_dedup::watermark_hysteresis_gate`、`arith::{streak_step, latch_u64, min_latch_u32, min_latch_f64, ladder_step_up, ladder_step_down, ladder_step_down_f64}` |

两条硬边界：

- 循环表化两分法：集合变换、聚合、去重、分区、排序、分页和区间覆盖直接用 `fold` / `range` / `ring_dedup` 与配置表消除循环；重试、退避和长程状态循环抽成单步纯电路 `(next_reg, control_word) = tick(&table, reg, sample)`，外层壳只机械驱动迭代与 IO，严禁在循环体内做二次业务判断。
- 唯一允许手写控制流的边界：最外层薄 IO / 并发锁 / 进程驱动壳的机械派发，以及真正的连续数学或底层编解码算法本身。

## 1. 最小项目配置

在新项目运行 `appsdk init [workspace]` 建立骨架，用 `appsdk verify [project]` 校验。已有项目先读当前配置。字段示例见文末。

按目录项名称治理禁用层。检查声明路径和解析后路径的项目内祖先及业务目录的同级目录。文件系统识别为同一名称的拼写按同一规则处理。独立名称即使共享 inode 或链接目标，也分别裁决。

将 `blackbox_test_command` 设为实际公开入口测试。未配置或旧值为 `true` 时，先补齐实际测试。校验只检查声明和布局，验收须另行运行测试并核对副作用。

AppSDK 引入同时要求正面建制（`skeleton / operators / config` + 源码表 + `chip-netlist`）与实证主义验证（按 [appsdk-empirical-verification](../appsdk-empirical-verification/SKILL.md) 建立 `.agents/skills/verify-<app>/` 及 `features/`）。每次 Feature 新增或升级后，必须同步更新对应 `features/<feature>.md`，在隔离环境中重新采集实证证据，并完成环境清理与证据存活校验。

## 2. 统一表格式与执行

新增或修改治理路径时，按 [表驱动总纲](../table-driven-architecture/SKILL.md) 和[标准列与模板](../table-driven-architecture/references/schema-and-templates.md)维护所属模块的强类型表。沿用已有对象、状态和操作 ID。工具路由、权限目标与迁移共用操作 ID，运行声明绑定真实算子。源码证据按 [nn-code](../nn-code/SKILL.md) 查询并核对候选版本。

按[表驱动总纲 §3](../table-driven-architecture/SKILL.md#3-执行-dag-与行为算子)区分模型和执行。关系、状态、生命周期、协议、事件和协作允许有环，按各自业务规则裁决。单次操作中执行实例之间的因果依赖必须无环，同一算子可以重复调用。

业务入口按表裁决并调用注册算子。采用 DAGPipe 的 Rust 项目使用 `pipeline_runtime` 注册和执行项目算子，
只用 `dagpipe graph validate` 校验执行拓扑。可执行 DAG 以实际运行声明为准，图示由同一声明生成。
最终通过目标项目的公开入口验证提交与拒绝，也核对实际副作用。

### 绕表审计门禁

在候选根目录用 `appsdk table extract --root . --strict` 实时抽取。按 nn-code Skill 查引用和写入。`table query` 只提供已有事实。未抽到执行步骤时，从实际入口核对步骤声明、算子绑定和终点。

合并治理变更前，在现有 CI 或 Review 中执行适用的绕路检查。保留当前表行、受影响路径和审计回执。

- 按表驱动总纲[全局唯一化](../table-driven-architecture/SKILL.md#全局唯一化)和 §4、§5 做双向核算和严格审计。复核 `WILD_STATE_WRITE`、`WILD_STATE_BRANCH` 和实际写入链。Rust 也要从受保护算子反查入口。即使调用同一张表，也要核对输入事实的计算来源、权威写入和表外执行。
- `ASYNC_EVENT_CYCLE` 提示生产者与消费者形成回路。沿同一请求核对触发、消费、状态变化和终止条件。合法请求与回复可以往返。确认无条件自触发、循环等待或执行无法终止时，记录触发边并阻断该路径。
- TS/JS 先从项目 CI 或审查配置定位现行规则。已声明调用边界的项目按 nn-code Skill 执行 `nn-code table audit --repo "$PWD" --rules "$RULES" --staged --strict`，`RULES` 是仓库相对路径。该模式读取暂存的规则、调用方和被导入文件，核对回执的 `staged`、`rules` 和 `coverage.blobs`。审查工作区时去掉 `--staged`。规则变化时分别审原策略和候选策略。合法调用应通过，越界调用应返回 violations，未解析边应返回 incomplete。后两种均阻断。未声明调用边界的目录依赖仍沿项目已有检查，不将调用审计当作全仓依赖证明。
- 保留候选对应的通过回执。禁止依赖、确认绕表、读取失败、未解析的受影响边或缺少覆盖证据均阻断合入。
- Chip / 规则表 / 接线修改门禁：凡命中 `~/.local/bin/chip-netlist` 实时构建之 `file_index` 的文件改动，按 §8 分流：新增功能逐项登记需求并验收，合法拆分按 §8.3 验证，缺陷修复须严格经 `~/.local/bin/chip-change-gate` 闭合执行 `record-repro`（修改前先跑白盒与黑盒双路红测失败）→ `bind-bug`（绑定 `bug_id` 与单一 `root_cause_layer`）→ `verify-fix`（双绿并通过 `chip-netlist build --strict`；已建制仓加 `--require-registry --enforce-reuse`，纯电路文件加 `--enforce-zero-branch`）→ `check`（放行审查与提交）；注册制、L0/L1/L2 自底向上拆分与零手写电路规则见 [chip-spec §8–§12](references/chip-spec.md#8-静态-gate-与动态问题复现--bug-闭环绑定)。

表行读取、绕路审计和公开入口黑盒验证分别提供证据。合入判定使用与候选一致的回执。

反馈时标明首次偏离、影响范围、已发生的写入和恢复条件。工具失败或覆盖不足时保留原错，标明未完成的检查，阻断依赖该证据的合入。独立检查继续。疑似绕表须沿消费链区分观测结果与业务裁决。

## 3. 四条审计硬红线（Review Blocking Gates）

任意一条违反即 **Block Review**，无需填写多节合规表格：

1. **三件套目录形态红线**：业务模块只允许存在 `skeleton`（进程入口、路由分发、核心状态持有）、`operators`（平铺纯业务算子）和 `config`（声明式路由、拓扑与参数表）。凡新增 `ports` / `adapters` / `composition` / `facade` / `dto` 透传层直接打回。
2. **零内部合同红线**：同进程算子间直接传递语言原生数据结构，严禁定义内部 `Envelope` / `Receipt` / `Observation` / `ResultUnion` 包装合同；仅进程外公开协议边界（CLI / HTTP / RPC / 持久化文件）保留最小 Schema。
3. **单点边界解析红线**：仅在外部不可信输入入口做一次解析（Parse at boundary）；同进程内部算子默认信任上游已解析数据，严禁同进程二次 Token/ACL/Scope/Grant 鉴权、严禁写后重读 SHA256 校验、严禁防御性深拷贝/冻结（`Object.freeze` / `structuredClone`）与重复空值断言。
4. **公开入口黑盒唯一验收红线**：只验收公开入口的真实输入→输出/副作用黑盒测试（`blackbox_test_command`）；测试须守双假设判据（破坏用户可观察行为必红、仅重构内部实现保持绿），凡锁死内部调用栈、私有结构或源码字符串的测试一律物理删除。每次 Feature 升级必须同步更新 `.agents/skills/verify-<app>/features/` 并提供清理后仍存活的隔离环境实证证据（严拒“只打开页面”水证据）；命中形式化验证覆盖代码时须核对 `sync commit`，缺失新证据或泄漏测试进程/临时环境直接阻断审查。

## 4. 存量项目旁路重塑步骤

1. **拆门禁锁**：删除旧 `.appsdk/` 回执门禁与锁死内部实现的白盒单测，保留公开入口黑盒测试。
2. **立三件套**：顶层平铺新建 `config/`、`skeleton/`、`operators/`。
3. **抽核心入算子**：将真正执行状态变更与 I/O 的逻辑迁入 `operators/`，丢弃内部 DTO/Port/Adapter 包装、内部二次鉴权与冗余哈希校验。
4. 新公开入口通过黑盒回归后，在同一 PR 中精确删除已被替代的旧目录与内部合同。保留无关内容和他人未交付的修改。

## 5. 配置与命令参考

```json
{
  "project_id": "<id>",
  "skeleton": "src/skeleton",
  "operators": "src/operators",
  "config": "src/config",
  "blackbox_test_command": "<public blackbox command>",
  "verification_skill": ".agents/skills/verify-<app>"
}
```

可用 CLI：
- `appsdk init [workspace]`：生成极简 `.appsdk/project.json`、`AGENTS.md` 与 `src/{skeleton,operators,config}` 骨架。
- `appsdk verify [project] [--emit-shell-rules]`：校验 `.appsdk/project.json` 字段、声明目录存在性、需求账本、反膨胀预算（`bloat_budget`、`zero_debt`、`.appsdk/shell-manifest.json` 与 `.nncode/checks.toml` `allowed_scopes` 交叉校验），通过 `check_verification` 校验 `.agents/skills/verify-<app>/`，并通过 `check_reuse` 原生执行 Table Standard v1、表重叠、Token 骨架相似度、反行内豁免（例外集中于 `.appsdk/reuse-waivers.json`）与只降不升基线（`.appsdk/reuse-baseline.json`）门禁；传 `--emit-shell-rules` 输出从 `shell-manifest.json` 生成的 `allowed_scopes` 规则片段。
- `appsdk catalog search <query>` / `appsdk catalog baseline [project] --write`：零落盘实时检索已有表、Chip 与基础算子，或为存量项目生成只降不升复用基线。
- `appsdk-empirical-verification` Skill（[SKILL.md](../appsdk-empirical-verification/SKILL.md)）：生成与维护 `.agents/skills/verify-<app>/`（隔离启动、只读 Doctor、真实路径驱动、证据留存、安全清理与 Feature 升级更新证据）。
- `appsdk dagpipe operators [--category <分类>] [--name <算子名>] [--query <关键词>]`：输出或检索公开基础门与表算子目录（`pipeline_runtime::operators::BASE_OPERATORS` JSON，含带参数名签名）。
- `appsdk catalog operator [--search <关键词> | <分类> [<算子名> | --full]]`：分层检索并查阅基础算子第一层总览/样本与第二层签名、结构体、边界语义与错误码。
- `appsdk dagpipe ...` / `appsdk requirements ...` / `appsdk memory ...` / `appsdk goal ...`。
- `~/.local/bin/chip-netlist build --root <repo> --strict [--require-registry] [--enforce-reuse] [--enforce-zero-branch] [--enforce-shell-complexity] [--enforce-sealed-ontology] [--enforce-banned-reimpl]` / `table` / `render --view fsm|execution|flow|permissions|all`：实时生成电路原理网表（`appsdk-chip-netlist/v1`）、注册/复用度、零手写分支、Shell 复杂度、密封 Ontology 与禁本地重复实现核心算子（`find_rule`/`eval_pla`/`transition_reduce`/`lookup_unique`/`retry_backoff`）审计（顶层 `zero_debt: true` 时自动启用后三项）、原理电路表与四维全局 Mermaid 视图。
- `~/.local/bin/chip-change-gate record-repro|bind-bug|verify-fix|record-split|verify-split|record-feature|verify-feature|check`：基于 `chip-netlist` 动态 `file_index` 执行 Chip/表缺陷修复的双路红测绑 Bug 门禁、合法拆分或新增功能验收。
- `~/.local/bin/wt-new` / `wt-ship` / `wt-clean`：全局标准 worktree 创建、PR/FF 合流与存量盘点回收入口。
- `appsdk gate install-hook` / `appsdk gate pre-commit`（[references/commit-gate.md](references/commit-gate.md)）：三层提交前门禁（worktree/分支保护 → `nn-code check --repo . --staged [--scope <subdir> --config <subdir>/.nncode/checks.toml] --compact` + `.nncode/checks.toml` → `chip-change-gate` + `appsdk verify`）；保持 `nn-code` 与零依赖 `appsdk verify` 解耦，死代码消融走 `nn-code unused --repo . --symbol <sym> --ignore-tests --compact`。

## Explicit observation layout contract

The optional `observation` string in `.appsdk/project.json` declares the IO boundary role.
It is a project-relative, existing directory, separate from skeleton/operators/config;
absolute paths, dot segments, symlink aliases and overlapping roots are rejected.
For this role only, the exact declared `adapters` boundary is supported. Undeclared
adapters and ports/composition/facade/dto remain forbidden. Do not infer a role from
AGENTS prose or directory/project names. Keep boundary IO separate from policy and
orchestration. `verify` checks layout, not semantic purity or blackbox behavior.
Adoption is a consumer-owned declaration migration and creates a new source seal.
Run netlist and verify on that same seal; never join old netlist evidence to a new
verify result. Existing consumers without this optional field retain prior behavior.
