# 提交前门禁（Commit Gate）：三层架构与 `nn-code check`

AppSDK 治理将提交前门禁划分为职责不重叠的三层，不把外部 `nn-code` 二进制耦合进零依赖的 `appsdk verify` Rust 主流程：

1. 工作树与分支保护：`appsdk wt check-limit`（默认钩子）或仓库 `.githooks/pre-commit`（禁止直提 `main`/`master` 并限制注册工作树总数）。
2. 增量 AST、值流与调用链快检：`nn-code check --repo . --staged --compact` + 仓库级 `.nncode/checks.toml`（毫秒级拦截静默吞错、生产 `unwrap`/`expect`/`panic!`、新增 `#[allow(...)]`、白名单外受限 API 调用与捕获未消费错误）。
3. 架构结构、芯片与复用门禁：`chip-change-gate check --staged`（网表拓扑、纯电路零分支、Bug/Split/Feature 证据）与 `appsdk verify .`（表规范、表重叠、Token 骨架查重、实证验证技能合同）。

## 神经符号裁决边界

`nn-code check` 返回的 `verdictAuthority` 必须为 `"deterministic_symbolic_receipts"`：`op-diagnose-rank.nnbin` 微芯片仅对下一步核验动作排序，所有豁免与违规裁决一律由确定性符号核验（`ast-grep` / `slice` 测试作用域 / `value-flow --direction sink` / `calls --direction callers`）回执给出。

## 退出码与缺失二进制契约

由 `appsdk gate pre-commit` 统一实现，仅在仓库根目录存在 `.nncode/checks.toml` 时运行：

- `RC=0`：放行。
- `RC=1`（确证违规）与 `RC=4`（配置或参数非法）：严格拦截（fail-closed），输出违规位点 JSON 与修复提示。
- `RC=2`（0 确证违规但触发候选/步数预算上限）：默认打印 `[pre-commit] nn-code check incomplete (gaps)` 与 JSON 缺口并放行；设置 `NN_CODE_CHECK_STRICT_INCOMPLETE=1` 时转为严格拦截。
- 缺少 `nn-code` 二进制（如远端 CI）：默认打印 `[pre-commit] nn-code not installed, skipping local AST/flow check` 并放行；设置 `NN_CODE_REQUIRED=1` 时严格拦截。

## 规则单真源（SSOT）边界

- 不在 `.nncode/checks.toml` 中重复 `appsdk verify`（Table Standard v1、表重叠、Token 骨架查重、`bloat_budget` 行数/依赖/命名预算）或 `chip-netlist`（纯电路零分支、Shell 复杂度、密封 Ontology、禁本地重复实现核心算子、拓扑连线）的规则。四门禁完整分工见 [anti-bloat.md](anti-bloat.md)。
- Shell 允许作用域以 `.appsdk/shell-manifest.json` 为唯一真源；修改清单后运行 `appsdk verify . --emit-shell-rules` 生成并同步 `.nncode/checks.toml` 中的 `allowed_scopes`，并自动附带 `no-placeholder-mock` 与 `no-internal-test-mock` 两条增量防占位/防内部 Mock 规则，`appsdk verify` 会交叉核对两份配置一致性（这两条规则不绑定 shell effect，不会触发 `BLOAT_SHELL_CHECKS_SCOPE_ESCAPE`）。
- `.nncode/checks.toml` 只承载跨语言增量代码卫生、占位与内部 Mock 拦截（`no-placeholder-mock`、`no-internal-test-mock`）、模块越权边界（`allowed_scopes` + `trace_callers = true`）与捕获未消费错误（`verify_flow_capture = "ERR"`）。

## 标准 `.nncode/checks.toml` 模板

建议显式覆写 `silent-swallow`（仅拦截被丢弃的函数调用、方法调用或 `.await`，避免误报 `let _ = plain_ident;`）与 `allow-suppress`（仅拦截安全、错误处理与关键 Clippy 抑制，避免误报静态表与 serde 结构上的 `#[allow(dead_code)]`）：

