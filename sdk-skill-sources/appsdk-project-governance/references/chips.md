# 从用户操作定位 Chip

先选一行。图名是查询键，同名 Chip 用图名区分。只想知道某一步时，在 Skill 目录执行 `python3 scripts/chip.py <图名> <步骤名>`。只传图名会显示用途和有序步骤。没有 Python 时打开对应链接，定位同名二级标题。

| 用户操作或现象 | 图名与详细说明 | 先查哪一步 |
|---|---|---|
| 别名、帮助或所有命令都被拒绝 | [appsdk.dispatch](chips/appsdk.dispatch.md) | resolve |
| 建立项目、文件未写入 | [init](chips/init.md) | validate 或 write_files |
| 校验项目、布局、账本、实证验证 Skill 或复用/表规范 | [verify](chips/verify.md) | check_contract、check_layout、check_ledger、check_verification 或 check_reuse（`verification_checked → reuse_checked → receipt`） |
| 需求申请、撤销、冲突或重放 | [requirements.apply](chips/requirements.apply.md) | decide_request，锁内冲突查 recheck_candidate |
| 记忆命令、参数或子命令选择 | [memory](chips/memory.md) | select_command |
| 记忆批量写入、修订或索引 | [memory.commit](chips/memory.commit.md) | lock_and_validate，索引异常查 project_index |
| 通信操作、事件或错误记录 | [communication.dispatch](chips/communication.dispatch.md) | load_operation |
| Goal、LongHorizon 子命令 | [appsdk.goal_commands](chips/appsdk.goal_commands.md) | resolve |
| 目标归属、数量或持久化 | [goal.store](chips/goal.store.md) | bind_owner |
| Bug 操作与外部处理器 | [bug](chips/bug.md) | bind |
| 检查或安装依赖 | [setup_deps](chips/setup_deps.md) | prepare |

每节的箭头表示输入和输出端口。Pure、Read、Write、External 是声明的效果。实际发生了哪些读写，要结合正文和真实结果核实。图中只列正常路径，拒绝、重放或错误可能提前结束。排查写入失败时先确认已提交的部分，避免重复执行外部操作。

若要决定怎样组合基本功能，单独读取[基础门和编表](primitives.md)。需要合法拆分既有 Chip 时，使用 [chip-change-gate split](chip-spec.md#83-合法拆分工作流chip-change-gate-split免伪造-bug-xxx)（免伪造 `BUG-xxx`）。查单步行为时可在这里停止。
