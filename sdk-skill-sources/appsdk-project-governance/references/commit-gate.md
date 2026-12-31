# 提交前门禁（Commit Gate）：三层架构与 `nn-code check`

AppSDK 治理将提交前门禁划分为职责不重叠的三层，不把外部 `nn-code` 二进制耦合进零依赖的 `appsdk verify` Rust 主流程：

1. 工作树与分支保护：`scripts/check-worktree-limit.sh`（默认钩子）或仓库 `.githooks/pre-commit`（禁止直提 `main`/`master` 并限制注册工作树总数）。
2. 增量 AST、值流与调用链快检：`nn-code check --repo . --staged --compact` + 仓库级 `.nncode/checks.toml`（毫秒级拦截静默吞错、生产 `unwrap`/`expect`/`panic!`、新增 `#[allow(...)]`、白名单外受限 API 调用与捕获未消费错误）。
3. 架构结构、芯片与复用门禁：`chip-change-gate check --staged`（网表拓扑、纯电路零分支、Bug/Split/Feature 证据）与 `appsdk verify .`（表规范、表重叠、Token 骨架查重、实证验证技能合同）。

## 神经符号裁决边界

`nn-code check` 返回的 `verdictAuthority` 必须为 `"deterministic_symbolic_receipts"`：`op-diagnose-rank.nnbin` 微芯片仅对下一步核验动作排序，所有豁免与违规裁决一律由确定性符号核验（`ast-grep` / `slice` 测试作用域 / `value-flow --direction sink` / `calls --direction callers`）回执给出。

## 退出码与缺失二进制契约

由 `scripts/check-nn-code-gate.sh` 统一实现，仅在仓库根目录存在 `.nncode/checks.toml` 时运行：

- `RC=0`：放行。
- `RC=1`（确证违规）与 `RC=4`（配置或参数非法）：严格拦截（fail-closed），输出违规位点 JSON 与修复提示。
- `RC=2`（0 确证违规但触发候选/步数预算上限）：默认打印 `[pre-commit] nn-code check incomplete (gaps)` 与 JSON 缺口并放行；设置 `NN_CODE_CHECK_STRICT_INCOMPLETE=1` 时转为严格拦截。
- 缺少 `nn-code` 二进制（如远端 CI）：默认打印 `[pre-commit] nn-code not installed, skipping local AST/flow check` 并放行；设置 `NN_CODE_REQUIRED=1` 时严格拦截。

## 规则单真源（SSOT）边界

- 不在 `.nncode/checks.toml` 中重复 `appsdk verify`（Table Standard v1、表重叠、Token 骨架查重）或 `chip-netlist`（纯电路零分支、拓扑连线）的规则。
- `.nncode/checks.toml` 只承载跨语言增量代码卫生、模块越权边界（`allowed_scopes` + `trace_callers = true`）与捕获未消费错误（`verify_flow_capture = "ERR"`）。

## 标准 `.nncode/checks.toml` 模板

```toml
use_defaults = true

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

## 接入方式

1. 未使用自定义 `core.hooksPath` 的仓库：运行 `scripts/install-project-commit-gate.sh <target-repository>`，一次性原子安装 `pre-commit`、`appsdk-worktree-limit-gate` 与 `appsdk-nn-code-gate`。
2. 已配置 `core.hooksPath = .githooks` 的仓库（如 `routecodex`、`zterm`）：在 `.githooks/pre-commit` 中保留分支保护后插入：

```sh
if test -f "$repo_root/.nncode/checks.toml"; then
  nn_bin=""
  if command -v nn-code >/dev/null 2>&1; then
    nn_bin="$(command -v nn-code)"
  elif test -x "$HOME/.local/bin/nn-code"; then
    nn_bin="$HOME/.local/bin/nn-code"
  fi
  if test -z "$nn_bin"; then
    if test "${NN_CODE_REQUIRED:-0}" = "1"; then
      echo "nn-code is required (NN_CODE_REQUIRED=1) but not installed." >&2
      exit 1
    fi
    echo "[pre-commit] nn-code not installed, skipping local AST/flow check" >&2
  else
    set +e
    nn_out="$("$nn_bin" check --repo "$repo_root" --staged --compact 2>&1)"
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
  fi
fi
```
