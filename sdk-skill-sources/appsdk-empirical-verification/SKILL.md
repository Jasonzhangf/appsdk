---
name: appsdk-empirical-verification
description: "在引入 AppSDK 时为项目生成实证主义可验证环境与项目级 Skill（.agents/skills/verify-<app>/），并在每次 Feature 升级后更新功能地图与实证证据、执行 Launch→Doctor→Drive→Evidence→Cleanup 闭环与定期防漂移审计。"
---

# AppSDK Empirical Verification

> 改编自 `cursor/plugins`（MIT License）的 `pstack/skills/create-verification-skill` 与 `pstack/skills/maintain-verification-skill`，并对齐 AppSDK 的双面治理合同。

AppSDK 的项目治理包含两面：

- 正面建制（[appsdk-project-governance](../appsdk-project-governance/SKILL.md)）：`skeleton / operators / config` 三件套、统一源码表、`chip-netlist` 与 `chip-change-gate`。
- 实证验证（本 Skill）：在项目本地建立可冷启动、可隔离驱动、可采集真实证据、可干净清理的验证环境（`.agents/skills/verify-<app>/`），确保每次 Feature 升级都有来自真实用户路径的新证据。

没有实际端到端跑通过的验证 Skill 只是草稿，不能作为交付物。

## 先选模式

| 场景 | 触发条件 | 动作与闭环 | 必读参考 |
|---|---|---|---|
| **Bootstrap（建立实证环境）** | 引入 AppSDK 或项目尚无 `.agents/skills/verify-<app>/` | 调研仓库（Surface / Run / Drive / Observe / Isolate）→ 生成 `.agents/skills/verify-<app>/` 与 Top 3–5 `features/<feature>.md` → 端到端自证 1 条链路（Launch → Doctor → Drive → Evidence → Cleanup → 确认证据存活） | [bootstrap-and-harness.md](references/bootstrap-and-harness.md)、[feature-map-example/README.md](references/feature-map-example/README.md) |
| **Feature Upgrade（升级更新证据）** | 每次新增或修改面向用户的 Feature | 更新对应 `features/<feature>.md`（新增功能补文件与索引）→ 在隔离环境执行 Launch → Doctor → Drive → 采集动作+结果+副作用新证据 → Cleanup → 校验无残留且证据存活，并保持 `.appsdk/project.json` 的 `blackbox_test_command` 对齐 | [feature-upgrade-and-audit.md](references/feature-upgrade-and-audit.md#part-a--feature-upgrade--evidence-update-sop) |
| **Maintain / Audit（防漂移审计）** | 定期巡检或怀疑验证地图/脚本漂移 | 索引卫生检查 → 按 Feature 并发只读源码审计 → 汇总配方 → 单协调者 live 全量实测 → 分流（`doc drift` / `harness gap` / `product gap`）→ 输出唯一结论（`clean` / `changed` / `blocked`） | [feature-upgrade-and-audit.md](references/feature-upgrade-and-audit.md#part-b--periodic-maintain--audit-pass) |
| **Formal Verification（形式化验证）** | 并发竞态、锁、重试、FSM 迁移、解析器或 unsafe 代码等高代价且测试难覆盖的不变量 | 选最易出错且代价最高的属性 → 选最小工具（并发交错默认 TLA+/TLC、代码输入用语言级 verifier、无界用 Lean 4）→ 人为破坏代码证明检查能抓红 → 记录覆盖文件与 `sync commit` 并按代码 diff 维护防假绿（`in sync` / `updated` / `bug` / `blocked`） | [formal-verification.md](references/formal-verification.md) |
| **Large-App & Decision Trail（大项目隔离与轨迹）** | ≥15–30 Feature 的大型多界面应用或长程/多波迁移任务 | worktree 强制 `--checkout` 隔离拒绝污染主会话、按回归扫单分组并补 `multi-surface-journeys.md`、严拒“只打开页面”水证据；长程运行用只追加 TSV 决策轨迹 + transcript 自审 + 跨模型 `Attention` 复核 | [large-app-and-audit-trail.md](references/large-app-and-audit-trail.md)、[scripts/log-decision.sh](scripts/log-decision.sh) |

## 四条硬红线与三条 Live Pass 不变量

1. **Doctor 门禁**：首次驱动前、每次新开隔离会话时、以及任意一次驱动失败后，都必须先运行只读 `Doctor` 检查。进程健康但 UI/状态卡死时，必须重置或重启隔离实例，禁止带病硬跑。
2. **证据必须跨清理存活**：所有实证产物（命令、stdout/stderr、退出码、截图、ARIA 快照、持久化读回 JSON）写入明确命名的独立证据目录，严禁放在会被清理的 scratch 目录内。每次 `Cleanup` 之后必须显式断言证据文件依然存在。
3. **成功与失败都必须干净清理**：验证实例必须隔离端口、临时数据目录与浏览器 profile；禁止双驱共享的用户实例。停止进程只能按本次启动记录的精确 PID/会话清理，严禁 `pkill` / `killall`。失败轮次的残留同样必须当场清理，禁止泄漏进程、端口、临时目录或脚手架。
4. **真实用户路径与诚实报告**：只能驱动真实公开入口，禁止调用内部 setter 或测试专用后门；同时采集“动作 + 结果状态 + 副作用（文件/数据库/消息）”。若依赖 dry-run/测试模式，必须实测观察它实际跳过了什么。禁止弱化断言迁就缺陷；无法触达的路径必须标记 `verified-unreachable`，写清已尝试路由与缺失前置条件。

## 最小标准目录结构

`appsdk verify` 通过 `check_verification` Chip 与 `@chip:circuit-pure` 真值表 `EMPIRICAL_DECISIONS` 对下列结构执行机器门禁（命中 `VERIFICATION_SKILL_*` / `VERIFICATION_FEATURE_*` / `VERIFICATION_HELPER_NOT_EXECUTABLE` 即阻断）：

```text
.agents/skills/verify-<app>/
├── SKILL.md                 # Launch / Doctor / Drive / Evidence / Cleanup / Helpers
├── scripts/
│   └── verify-<app>.sh      # 可执行验证辅助脚本（参数与调用方式写在 SKILL.md）
└── features/
    ├── README.md            # 前置条件、驱动约定、证据规范与 Feature 索引
    └── <feature>.md         # 严格四段 H2：Sub-features / How to get to it (user POV) / Driving it with <harness> / Gotchas
```

## 参考文档路由（按需加载，零孤立文件）

| 需要什么 | 读取路径 |
|---|---|
| 5 维仓库调研清单、不同 Surface 的驱动配方、6 段必填 `SKILL.md` 模板、端到端自证清单 | [references/bootstrap-and-harness.md](references/bootstrap-and-harness.md) |
| Feature 升级更新证据 SOP、交付回执字段、定期防漂移审计 6 步流程与结论规范 | [references/feature-upgrade-and-audit.md](references/feature-upgrade-and-audit.md) |
| Feature 地图索引与四段 H2 完整范例 | [references/feature-map-example/README.md](references/feature-map-example/README.md)、[create-note.md](references/feature-map-example/create-note.md)、[search.md](references/feature-map-example/search.md) |
| 形式化验证构建、能失败自证、sync commit 防假绿维护与 Mermaid 状态图可视化 | [references/formal-verification.md](references/formal-verification.md) |
| 大型应用 worktree 隔离门禁、跨界面旅程、反水证据门槛与只追加 TSV 决策轨迹 | [references/large-app-and-audit-trail.md](references/large-app-and-audit-trail.md)、[scripts/log-decision.sh](scripts/log-decision.sh) |