```toml
use_defaults = true

[[rules]]
id = "silent-swallow"
severity = "error"
message = "Result or exception from a call/await is silently discarded without handling or propagation"
hint = "Propagate the error with `?`, log/handle it explicitly, or return a typed error."
exclude_tests = true
patterns = [
  { lang = "rust", ast = "let _ = $FN($$$ARGS);" },
  { lang = "rust", ast = "let _ = $RECV.$METHOD($$$ARGS);" },
  { lang = "rust", ast = "let _ = $EXPR.await;" },
  { lang = "typescript", ast = "try { $$$BODY } catch ($ERR) {}" },
  { lang = "javascript", ast = "try { $$$BODY } catch ($ERR) {}" },
]

[[rules]]
id = "allow-suppress"
severity = "warning"
message = "Safety, error-handling, or Clippy lint suppression attribute introduced"
hint = "Resolve the underlying compiler or Clippy diagnostic instead of suppressing it with `#[allow(...)]`."
exclude_tests = true
patterns = [
  { lang = "rust", ast = "#[allow(unused_must_use)]" },
  { lang = "rust", ast = "#[allow(unused_results)]" },
  { lang = "rust", ast = "#[allow(unreachable_patterns)]" },
  { lang = "rust", ast = "#[allow(improper_ctypes)]" },
  { lang = "rust", ast = "#[allow(unsafe_code)]" },
  { lang = "rust", ast = "#[allow(clippy::unwrap_used)]" },
  { lang = "rust", ast = "#[allow(clippy::expect_used)]" },
  { lang = "rust", ast = "#[allow(clippy::panic)]" },
  { lang = "rust", ast = "#[allow(clippy::todo)]" },
  { lang = "rust", ast = "#[allow(clippy::unimplemented)]" },
  { lang = "rust", ast = "#[allow(clippy::let_underscore_must_use)]" },
]

[[rules]]
id = "no-debug-stubs"
severity = "error"
message = "Debug or unfinished stub left in production code"
hint = "Remove todo!/unimplemented!/dbg!/debugger before committing."
exclude_tests = true
patterns = [
  { lang = "rust", ast = "todo!($$$ARGS)" },
  { lang = "rust", ast = "unimplemented!($$$ARGS)" },
  { lang = "rust", ast = "dbg!($$$ARGS)" },
  { lang = "typescript", ast = "debugger" },
  { lang = "javascript", ast = "debugger" },
]

