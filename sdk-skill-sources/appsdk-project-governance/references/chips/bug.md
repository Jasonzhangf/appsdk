# bug · 将项目和缺陷命令绑定到 git-bug

在准备好 git-bug 的测试仓库执行 `appsdk bug . list`。入口和动作表位于 `rust/src/operators/bug/mod.rs`，二进制定位由 `rust/src/operators/bug/tracker.rs` 负责。先确认 Project → tracks → Bug 的方向绑定有效。

## parse

`args → command` · `Pure`

默认根目录为当前目录。首项既非选项或 `help`，又不属于允许省略项目路径的动作键时，将它消费为项目路径。再取子命令，连同剩余参数交给绑定步骤。缺少子命令时返回用法，内部状态不符时报 `BUG_EXPECTED_ARGS`。

用 `appsdk bug list` 与 `appsdk bug . ls` 比对同一仓库的结果。`ls` 仅在显式路径之后才是别名，独立写成 `appsdk bug ls` 会被当作路径并缺少子命令。

## bind

`command → binding` · `Read`

登记命令所属项目，依次检查 `GIT_BUG_BIN` 指向的现有路径、`which git-bug` 的结果和 `$HOME/.local/bin/git-bug`。随后在 Bug 动作表中取出处理器，转交根目录、二进制路径、函数与原参数。此步可能启动 `which` 子进程，尚未执行缺陷动作。

定位失败报 `GIT_BUG_NOT_FOUND`，优先于未知子命令错误。确保已定位 git-bug 后，用 `appsdk bug . unknown` 验证 `UNKNOWN_BUG_SUBCOMMAND`。缺少解析状态时报 `BUG_EXPECTED_COMMAND`。

## invoke

`binding → receipt` · `External`

只调用已绑定的动作一次，动作自行解析选项、选择存储并输出结果，正常返回后本链结束。缺少绑定时报 `BUG_EXPECTED_BINDING`。用 `list` 核实操作所在仓库和筛选结果。

对写操作要分别核对外部副作用。例如 `close` 要求解决说明，先写评论再关闭。若出现 `GIT_BUG_CLOSE_FAILED`，先查看评论与实际状态，避免重试时重复写入。
