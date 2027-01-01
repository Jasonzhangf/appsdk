# verify · 校验项目

用 `appsdk verify ./demo` 检查项目配置、目录和需求账本。流水线在 `rust/src/operators/verify.rs`，配置合同在 `rust/src/skeleton/project.rs`。各步只接收前一步的状态，错序报 `VERIFY_INVALID_STEP_ORDER`。

## load_project

`request → loaded` · `Read`

从指定根目录读取 `.appsdk/project.json` 并解析为 JSON。读取失败报 `PROJECT_CONFIG_READ_FAILED`，格式错误报 `PROJECT_CONFIG_PARSE_FAILED`。用空目录和含损坏 JSON 的临时项目分别复现，核对错误中的实际路径。此步不补建配置。

## check_contract

`loaded → contract_checked` · `Read`

检查配置为对象，`project_id`、`skeleton`、`operators`、`config` 为非空字符串，三个声明目录均存在。测试命令为 `null`、字符串 `true`、其他非空字符串时，分别标记为 `unconfigured`、`placeholder`、`configured`。缺字段或空字符串会失败。

保留一个指向不存在目录的配置，确认报 `PROJECT_TOPOLOGY_DIR_MISSING`。修正后，配置与测试命令状态一起传给布局检查。

## check_layout

`contract_checked → layout_checked` · `Read`

解析项目根和三个目录的真实路径，检查声明路径、解析路径及对应源目录下的禁用层。解析失败报 `PROJECT_LAYOUT_RESOLVE_FAILED`，命中禁用层报 `FORBIDDEN_LAYER_DIR`。通过时原样传递配置和测试状态。

在默认布局的临时项目添加 `src/adapters`，确认拒绝并定位到该目录。若路径含符号链接，同时核对链接目标。

## check_ledger

`layout_checked → ledger_checked` · `Read`

调用 `rust/src/operators/requirements.rs` 的账本验证逻辑。缺少账本时继续，版本为空。已有账本须匹配项目 ID，并能按顺序重放各次请求和结果，成功后传出账本版本。用另一个项目的账本副本验证 `REQUIREMENTS_PROJECT_MISMATCH`，确认拒绝时没有改写文件。

## check_verification

`ledger_checked → verification_checked` · `Read`

经 `rust/src/operators/verify/empirical_io.rs` 只读采集 `VerificationSkill`（`.appsdk/project.json` 可选 `verification_skill` 或自动发现唯一 `.agents/skills/verify-*`）的 6 个布尔事实，交给 `// @chip:circuit-pure` 纯电路 `rust/src/operators/verify/empirical_policy.rs` 的 `EMPIRICAL_DECISIONS`（`lut::pla_unique`）做唯一裁决。未声明且未发现时返回 `unconfigured`；声明缺失、缺少 5 个必填段、Feature 索引漂移、四段 H2 合同错误、辅助脚本不可执行或自动发现歧义时均 fail-closed 报错并阻断。

## check_reuse

`verification_checked → reuse_checked` · `Read`

原生执行复用门禁与 Table Standard v1（8 条规则）检查，由纯策略电路 `@table:decisions id=verify.reuse`（`FlagRow<ReuseOutcome, 6>`）统一裁决。覆盖：

- Table Standard v1 全部 8 条规则校验（禁别名、未知表名、重复 ID、单字段/KV 包装壳、自定义 FlagRow/FSM Row、常量列表误标）。
- 小表键值重叠检测：Jaccard `>= 0.60`，或子集重叠 `>= 3` 项且占比 `>= 0.85` 时拦截重复声明（跨 `config/` 与算子局部表全仓检测）。
- 归一化 Token 骨架相似度检测（Rust 与 TS/JS，有效 Token `>= 40`，5-gram Jaccard `>= 0.75`，排除样板代码）。
- 禁止行内豁免：源码注释中禁止出现 `@reuse:waiver`；极少数例外必须集中登记到 `.appsdk/reuse-waivers.json`。
- 只降不升棘轮基线：存量债使用 `.appsdk/reuse-baseline.json`（缺失时默认零债基线，仅允许缩减、禁止新增）。

## check_bloat

`reuse_checked → bloat_checked` · `Read`

经 `rust/src/operators/verify/bloat_io.rs` 只读采集仓库反膨胀预算与三锁 Shell 事实（`.appsdk/project.json` 顶层 `zero_debt` 与 `bloat_budget`、`.appsdk/shell-manifest.json`、`.nncode/checks.toml` `allowed_scopes`、`@table:*` 行数与 `non_goals` 名称级检查），交给 `// @chip:circuit-pure` 纯电路 `rust/src/operators/verify/bloat_policy.rs` 的 `@table:decisions id=verify.bloat`（`FlagRow<BloatOutcome, 12>`）统一裁决。未配置 `zero_debt` 与 `bloat_budget` 时返回 `not_configured`；`zero_debt: true` 阻断基线、豁免文件与行内豁免；超限、清单非法、`allowed_scopes` 越权或表行数超阻断阈值时 fail-closed 报错。支持 `appsdk verify [--emit-shell-rules] [project]` 导出合法的 `.nncode/checks.toml` 规则片段。

## produce_receipt

`bloat_checked → receipt` · `Pure`

对应 8 芯片 `StaticChain` 终点。返回 `status=ok`、项目 ID 与根路径、三个目录、需求版本、测试命令及状态、`verification_skill`、`verification_skill_status`、`verification_feature_count`、复用检查字段（`reuse_status`、`reuse_findings_count`、`reuse_baseline_count`、`reuse_waiver_count`），以及反膨胀字段（`bloat_status`、`bloat_findings_count`、`bloat_warnings_count`、`bloat_metrics`，非空时附 `bloat_findings` / `bloat_warnings`）。核对 `requirements_version` 与账本版本，未建账时应为 `null`。回执的 `evidence_scope=project_layout` 只证明项目布局、验证 Skill 结构、复用/表规范、反膨胀预算检查和相关合同通过，实证运行结果仍需通过项目真实入口另行取得。
