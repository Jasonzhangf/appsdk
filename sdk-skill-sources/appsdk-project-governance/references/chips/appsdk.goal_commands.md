# appsdk.goal_commands · 选择目标或任务动作

本链处理 `goal`、`longhorizon` 和 `task` 的子命令。例子用 `appsdk longhorizon show --json`。入口先拆出项目根目录，再把剩余参数交给 `rust/src/operators/goal/dispatch.rs`。顶层命令未匹配时先查 [appsdk.dispatch](appsdk.dispatch.md)。

## resolve

`args → binding` · `Pure`

从 `Invocation::Input` 取首个参数，在当前对象的动作表中查一次，输出处理函数和剩余参数组成的 `Invocation::Bound`。输入阶段错误返回 `GOAL_EXPECTED_INPUT`。Goal 在分发前还会绑定状态规则。

| 对象 | 命中与别名 | 缺失或未命中 |
|---|---|---|
| Goal | `apply`、`subscribe/register`、`list`、`status`、`edit/update`、`cancel`、`prompt` | 缺失时给出用法，未知动作报 `UNKNOWN_GOAL_SUBCOMMAND` |
| LongHorizon | `show/brief` 共用处理函数，`--json` 直接选择 JSON 展示 | 省略动作时进入展示，未知动作报 `UNKNOWN_LONGHORIZON_SUBCOMMAND` |
| Task | `block` 进入本地阻塞链 | 还原首参数并保留其余参数，绑定到任务转发函数 |

核验时可用 `appsdk goal . unknown` 显式指定项目目录。省略 `.` 时，入口可能把未知单词当作目录。解析失败应停在本步。

## invoke

`binding → result` · `External`

只接受已绑定的函数和参数，否则返回 `GOAL_EXPECTED_BINDING`。用项目根目录和剩余参数调用该函数一次。函数正常返回时以 `Break(())` 结束，具体输出、写入或外部命令退出码由处理函数负责。

核验 `show --json` 与 `brief --json` 是否进入同一展示路径。若动作已选中，按实际副作用继续查 [目标落盘](goal.store.md) 或 [任务阻塞](task.block.md)。Task 转发路径直接调用 `collab task`，不经过本地阻塞链。