[[rules]]
id = "unhandled-error-binding"
severity = "error"
message = "Captured error binding does not flow to any log, conversion, report, or return sink"
hint = "Log, propagate, or explicitly convert the captured error binding instead of ignoring it."
exclude_tests = true
verify_flow_capture = "ERR"
patterns = [
  { lang = "rust", ast = "if let Err($ERR) = $CALL { $$$BODY }" },
  { lang = "typescript", ast = "try { $$$BODY } catch ($ERR) { $$$HANDLER }" },
  { lang = "javascript", ast = "try { $$$BODY } catch ($ERR) { $$$HANDLER }" },
]
```

## 自动生成的防占位与防内部 Mock 规则（`--emit-shell-rules`）

运行 `appsdk verify . --emit-shell-rules` 会自动输出以下两条规则片段（完整红线与白名单见 [anti-bloat.md](anti-bloat.md)）：

- `no-placeholder-mock`（`exclude_tests = true`）：增量拦截生产代码中的未实现桩、Mock/Stub/Fake/Dummy/Noop 声明及 fallback 接线；不接受行内豁免注释。
- `no-internal-test-mock`：拦截测试代码中使用 `vi.mock`、`jest.mock`、`sinon.stub` 替身内部 `operators/`、`chips/`、`fsm/`、`policy`、`table_engine` 或 `pipeline_runtime` 路径；仅允许在真实外部 I/O 边界使用替身。

## 多工作区 / 子目录接入（如 `v4/`、`mini-daemon/`）

当子项目位于单仓子目录且持有独立 `<subdir>/.nncode/checks.toml` 时：

1. `--config` 必须为相对于 `--repo` 的路径（禁止传仓库外绝对路径）。
2. 提交前增量门禁：
   `nn-code check --repo . --staged --scope <subdir> --config <subdir>/.nncode/checks.toml --compact`
3. 全量治理巡检（较大子树显式调高步数预算，避免默认 128 步触发 `RC=2 CHECK_STEP_BUDGET_EXHAUSTED`）：
   `nn-code check --repo . --scope <subdir> --config <subdir>/.nncode/checks.toml --all-files --max-steps 256 --compact`
4. 双路径 `allowed_scopes` 约定：每条边界规则同时写入 `<subdir>/...` 与子目录相对路径（例如 `"v4/config/v4-config/src/io.rs"` 与 `"config/v4-config/src/io.rs"`），确保 `--repo . --scope <subdir>` 和 `--repo <subdir>` 两种调用语义完全一致。
5. `ast`、`check` 与 `unused` 目前为 `nn-code` 直调子命令（尚未封装进 `nn code` 统一路由）。

## 死代码消融核验（`nn-code unused`）

删除疑似无用符号前执行确定性零消费者核验：

```sh
nn-code unused --repo . [--scope <subdir>] --symbol <sym[,sym2]> --ignore-tests --compact
```

- `--scope` 仅收窄目标声明查找范围；代码消费者、`export *` 桶重导出与 `.json`/`.toml`/`.yaml`/`.yml` 配置绑定始终在全 `--repo` 范围核验，防止漏检跨 crate/跨目录真实消费者。
- `RC=0` 且 `allUnused: true`（`verdict: "proven_unused"`）：确定性零消费者，可安全删除。
- `RC=1`（`in_use_code` / `in_use_config`）：存在真实代码或配置消费者，禁止删除。
- `RC=2`（`incomplete_gap` 或 `PUBLIC_LIBRARY_API_EXPORT`）：存在宏/重导出未决缺口或属公开库 API 导出（`publicApiExport: true`），禁止盲删；仅在确认单仓内移除公开 API 时才传 `--include-public-api`。

## 接入方式

1. 未使用自定义 `core.hooksPath` 的仓库：运行 `appsdk gate install-hook <target-repository>`，一次性原子安装 `pre-commit` 钩子。
2. 已配置 `core.hooksPath = .githooks` 的仓库（如 `routecodex`、`HumanAgents`、`zterm`）：在 `.githooks/pre-commit` 中保留原有分支保护与门禁后接入分派函数（同时支持 `<subdir>/.nncode/checks.toml` 与根 `.nncode/checks.toml`）：

```sh
run_nn_code_check() {
  nn_scope="$1"
  nn_config="$2"
  nn_bin=""
  if command -v nn-code >/dev/null 2>&1; then
    nn_bin="$(command -v nn-code)"
  elif test -x "$HOME/.local/bin/nn-code"; then
    nn_bin="$HOME/.local/bin/nn-code"
  fi
  if test -z "$nn_bin"; then
    if test "${NN_CODE_REQUIRED:-0}" = "1"; then
      echo "[pre-commit] nn-code not installed and NN_CODE_REQUIRED=1" >&2
      exit 1
    fi
    echo "[pre-commit] nn-code not installed, skipping local AST/flow check" >&2
    return 0
  fi
  set +e
  if test -n "$nn_scope"; then
    nn_out="$("$nn_bin" check --repo "$repo_root" --staged --scope "$nn_scope" --config "$nn_config" --compact 2>&1)"
  else
    nn_out="$("$nn_bin" check --repo "$repo_root" --staged --config "$nn_config" --compact 2>&1)"
  fi
  nn_rc=$?
  set -e
  case "$nn_rc" in
    0) ;;
    1|4) printf '%s\n' "$nn_out" >&2; exit "$nn_rc" ;;
    2)
      echo "[pre-commit] nn-code check incomplete (gaps)" >&2
      printf '%s\n' "$nn_out" >&2
      test "${NN_CODE_CHECK_STRICT_INCOMPLETE:-0}" = "1" && exit 2
      ;;
    *) printf '%s\n' "$nn_out" >&2; exit "$nn_rc" ;;
  esac
}

if test -f "$repo_root/<subdir>/.nncode/checks.toml" && test -n "$(git -C "$repo_root" diff --cached --name-only -- <subdir>)"; then
  run_nn_code_check "<subdir>" "<subdir>/.nncode/checks.toml"
fi

if test -f "$repo_root/.nncode/checks.toml" && test -n "$(git -C "$repo_root" diff --cached --name-only -- . ':(exclude)<subdir>')"; then
  run_nn_code_check "" ".nncode/checks.toml"
fi
```
