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

## 2. 统一表格式与执行

目标项目用 `appsdk init` 取得项目规则和骨架，再用 `appsdk verify` 验证项目配置和目录。
新增和修改治理路径时，在所属模块的强类型源码表上使用以下标记。沿用已存在的对象、状态和操作 ID。

| 方向 | 源码标记 | 标准列或字段 |
| --- | --- | --- |
| 对象与关系 | `@table:objects` 和 `@table:relations` | Objects 使用 `Object, IdField, AuthorityStore, DerivedViews, Owner, Stateful`。Relations 使用 `From, Relation, To, Cardinality, Direction, Cascade` |
| 状态机 | `@table:transitions object=<Object> module=<module> initial=<State>` | `from, op, guard, to, emit` |
| 权限 | `@table:permissions module=<module>` | `actor, channel, target, effect, guard`，`target` 为操作 ID |
| 工具绑定 | `@table:protocols protocol=<protocol> direction=route module=<module>` | `wire, canonical, op`，并在运行声明中绑定实际算子 |

源码表是执行和审计的共同来源。工具绑定、权限目标与状态迁移使用同一个操作 ID。
按对象的实际行为选用适用的表。有状态的对象声明合法迁移，有权限边界的操作声明其裁决。
存量模块暂用 `.tables/modules/` 中的标准工程地图，绑定实际源码位置。迁到源码表后删除对应的手工映射。
跨语言声明的具体写法见 `table-driven-architecture` Skill 的标准表模板。

```sh
nn-code table ensure --repo "$REPO"
nn-code table query --repo "$REPO" --file "$FILE" --evidence source_table --current
```

`REPO` 使用目标 Git 工作区的绝对路径，`FILE` 使用表所在文件的仓库相对路径。
首次索引处于 `building` 时用 `nn-code table status --repo "$REPO"` 确认就绪。
源码行应以 `source_table` 证据返回。审查核对实际操作、来源和当前版本。

业务入口按表裁决并调用注册算子。采用 DAGPipe 的 Rust 项目使用 `pipeline_runtime` 注册和执行项目算子，
用 `dagpipe graph validate` 校验图拓扑。可执行 DAG 以实际运行声明为准，图示由同一声明生成。
最终通过目标项目的公开入口验证提交与拒绝，也核对实际副作用。

### 绕表审计门禁

合并治理变更前，在现有 CI 或 Review 中执行适用的绕路检查。保留当前表行、受影响路径和审计回执。

- TS/JS 禁止依赖使用 `nn-code audit --repo "$REPO" --staged --rules "$RULES" --evidence-only`。
  `RULES` 为项目已有的 Git 相对规则文件。用 `forbid` 数组声明 `id`、`from`、`to`，其中两个目录前缀以 `/` 结尾。
  例如，根据该项目的实际边界禁止入口文件直接导入仅供算子使用的写入模块。审计比较 `HEAD` 和 Git 暂存区。
  审查已提交的候选时，在以 PR 合并基点为 `HEAD` 的独立工作树暂存完整候选差异后执行。
  核对回执的 `trace.rulesSource`。已有规则优先从 `HEAD` 读取。若候选修改规则，先审现行规则，再在独立工作树
  的基点上单独提交候选规则文件、暂存候选代码，用新规则再审一次。验证合法和违规样例都使用生效规则。
  合入须有与候选一致的 `status: passed` 回执。禁止依赖、未解析边或读取失败阻断合入。
- 状态直写和手写分支使用
  `python3 "$HOME/.agents/skills/table-driven-architecture/scripts/table_tool.py" audit --root "$REPO" --live --check-code --strict`。
  复核受影响路径上的 `WILD_STATE_WRITE` 与 `WILD_STATE_BRANCH`。确认绕表或无法核实受影响覆盖时阻断合入。
  Rust 路径还要核对当前入口到受保护算子的调用链，包括反查未覆盖的写入和分支，并从真实入口验证允许与拒绝。

表行读取、绕路审计和公开入口黑盒验证分别提供证据。合入判定使用与候选一致的回执。

## 3. 四条审计硬红线（Review Blocking Gates）

任意一条违反即 **Block Review**，无需填写多节合规表格：

1. **三件套目录形态红线**：业务模块只允许存在 `skeleton`（进程入口、路由分发、核心状态持有）、`operators`（平铺纯业务算子）和 `config`（声明式路由、拓扑与参数表）。凡新增 `ports` / `adapters` / `composition` / `facade` / `dto` 透传层直接打回。
2. **零内部合同红线**：同进程算子间直接传递语言原生数据结构，严禁定义内部 `Envelope` / `Receipt` / `Observation` / `ResultUnion` 包装合同；仅进程外公开协议边界（CLI / HTTP / RPC / 持久化文件）保留最小 Schema。
3. **单点边界解析红线**：仅在外部不可信输入入口做一次解析（Parse at boundary）；同进程内部算子默认信任上游已解析数据，严禁同进程二次 Token/ACL/Scope/Grant 鉴权、严禁写后重读 SHA256 校验、严禁防御性深拷贝/冻结（`Object.freeze` / `structuredClone`）与重复空值断言。
4. **公开入口黑盒唯一验收红线**：只验收公开入口的真实输入→输出/副作用黑盒测试（`blackbox_test_command`）；凡锁死内部调用栈、私有结构或源码字符串的测试一律物理删除。

## 4. 存量项目旁路重塑步骤

1. **拆门禁锁**：删除旧 `.appsdk/` 回执门禁与锁死内部实现的白盒单测，保留公开入口黑盒测试。
2. **立三件套**：顶层平铺新建 `config/`、`skeleton/`、`operators/`。
3. **抽核心入算子**：将真正执行状态变更与 I/O 的逻辑迁入 `operators/`，丢弃内部 DTO/Port/Adapter 包装、内部二次鉴权与冗余哈希校验。
4. **切流即爆破**：公开入口切到 `skeleton + operators + config` 并跑通黑盒测试后，同一 PR 内 `git rm -rf` 整个旧多层目录与旧内部合同。
