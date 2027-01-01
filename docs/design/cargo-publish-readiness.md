# Cargo Publish Readiness（crates.io 发布就绪清单）

本文档记录 AppSDK 相关 4 个 Rust crate 发布到 crates.io 的依赖顺序、当前阻塞项与解阻后的标准发布命令。在阻塞项全部清除并完成 dry-run 验证前，不执行正式发布。

## 1. 四 Crate 发布顺序

按依赖拓扑从底层到顶层依次发布：

| 顺序 | Crate | 清单路径 | 当前版本 | 关键依赖 |
|---|---|---|---|---|
| 1 | `appsdk-table-engine` | 外部仓 `routecodex`（`v3/crates/routecodex-v3-fsm`） | git rev `c1a255e95c34f57a87df61ed36e4897f766c4b09` | 无 AppSDK 内部依赖 |
| 2 | `pipeline_runtime` | `dagpipe/Cargo.toml` | `0.4.0` | `table_engine`（当前为 git 依赖） |
| 3 | `appsdk-chip-compiler` | `dagpipe/src/chip-compiler/Cargo.toml` | `0.1.0` | `pipeline_runtime = "0.4.0"`（当前为 path 依赖） |
| 4 | `appsdk` | `rust/Cargo.toml` | `0.1.49` | `appsdk-chip-compiler = "0.1.0"`、`pipeline_runtime = "0.4.0"`、`table_engine`（当前为 git 依赖） |

## 2. 当前阻塞项

1. `appsdk-table-engine` 未在 crates.io 发布（HTTP 404）：
   - `dagpipe/Cargo.toml` 与 `rust/Cargo.toml` 的 `table_engine` 均以 git 依赖指向 `https://github.com/Jasonzhangf/routecodex.git` rev `c1a255e95c34f57a87df61ed36e4897f766c4b09`。
   - crates.io 拒绝包含未指定注册表版本的 git 依赖；须先在 `routecodex` 发布 `appsdk-table-engine` 到 crates.io，再将两个 manifest 改为对应 crates.io 版本号。
2. 跨 crate 边界的 `include_str!` 路径（`cargo package` 打包时无法读取包根之外的文件）：
   - `rust/src/operators/dagpipe/embedded.rs`：46 处 `include_str!("../../../../...")`（指向 `rust/` 包根外的 `docs/dagpipe/` 等文件）。
   - 其他同级跨包 `include_str!` 引用：`rust/src/config/mod.rs`（4 处）、`rust/src/operators/dagpipe/mod.rs`（4 处）、`rust/src/operators/dagpipe/tests.rs`（3 处）、`rust/src/operators/memory/mod.rs`（1 处）。
   - 须通过 `build.rs` 拷贝/生成或将资产收编进 `rust/` 包内并核对 `Cargo.toml` 的 `include` 列表。
3. 缺少本机 crates.io 凭据：
   - 当前环境不存在 `~/.cargo/credentials*`，无法执行 `cargo publish`（需通过 `cargo login` 或 CI secret `CARGO_REGISTRY_TOKEN` 注入）。

## 3. 解阻后的发布命令

在 3 个阻塞项全部清除且 `main` 通过完整 CI 后，按顺序执行（每步先 `--dry-run`，发布后确认 crates.io 索引同步再继续下一步）：

```sh
# 1. 在 routecodex 仓库发布 appsdk-table-engine
cargo publish --manifest-path v3/crates/routecodex-v3-fsm/Cargo.toml --dry-run
cargo publish --manifest-path v3/crates/routecodex-v3-fsm/Cargo.toml

# 2. 发布 pipeline_runtime（先将 table_engine 改为 crates.io 版本）
cargo publish --manifest-path dagpipe/Cargo.toml --dry-run
cargo publish --manifest-path dagpipe/Cargo.toml

# 3. 发布 appsdk-chip-compiler
cargo publish --manifest-path dagpipe/src/chip-compiler/Cargo.toml --dry-run
cargo publish --manifest-path dagpipe/src/chip-compiler/Cargo.toml

# 4. 发布 appsdk（先将 table_engine 改为 crates.io 版本并解决跨包 include_str!）
cargo publish --manifest-path rust/Cargo.toml --dry-run
cargo publish --manifest-path rust/Cargo.toml
```

## 4. 说明

- `collab/` 已从 `main` 物理移除并归档于 git tag `archive/collab-final`，不纳入发布计划。
- 本清单不替代既有 npm / GitHub Release 发布通道（见 [release-distribution.md](release-distribution.md)）。
