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
- 分发目录是开发和发布源码。已注册参与者使用当前正式安装的 Skill 与 daemon
  当前 `role_brief`；旧 worktree 内的分发副本不构成第二套运行规则。

## 产品与架构

AppSDK 提供通用项目骨架、治理合同、确定性编译和证据校验。
消费者项目拥有业务语义、provider、业务协议和 pipeline；SDK 提供机制。
仓库包含三个独立 Cargo package，执行命令须指定对应 manifest。

| 单元 | 唯一源码入口 | 职责与依赖 |
|---|---|---|
| AppSDK | `rust/src/main.rs`、`rust/src/main/` | `appsdk` CLI：初始化、迁移、合同验证、编译、promotion/freeze/publish、需求与交付证据；主入口分派到各 owner |
| Guidance | `rust/src/guidance.rs`、`rust/src/guidance/` | 编译声明规则，校验并记录 Plan/Revision/Step，投影下一步；不调用模型，默认辅助 |
| Communication | `rust/src/communication.rs`、`rust/src/communication/` | `appsdk-comm/v1` 请求、事件、adapter、投递与消费记录；队列接受与实际执行分开 |
| Registry / long horizon | `rust/src/global_registry*.rs`、`rust/src/long_horizon_*.rs`、`rust/src/main/longhorizon.rs` | 项目/runtime 注册与长期任务控制；身份与通信事实依各自 owner |
| Project Memory | `rust/src/memory.rs`、`rust/src/memory_cli.rs`、`rust/src/bin/project-memory.rs` | 本地记忆索引、查询与显式 review/promote；独立 `project-memory` binary，共用实现 |
| DAGPipe | `dagpipe/src/lib.rs`、`dagpipe/src/bin/dagpipe.rs` | `pipeline_runtime` 库与独立 `dagpipe` CLI；`rust/` 以 path dependency 使用；AppSDK 专用接入在 `rust/src/dagpipe*.rs` |
| Collab | `collab/src/`、`collab/skills/collab/` | 独立 `collab` / `collab-mcp` binary、daemon、身份、mailbox、协作与资源归属 |
| Sealed Chips | `chips/`、`scripts/seal-wasm-chip.sh`、`scripts/tests/wasm-chip-conformance.mjs` | 被吸收通用 Chip 的独立仓库入口、标准 WASM 封测门禁与不可变 `.wasm` 封装发布 |
| 资源与安装 | `contracts/`、`templates/minimal/`、`sdk-skill-sources/`、`scripts/` | bundle、schema、迁移历史、项目骨架、分发 Skills、全局工具（`wt-new`/`wt-ship`/`wt-clean`/`chip-netlist`/`chip-change-gate`）与正式安装入口 |

主要路径：

```text
消费者 CLI 输入 → AppSDK 命令分派 → 对应合同/实现 owner → 校验/产物/明确错误
合同 + 模板 + 分发 Skills → bundle/正式 installer → 消费者初始化与升级
AppSDK 图命令 → AppSDK DAG 接入 → pipeline_runtime
协作请求 → Collab CLI/daemon → 身份与 durable mailbox → 宿主投递/消费回执
```

仓库和消费者使用同一 `.appsdk/project.json` 合同。源码按「骨架 + 算子 + 配置」组织（`rust/src/skeleton/`、`rust/src/operators/`、`rust/src/config/`）。用 `appsdk verify .` 校验项目与需求归属，用 `appsdk dagpipe inspect` 查看实际命令绑定和执行图。
复用 `docs/dagpipe/` 中适用的图；文档编辑和拓扑未变的局部修复不新建图。

## 表驱动治理

统一使用 AppSDK Table Engine（`appsdk-table-engine`）。Rust 包用 `table_engine` 别名依赖同一 Git 修订。其他语言调用同名 CLI。唯一源码由 RouteCodex 的 `v3/crates/routecodex-v3-fsm` 维护。禁止本地引擎、预选与二次裁决。升级时同步核对依赖锁、安装来源、改表后的公开入口结果和拒绝时的写入。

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
`python3 scripts/ci/check-governance-tables.py`。该命令实时抽取需求表，用 nn-code 核对校验入口引用和必经步骤顺序，并检查已知的状态写入和分支模式。静态结果只覆盖所列检查。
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
- Collab：[模块入口](collab/README.md)、
  [验证映射](collab/docs/verification-map.md)、
  [原生投递架构](docs/codex-tui-collab-architecture.md)。

## 源码、消费者与控制状态边界

本根目录默认是 SDK 源码与发布仓库。创建本文件和开发 Skill 不等于注册
AppSDK 消费者合同。将本仓库纳入消费者治理时，按
`appsdk-project-governance` 的 prepare/确认/init 流程，显式绑定源码模块。

消费者的 `.appsdk/` 保存项目合同与记录，`.appsdk-control/` 保存本地运行态；
Playground/Active/Protected/generated 是消费者治理分区。不能据此把本仓库
`rust/`、`dagpipe/`、`collab/` 当作生成物或冻结副本。

