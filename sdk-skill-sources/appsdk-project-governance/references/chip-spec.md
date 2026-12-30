# Chip 算子规格（Chip Spec）

本规格是 Chip（原子算子芯片）与 CompositeChip（复合芯片）的唯一权威定义。所有需要复用、封装、组合、高频执行或后续可被吸收的业务算子，均按本规格设计、实现与审查。

## 1. 定位与三大基本特征

Chip 是完成单一可独立验证职责的执行单元；CompositeChip 是由基础门与连线组合已有 Chip 形成的子图模块。两者均须具备以下三个特征：

1. **可共用性（Reusability）**：具备稳定且边界清晰的能力语义。跨项目共享的 Chip 必须能代表一类通用能力或应用范式（如流水线编排、Agent 推理循环、协议编解码），而非单一项目的业务流程语义。同一语义只保留一份唯一实现；跨调用方或跨实例复用时只替换输入表或实例数据，禁止按业务场景复制实现，禁止在算子内部挑选业务下游。
2. **可封装性（Encapsulation）**：隐藏内部算法、中间阶段、私有连线类型（如 `__ChipWire`）与私有状态，对外只暴露明确端口、错误契约与声明效果（`Effect`）。调用方只依赖公开契约，不得读写内部状态或构造中间产物。
3. **可组合性（Composability）**：CompositeChip 对外暴露与原子 Chip 同构的端口契约，支持多层嵌套而上层不穿透子图。固定线性拓扑在构建期完成端口连线与类型检查；存在多入口、扇出并行或动态分支时，通过声明式 DAG 组合，不手写平行调度代码。

## 2. 标准封装规格与形态收敛

### 2.1 标准四槽契约

| 槽位 | 角色与内容 | 约束 |
|---|---|---|
| 冷输入槽（`&Table / &Context`） | 只读编译表、规则表、静态配置、共享只读句柄 | 在构建期或加载期准备一次，以不可变借用或共享句柄传入；禁止随每次热调用重新解析或克隆 |
| 热输入槽（`Input / Handle`） | 当次调用的变化事实、对象键、借用切片、可变缓冲区所有权或共享内存句柄 | 紧凑传递；禁止按值拷贝大载荷或将整棵配置树混入热输入 |
| 输出槽（`Output`） | 紧凑计算结果、原地变更后交出所有权的缓冲或输出句柄 | 类型须表达明确业务语义，同形异义（如不同 ID 或许可）使用独立类型区分 |
| 错误槽（`Error`） | 明确的失败与拒绝契约 | 区分业务拒绝与系统故障；禁止吞错或静默 fallback。若 `TypedChip` 固定的 `Err(String)` 粒度不足，在 `O` 中显式承载类型化业务 `Result` |

### 2.2 必选元数据与安全边界

每个公开 Chip 必须具备可核对的契约元数据：

- 稳定算子标识（及版本，适用动态注册时）与输入/输出语义端口。
- 声明效果（`Pure` / `Read` / `Write` / `External`）与重放属性（纯计算默认 `Replayable`，有外部副作用默认 `RequiresConfirmation`）。
- 并发安全声明（`Send + Sync`），纯计算 Chip 不得持有未受保护的可变全局状态。

### 2.3 标准封装 vs 禁止的运行时壳层

