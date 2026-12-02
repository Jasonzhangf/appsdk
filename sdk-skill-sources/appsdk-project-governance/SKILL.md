---
name: appsdk-project-governance
description: AppSDK 极简治理规范（骨架 + 算子 + 配置）与 4 条 Review 阻断红线；用于项目初始化、配置校验与代码消融审计。
---

# AppSDK Governance (`Skeleton + Operators + Config`)

AppSDK 治理只保留 1 份最小项目配置（`.appsdk/project.json`）与 4 条直接阻断合入的审计硬红线。废除四分区（`playground`/`active`/`protected`/`generated`）、废除 19 张生命周期回执合同、废除三轴本体审批与填表式 Review。

## 1. 最小项目配置（`.appsdk/project.json`）

```json
{
  "project_id": "<id>",
  "skeleton": "src/skeleton",
  "operators": "src/operators",
  "config": "src/config",
  "blackbox_test_command": "<public blackbox command>"
}
```

可用 CLI：
- `appsdk init [workspace]`：生成极简 `.appsdk/project.json`、`AGENTS.md` 与 `src/{skeleton,operators,config}` 骨架。
- `appsdk verify [project]`：校验 `.appsdk/project.json` 字段与声明目录存在性。
- `appsdk dagpipe ...` / `appsdk requirements ...` / `appsdk memory ...` / `appsdk goal ...`。

## 2. 四条审计硬红线（Review Blocking Gates）

任意一条违反即 **Block Review**，无需填写多节合规表格：

1. **三件套目录形态红线**：业务模块只允许存在 `skeleton`（进程入口、路由分发、核心状态持有）、`operators`（平铺纯业务算子）和 `config`（声明式路由、拓扑与参数表）。凡新增 `ports` / `adapters` / `composition` / `facade` / `dto` 透传层直接打回。
2. **零内部合同红线**：同进程算子间直接传递语言原生数据结构，严禁定义内部 `Envelope` / `Receipt` / `Observation` / `ResultUnion` 包装合同；仅进程外公开协议边界（CLI / HTTP / RPC / 持久化文件）保留最小 Schema。
3. **单点边界解析红线**：仅在外部不可信输入入口做一次解析（Parse at boundary）；同进程内部算子默认信任上游已解析数据，严禁同进程二次 Token/ACL/Scope/Grant 鉴权、严禁写后重读 SHA256 校验、严禁防御性深拷贝/冻结（`Object.freeze` / `structuredClone`）与重复空值断言。
4. **公开入口黑盒唯一验收红线**：只验收公开入口的真实输入→输出/副作用黑盒测试（`blackbox_test_command`）；凡锁死内部调用栈、私有结构或源码字符串的测试一律物理删除。

## 3. 存量项目旁路重塑步骤

1. **拆门禁锁**：删除旧 `.appsdk/` 回执门禁与锁死内部实现的白盒单测，保留公开入口黑盒测试。
2. **立三件套**：顶层平铺新建 `config/`、`skeleton/`、`operators/`。
3. **抽核心入算子**：将真正执行状态变更与 I/O 的逻辑迁入 `operators/`，丢弃内部 DTO/Port/Adapter 包装、内部二次鉴权与冗余哈希校验。
4. **切流即爆破**：公开入口切到 `skeleton + operators + config` 并跑通黑盒测试后，同一 PR 内 `git rm -rf` 整个旧多层目录与旧内部合同。