- AppSDK 全局项目/runtime/communication 真源：`~/.appsdk/` 的声明注册资源。
- Collab 全局身份、route、mailbox 与 daemon 真源：`~/.collab/`，由 Collab 控制入口管理。
- 绑定恢复由 daemon 的既有维护节奏推进，不要求 agent 在重启后调用 `context`。
  DSH gateway 的 runtime UUID 只定位当前连接，不是 Collab runtime identity。
  地址变化时，daemon 从已绑定 control endpoint 核实同 session、同项目的唯一当前宿主，
  沿原绑定 owner 更新代际，再恢复 gateway 接收循环；不重新 Register 或退役身份。
  Desktop bridge 的真实 enrollment 仅在同宿主 pipe 的私有控制资源中持久化，重启后
  仍须经当前 native host 核实，公开 capability 不含 caller turn。流程与重启依赖见
  [绑定生命周期](docs/design/collab-binding-lifecycle.md)。
- Desktop 通信使用正常受宿主管理的 MCP bridge，daemon 只连接其本地 UDS，
  agent 使用 Collab CLI 注册、恢复、收发；调用 MCP 工具不是前置条件。
  Desktop 的身份锚点是 agent sessionID，沿用既有名字与工作继承规则；
  native thread ID 与 bridge endpoint 只定位通信，不因端点变化创建新身份。
  不把 app-tools pipe 当作 AppServer WebSocket endpoint。真实 caller thread/turn
  来自 executor metadata；投递目标来自当前注册 route，两者不由消息发送者互相替代。
  服务遵守宿主正常停止，不使用 detached keeper、忽略终止或伪造调用上下文。
  bridge 接受、实际新 turn、消费和回复分别验收；其他 transport 的失败不否定
  已验证的 bridge 能力，选定 bridge 后也不回退旧 socket 或其他 transport。
- Collab 的名字承载工作归属，sessionID 是当前执行载体。这是本项目一切命名、
  注册、身份恢复与任务续接的统一规则。`cwd` 选择项目；注册提供 agent 会话的
  sessionID 并绑定，不使用 tmux session `$N` 代替 agent sessionID。
  名字是 TUI、Codex Desktop 和 DSH 唯一的工作归属、身份、投递和任务锚点：第一次
  绑定分配固定名字，后续绑定与恢复可显式继承已有名字，新注册为新会话新增名字，
  旧名字在旧持有者离线或获得用户授权时可顶替；被顶替旧持有者再次普通 context
  时另行取可用名字，不自动生成 companion 或夺回。TUI 首次绑定优先将当前 tmux
  session 改名为角色注册名并读回实际结果；必需位置条件失败不提交身份，可选
  物理效果未完成时保留已发布身份与通信并返回真实 incomplete，不回滚基础身份。
  Codex
  Desktop 按 agent sessionID、DSH 按 gateway sessionID 承载传输，两者不执行 tmux
  改名。旧版本按名字一次性迁移后，身份恢复不依赖旧 operation journal。
  名字仍归当前工作者而 sessionID 变化时，daemon 更新该名字的 sessionID，并自动
  换绑 board 中该名字下全部未关闭任务的 sessionID；任务 ID、状态、历史、证据与
  资源保持，已关闭任务保留历史。当前名字工作者继续任务，不以旧 sessionID 阻塞，
  不要求 Jenny 对正常会话续接重新 assign，也不处理旧执行者。
  Jenny 自身 unknown 且无法响应时，用户明确指定恢复 Jenny 并完成本次接管确认，
  直接接管其名字和 master；用户确认高于 Jenny 裁决，不等待旧执行者。
  名字交接时，未消费消息随名字交给当前持有者，并同步收件与唤醒归属；已消费消息
  保留历史，不重放，不改写正文、消息 ID 或真实消费回执。
  tmux session `$N`、pane、socket 路径和 server PID 只定位投递与观测，不作为
  身份键；TUI 的固定 tmux session 名字是工作归属锚点，与 agent sessionID 分开。
  CLI 不从 `TMUX` 环境变量注入 socket 路径。历史 pane/native 绑定不否决当前恢复。
  `collab context` 自己迁移历史身份、收敛重复 session 载体并恢复当前通信；不得让
  agent 选择档案、清理旧 route、构造内部 fence 或运行独立迁移作为恢复前置。
  本次明确用户恢复授权先于历史歧义处理；同项目/app/session 后提交的注册替换旧
  执行载体，不停止旧进程，不影响其他 session。不同 session 在线占名仍沿本次
  用户确认规则；已有授权不重复索取。

  身份丢失、普通名字退役、任务重派和消息交接的完整边界由
  [Collab 身份生命周期一致性合同](docs/design/collab-identity-lifecycle-consistency.md)
  承载。B2 事实不足必须列出具体缺失或冲突；daemon 确定丢失后固定等待十五分钟；
  新 owner 接受且 daemon 提交任务归属才完成派发；项目 master 只使用 Jenny。
  T2-M 与 E3 已批准。T2-M 只约束 daemon 自动重派等待十五分钟。manager 可按现有
  合法入口提前邀请。接受并提交后才转任务归属。E3 释放 Jenny 当前绑定和该 holder
  的 master grant。Jenny 保留 master 专用名和恢复入口。E3 执行验收尚未交回。
