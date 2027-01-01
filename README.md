# AppSDK

AppSDK 自身使用仓库内的 `.appsdk/project.json` 和 `.appsdk/requirements.json`。
在仓库根目录运行 `appsdk verify .` 可检查项目布局、需求归属和版本。
`appsdk dagpipe inspect` 从执行时绑定的命令表、对象关系和流水线导出 JSON。
命令行别名直接选择同一函数。
执行 `cargo test --locked --manifest-path rust/Cargo.toml --test cli_smoke -- --test-threads=1`
同时验证本仓库和独立临时项目。

AppSDK 为 AI 与开发者提供通用项目治理：明确目标和变更边界，维护项目规则与
模块合同，校验交付证据，编译并发布可追溯产物。业务源码、协议、provider 和
业务 pipeline 由使用它的项目拥有。

默认流程是：**明确目标与范围 → 实现 → 受影响验证 → 适用 review → 交付**。
日常按风险选测，release 执行完整发布门禁。Guidance 与 Memory 按需使用。

## 两个活跃模块如何配合

| 模块 | 提供什么 | 何时使用 | 安装入口 |
|---|---|---|---|
| **AppSDK** · `rust/` | 单一 multicall `appsdk` 二进制（符号链接 `chip-netlist`/`chip-change-gate`/`wt-new`/`wt-ship`/`wt-clean`/`project-memory`/`table-tool`）与四个 SDK Skills | 开始项目治理；按需启用 Guidance 和 Memory | `scripts/install.sh` / `scripts/install.ps1` |
| **DAGPipe** · `dagpipe/` | `pipeline_runtime` Rust 库、`dagpipe` CLI、SDK 副本与运行 Skill | 声明、校验和执行确定性 DAG，或在 Rust 项目注册 Operators | `dagpipe/scripts/install.sh` / `dagpipe/scripts/install.ps1` |
| **Table Engine** · `table-engine/` | `appsdk-table-engine`（workspace 内唯一 PDP 引擎） | 所有离散规则表与状态机求值 | 随 workspace 构建 |

`collab/` 已从 `main` 物理移除并归档于 git tag `archive/collab-final`，不再构建、测试、发布、安装或随 Skill 分发。

```mermaid
flowchart LR
    P[消费者项目] --> A[AppSDK：治理与交付验证]
    A --> D[DAGPipe：确定性图运行库]
```

AppSDK 在源码中以 path dependency 使用 DAGPipe；普通 `appsdk init` 不重复
安装独立 DAGPipe CLI。两个模块在同一仓库维护，安装生命周期各有 owner。

## 安装 AppSDK

AppSDK npm 主包 `0.1.15` 已公开发布，支持 macOS ARM64、Linux x64 GNU 和原生
Windows x64 MSVC。需要 Node.js 24 或更新版本：

```bash
npm install --global @jsonstudio/appsdk@0.1.15
appsdk version
```

npm 安装提供 `appsdk` 与 `project-memory` 命令；它不会初始化项目、启动 daemon，
也不会覆盖共享 Skill 目录。npm 包内含随 SDK 发布的 Skill 文件。

源码安装供 macOS/Linux 开发者使用，需要 Git、Rust/Cargo 与本机 C 工具链：

```bash
git clone https://github.com/Jasonzhangf/appsdk.git
cd appsdk
./scripts/install.sh
appsdk version
```

`scripts/install.sh`（Windows 用 `scripts/install.ps1`）执行 `cargo install --path rust --force --locked` 并调用 `appsdk install-assets`，将 `appsdk` 与 multicall 符号链接安装到 `~/.local/bin`，将四个 Skills 安装到 `~/.agents/skills/`，将封测 WASM chips 安装到 `~/.local/share/appsdk/chips/sealed`。

