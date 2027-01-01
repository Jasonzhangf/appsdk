# Cargo Publish Readiness（crates.io 发布就绪清单）

本文档记录 AppSDK 4 个本地 workspace Rust crate 的依赖顺序、当前就绪状态与发布命令。

## 1. 四 Crate Workspace 发布顺序

仓库根 [Cargo.toml](../../Cargo.toml) 将以下 4 个 crate 组织为单一本地 workspace，按依赖拓扑从底层到顶层依次发布：

| 顺序 | Crate | 清单路径 | 当前版本 | 关键依赖 |
|---|---|---|---|---|
| 1 | `appsdk-table-engine` | `table-engine/Cargo.toml` | `0.2.0` | 无 AppSDK 内部依赖（已吸收进本仓，不再依赖外部 git 修订） |
| 2 | `pipeline_runtime` | `dagpipe/Cargo.toml` | `0.2.0` | `table_engine`（workspace 内本地路径依赖） |
| 3 | `appsdk-chip-compiler` | `dagpipe/src/chip-compiler/Cargo.toml` | `0.2.0` | `pipeline_runtime`（workspace 内本地路径依赖） |
| 4 | `appsdk` | `rust/Cargo.toml` | `0.2.0` | `appsdk-chip-compiler`、`pipeline_runtime`、`table_engine`（单一 multicall `appsdk` 二进制，由 `appsdk install-assets` 创建 `chip-netlist`/`chip-change-gate`/`wt-new`/`wt-ship`/`wt-clean`/`project-memory`/`table-tool` 符号链接） |

## 2. 已解除项与剩余前提

- 已解除：`appsdk-table-engine` 已吸收进本仓 `table-engine/`，消除外部 git 依赖。
- 已解除：所有跨包 `include_str!("../../../../...")` 已迁移为 `rust/build.rs` 拷贝至 `OUT_DIR/assets/` 并优先复用仓根单源、独立打包回退 `rust/assets/`。
- 已解除：`npm/`、`collab/` 及业务级 `.py`/`.js`/`.mjs`/`.ts`/`.sh` 脚本已全部移除，统一为单二进制 multicall Rust 工具链。
- 剩余发布前提：在发布到 crates.io 前，为内部路径依赖补齐对应注册表版本约束，并在具备 `CARGO_REGISTRY_TOKEN` 的环境中按顺序执行 `--dry-run` 与正式发布。

## 3. 发布命令

```sh
# 1. 发布 appsdk-table-engine
cargo publish --manifest-path table-engine/Cargo.toml --dry-run
cargo publish --manifest-path table-engine/Cargo.toml

# 2. 发布 pipeline_runtime
cargo publish --manifest-path dagpipe/Cargo.toml --dry-run
cargo publish --manifest-path dagpipe/Cargo.toml

# 3. 发布 appsdk-chip-compiler
cargo publish --manifest-path dagpipe/src/chip-compiler/Cargo.toml --dry-run
cargo publish --manifest-path dagpipe/src/chip-compiler/Cargo.toml

# 4. 发布 appsdk
cargo publish --manifest-path rust/Cargo.toml --dry-run
cargo publish --manifest-path rust/Cargo.toml
```

## 4. 说明

- `collab/` 已冻结/归档于 git tag `archive/collab-final`，不纳入发布计划。
- 仅保留极简引导脚本 `scripts/install.{sh,ps1}`（调用 `cargo install --path rust --force --locked` 后执行 `appsdk install-assets`）与 `dagpipe/scripts/install.{sh,ps1}`。