- 工作角色按项目和稳定名字持久化，用于任务匹配。Jenny 单独分配 Collab
  任务。Architect、executor、reviewer、QA 和其他 peer 各自负责独立任务。
  Owner 使用 Codex 编排完成探索、Plan、执行、独立 Review、验证、合并和
  清理，并在原 Board 留存证据。实际资源占用冲突可由受影响的 owner 直接协调。
  巡检者核对自己目标内的运行行为，记忆 agent 只做记忆总结和记忆巡检。
  Context 按当前模板和任务状态回显职责。
  master 与 peer 均可维护本人的 longhorizon goal。项目 master 派发任务单时填写
  长程任务内容和明确周期，并自动开启目标 peer 的订阅。当前 typed CEO 可修改
  任意项目成员的长程订阅，目标稳定名字保持归属。新周期长程订阅默认100次，
  显式次数优先。有效批次继续复用，不逐轮重置次数。
  各角色的目标文档先写长期目标和验收，再写实现细节；重大细节变化同步更新目标。
  目标按规范项目和稳定名字隔离，sessionID 是执行载体；同名换会话或 worktree 继续
  原目标。任务派发须返回真实目标订阅回执，笔记或任务字段存在不能证明已经开启。
- `.agent-collab/` 为项目局部状态；存在目录不证明当前 peer 已注册。
- 任务工作空间按项目实际工作流选择 Git worktree 或 LayerFS。已有 Git worktree
  项目保持原路径、校验和清理规则；已启用 LayerFS 的项目使用
  `layerfs:<项目名>/<分支>` 声明任务分支，不创建或清理本机 Git worktree。
  LayerFS 项目解析、分支同步、publish、Git 提交捕获和远端交付遵循
  `layerfs` Skill；Collab 只绑定任务分支和 owner，不回退为 worktree。
- 当前 Collab 运行态只使用 `~/.collab/` 下的 central project/app 存储。
  旧项目本地 `.agent-collab/server` journal、信箱和任务按存储版本隔离，
  不自动导入或重放，也不删除。当前 central 数据保持，损坏仍明确失败。
- Desktop bridge 按 host runtime 共享，session/thread 只登记身份与投递范围。
  公开 `collab context` 自动接入并由 native host 核实 thread/cwd；新聊天不先调 MCP。
  bridge 生命周期跟随 host pipe，不随 MCP wrapper stdin 退出。
- AppSDK/Collab 不拥有 tmux server 的生命周期。tmux adaptor 只使用已存在的
  通信端点；安装、升级、daemon 维护、注册、恢复、巡检或数据迁移不关闭、
  重启 tmux server，不终止宿主 pane，也不将这些动作作为前置条件。
- 只修改所属产品的源码与控制入口。SDK 文档/规则升级不触发 Collab reset、
  身份迁移或 daemon 重启；协作准入与质量准入分开。

## 演进与验收边界

- 采用最小充分结构、最小必要流程；沿实际依赖修唯一 owner，并消融范围内已确认冗余。
- 日常变更只做受影响检查及必要消费者验证；共享合同或依赖的风险决定扩大范围。
  release 执行声明的完整门禁。实际 CI 选择规则见开发 Skill。
- 新证据只更新受影响结论；实质性的目标、范围、验收、关键方案或依赖变化才重新规划。
  review 触发遵循宿主重大 milestone 合同；文档/Skill 使用针对性检查。
- Guidance、Memory 和未启用的 Collab 属于辅助能力；不将所有可用命令列为每次必经步骤。
- 历史迁移快照、已发布 tag/assets 保持不可变；版本演进使用现有迁移机制追加。
  版本来源是 `rust/release-version`、`rust/build.rs`、bundle 与模板 pin，按真实依赖同步。
- AppSDK release 产品包含 `appsdk`、`project-memory` 与三个 SDK-managed Skills。
  DAGPipe 参与发布门禁，使用独立 installer；Collab 使用独立构建、安装与维护流程。
- 文件存在、`verify` 成功或 review PASS 分别只证明对应范围；报告源码、安装、
  live/消费者、远端、发布与资源清理的实际状态，不扩大证据含义。

## 对外发布入口

- 根 README 保存产品介绍、文档路由、治理起步、三模块关系与实际安装操作。
- 平台支持按产品、OS、CPU/ABI 及真实安装/运行证据声明；源码可构建、CI 通过、
  下载产物和 live 支持分别报告。WSL 不等于原生 Windows。
- 渠道复用相同源码版本和已验产物；npm 等包装不复制核心实现，也不隐式接管
  daemon、身份或项目初始化。当前状态和后续实施见
  [跨平台与发布渠道方案](docs/design/release-distribution.md)。