当前最新公开源码版本为 [`v0.1.0015`](https://github.com/Jasonzhangf/appsdk/releases/tag/v0.1.0015)；
npm 主包版本为 [`@jsonstudio/appsdk@0.1.15`](https://www.npmjs.com/package/@jsonstudio/appsdk)。
源码 installer 仍用于将 Skills 安装到 `~/.agents/skills/`；Windows 用户可通过 npm
安装 CLI，但本仓库的 Bash 源码 installer 不支持原生 Windows。WSL 按 Linux 环境验收。

## 如何开始治理

### 新项目

在目标项目的父目录运行：

```bash
appsdk new ./my-project
cd my-project
appsdk verify
```

生成骨架后，读取项目 `AGENTS.md`，由项目 owner 明确目标、模块归属、
业务源码位置、构建命令和验收要求。`verify` 检查配置和目录布局。请在
`.appsdk/project.json` 中配置真实的 `blackbox_test_command` 并单独运行。
未配置或旧值为 `true` 时，仍缺少业务验收证据。

### 已有项目

在已有项目的 canonical main checkout 中准备初始化：

```bash
cd /path/to/existing-project
appsdk prepare
```

与 Agent 确认 `.appsdk-prepare.json` 中的目标、项目根、旧代码边界、允许/
禁止修改路径及验收，将准备记录完整确认后执行：

```bash
appsdk init
appsdk verify
```

需要将治理项目放在子目录时，在准备记录中确认该相对根，并使用
`appsdk init --project-root <relative-path>`。普通 init 保留已有项目规则；
旧 SDK pin 不匹配时应按迁移 Skill 升级，不能通过重复 init 绕过。

### 从规则走到日常开发

请 Agent 读取上层规则、项目 AGENTS/Skills、真实测试命令和 CI/hooks，
审计哪些旧规则应删除、合并或收窄；将项目事实保存在项目 AGENTS，开发
操作保存在项目 Skill，并同步实际测试入口。已有规则无需整份替换。

- 提交前验证变更影响范围和必要消费者；共享合同/依赖的风险决定扩大范围。
- 适用的独立 review 在完整重大 milestone 的交付边界执行。
- release 执行完整门禁，保留准确的源码、产物与消费者证据。
- Guidance、Memory 和协作队列按实际需要启用。

若选择 Guidance，在模块已绑定后执行只读 setup intake：

```bash
appsdk guide init --task guidance-setup --mode bootstrap --module app-core
```

`app-core` 替换为真实 module ID。读取返回的 setup proposal，按项目授权更新
规则源，再执行 `appsdk guide compile`。详细用法见下方 Guidance 文档。
治理 reset 会替换旧 epoch，须按迁移 Skill 明确范围和授权。

## 使用 DAGPipe

以下安装命令从 AppSDK 源码 checkout 根目录运行。

```bash
./dagpipe/scripts/install.sh
dagpipe modules list
dagpipe sdk path
dagpipe graph validate dagpipe/examples/governance_graph.json
```

图校验检查拓扑与合同；业务 Operators 由消费者注册。
Rust 库消费、并发和效果语义见 [DAGPipe 使用指南](dagpipe/docs/usage.md)。
DAGPipe 无 daemon。

## 平台与渠道状态

下表按产品和 CPU 架构区分，并只标记已有原生构建与消费者证据的范围：

| 平台 | AppSDK | DAGPipe | 下载/渠道 |
|---|---|---|---|
| macOS ARM64 | v0.1.0015 原生 release 与 npm consumer 通过 | 随 AppSDK 构建依赖；独立 CLI 未单独发布 | [GitHub release](https://github.com/Jasonzhangf/appsdk/releases/tag/v0.1.0015)、npm |
| Linux x64 GNU | v0.1.0015 原生 release 与 npm consumer 通过 | release 测试及 AppSDK consumer 通过 | [GitHub release](https://github.com/Jasonzhangf/appsdk/releases/tag/v0.1.0015)、npm |
| Windows x64 MSVC | 原生 MSVC、reset/junction 和 npm consumer 通过 | 原生安装/升级与 Cargo consumer 通过 | [GitHub release](https://github.com/Jasonzhangf/appsdk/releases/tag/v0.1.0015)、npm |
| macOS x64 / Linux ARM64 / Windows ARM64 | 未提供对应架构产物与完整消费者验收 | 未提供对应架构矩阵 | 当前不支持声明 |

本次发布的完整三平台 release matrix 为 [run 38067264460](https://github.com/Jasonzhangf/appsdk/actions/runs/38067264460)，
PR 集成矩阵为 [run 38067143144](https://github.com/Jasonzhangf/appsdk/actions/runs/38067143144)。
归档 manifest 绑定源提交 `ab6e57501316b92f4e84247924ea13cbc809dd06`。`collab/` 已从 `main` 物理移除并归档于 git tag `archive/collab-final`，不随 AppSDK 发布或安装。三平台产物、
npm 包边界、版本映射与交付顺序见
[跨平台与发布渠道方案](docs/design/release-distribution.md)。新增平台和渠道
完成对应验收后更新本表；编译成功不等于该平台的完整运行支持。

## 文档路由

| 你要做什么 | 阅读入口 |
|---|---|
| 开始项目治理、理解初始化与模块合同 | [项目集成](docs/design/appsdk-project-integration.md)、[治理 Skill](sdk-skill-sources/appsdk-project-governance/SKILL.md) |
| 审计/升级现有规则 | [治理 Skill：绕表审计门禁](sdk-skill-sources/appsdk-project-governance/SKILL.md#绕表审计门禁) |
| 建立实证验证环境与 Feature 升级更新证据 | [实证验证 Skill](sdk-skill-sources/appsdk-empirical-verification/SKILL.md) |
| 迁移 SDK 或授权重置治理 | [迁移 Skill](sdk-skill-sources/appsdk-migration/SKILL.md) |
| 使用 Guidance | [Harness 架构](docs/architecture/development-process-control-harness.md)、[详细合同](docs/design/appsdk-guidance-framework.md) |
| 编译、promotion、freeze 与版本化消费 | [Promotion 合同](docs/design/playground-active-promotion.md)、[生命周期记录](docs/design/lifecycle-records.md)、[分区转换](docs/architecture/zone-transition-matrix.md) |
| 使用项目记忆 | [Memory 设计](docs/design/project-memory.md)、[Memory Skill](sdk-skill-sources/project-memory/SKILL.md) |
| 接入通信、投递与消费回执 | [Communication 合同](docs/design/apps-sdk-communication.md) |
| 声明/运行 DAG | [DAGPipe](dagpipe/README.md)、[SDK 接入职责](docs/design/dagpipe-internal-module.md) |
| 开发本仓库、按风险选测 | [根级 AGENTS](AGENTS.md)、[appsdk-dev Skill](.agents/skills/appsdk-dev/SKILL.md) |
| 平台适配、发布资产与 npm 等渠道 | [发布方案](docs/design/release-distribution.md) |

## 验证与发布

[verify.yml](.github/workflows/verify.yml) 按实际变更选择组件。部分未细分 Rust
路径、共享合同/版本与未知路径仍扩大到整个 AppSDK 包；该限制在开发 Skill
中记录。版本 tag 或 `workflow_dispatch` 执行完整 AppSDK release 候选门禁：
AppSDK/DAGPipe 完整测试、合同/版本一致性、Linux/Windows/macOS release binaries、
installer、source registry 与三个原生 npm consumer smoke。`collab/` 已从 `main` 物理移除并归档于 git tag `archive/collab-final`，不参与发布门禁或安装。

此仓库的根级规则和开发 Skill 管理 SDK 源码开发。消费者项目的
Playground/Active/Protected 分区和治理合同在相应设计中定义；根仓库
不会因为存在 AGENTS 就自动成为已注册的 AppSDK 消费者项目。
