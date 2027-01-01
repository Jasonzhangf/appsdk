# AppSDK 项目规则

## 入口与归属

本文件保存 AppSDK 源码仓库的架构、功能和边界。开发、debug、重构、
规则升级和发布时，读取项目 [appsdk-dev Skill](.agents/skills/appsdk-dev/SKILL.md)。
通用方法、独立 plan/review、授权和资源管理沿用生效的全局规则与宿主编排合同；
项目 Skill 只补充实际入口和验收，不建立第二套生命周期。

- 架构、功能边界 → 本文件；开发命令、选测和交付 → `appsdk-dev`。
- 机器合同与 owner → `contracts/`；设计理由 → `docs/design/`。
- 当前任务事实与证据 → 独占任务笔记；项目摘要 → 单 owner 追加 `note.md`。
- 对消费者分发的规则 → `templates/minimal/AGENTS.md`；SDK 分发 Skills →
  `sdk-skill-sources/`。它们与本项目开发 Skill 的作用域不同。
- 分发目录是开发和发布源码；旧 worktree 内的分发副本不构成第二套运行规则。

## 产品与架构

AppSDK 提供通用项目骨架、治理合同、确定性编译和证据校验。
消费者项目拥有业务语义、provider、业务协议和 pipeline；SDK 提供机制。
仓库包含四个本地 workspace Cargo crate（`table-engine`、`dagpipe`、`dagpipe/src/chip-compiler`、`rust`），见根 [Cargo.toml](Cargo.toml)。

| 单元 | 唯一源码入口 | 职责与依赖 |
|---|---|---|
| AppSDK | `rust/src/main.rs`、`rust/src/main/` | `appsdk` CLI：初始化、迁移、合同验证、编译、promotion/freeze/publish、需求与交付证据；主入口分派到各 owner |
| Guidance | `rust/src/guidance.rs`、`rust/src/guidance/` | 编译声明规则，校验并记录 Plan/Revision/Step，投影下一步；不调用模型，默认辅助 |
| Communication | `rust/src/communication.rs`、`rust/src/communication/` | `appsdk-comm/v1` 请求、事件、adapter、投递与消费记录；队列接受与实际执行分开 |
| Registry / long horizon | `rust/src/global_registry*.rs`、`rust/src/long_horizon_*.rs`、`rust/src/main/longhorizon.rs` | 项目/runtime 注册与长期任务控制；身份与通信事实依各自 owner |
| Project Memory | `rust/src/memory.rs`、`rust/src/memory_cli.rs`、`rust/src/bin/project-memory.rs` | 本地记忆索引、查询与显式 review/promote；独立 `project-memory` binary，共用实现 |
| DAGPipe | `dagpipe/src/lib.rs`、`dagpipe/src/bin/dagpipe.rs` | `pipeline_runtime` 库与独立 `dagpipe` CLI；`rust/` 以 path dependency 使用；AppSDK 专用接入在 `rust/src/dagpipe*.rs` |
| Collab（已移除） | git tag `archive/collab-final` | 已从 `main` 物理移除并归档于 git tag `archive/collab-final`；不参与构建、CI、release、安装器、Skill 与 CLI |
| Sealed Chips | `chips/`、`appsdk seal` | 被吸收通用 Chip 的独立仓库入口、纯 Rust `wasmi` 封测门禁与不可变 `.wasm` 封装发布 |
| 资源与安装 | `contracts/`、`templates/minimal/`、`sdk-skill-sources/`、`scripts/install.{sh,ps1}` | bundle、schema、迁移历史、项目骨架、分发 Skills、单一 multicall `appsdk` 二进制（符号链接 `chip-netlist`/`chip-change-gate`/`wt-new`/`wt-ship`/`wt-clean`/`project-memory`/`table-tool`）与极简引导脚本 |

主要路径：

```text
消费者 CLI 输入 → AppSDK 命令分派 → 对应合同/实现 owner → 校验/产物/明确错误
合同 + 模板 + 分发 Skills → bundle/正式 installer → 消费者初始化与升级
AppSDK 图命令 → AppSDK DAG 接入 → pipeline_runtime
```

仓库和消费者使用同一 `.appsdk/project.json` 合同。源码按「骨架 + 算子 + 配置」组织（`rust/src/skeleton/`、`rust/src/operators/`、`rust/src/config/`）。用 `appsdk verify .` 校验项目与需求归属，用 `appsdk dagpipe inspect` 查看实际命令绑定和执行图。
复用 `docs/dagpipe/` 中适用的图；文档编辑和拓扑未变的局部修复不新建图。

## 表驱动治理

统一使用本地 workspace crate `table-engine`（`appsdk-table-engine`，Cargo 中以 `table_engine` 别名引入）。禁止本地引擎、预选与二次裁决。升级时同步核对依赖锁、改表后的公开入口结果和拒绝时的写入。

按 `table-driven-architecture` §3 区分模型和执行。只有单次操作中执行实例之间的因果依赖必须无环。
对象关系、状态迁移、生命周期、协议、事件与协作允许有环，具体限制由各自业务规则声明。
审查事件回路时，沿同一请求核对触发条件、消费回执和终止条件。

本仓库新增或修改治理操作时，沿对应 owner 声明对象关系、状态迁移、权限和工具绑定。
使用强类型静态表承载适用的规则。CLI 或 daemon 入口交给执行器按表推进。
算子执行单步行为并返回结果，下一步由执行表决定。修改一条已迁移路径时，同步移除该路径的旧编排。
无生命周期的只读检查直接使用步骤表。

