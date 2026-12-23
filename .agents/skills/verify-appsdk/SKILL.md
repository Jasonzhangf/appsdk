---
name: verify-appsdk
description: "AppSDK 仓库自身 CLI（appsdk / project-memory）的实证主义验证 Skill：隔离沙盒构建启动、只读 Doctor 体检、真实 CLI 路径驱动、跨清理存活证据采集与安全清理。"
---

# Verify AppSDK

针对 AppSDK 源码仓库自身的项目级实证验证入口（由 [appsdk-empirical-verification](../../../sdk-skill-sources/appsdk-empirical-verification/SKILL.md) 规范生成）。

- **Surface**：本地短生命周期 CLI（`appsdk` 与 `project-memory`），无常驻 daemon。
- **Isolation**：每次驱动使用独占 `--run-dir`（内部隔离 `HOME`、`APPSDK_HOME` 与 `PROJECT_MEMORY_HOME`），可安全并发，不污染真实 `$HOME` 或仓库源码。

## Launch

先在当前候选 checkout 构建 release binary 一次：

```bash
cargo build --release --manifest-path rust/Cargo.toml --locked
```

就绪条件：`${CARGO_TARGET_DIR:-rust/target}/release/appsdk` 与 `${CARGO_TARGET_DIR:-rust/target}/release/project-memory` 均为可执行文件，且 `doctor` 校验通过。

## Doctor

驱动任何 Feature 前以及任意失败后，先运行只读体检：

```bash
bash .agents/skills/verify-appsdk/scripts/verify-appsdk.sh doctor
```

预期输出 `DOCTOR_OK`（检查可执行文件存在、`appsdk version` 与 `rust/release-version` 一致、`appsdk dagpipe inspect` 正常返回 JSON，且零写入副作用）。

## Drive

按 [features/README.md](features/README.md) 索引驱动目标 Feature（`--run-dir` 与 `--evidence-dir` 必须为仓库外两个独立目录）：

```bash
RUN_DIR="$(mktemp -d "${TMPDIR:-/tmp}/appsdk-verify-run.XXXXXX")"
EVIDENCE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/appsdk-verify-evidence.XXXXXX")"

bash .agents/skills/verify-appsdk/scripts/verify-appsdk.sh drive init-and-verify \
  --run-dir "$RUN_DIR" --evidence-dir "$EVIDENCE_DIR"
```

可选 Feature ID：`init-and-verify`、`requirements-ledger`、`project-memory`。

## Evidence

- 证据根目录：由 `--evidence-dir <dir>` 显式指定（位于 `--run-dir` 外部，跨清理存活）。
- 每个 Feature 产出位于 `<evidence-dir>/<feature>/`：
  - `transcript.log`：每一步执行命令、退出码与关键断言结果。
  - `*.stdout` / `*.stderr`：真实 CLI 原始输出与报错。
  - `*.json`：回执 JSON 与持久化文件读回快照。
- 实证标准：同时覆盖合法路径与拒绝路径，且对写入类操作做只读二次读回校验。

## Cleanup

每次运行结束（包含失败轮次）后立即清理沙盒运行目录，绝不删除 `--evidence-dir`：

```bash
bash .agents/skills/verify-appsdk/scripts/verify-appsdk.sh cleanup "$RUN_DIR"
test ! -e "$RUN_DIR" && test -d "$EVIDENCE_DIR"
```

`cleanup` 仅删除传入的 `<run-dir>`，不会调用 `pkill` / `killall`，也不会触碰真实 `$HOME`、仓库文件或 `--evidence-dir`。

## Helpers

可执行脚本：[scripts/verify-appsdk.sh](scripts/verify-appsdk.sh)

| 子命令 | 用法 | 说明 |
|---|---|---|
| `doctor` | `verify-appsdk.sh doctor` | 只读检查 release binary、版本一致性与 `dagpipe inspect` |
| `drive` | `verify-appsdk.sh drive <feature> --run-dir <dir> --evidence-dir <dir>` | 在隔离沙盒中驱动单个 Feature 并采集完整证据 |
| `cleanup` | `verify-appsdk.sh cleanup <run-dir>` | 仅删除指定沙盒运行目录，保留证据目录 |
