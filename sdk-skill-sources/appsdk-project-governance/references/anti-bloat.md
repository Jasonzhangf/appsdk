# 反代码膨胀治理（Anti-Code-Bloat Governance）

本规范定义 AppSDK 项目的反膨胀红线、双轨适用范围与四门禁单一归属（SSOT）。所有门禁保持 Fail-Closed，不在私有脚本中复制通用检查。

## 1. 双轨适用范围

通过 `.appsdk/project.json` 顶层的 `"zero_debt"` 与 `"bloat_budget"` 区分新重写项目与存量项目：

| 模式 | 适用场景 | 行为与门禁 | 基线与豁免 |
|---|---|---|---|
| `zero_debt: true` | 新项目、重写项目 | 全量硬阻断（Fail-Closed）；默认启用密封 Ontology；`chip-netlist build` 自动开启 `--enforce-shell-complexity`、`--enforce-sealed-ontology`、`--enforce-banned-reimpl` | 禁止使用 `.appsdk/reuse-baseline.json` 与 `.appsdk/reuse-waivers.json` |
| `zero_debt: false` | 存量仓库 | 单调棘轮：缺陷修复与重构 PR 须满足 `net_prod_loc <= 0`（紧急补丁上限 `+50`）；活跃 Feature 扩容前须先跑 `nn-code unused` 完成死代码消融 | 允许只降不升基线与集中式豁免 |

## 2. 六条硬红线

1. 分层单文件行数上限（零豁免）
   - `circuit_pure <= 450` 行（标记 `// @chip:circuit-pure` 的纯策略电路）
   - `table <= 550` 行（静态规则表文件）
   - `shell <= 400` 行，且受 `.appsdk/shell-manifest.json` 对应条目 `max_loc` 进一步收窄
   - `test_or_script <= 600` 行（测试文件与脚本）
2. `bloat_budget` 仓库与模块预算上限
   - `max_prod_loc`：全仓生产代码总行数上限
   - `crate_prod_loc`：按 crate 或模块声明的生产代码行数上限
   - `max_workspace_crates`：workspace crate 总数上限
   - `max_direct_dependencies`：直接依赖总数上限
   - `max_test_to_prod_ratio <= 0.8`：测试代码与生产代码行数比上限
   - `forbidden_file_patterns`：默认禁用 `*_part[0-9]*`、`*_helpers.*`、`*_utils.*` 等垃圾桶/分片命名
   - 预算调整规则：bugfix PR 禁止上调预算；仅里程碑或活跃 Feature PR 可上调，且须附带压缩理由（compression rationale）
3. 三锁 Shell 白名单
   - 比例上限：`shell_prod_loc / runtime_prod_loc <= 0.25`
   - 函数 AST 复杂度上限（Rust + TS/JS）：`max_lines <= 50` 且 `max_branches <= 6`
   - 单一真源清单：`.appsdk/shell-manifest.json` 记录每条 Shell 文件的 `path`、`max_loc`、`allowed_effects`、`reason`；`appsdk verify` 交叉校验 `.nncode/checks.toml` 中的 `allowed_scopes`，并可通过 `appsdk verify --emit-shell-rules` 导出同步规则片段
4. 表膨胀、`N*M` 控制与密封 Ontology
   - `table_row_limits`：单表行数 `> 80` 告警，`> 120` 阻断
   - 格式转换收敛为 `N + M` 规范中间表示（Canonical IR），禁止 `N * M` 两两直转器
   - `non_goals` 对象（`forbidden_crates_or_paths` 与 `forbidden_deps`）仅匹配 crate 名、文件路径与依赖名，禁止匹配原始报错文案或字符串字面量
   - `zero_debt: true` 强制所有 `@table:objects` 类型字段私有，且禁止派生 `Deserialize` 或 `Default`，除非显式标记 `// @ontology:external-dto`
5. 算子下沉、L0 吸收飞轮与零私有元门禁
   - 两次规则（Rule of Two）：同类逻辑出现 2 次即下沉为共享 `L0` 算子（满足 `fan-in >= 2`）
   - L0 算子吸收飞轮（L0 Operator Absorption Flywheel）：从重写项目中沉淀的通用基础 `L0` 算子统一吸收进 `pipeline_runtime::operators` 并注册到 `BASE_OPERATORS`（当前已纳入 `sealed`、`compat`、`fold::paginate_clamped`/`clamp_page_query`、`identity::validate_non_empty_trimmed`/`check_external_suffix_boundary`/`split_scoped_key`）；新项目与重写项目须直接导入复用，禁止本地重复编写（检索入口：`appsdk dagpipe operators --query <词>` 或 `operator.py --search <词>`）
   - 通用静态门禁统一收口在 `appsdk verify`、`chip-netlist` 与 `nn-code`；禁止在本地重复实现核心算子（`find_rule`、`eval_pla`、`transition_reduce`、`lookup_unique`、`retry_backoff`）或自建私有元门禁