| 类别 | 允许（标准零成本封装） | 禁止（运行时冗余壳层） |
|---|---|---|
| 边界与类型 | 编译期端口类型区分（如 `Newtype` / 授权凭证）、`#[compile_chips]` 生成的零成本连线、`StaticChain` / `CompositeChip` 公开契约 | 同进程内新增 `ports/`、`adapters/`、`composition/`、`facade/`、`dto/` 透传目录（违反[治理红线](../SKILL.md#3-四条审计硬红线review-blocking-gates)） |
| 内部传参 | 同进程原生数据结构、借用切片、`Arc<T>`、所有权 move、共享内存句柄 | 同进程内部包装 `Envelope` / `Receipt` / `Observation` / `ResultUnion` 或深拷贝序列化 |
| 校验位置 | 外部不可信边界做一次解析与鉴权 | 同进程算子间重复鉴权、防御性 `clone` / `freeze`、写后重读 SHA256 校验 |

### 2.4 三套 Rust 算子形态的收敛边界

1. **线性强类型链（首选）**：每步成功产出下一步输入、失败即中止时，使用 `#[compile_chips(typed)]` 与 `TypedChip` / `CompositeChip`。
2. **显式提前返回链**：仅当链中步骤需要以 `ControlFlow::Break(O)` 提前成功返回时，使用 `StaticChain`。
3. **通用动态图算子（受限使用）**：`dagpipe::Operator`（基于 `serde_json::Value`）仅用于低频编排、多分支/扇出动态图或冷路径；严禁在高频热路径或大载荷数据面上通过 `serde_json::Value` 往返传递。

## 3. 表输入优先规则

1. **离散规则全部表化**：状态迁移、权限矩阵、路由映射、阈值分支、多版本参数与错误恢复策略，必须从只读表或构建期编译表通过冷输入槽注入，由共享 `table_engine` 唯一裁决。
2. **算子体只留核心动作**：Chip 内部仅保留连续数值计算、确定性编解码、索引查找或原子 IO。修改表中的一行规则必须直接改变公开结果，无需重写 Chip 逻辑。
3. **基础算子全局复用强制规范**：跨项目通用的组合逻辑门、多路选择器、比较器、寄存器锁存、EMA、阶梯步进与 PLA 真值表查表必须统一复用 `pipeline_runtime::ontology::operators`（`logic` / `mux` / `cmp` / `arith` / `lut`），禁止各项目重复实现或手写命令式 `if` / `match` 策略分支。全局参考样本工程：`zterm/rust/crates/zterm-network`（零手写分支 CI 门禁 + 门级电路 + `@table:decisions` / `@table:transitions` + `#[compile_chips(typed)]`）。
4. **冷热分离准备**：静态规则与固定接线在构建期编成静态表或函数；部署/加载期确定的规则在加载时编译一次并共享只读句柄；禁止在每次请求热路径中扫描或重解析整张规则表。

## 4. 指针输入、零拷贝与共享内存数据面

### 4.1 进程内（Rust / 同进程内存）

Rust `#[compile_chips(typed)]` 与 `StaticChain` 的栈枚举及具体细节见[复合 Chip 内存与零拷贝约束](composite.md#4-内存与零拷贝约束)，核心要求如下：

1. **只读大对象走借用或共享句柄**：长历史、配置、规则表、静态前缀、Schema 等大体积只读事实放进 `&C`、带生命周期借用 `Port<'a>` 或 `Arc<T>`；严禁在调用 `run` 前为凑 owned 结构对大集合或大文本执行 `.clone()`。
2. **可变大缓冲走所有权 move 与原地变更**：需要追加、过滤或截断的大缓冲区按所有权 move 进链并在算子内原地修改后再 move 返回，禁止每步重分配整份 `Vec` 或 `String`。
3. **紧凑 Port 体积与短链**：中间 Port 只放元数据、指针或句柄（大结构体改走 `&C`、`Box<T>` 或 `Arc<T>`，单 Port 建议控制在约 128 字节内）；单条线性链保持短小（通常 2–4 步），不为微小字段变换硬拆节点。
4. **直写序列化**：协议或外部输出 Chip 直接消费借用结构体（持有 `&'a str` / `&'a [T]`）写入目标缓冲，禁止先构建中间 `serde_json::Value` DOM 再二次序列化。

### 4.2 跨语言 / 跨进程边界（FFI / Shared Memory / Arena）

1. **大数据留在共享内存或 Arena**：大载荷（图像、音视频帧、大文本语料、批量张量或长日志）存放在共享内存（`shm` / `mmap`）、统一 Arena 或外部对象存储中；Chip 端口只传递轻量句柄（`region_id + offset + len + generation` 或只读切片指针）。
2. **明确租约与唯一释放**：句柄须声明只读租约或独占可变切片所有权，由唯一 `finalize` / RAII owner 负责回收，禁止悬空指针与未同步并发写。
3. **禁止热路径跨进程序列化或拉起子进程**：高频/大载荷路径不得将大对象序列化为 JSON 字符串跨边界往返，也不得逐次启动外部 CLI 进程求值。

### 4.3 零拷贝核对点

审查或压测时核对：入口无大对象 `.clone()`、热路径 Port 无大快照内嵌（必要时用 `std::mem::size_of` 断言）、编码无中间 DOM 复制、跨边界只传句柄，并以真实载荷复核峰值内存。

## 5. 快速处理与执行约束

1. **零额外开销目标**：纯计算热路径 Chip 应达到零堆分配（或复用调用方预分配缓冲）、零序列化、无内部可变全局状态、无隐式锁竞争。
2. **锁与并发边界**：纯算子保持无锁可重入；需要持锁或外部副作用的 Chip，其锁获取与唯一释放留在薄骨架的 `finalize` 收口点，不在热路径 Chip 内私自加全局锁或阻塞 IO。
3. **编译折叠演进**：规则固定时优先采用构建期编译的专用函数与静态只读数据。当前 `StaticChain` 仍通过函数指针数组与 `__ChipWire` 枚举分步分发，属于过渡形态；高频热路径应向构建期静态内联展开演进以消除间接跳转与标签分支。
4. **性能实测基线**：涉及引擎、编译形态或热路径的改动，必须在同机、同等优化构建、相同规则规模与真实输入分布下对比变更前后吞吐、P50/P95/P99 延迟及峰值内存；缺少前后对比或确认回退时不得切换热路径。

## 6. 后续吸收规则（Absorption Lifecycle）

业务侧编写的 Chip 应以“先独立封装验证，确认具备类别泛化性后再按半径吸收，否则留在业务层”为演进准则。

### 6.1 泛化性与可吸收前置条件（缺一禁止吸收）

一个业务 Chip 必须同时满足以下四条才具备可吸收性；第 1 条为硬门禁，不满足则无吸收价值：

1. **类别泛化性（第一硬门禁，一票否决）**：必须能够代表某一类通用应用或通用使用范式（如流水线编排、Agent 推理循环、协议编解码/网关、流式事件处理、上下文与预算控制等），在去除原项目专属文案、私有头与特化字段后，仅靠替换冷输入表和宿主边界即可服务该类多个独立应用。不能代表一类通用使用、仅服务单一产品流程的 Chip 无吸收价值，严禁吸收。
2. **无私藏状态与隐式依赖**：不持有业务私有全局状态，不暗中穿透外部存储或绑定特定业务框架。
3. **规则已全部表化**：所有离散条件、阈值、路由、提示词模板与模型参数均已外置为冷输入表，算子本身只剩通用机械动作。
4. **符合标准四槽与零拷贝签名**：端口使用紧凑值或指针/句柄，效果边界清晰。

### 6.2 吸收分层落点（按泛化半径归口）

| 归口层级 | 适用泛化半径 | 准入内容与边界 |
|---|---|---|
| **通用底座层**（AppSDK / DAGPipe / Table Engine） | 跨一切应用类别通用的底层机制 | 基础门、零分配查表、编译连线、目录导出；禁止混入具体领域协议、模型厂商细节或业务文案 |
| **类别共享芯片包**（Archetype Chip Pack，如推理类、流水线类、协议网关类） | 代表某一类通用应用或使用范式的标准 Chip | 吸收进 AppSDK 后经标准封测，在 `chips/sealed/` 下发布为不可变 `.wasm` 封测产物供多个项目按需加载，不污染非同类项目的底座依赖 |
| **业务私有层**（禁止吸收） | 仅表达单个项目的产品流程、角色文案或特定会话策略 | 保留在业务仓库，或按冗余治理降级为业务表行与普通函数 |

### 6.3 三条标准吸收路径

| 吸收路径 | 触发信号 | 吸收动作 | 验收与清理 |
|---|---|---|---|
| **原语吸收** | 满足泛化性门禁，能代表一类通用应用或使用范式，并在 2 个及以上独立消费者/业务域存在同构需求 | 剥离原项目专属名称、文案与特化字段后，提炼并吸收进通用底座或对应类别共享芯片包 | 公共契约与去特化校验通过后，物理删除各业务侧重复实现，改为直接复用 |
| **表驱动合并吸收** | 多个业务 Chip 骨架一致，差异仅在于规则、映射或阈值参数 | 合并为“1 个通用表驱动 Chip + N 份静态数据表”，通过冷输入注入不同表 | 验证改表行即可切换原业务行为且结果一致后，物理删除原特化 Chip |
| **编译期折叠吸收** | 一组 `CompositeChip` 或 `StaticChain` 拓扑完全静态固定且无运行时变体 | 由编译器在构建期将其折叠内联为直接静态调用链与常量表，消除中间分发开销 | 同负载验证结果一致且延迟/内存不回退后，移除运行时包装与冗余中间状态 |

### 6.4 吸收验收与收口原则

1. **泛化性实证**：吸收前须明确所代表的应用或使用类别，给出至少 2 个独立应用/场景的映射，并验证在不改 Chip 代码、只替换冷输入表与宿主边界的前提下可自洽运行且零单项目残留。
2. **仓内封测与公开入口验收**：先经仓内标准 WASM 封测入口（`scripts/seal-wasm-chip.sh`）验证合法路径、零副作用拒绝与性能基线，并封为不可变版本后，再由消费者通过真实公开入口验收。
3. **物理清理收口**：封测发布与消费者验收通过后，在同一变更中物理删除业务仓被吸收的旧源码与旧接线，严禁保留新旧双轨共存。

## 7. 标准封测与 WASM 不可变封装发布（Sealed WASM Release）

吸收进 AppSDK 仓库的通用 Chip 统一按“仓内吸收 → 标准封测 → 不可变 `.wasm` 封装发布”推进。业务代码只加载已封测版本，禁止在业务侧修改已封测芯片逻辑。

### 7.1 吸收进仓与封测发布流程

1. **泛化性与技术准入**：通过 §6.1 全部四条前置门禁，确认能代表一类通用应用或通用使用范式。
2. **吸收进仓**：在 AppSDK 仓库的 `chips/<chip-id>/` 下建立独立隔离包（携带独立 `[workspace]`、零业务仓依赖）及 `conformance.json` 封测声明，不混入 `rust/` 主 CLI 核心。
3. **仓内执行标准封测**：运行 `bash scripts/seal-wasm-chip.sh chips/<chip-id>`，依次执行原生 Rust 单元测试、编译 `wasm32-unknown-unknown` 产物，并由标准封测执行器验证 6 项硬门禁：
   - 零 Host Import 沙盒纯度（`WebAssembly.Module.imports(mod).length === 0`，物理保证 `Effect::Pure`）；
   - 契约与确定性（同输入重复调用输出字节完全一致）；
   - 表驱动控制权与跨类别泛化（固定热输入只换冷输入表即可切换行为，且至少覆盖 2 个独立领域冷表复用）；
   - 共享线性内存零重复拷贝与零页增长（冷表常驻线性内存、输出缓冲复用、热调用期间内存页不增长）；
   - 性能基线（记录固定迭代次数下的吞吐与 P50/P95/P99 微秒延迟）；
   - 故障与越界输入 Fail-Closed 注入（空输入、畸形表、重复键、无命中、过小输出缓冲、空指针等全部返回显式负错误码且不污染输出缓冲，不发生 WASM trap）。
4. **封装发布为不可变 `.wasm`**：执行 `bash scripts/seal-wasm-chip.sh chips/<chip-id> --seal chips/sealed`，生成 `chips/sealed/<chip-id>/<version>/<chip-id>.wasm` 与 `manifest.json`。若同版本目录已存在，封测脚本直接报错 `SEALED_VERSION_ALREADY_EXISTS` 拒绝覆写。任何芯片逻辑改动必须升级新版本并重新通过全部封测。
5. **业务侧切换与旧源码退场**：消费者通过只读 `.wasm` 加载已封测版本并经真实公开入口验收后，物理删除业务侧旧源码副本。

### 7.2 标准 WASM 线性内存 ABI（`appsdk-chip-wasm/v1`）

吸收进 AppSDK 的纯计算 `.wasm` Chip 统一采用 `wasm32-unknown-unknown`（`cdylib`），零 WASI 与 Host Import，并导出以下标准符号：

| 导出符号 | 签名 | 职责与内存语义 |
|---|---|---|
| `memory` | 导出线性内存 | 宿主与芯片共享同一块线性内存，只传偏移指针与长度 |
| `chip_abi_version` | `() -> u32` | 固定返回 `1`（标识 `appsdk-chip-wasm/v1`） |
| `chip_alloc` | `(len: u32) -> u32` | 分配线性内存区间，供宿主写入常驻冷表、热输入与可复用输出缓冲 |
| `chip_dealloc` | `(ptr: u32, len: u32)` | 释放宿主显式申请的线性内存区间 |
| `chip_eval` | `(table_ptr: u32, table_len: u32, input_ptr: u32, input_len: u32, out_cap_ptr: u32, out_cap_len: u32) -> i64` | 复用常驻只读冷表 `(table_ptr, table_len)` 处理热输入并写入预分配输出缓冲 |

`chip_eval` 返回值契约：
- 返回 `>= 0`：实际写入输出缓冲的字节数。
- 返回 `< 0`：显式 Fail-Closed 错误码，禁止改写输出缓冲任何字节（`-1` 非法指针或越界、`-2` 冷表格式非法、`-3` 热输入格式非法、`-4` 输出缓冲容量不足、`-5` 规则拒绝或未命中）。

### 7.3 不可变性与版本演进边界

- 已封测发布的 `<chip-id>@<version>` 一旦落盘即为不可变产物；禁止在已有版本上热补丁或跳过封测覆盖产物。
- 日常开发期只跑标准封测，不在提交前额外维护哈希台账；正式封测 release 通过版本目录不可变性与封测门禁保证产物一致性。

---

## 8. 静态 Gate 与动态问题复现 / Bug 闭环绑定

### 8.1 缺陷修复顺序（Red -> Bug -> Fix+Green -> Gate）

所有命中「电路网表（`chip-netlist`）」索引文件的变更（含 Chip 算子、电路接线、Ontology、FSM 迁移表、权限表、冷输入表、Sealed WASM 宿主适配），按变更目的分流：合法拆分见 §8.3，新增功能见 §8.4。缺陷修复必须严格按以下四步闭合执行：

1. **双路红测复现（`record-repro`）**：在修改任何受控源码或登记 Bug 前，必须先运行至少 1 条白盒测试命令与 1 条黑盒真实入口测试命令，且两条命令均须失败（`exit != 0`）。禁止“只看代码猜原因”直接开修或无红测填 Bug。
2. **绑定 Bug 与根因分层（`bind-bug`）**：基于已落盘的 `repro_red` 回执绑定唯一 `bug_id` 与单一 `root_cause_layer`（`ontology` / `fsm_transition` / `permission` / `cold_table` / `chip_operator` / `circuit_wiring`）。未经过红测的回执禁止进入 `bug_bound`。
3. **修复并双绿验证（`verify-fix`）**：完成修复后重跑白盒与黑盒命令（须双绿 `exit == 0`），并自动运行 `chip-netlist build --strict` 确认零拓扑错误，生成 `appsdk-chip-change-receipt/v1`（`phase: verified_green`）。
4. **静态 Gate 动态绑定（`chip-change-gate check`）**：提交门禁与 CI 不硬编码正则猜路径，而是实时读取 `chip-netlist build` 输出的 `file_index`，核查本次变更命中的所有受控文件是否均被 `verified_green` 回执覆盖、提交说明是否带 `bug_id`，并可选执行 `--run-live` 复跑。

### 8.2 缺陷修复 CLI 入口

全局安装目录 `~/.local/bin/chip-change-gate`：
- `chip-change-gate record-repro --root <repo> --receipt <json> --whitebox-cmd <cmd> --blackbox-cmd <cmd> [--files ...]`
- `chip-change-gate bind-bug --root <repo> --receipt <json> --bug-id <BUG-XXXX> --root-cause-layer <layer>`
- `chip-change-gate verify-fix --root <repo> --receipt <json> --whitebox-cmd <cmd> --blackbox-cmd <cmd> [--files ...]`
- `chip-change-gate check --root <repo> [--staged | --range <A..B> | --files ...] --receipt <json> [--commit-msg-file <msg> | --commit-msg <text>] [--run-live]`

### 8.3 合法拆分工作流（`chip-change-gate split`，免伪造 `BUG-xxx`）

将既有 Chip 拆分为多个独立职责的新 Chip 时，不走缺陷修复链路、严禁伪造 `BUG-xxx`，改走一等拆分闭环（`record-split` → `verify-split` → `check`）：

1. 记录拆分声明（`record-split`）：`chip-change-gate record-split --root <repo> --receipt <json> --source-chip <id> --target-chips <id1> <id2> [...] --reason <text> [--files ...]`。校验 `source_chip` 存在于网表、`target_chips` 至少 2 个且无重复、`reason` 至少 12 个字符。
2. 双证与去重验证（`verify-split`）：`chip-change-gate verify-split --root <repo> --receipt <json> --parity-cmd <cmd> --divergence-cmd <cmd> [--target-file <chip_id>=<path> ...] [--files ...]`。强制校验全部 `target_chips` 已在 `@table:chips` 注册、`--parity-cmd`（拆分前后等价行为）与 `--divergence-cmd`（职责真实分化）均为非空命令且通过，并校验目标芯片归一化 Token 骨架（`>= 40` tokens）5-gram Jaccard 相似度 `< 0.75`；达到或超过 `0.75` 时 fail-closed 报错 `SPLIT_TARGETS_TOO_SIMILAR`。
3. 门禁放行（`check`）：`chip-change-gate check --root <repo> [--staged | --range <A..B> | --files ...] --receipt <json> [--run-live]`。核对变更命中文件均被拆分回执覆盖、`@table:chips` 注册有效、实时相似度 `< 0.75`，无需虚构 `bug_id`。

### 8.4 新增功能（Feature）

新增功能绑定真实需求，不伪造 Bug 或拆分。先分别查看 `chip-change-gate record-feature --help`、`chip-change-gate verify-feature --help` 和 `chip-change-gate check --help`，确认已安装版本支持 `--base`；缺少接口时报告版本依赖，不跳过门禁。

1. 在项目根目录用 `appsdk requirements apply . --input request.json` 提交真实授权的需求请求，再运行 `appsdk requirements verify .`。用 `appsdk requirements show .` 确认需求为 `active`，记下 `requirement_id`（下称 `RID`）。需求 `text` 中每项功能独占一行，格式如下。普通描述不能替代绑定。

   ```text
   appsdk-feature: {"feature_id":"FEAT-example-1","files":["src/registry.rs","test.py"],"acceptance_cmd":"python3 test.py"}
   ```

2. 完成实现，暂存账本、实现和验收输入的实际变更，不留未暂存的源码修改。确保 `.appsdk/project.json`、`.appsdk/requirements.json` 和所有登记文件均在索引树中。`files` 使用项目相对路径。

   - `record-feature`、`verify-feature` 和 Feature 通道的 `check --staged` 都从 `git merge-base origin/main HEAD` 到当前索引树计算完整净差异。用 `git diff --cached --no-renames --name-only BASE` 核对路径（`BASE` 换成共同基点的提交号）。需要显式指定基线时，三步都传同一 `--base BASE`。无法解析基线或找不到共同基点时拒绝，不回退到 `HEAD`。
   - `required` 包含 `files` 与净差异有交集的所有 `active` 功能。一条路径命中多项就全部验收。每项按同一索引树中的完整 `files` 登记和验收。例如上例只改 `src/registry.rs` 时，仍登记并使用树内的 `test.py`，无需改动或重复暂存它。
   - 反向核对净差异与 `file_index` 的交集。每个命中的 Chip 路径都须由 `active` 功能覆盖，包括此前提交中仍有净变更的路径。若有遗漏，优先拒绝并返回 `UNCOVERED_CHIP_FILES`；`files` 列出未覆盖路径，`feature_ids` 列出相关登记 ID。
3. 对每个命中项执行 `chip-change-gate record-feature --root . --receipt PATH --feature-id ID --requirement-id RID --files FILE...`。`ID` 是唯一的 `feature_id`，文件列表须与声明一致。所有项共用同一工作树内的一份回执（`PATH` 不入树）。先全部登记，再开始验收；再次登记会清空全部验收结果。
4. 逐项执行 `chip-change-gate verify-feature --root . --receipt PATH --feature-id ID --acceptance-cmd 'CMD'`。将 `CMD` 替换为声明的 `acceptance_cmd` 原文，作为单个参数传入。门禁用独立临时索引和 `git checkout-index` 将暂存树投影到临时目录，在该目录运行验收命令。仓库输入只用入树版本（含 `test.py`），不依赖原工作区的未暂存改动、未跟踪文件或本地忽略文件。

   启动验收前，门禁清除继承的 `GIT_*`、`PWD`、`OLDPWD`、`PYTHONPATH`、`NODE_PATH` 和 `BASH_ENV`。外置工具、模型与缓存仍可使用。先导出它们的绝对路径，再在声明和验收中显式传入同一命令，例如 `python3 test.py --model "$MODEL_PATH" --runner "$RUNNER_PATH" --cache "$CACHE_DIR"`。
5. 全部通过后运行 `chip-change-gate check --root . --staged --receipt PATH --commit-msg-file MSG_FILE`。`MSG_FILE` 指向实际提交消息文件，消息须列全 `required` 的功能 ID，例如 `feat: FEAT-example-1`。回执绑定暂存树和验收投影策略。暂存树改变或从旧策略升级后，改用新的回执路径，重新登记、验收和检查。需求校验、未暂存改动限制、回执校验和提交消息检查不变。

原提交钩子仍调用 `check --staged`，不要绕过钩子。按返回值区分：

- `pass_feature_verified`：例如先提交已登记的 Chip A，本轮暂存已登记的 Chip B，按当前索引树重新登记并验收全部命中项，提交消息列全 ID，检查通过。若 A 或 B 任一未覆盖，Feature 通道拒绝，不能只核对本轮的 B。
- `pass_non_chip`：普通 `check` 本轮只暂存非芯片文件时，即使保留旧回执也沿用非芯片放行。这不表示 Feature 已验收，也不能用旧回执证明新索引树通过。

---

## 9. Schematic Circuit Netlist 与四维全局自动生成图

### 9.1 电路原理网表（`appsdk-chip-netlist/v1`）

合规 Chip 项目不再仅输出扁平清单，而应通过 `~/.local/bin/chip-netlist` 从源码与声明表实时综合出电路原理网表（`appsdk-chip-netlist/v1`）：
- 数据真源：`@table:objects` / `relations` / `transitions` / `permissions` / `protocols` / `routes` / `decisions` / `events` + Rust `StaticChain::bind_chips` / `CompositeChip` + TS `bindTypedChips` + Sealed WASM 引用（`load_from_sealed_catalog` / `SealedChipHost`）。
- 拓扑硬检查（`topology_errors`）：检测断线输入端口（`BROKEN_INPUT_WIRE`）、缺失出口（`MISSING_EXIT_WIRE`）、电路成环（`CYCLE_DETECTED`）与表语法错误（`TABLE_PARSE_ERROR`）。
- 原理电路表（`chip-netlist table`）：输出每条电路的绑定对象/表、冷输入槽 `&C`、`Entry -> Chip(Port) -> Exit` 有向连线链、效应集合、Sealed WASM 依赖与源码位置。

#### 9.1.1 Rust 链声明与绑定

`chip-netlist` 的 Rust 扫描器支持现有的 `StaticChain::bind_chips` / `CompositeChip` 形式，并支持通过 `ChipChainSpec` 声明、通过 `Chain2`、`Chain3` 或 `Chain4` 绑定的 2–4 步电路。推荐的链声明形式如下（声明与绑定必须位于同一源码文件）：

```rust
pub const ROUTE_SPEC: ChipChainSpec<2> = ChipChainSpec::new(
    "Route", "request", "planned",
    [
        ChipStepSpec::new("Guard", "request", "scoped", Effect::Pure),
        ChipStepSpec::new("Plan", "scoped", "planned", Effect::Pure),
    ],
);

pub fn route() -> impl CompositeChip<Policy, Request, Output> {
    Chain2::new(&ROUTE_SPEC, check_scope, make_plan)
}
```

- `ChipChainSpec<N>` 的 `N`、步骤数、`ChainN::new` 的 `N` 和函数数量必须相同。按步骤顺序传入函数名或限定路径。`&SPEC` 必须指向同文件中唯一的规格常量。
- 电路 ID、步骤 ID 和端口名使用非空字符串字面量。效果使用 `Effect` 或 `ChipEffect` 的 `Pure`、`Read`、`Write` 或 `External`。首步输入匹配入口，每步输出匹配下一步输入，末步输出匹配出口。链上不同位置不得复用端口名。
- 注释和字符串中的链不算绑定。未绑定、引用无法解析或步骤数量不符会产生 `topology_errors`，`--strict` 拒绝这些错误。零手写分支检查需另加 `--enforce-zero-branch`。
- `--require-registry` 要求登记电路 ID（如 `Route`），不要求逐步登记。已登记的步骤 ID（如 `Guard`）可匹配已绑定链中的步骤。没有匹配电路、步骤或封装引用的登记项仍会触发 `DEAD_REGISTERED_CHIP`。

### 9.2 四维全局 Mermaid 自动视图（`chip-netlist render --view ...`）

基于同一份 `appsdk-chip-netlist/v1` 网表可无损生成四张全局关联图：
1. **全局状态迁移图（`--view fsm`）**：汇总全部 `@table:transitions` 状态机，输出初态、事件与 guard 驱动的 `stateDiagram-v2`。
2. **状态下的执行图（`--view execution [--circuit <id>]`）**：展示每条电路内部 `Entry -> Chip [Effect] --port--> Chip -> Exit` 接线子图与冷表槽位。
3. **全局业务流程图（`--view flow`）**：串联路由入口、核心实体关系（`@table:relations`）、电路节点、Sealed WASM 原语以及外部/写边界。
4. **全局权限图（`--view permissions`）**：展示 `Actor --Channel--> Permission --Effect--> Target` 及其放行/未受控告警（`UNGATED_WRITE_OR_EXTERNAL`）的电路。

---

## 10. 芯片注册制与四道机器检查门禁

### 10.1 唯一权威注册表（`@table:chips`）

启用严格芯片治理的仓库必须维护唯一权威 `@table:chips` 声明表，覆盖后端 Rust 电路、共享原子芯片、Sealed WASM 桥接与前端 JS/TS 电路，禁止野生未登记芯片：

```rust
// @table:chips module=chip_registry
pub const CHIP_REGISTRY: &[ChipRegistryRow] = &[
    ChipRegistryRow {
        chip_id: "scope.validate_non_global",
        tier: "L0",
        cold_policy: "ScopePolicyTable",
        in_port: "ScopeCheckReq",
        out_port: "ValidatedScope",
        effect: "Pure",
        owner: "ha_operators::l0_scope",
        sealed_ref: "",
    },
    ChipRegistryRow {
        chip_id: "S2BugCreate",
        tier: "L2",
        cold_policy: "S2BugCreatePolicyTable",
        in_port: "BugCreateRequest",
        out_port: "AdmittedBugCreate",
        effect: "Pure",
        owner: "ha_operators::subjects::s2_archive",
        sealed_ref: "",
    },
];
```

标准列：`ChipId`、`Tier`（`L0` / `L1` / `L2`）、`ColdPolicy`（冷输入策略表名；纯无配置算子显式填 `Stateless`，禁止留空或写 `()`）、`InPort`、`OutPort`、`Effect`、`Owner`、`SealedRef`、`Source`（由抽取器自动填入）。

### 10.2 四道机器硬门禁

1. **注册与拓扑门禁**：`chip-netlist build --root . --strict --require-registry`
   - 拦截拓扑断线/成环/语法错误（`BROKEN_INPUT_WIRE` / `MISSING_EXIT_WIRE` / `CYCLE_DETECTED` / `TABLE_PARSE_ERROR`）。
   - 拦截缺少注册表或本体表（`MISSING_CHIP_REGISTRY` / `MISSING_OBJECTS_TABLE`）。
   - 双向校验注册表：`UNREGISTERED_CHIP`（源码有电路但未登记）、`DEAD_REGISTERED_CHIP`（已登记但无任何绑定调用/引用）、`DUPLICATE_REGISTERED_CHIP`、`INVALID_CHIP_TIER`。
2. **复用度与防壳化门禁**：`chip-netlist build --root . --enforce-reuse`
   - 禁止 `1-chip` 空壳电路（`SINGLE_CHIP_SHELL`）：单步纯函数直接调用，不包 `StaticChain`。
   - 禁止 `L0` 原子芯片省略冷策略表（`L0_EMPTY_COLD_POLICY`）：离散条件必须经 `&C` 注入（无离散条件的纯算法显式声明 `Stateless`）。
   - 强制 `L0` 最小扇入复用度（`UNDERUSED_L0_CHIP`）：每颗 `L0` 芯片必须被 ≥ 2 条不同电路引用；仅服务单条电路者必须泛化合并或降级为局部纯函数。
3. **编译期端口尺寸锁**：禁止手工维护抽检名单，由注册表宏或类型约束对每颗注册芯片的输入/输出端口自动施加 `const { assert!(size_of::<Port>() <= 128); }`（`L0` 目标 `<= 64` 字节）。
4. **动态变更门禁**：`chip-change-gate` 挂入 `.githooks/pre-commit` 与 CI，按 `chip-netlist` 实时 `file_index`（含 `circuit` / `chip_registry` / `ontology` / `table` / `wasm_bridge`）按 §8 分流。缺陷修复强制执行 `record-repro`（白盒+黑盒双路红测）→ `bind-bug` → `verify-fix --require-registry --enforce-reuse` → `check --require-registry --enforce-reuse`。

---

## 11. 自底向上最小芯片分层规划与拆分重构方法（L0 → L1 → L2）

### 11.1 三层严格契约与单向依赖

依赖方向只允许 `L2 -> L1 -> L0`，禁止逆向依赖，禁止同层拷贝私有判断逻辑：

| 层级 | 职责边界 | 准入硬规则 |
|---|---|---|
| `L0` 共享最小原子芯片 | 领域无关的最小可复用算子（如 Scope 校验、FSM 守卫迁移、去重复用/幂等判定、DAG 拓扑/级联、阈值折叠、过滤排序投影） | 零 IO、必有只读冷表 `&C`（或显式 `Stateless`）、端口 ≤ 64B、无业务专属字符串、扇入复用 ≥ 2 条电路；通用成熟后按 §7 封测进 AppSDK Sealed WASM |
| `L1` 领域复合子电路 | 组合 2–4 颗 `L0` 芯片，封装跨操作复用的子流程（如标准准入+权限检查、标准终态结算） | 只允许由 `L0` 或更小的 `L1` 接线构成，禁止夹带新的离散判断分支 |
| `L2` 场景顶层电路 | 对应具体命令/Subject 入口（如 `S2BugCreate`、`S3TicketDispatch`） | 只负责“选 `L0`/`L1` 芯片接线 + 注入本场景冷表 `&PolicyTable`”，原则上不再新写私有判断 `step_fn` |

### 11.2 新增或拆分芯片前的“自底向上三问”

1. 现有 `L0` 芯片换一张冷表 `&C` 能否直接解决？能则只加表，不加芯片。
2. 新逻辑是否在 ≥ 2 个 Subject 或电路中重复出现？是则先下沉为 `L0` 共享最小芯片，再由上层接线复用。
3. 若逻辑仅此一处使用且无独立复用价值，保留普通纯函数，禁止为凑芯片数量制造 `1-chip` 或一次性 `Validate -> Build` 两段薄壳。

### 11.3 四波次迁移重构法（从自顶向下散写到自底向上共享）

1. **Wave 1 — 建制与锁线**：补齐唯一 `@table:objects` 与 `@table:chips` 注册表；将硬编码路径正则的旧门禁替换为 `chip-change-gate` 并接入 `.githooks/pre-commit` 与 CI；将手工端口尺寸名单改为编译期断言。此波次不改业务行为，先让 `chip-netlist build --strict --require-registry` 建立基线。
2. **Wave 2 — 自底向上抽 `L0` 最小芯片**：按重复度聚类全部私有 `step_fn`，每波优先抽离跨 ≥ 2 个 Subject 的最小原子能力（优先顺序：Scope/身份校验 → FSM 守卫迁移 → 派发去重与幂等 → DAG 拓扑/级联 → 阈值与异常折叠 → 过滤排序投影）。每抽一颗 `L0` 须在同提交内接入 ≥ 2 条调用电路并物理消融原私有实现，通过 `chip-change-gate` 双路红绿验收。
3. **Wave 3 — `L2` 瘦身、冷表收口与前端统一**：裁撤 `1-chip` 空壳与形式化一次性两段薄壳；把残留 `cold = ()` 离散规则外置为 `&PolicyTable` 冷表；将前端 `*-chips.js` 迁移到 `bindTypedChips` 并补入 `@table:chips`，达成 `chip-netlist build --strict --require-registry --enforce-reuse` 退出码 0。
4. **Wave 4 — 跨仓封测吸收**：筛选零业务名词、经双消费者验证稳定的 `L0` 芯片，按 §7 封测发布为不可变 `appsdk-chip-wasm/v1` 产物，并在业务仓切换为只读加载后物理删除旧源码副本。

---

## 12. 零手写电路原则（0 手写，全 Table + 算子驱动，芯片本身 = 电路图）

### 12.1 核心原则与边界

纯策略芯片内部严禁手写离散 `if` / `match` 业务分支：
- **零手写分支**：凡标记 `// @chip:circuit-pure` 的策略电路文件，在非 `#[cfg(test)]` 代码中只允许声明 `@table:*` 规则表、调用公开基础算子（`pipeline_runtime::operators::{logic, mux, cmp, arith, lut, flag_lut, fold, timer, ring_dedup, geometry, parse_gate, fsm, range, identity, budget, graph}`，亦可经 crate 根直接导入）及使用 `StaticChain` / `CompositeChip` 接线。
- **薄 I/O 壳边界**：磁盘、网络、锁、进程与系统调用留在薄 I/O 壳中，壳只向纯电路送入采样值与冷策略表 `&C`，并按返回的控制字执行动作；严禁在壳内二次裁决。
- **公开算子自省与分层手册**：无需翻阅 `operators.rs` 源码——写代码前先读[基础算子手册（第一层总览与样本）](operators.md)，再用 `python3 scripts/operator.py --search <关键词>`、`python3 scripts/operator.py <分类> [算子名]` 查阅第二层完整签名、结构体/Trait、边界语义与错误码，或运行 `appsdk dagpipe operators [--category <分类>] [--name <算子名>] [--query <关键词>]` 查看 `pipeline_runtime::operators::BASE_OPERATORS` JSON（16 组、168 个算子：`logic`、`mux`、`cmp`、`arith`、`lut`、`flag_lut`、`fold`、`timer`、`ring_dedup`、`geometry`、`parse_gate`、`fsm`、`range`、`identity`、`budget`、`graph`）。

### 12.2 新写芯片标准规范（5 步）

1. **列采样信号（1-bit Wires）**：列出决定行为的原始采样输入，用 `cmp::*`（`eq`/`ne`/`lt`/`le`/`gt`/`ge`/`in_range_*`/`elapsed_ge`/`is_some`/`is_none`）转为 1-bit 布尔线。
2. **用逻辑门组合条件**：用 `logic::*`（`not`/`and`/`and3`/`and4`/`or`/`or3`/`or4`/`nand`/`nand3`/`nor`/`nor3`/`xor`/`xnor`/`implies`/`enable`/`all`/`any`/`none`/`SignalBus<N>`）组合信号，禁止手写冗长 `if/else if` 条件树。
3. **用声明式表承载离散规则**：将所有状态迁移与真值决策写入 `@table:transitions`、`@table:permissions` 或 `@table:decisions`，通过 `lut::pla_unique` / `lut::pla_ordered` / `lut::lookup_unique`（底层唯一调用 `appsdk-table-engine`）求值，歧义与未命中一律 Fail-Closed。
4. **用选择/算术/锁存算子输出控制字**：用 `mux::*`（`mux2`/`mux2_lazy`/`mux4`/`mux_opt`/`gate_opt`/`demux2`/`require`/`select_result`/`priority_mux`）与 `arith::*`（`clamp_*`/`scale_ratio_u32`/`ema_u64`/`streak_step`/`latch_u64`/`min_latch_u32`/`ladder_step_*`）产生输出、错误或下一寄存器值。
5. **标记门禁并注册**：在文件顶部加 `// @chip:circuit-pure`，在 `@table:chips` 登记 `L0`/`L1`/`L2`，执行 `chip-netlist build --root . --strict --enforce-zero-branch` 验收（`zero_branch_errors == 0`）。

最小标准模板：

```rust
// @chip:circuit-pure
use pipeline_runtime::operators::{cmp, logic, lut, mux};

struct GateRow {
    flag_a: bool,
    flag_b: bool,
    result: Result<u8, &'static str>,
}

const GATE_TABLE: &[GateRow] = &[
    GateRow { flag_a: true,  flag_b: true,  result: Ok(2) },
    GateRow { flag_a: true,  flag_b: false, result: Ok(1) },
    GateRow { flag_a: false, flag_b: true,  result: Err("FLAG_A_MISSING") },
    GateRow { flag_a: false, flag_b: false, result: Err("DENIED") },
];

pub fn evaluate_gate(a: u32, b: u32, limit: u32) -> Result<u8, &'static str> {
    let flag_a = cmp::ge(a, limit);
    let flag_b = logic::enable(flag_a, cmp::ne(b, 0));
    lut::pla_unique(
        GATE_TABLE,
        |row| logic::and(cmp::eq(row.flag_a, flag_a), cmp::eq(row.flag_b, flag_b)),
        |row| row.result,
    )
}
```

### 12.3 存量芯片重构规范（5 步消融法）

1. **界定边界与红测基线**：分离纯决策与 I/O 副作用，先按 §8 跑通白盒+黑盒基线测试；保留外部接口与错误码不变。
2. **提取采样信号与逻辑门**：将原有条件判断中的比较与布尔表达式替换为 `cmp::*` 与 `logic::*`。
3. **展开互斥真值表**：将每个 `if/else if` 链与 `match` 枚举分发收编为互斥的 `const` 静态表，交由 `lut::pla_unique` / `lut::pla_ordered` / `lut::lookup_unique` 求值。
4. **消融剩余选择分支**：将双分支取值、错误映射、守卫早退与惰性回调分别替换为 `mux::mux2`、`mux::require`、`mux::select_result`、`mux::demux2`、`mux::mux2_lazy`，物理删除全部手写 `if` / `match`（仅 `#[cfg(test)]` 测试断言保留豁免）。
5. **加锁验收**：在文件顶部写入 `// @chip:circuit-pure`，运行 `chip-netlist build --root . --strict --enforce-zero-branch` 与 `chip-change-gate verify-fix --enforce-zero-branch` 确认 `zero_branch_errors == 0`，并跑通公开入口黑盒测试。

### 12.4 样板工程索引

- **ZTerm 网络样板**：`zterm/rust/crates/zterm-network`（门级组合逻辑 + 真值表 + 薄 IO 壳）。
- **AppSDK 本项目试点**：
  - `rust/src/operators/requirements/tables.rs`（`ENTRY_STATES`、`TEXT_ADMISSION_RULES`、`lut::pla_unique`、`mux::require`、`mux::mux2`、`logic::and3`，0 非测试 `if`/`match`）。
  - `rust/src/operators/communication/bug_update.rs`（`logic::or`/`and`、`mux::mux2`、`mux::mux2_lazy`，0 非测试 `if`/`match`）。