评审图从执行声明生成。验收从真实入口运行合法和拒绝样例。涉及迁移、权限或必经步骤的改动，
还要证明改动对应表项会改变真实入口的结果，并核对实际写入。
当前执行样板见 [需求账本](rust/src/operators/requirements/tables.rs) 和 [项目校验](rust/src/operators/verify.rs)。

合并需求账本或项目校验的治理变更前，评审者在候选工作树运行
`appsdk ci check-governance-tables --root .`。该命令实时抽取需求表，核对校验入口引用和必经步骤顺序，并检查已知的状态写入和分支模式。静态结果只覆盖所列检查。
评审记录受影响路径上的源码位置和公开入口结果：

- `requirements apply` 从入口核对权限表、迁移表、提交许可到实际账本写入。追查受影响的写入来源，
  包括 JSON 索引赋值以及表 owner 文件中的写入。
- `verify` 与 `requirements apply` 从入口核对 DAGPipe 端口绑定、实际执行的必经检查和最终回执。对象关系由共享 Ontology 装载，状态裁决走共享迁移表。执行图是运行路径，禁止在图外复制步骤顺序。
  用公开 CLI 的通过和拒绝样例证明受影响步骤生效。

脚本失败、确认绕表或受影响路径的证据缺口均阻断合入。

## 功能与合同导航

按任务读取相应设计，不全量加载：

- 初始化、模块绑定与 SDK 集成：[项目集成](docs/design/appsdk-project-integration.md)。
- 编译、promotion、freeze、Active/Protected 与生命周期证据：
  [promotion 合同](docs/design/playground-active-promotion.md)、
  [生命周期记录](docs/design/lifecycle-records.md)、
  [消费者治理架构](docs/architecture/appsdk-governance-architecture.md)。
- Guidance：[Harness 架构](docs/architecture/development-process-control-harness.md)、
  [详细合同](docs/design/appsdk-guidance-framework.md)。
- Communication：[通信接口](docs/design/apps-sdk-communication.md)。
- DAGPipe：[模块职责](docs/design/dagpipe-internal-module.md)、[运行库入口](dagpipe/README.md)。
- 本项目算子化采用见[本地 Operation 与迁移边界](docs/design/appsdk-local-operator-adoption.md)。

## 源码、消费者与控制状态边界

本根目录默认是 SDK 源码与发布仓库。创建本文件和开发 Skill 不等于注册
AppSDK 消费者合同。将本仓库纳入消费者治理时，按
`appsdk-project-governance` 的 prepare/确认/init 流程，显式绑定源码模块。

消费者的 `.appsdk/` 保存项目合同与记录，`.appsdk-control/` 保存本地运行态；
Playground/Active/Protected/generated 是消费者治理分区。不能据此把本仓库
`rust/`、`dagpipe/` 当作生成物或冻结副本。

- AppSDK 全局项目/runtime/communication 真源：`~/.appsdk/` 的声明注册资源。
- `collab/` 已从 `main` 物理移除，历史代码保存在 git tag `archive/collab-final`：不再构建、
  不再运行 daemon、不再纳入 release/CI/Skill/CLI 转发。

## 演进与验收边界

- 采用最小充分结构、最小必要流程；沿实际依赖修唯一 owner，并消融范围内已确认冗余。
- 日常变更只做受影响检查及必要消费者验证；共享合同或依赖的风险决定扩大范围。
  release 执行声明的完整门禁。实际 CI 选择规则见开发 Skill。
- 新证据只更新受影响结论；实质性的目标、范围、验收、关键方案或依赖变化才重新规划。
  review 触发遵循宿主重大 milestone 合同；文档/Skill 使用针对性检查。
- Guidance 与 Memory 属于辅助能力；不将所有可用命令列为每次必经步骤。
- 历史迁移快照、已发布 tag/assets 保持不可变；版本演进使用现有迁移机制追加。
  版本来源是 `rust/release-version`、`rust/build.rs`、bundle 与模板 pin，按真实依赖同步。
- AppSDK release 产品包含 `appsdk`、`project-memory` 与四个 SDK-managed Skills（`appsdk-project-governance`、`appsdk-migration`、`appsdk-empirical-verification`、`project-memory`）。
  本仓库自身实证验证入口位于 `.agents/skills/verify-appsdk/`。
  DAGPipe 参与发布门禁，使用独立 installer。`collab/` 已从 `main` 物理移除并归档于 git tag `archive/collab-final`，不参与发布或安装。
- 文件存在、`verify` 成功或 review PASS 分别只证明对应范围；报告源码、安装、
  live/消费者、远端、发布与资源清理的实际状态，不扩大证据含义。

## 对外发布入口

- 根 README 保存产品介绍、文档路由、治理起步、活跃模块关系与实际安装操作。
- 平台支持按产品、OS、CPU/ABI 及真实安装/运行证据声明；源码可构建、CI 通过、
  下载产物和 live 支持分别报告。WSL 不等于原生 Windows。
- 渠道复用相同源码版本和已验产物；npm 等包装不复制核心实现，也不隐式接管
  daemon、身份或项目初始化。当前状态和后续实施见
  [跨平台与发布渠道方案](docs/design/release-distribution.md)。
