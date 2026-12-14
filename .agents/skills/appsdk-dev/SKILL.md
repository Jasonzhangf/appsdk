---
name: appsdk-dev
description: "开发、调试、重构和发布 AppSDK 源码仓库；提供模块入口、风险选测、SDK 规则升级及正式安装操作。"
---

# AppSDK Development

## 从项目事实进入

读取 [根级 AGENTS.md](../../../AGENTS.md) 和当前任务笔记。
先按根级 AGENTS 的模块表找 owner。修改原生流水线时，先在
[Chip 索引](../../../sdk-skill-sources/appsdk-project-governance/references/chips.md) 找图名，
只加载对应步骤。固定接线使用[构建期编表](../../../sdk-skill-sources/appsdk-project-governance/references/primitives.md)。
变更端口、效果或行为时同步该链说明，运行 `cargo test --locked --manifest-path rust/Cargo.toml --test cli_smoke chip_references` 并实测受影响入口。
消费者项目的治理使用
`appsdk-project-governance`；本 Skill 负责 SDK 源码开发。
通用编码方法和 plan/review/交付按全局规则与实际宿主合同执行。

巡检每轮按目标评估标准核对行动项。已验收或只等外部恢复信号，且当前没有可执行项时，
负责人在当轮[取消对应巡检](../../../collab/skills/collab/references/board-idle-patrol.md#无可执行项时取消巡检)，
并在原日志保留取消回执和恢复条件。收到新任务或恢复信号后，再判断是否需要恢复巡检。

## 项目开发操作

1. 观察实际入口、当前行为与目标；debug 先尝试原样本或最小复现。
   开发/debug 将观察与受影响路径交独立 Planner；纯文档/Skill 编辑直接执行。
2. 从最新 `origin/main` 按全局工作树规则创建独占 worktree，分支用 `codex/`。
   定位合同 → 分派 → owner → 消费者/失败终点，不新建无关治理骨架。
3. 实现唯一 owner；按下方范围选测，并在 CLI/公开接口验证受影响成功、失败和副作用。
   改安装或运行入口时再补对应正式安装/live 验收。
4. 完整重大 milestone 自检与适用行为验收完成后，在提交/集成边界独立 review 一次。
   finding 修复只补受影响验证和 finding 复核。按已有授权交付并追加项目摘要；
   文档/Skill 编辑只做针对性检查，不扩大到代码测试、构建或发布。

## 按风险选测

下面是选择入口，不是每次全部执行的清单。命令从仓库根运行。
先从测试源码确认 target/过滤器覆盖实际用例；过滤结果为零不算通过。
优先复用仍绑定相同输入、产物和范围的有效证据。

| 变更范围 | 相关验证入口 |
|---|---|
| 根级规则、项目开发 Skill、普通文档 | 检查语义、引用路径、Skill frontmatter 和 diff；不执行 Rust 测试 |
| 治理审计入口 | `python3 scripts/tests/test-governance-tables.py` 验证允许与拒绝，再按项目 AGENTS 在候选运行正式审计 |
| producer / 锁 | `--bin appsdk producer::lock_tests`、`--test platform_lock_cli`；producer 或共享生命周期/记录消费者变化再跑完整 `--test cli_smoke` |
| Guidance | `cargo test --manifest-path rust/Cargo.toml --locked --test cli_smoke guidance_`；涉及 setup/init 再选对应消费者用例 |
| Communication | `cargo test --manifest-path rust/Cargo.toml --locked --test communication_cli`；schema 变化再测 `communication_request_schema` / `communication_event_schema`；锁行为变化再测 `--bin appsdk communication::lock_tests` |
| Memory | `cargo test --manifest-path rust/Cargo.toml --locked --test cli_smoke project_memory`；涉及独立 binary 再验证其公开入口 |
| Registry | `cargo test --manifest-path rust/Cargo.toml --locked --bin appsdk registr`；再选 registration/init 和受影响 Communication 消费者 |
| 初始化、迁移、pin、编译、生命周期 | 在 `rust/tests/cli_smoke/` 和 `rust/tests/sdk_*_migration.rs` 找实际受影响用例，选择 target/精确名称；跨模块时扩大消费者覆盖 |
| 合同、模板、SDK 分发 Skills | JSON/版本一致性；bundle 投影、已有项目规则保护、init/升级与相应 Guidance/Memory 消费者；安装行为变化再测 installer |
| DAGPipe | `cargo test --manifest-path dagpipe/Cargo.toml --locked --all-targets` 或其中受影响用例；再选 `rust/` 的 DAG 接入消费者 |
| Collab | `cargo test --manifest-path collab/Cargo.toml --locked --test <target> <filter>` 或对应 binary 单测；target 从 `collab/tests/` / Cargo 目标确认；live 投递变化按模块验证映射复测 |
| AppSDK installer | `bash scripts/tests/test-install-global-appsdk.sh`；再验正式入口的版本、安装字节与受影响消费者 |

局部实现先运行对应测试；共享入口、schema、依赖或未知影响需要说明扩大的风险依据。
扩大到某个 Cargo 包不等于运行整个仓库，也不自动触发 release build、安装或 daemon 操作。
Rust 格式检查使用对应 manifest 的 `cargo fmt -- --check`。
结构/owner/maps 变化时，使用适用候选 binary 的
`appsdk verify-sdk-source-registry .` 验证源码映射；该检查不替代行为验收。

### 当前 CI 的实际范围

[verify.yml](../../../.github/workflows/verify.yml) 是自动选测与 release 门禁的执行入口。
选择逻辑单源在 [scripts/ci/select-verify-scope.sh](../../../scripts/ci/select-verify-scope.sh)，
其契约由 [scripts/tests/test-verify-selector.sh](../../../scripts/tests/test-verify-selector.sh)
用固定 fixture 驱动验证；workflow 只调用该脚本。

- 日常 push/PR 对 Guidance、Communication、Memory、Registry、producer、资源、
  registry home CLI target、安装器、DAGPipe、Collab、npm 和文档分别选择 job。
- producer 变化选择完整 `cli_smoke` target（覆盖 records/chain/retire 与 review
  消费者）、`--bin appsdk producer::lock_tests` 和 `--test platform_lock_cli`；
  Communication 变化在既有 `communication_cli`/schema 之外增加
  `--bin appsdk communication::lock_tests`。完整 `cli_smoke` 运行时，其覆盖的
  Guidance/Memory/Registry/资源 `cli_smoke` 分组步骤不再重复执行。
- verify foundation 的图、算子 owner、公开 CLI target 和静态 fixture 选择
  `rust_verify_foundation`。Linux 运行所有 target 的 `cargo check`，并验证
  当前 verify 算子、命令日志、嵌入图清单和公开 verify、DAGPipe 入口。
  Windows `windows-verify-foundation` 精确运行同一个公开 verify 用例。
  AppSDK full 另外验证当前内置模板和本项目需求账本，并运行 AppSDK Cargo
  测试。原生 Windows AppSDK job 构建两个正式 binary，运行现有锁、需求
  账本和公开 CLI 用例，并用正式 binary 验证最小项目和帮助入口。
- `rust_ontology_governance` 精确覆盖 `rust/src/guidance/compiler.rs`、
  `ledger.rs` 的 atomic writer、
  `rust/tests/ontology_governance_cli.rs`、`rust/tests/fixtures/ontology-governance/**`
  和 `contracts/guidance/guidance-manifest.schema.json`。Ubuntu 运行
  `ontology_governance_cli` 静态 fixture，覆盖 schema、新扩展、旧声明与重复替换，
  并执行 journal 到 plan cache 的静态共享 writer consumer，再做全部
  target 的编译检查。既有 Guidance 路由继续执行 scope/plan 回归。Windows 在既有
  `windows-verify-foundation` job 中运行同一静态 target，foundation CLI 步骤仍由
  `rust_verify_foundation` 控制。DAGPipe ontology 库、测试、示例和 fixture 选择
  `dagpipe` 与 `windows_dagpipe`，两平台执行库、治理 consumer 与示例真实入口，
  并用 `cargo check --all-targets` 检查其余调用者的编译兼容性。安装器 owner、
  包依赖、未知路径和 release 选择 `dagpipe_installer`，继续执行包级测试及适用
  原生安装黑盒。日常纯治理变更复用这一选择，减少无关安装及摘要用例。
- `contracts/maps/` 中的 module-registry、function-map、mainline-call-map、resource-map
  和 verification-map 选择 `source_registry`，从公开入口核对源码归属与绑定。
  未知 map 沿共享合同路由扩大检查。DAGPipe 的 AppSDK consumer 运行模块单测和 `dagpipe_validate` 公开
  用例。后者覆盖图与通知校验，生命周期记录链由其实际 owner 变化时选测。
- 上述共享文件可能同时承载其他职责。只改其他职责时，必须在同一变更补对应
  consumer 测试和选路，并由正常 Review 核对；selector 不解析源码符号、审批
  marker 或额外 registry，不从测试名称推断扩大覆盖。
- 仅 `rust/tests/cli_smoke/part_07.rs`、`part_08.rs` 和
  `rust/tests/sdk_resource_refresh_cli.rs` 的纯删除净变化，可用 same-diff numeric
  metadata 选择 compiler 加 replacement foundation suite。新增、rename、
  binary/unknown metadata 或测试支持变化保留原有 broader route。解锁只表示允许
  执行该替代选择，删除断言与替代语义 guard 仍须在 milestone Review 对照。
- `rust/tests/registry_home_cli.rs` 使用单独选择器：Ubuntu 运行两个通用 home
  用例，Windows AppSDK job 运行并要求精确三个用例（包括 USERPROFILE-only 注册
  消费者）；过滤不到或实际数不符均失败。其余 `rust/src/*` / `rust/tests/*`、
  共享合同、版本/依赖及未知路径目前仍可能选择整个 AppSDK 包；基线缺失仍扩大检查。
- workflow 或 selector 变化只选择 `workflow-contract` gate（选择器语法与契约），
  不再触发 AppSDK full、DAGPipe、Collab、installer 或 Windows 产品 job；同一 diff
  中的产品路径仍各自选测。`npm/**` 变化只选择 `npm` job（launcher/metadata 与
  artifact scripts 的 Node 测试），不扩大为 AppSDK full。
- 这是一项现存粒度限制。局部开发选测遵循上面的风险依据；修改 CI 选择器时，
  必须证明受影响消费者被覆盖，不能以空选择或绕 gate 缩短时间。
- 治理 Skill 的 `references/*.md` 参考正文变更选择 Docs 和 workflow-contract。
  后者使用正式安装器在隔离环境验证正文升级、导航和缺失目标拒绝。
  同一 diff 的机器 Guidance、schema、模板、源码和其他资源仍按各自路径选测。
- `sdk-skill-sources/project-memory/SKILL.md` 正文选择 Docs 和 workflow-contract。
  Memory 其他分发资产保留资源与 installer 路由。
- Memory 源码、公开 CLI target、schema、ontology 和规则晋升图选择 `rust_memory`。
  Ubuntu 检查三个声明 JSON 并执行 `memory_governance_cli`。
  Memory-only 在独立 `windows-memory` job 原生执行同一 target。
  混合输入同时选择 `windows_appsdk` 时，Memory target 由该通用 Windows job 执行。
  AppSDK full 和 release 也在通用 Windows job 执行该 target，两条 Windows 路径互斥。
- 普通功能分支 push 在精确默认分支 ref 可用时，按其与 head 的共同祖先选择
  完整 feature contribution，包括首次 push 的空/全零 before；默认 ref 不可用时
  才使用有效 before。两者都不可用或 contribution 为空时仍 full fallback。
  主线 push、PR 和 release 沿各自现有选择路径。
- 两个原生 Windows job 复用同一 selector：`windows_appsdk` 在 AppSDK 源码/测试或
  共享资源按现有路由变化时运行 MSVC 构建、共享锁与公开入口定向测试（包括三例
  Windows `registry_home_cli`）及公开 consumer smoke；`windows_dagpipe` 在 DAGPipe
  源码变化时运行库与 consumer 测试。`dagpipe_installer` 另选包级测试、release
  构建和安装黑盒，适用于安装器、依赖和需要扩大覆盖的路径。
  文档与 Collab-only 变化不触发它们。release run 的结果只绑定其 `head_sha`；
  任一适用 Review finding 修复后，须以修复候选重新执行受影响 job 和最终完整
  release matrix，不能将祖先 SHA 的产物当作当前发布证据。
- release（`v*` tag 或 `workflow_dispatch`）触发完整 release 产物图：Linux `release`
  完整门禁、Windows AppSDK MSVC 门禁与新增 macOS ARM64 native 门禁（断言 arm64
  host）各自构建并 stage/upload 一个 `appsdk-<version>-<triple>.tar.gz`（retention
  30 天）；三个 target 全部成功后 `package-appsdk` 用
  `npm/scripts/release-artifacts.js package` 校验并打包主包、三个平台包与
  `SHA256SUMS`；`npm-consumers` 在 Linux GNU x64、Windows MSVC x64、macOS ARM64
  三个原生 runner 上消费同一组最终 tarball。该图只在 release 运行，普通 push/PR
  不产出可发布包。手动 dispatch 等同于请求完整发布候选检查。

## 规则与 Skill 升级

读取生效的全局规则、根级 AGENTS、项目开发 Skill、相关分发规则及实际 CI/hooks。
按差异记录位置、owner、delete/merge/narrow/add、依据、保留保障和入口影响。
直接复用当前任务笔记或审计文档，不新建强制 registry、审批账本或测试调度系统。

- 本项目架构/边界修改根级 AGENTS；开发操作修改本 Skill。
- 消费者模板修改 `templates/minimal/AGENTS.md`；分发 Skill 修改
  `sdk-skill-sources/<name>/`，通过正式 installer 安装，保留一个正文 owner。
- 分发升级用当前迁移机制追加版本，保留历史快照；审计消费者当前规则与 CI/hooks，
  按 owner 删除、合并或收窄旧规则，不能只刷新 SDK pin 就宣称完成项目规则升级。
- Guidance 仅在已选择使用且规则输入变化时重新 compile；SDK-only 升级不触发
  Collab 状态迁移、reset 或无关 daemon 维护。

## 项目本地提交门禁

`scripts/check-worktree-limit.sh` 是 worktree 数量门禁的唯一运行时 owner。
从 `2026-10-30 04:36 UTC` 起，仓库全部注册 worktree（含主树）超过 20 个时
拒绝提交；截止前不因数量超限阻断。生产入口读取真实 UTC，无时间或跳过开关。

显式激活入口为 `bash scripts/install-project-commit-gate.sh <目标仓库绝对路径>`。
它在目标仓库 common Git hooks 目录安装 `pre-commit` 和独立 sidecar，
不引用临时工作树，不修改 `core.hooksPath` 或全局配置。项目 master 协调激活。
已有非本工具管理的 hook、sidecar、配置的 hooksPath 或不明确归属时，保留原状，
由 hook owner 确认接入位置；不得删除、绕过或自动搬移已有 hook。

验证使用 `bash scripts/tests/test-worktree-commit-gate.sh`，在独立临时仓库内执行
真实提交，覆盖截止前后、11/20 个工作树合法、21 个拒绝和已有 hook 行为。本地执行将 `TMPDIR`
设为本任务外置目录内的独占测试目录；不要用业务主树的提交或第 21 棵树做探测。
此变更只需 shell、选择器和真实提交验证，不触发 Rust 构建或 daemon 操作。

## 构建、安装与发布

按改动涉及的产品选择正式入口：

| 产品 | 构建/安装入口 | 运行验收边界 |
|---|---|---|
| AppSDK | `cargo build --release --manifest-path rust/Cargo.toml --locked`；`scripts/install-global-appsdk.sh` | 官方 installer 安装两个 binary 和三个分发 Skills；验证 installed 版本及受影响真实消费者，无 daemon |
| DAGPipe | `scripts/install-global-dagpipe.sh` | 独立 CLI/SDK 安装；验证受影响图或真实库 consumer，无 daemon |
| Collab | `scripts/build-collab.sh`；`scripts/install-global-collab.sh`；`collab/scripts/package-collab-tarball.sh` | 正式 release 构建由脚本分配 host build 版本；installer 不操作 daemon 生命周期。离线 tar 包由 `package-collab-tarball.sh` 生成，其 `install.sh` 与 installer 同为二进制 + Skills + `install-autostart`。全局 daemon 由 `collab up --restart` 重启生效，agent 只用 `collab context` 恢复 peer，不按任务内容增加身份校验 |

Collab 修复或升级的标准交付与生效流程：

1. 在独占 worktree 完成实现、受影响测试与独立 Review，将修复合流到最新 `main` 并清理已合流 worktree。
2. 从最新 `main` 检出执行本地构建与全局安装：`scripts/build-collab.sh` 后执行 `scripts/install-global-collab.sh`（更新 `~/.cargo/bin/collab*` 及 `~/.agents/skills/collab`）。
3. 从项目根执行 `~/.cargo/bin/collab up --restart` 重启全局 daemon，随后运行 `~/.cargo/bin/collab status` 与 `~/.cargo/bin/collab --version` 核对 `daemon_version` 与安装版本一致；需要恢复身份的原宿主会话运行 `collab context`（只读核对用 `collab context --query`）。`collab down`、维护密码与 `tmux kill-server` 仍严格禁止由 agent 自动执行。

候选 `target/` 产物用于 build/test；安装与 live 验收使用正式安装位置。
Collab 安装、源码与 live 验收分别报告；`collab up`（含 `--restart`）是唯一允许的 agent 启停入口，`collab down` 与维护凭据不进入 agent 接口。

完整 AppSDK release 门禁沿 `verify.yml` 的 release job：AppSDK 与 DAGPipe 完整测试、
格式、合同/版本、两个 release binary 构建、installer 事务、源码 registry 与真实
consumer smoke。Collab 不自动进入 AppSDK release 产品；受影响时走其单独门禁。

发布证据绑定准确候选与 commit/tag；公开资产下载后核对字节/哈希。
已发布 tag/assets 不修改。仅根级文档/开发 Skill 变化不升级 SDK 版本或重发产品。

### 平台与分发渠道

发布能力演进时，读取 [跨平台与渠道方案](../../../docs/design/release-distribution.md)。
按产品及 OS/CPU/ABI 定义验收；Windows 的路径、真实排他锁、事务、IPC 与进程
语义由对应 owner 处理，不能用无锁/空实现替代现有保障。各渠道复用已验 binary、
资源、版本与 commit；新增 npm 入口先验证 pack 和干净环境安装/升级，再公开发布。
同步 README 的起步命令与平台/渠道矩阵，只将已有适用证据的格子标为支持。