6. 确定性死代码消融
   - 替换旧符号时及每个里程碑结束前，执行全仓扫描：
     `nn-code unused --repo . [--scope <subdir>] --symbol <sym> --ignore-tests --compact`
   - 仅当返回 `RC=0` 且 `allUnused: true` 时允许删除；`RC=1`、`RC=2` 或 `PUBLIC_LIBRARY_API_EXPORT` 禁止盲删

## 3. 配置示例

### `.appsdk/project.json` 中的 `bloat_budget`

```json
{
  "project_id": "example-app",
  "skeleton": "src/skeleton",
  "operators": "src/operators",
  "config": "src/config",
  "blackbox_test_command": "cargo test --locked",
  "verification_skill": ".agents/skills/verify-example-app",
  "zero_debt": true,
  "bloat_budget": {
    "max_prod_loc": 12000,
    "crate_prod_loc": {
      "core": 6000,
      "runtime": 6000
    },
    "max_workspace_crates": 6,
    "max_direct_dependencies": 24,
    "max_test_to_prod_ratio": 0.8,
    "forbidden_file_patterns": [
      "*_part[0-9]*",
      "*_helpers.*",
      "*_utils.*"
    ],
    "max_shell_ratio": 0.25,
    "table_row_limits": {
      "warn": 80,
      "block": 120
    },
    "non_goals": {
      "forbidden_crates_or_paths": [
        "oauth",
        "legacy-plugin"
      ],
      "forbidden_deps": [
        "legacy-oauth"
      ]
    }
  }
}
```

### `.appsdk/shell-manifest.json`

```json
{
  "files": [
    {
      "path": "src/skeleton/main.rs",
      "max_loc": 180,
      "allowed_effects": ["fs", "process", "env"],
      "reason": "CLI Composition Root that parses args once and dispatches dumb PEP calls"
    },
    {
      "path": "src/skeleton/store.ts",
      "max_loc": 220,
      "allowed_effects": ["fs"],
      "reason": "Single-writer atomic write-rename persistence boundary"
    }
  ]
}
```

`allowed_effects` 仅允许以下枚举值：`["fs", "net", "process", "env", "sync"]`。运行 `appsdk verify . --emit-shell-rules` 可从 `.appsdk/shell-manifest.json` 生成可直接对照的 `.nncode/checks.toml` `allowed_scopes` 规则片段，避免两份配置漂移。

## 4. 四门禁 SSOT 矩阵（零重叠）

| 门禁入口 | 唯一职责 | 不负责 |
|---|---|---|
| `appsdk verify [project]` | 校验 `.appsdk/project.json`、`bloat_budget`（`zero_debt`、单文件上限、模块/依赖/测试比、禁用文件名、`table_row_limits`、`non_goals` 名称级检查）、`.appsdk/shell-manifest.json` 与 `.nncode/checks.toml` `allowed_scopes` 交叉一致性、表规范/重叠/克隆、实证技能合同；支持 `--emit-shell-rules` | AST 控制流复杂度、动态死代码消费者证明、增量吞错检查 |
| `chip-netlist build --strict` | 校验网表拓扑、注册制、复用度、纯电路零分支；新增 `--enforce-shell-complexity`（Shell fn `<= 50` 行且 `<= 6` 分支，覆盖 Rust + TS/JS）、`--enforce-sealed-ontology`（私有字段与禁 `Deserialize`/`Default`，放行 `// @ontology:external-dto`）、`--enforce-banned-reimpl`（禁在 Rust + TS/JS 本地重复实现 `find_rule`/`eval_pla`/`transition_reduce`/`lookup_unique`/`retry_backoff`）；顶层 `zero_debt: true` 时自动启用三项开关 | 仓库级行数预算、增量暂存 AST hygiene |
| `nn-code check --repo . --staged --compact` | 毫秒级增量 AST 与值流卫生检查（吞错、调试桩、越权调用 `allowed_scopes`、捕获未消费错误） | 重复表规范、网表拓扑、单文件行数预算 |
| `nn-code unused --repo . [--scope <subdir>] --symbol <sym> --ignore-tests --compact` | 确定性零消费者死代码证明（代码引用、重导出、配置绑定全仓核验） | 风格检查、新增代码预算检查 |

## 5. `chip-netlist build` 开关

```sh
~/.local/bin/chip-netlist build --root <repo> --strict \
  --require-registry \
  --enforce-reuse \
  --enforce-zero-branch \
  --enforce-shell-complexity \
  --enforce-sealed-ontology \
  --enforce-banned-reimpl
```

- `--enforce-shell-complexity`：校验 Rust 与 TS/JS Shell 函数满足 `max_lines <= 50` 且 `max_branches <= 6`。
- `--enforce-sealed-ontology`：校验 `@table:objects` 类型字段私有且不派生 `Deserialize` 或 `Default`（`// @ontology:external-dto` 豁免）。
- `--enforce-banned-reimpl`：拦截在 Rust 与 TS/JS 本地重复实现核心算子（`find_rule`、`eval_pla`、`transition_reduce`、`lookup_unique`、`retry_backoff`；放行 `pipeline_runtime` 与 `table-engine`/`routecodex-v3-fsm`）。
- 当 `.appsdk/project.json` 设置 `"zero_debt": true` 时，上述三项开关自动启用。
