# memory · 从命令行选择并执行记忆操作

用 `appsdk memory verify .` 检查当前项目的记忆。别名 `appsdk project-memory verify .` 与独立程序 `project-memory verify .` 复用 `rust/src/operators/memory/cli.rs` 的入口。进入本链前，先绑定 Project → records → Memory 及其策略表。排查写入时再读 [memory.commit](memory.commit.md)。

## select_command

`request → selected` · `Pure`

从参数首项取得命令键，用共享引擎在 `COMMANDS` 中唯一选出解析器，将解析器和剩余参数传给下一步。没有首项时报 `MEMORY_USAGE`，未知键报 `MEMORY_COMMAND_UNKNOWN`。声明为 Pure，选中后还会调用 `command_invocation::begin` 标记当前命令，尚未执行记忆操作。

核对 `resume` 与 `reentry` 共用解析器，`export` 与 `index` 共用解析器。未知键应在读取命令专属文件前退出。

## parse_arguments

`selected → prepared` · `Read`

调用已选解析器，得到只可调用一次的动作。以 `entry` 为例，解析项目路径、作用域及字段，将 `--text` 和 `--content` 归一到 content。用 `--input` 时读取 JSON 对象。输入文件与条目字段混用会报 `MEMORY_USAGE`，无效条目文件报 `MEMORY_ENTRY_INVALID`。

在隔离项目里混用 `--input` 和 `--title`，核对错误和原始 JSONL 未变。若连动作都未生成，先检查解析器，再查写入策略。

## execute_command

`prepared → receipt` · `External`

消费准备好的动作一次，直接结束链并交回 JSON 值。入口负责输出回执。具体副作用由动作决定，`entry` 可写原始记录，`verify` 遇到旧版索引可重建索引。任一步收到错误的内部状态都报 `MEMORY_INVALID_STEP_ORDER`。

用两个入口分别执行 `verify`，核对 `ok`、`schema_version` 和 `expected_schema_version`。索引升级后，已有原始记录应保持不变。
