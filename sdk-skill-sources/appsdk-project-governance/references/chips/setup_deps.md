# setup_deps · 检查或安装 git-bug

先用 `appsdk setup-deps --check` 查询当前依赖。选择和执行逻辑在 `rust/src/operators/bug/mod.rs`，查找顺序在 `rust/src/operators/bug/tracker.rs`。省略 `--check` 会进入安装路径，可能覆盖已有文件，仅在授权安装时使用。

## prepare

`request → ready` · `Read`

以 `check_only` 为键，由共享引擎从 `SETUP` 选出准备函数和动作。检查模式按 `GIT_BUG_BIN`、`which git-bug`、`$HOME/.local/bin/git-bug` 的顺序定位程序。安装模式读取 `HOME` 并计算目标目录 `.local/bin`。两条路径都输出路径和选定函数。

内部状态错误报 `SETUP_EXPECTED_REQUEST`，模式没有规则报 `SETUP_UNKNOWN_MODE`。检查时找不到程序会返回 `DEPENDENCY_CHECK_FAILED`，安装时缺少主目录报 `HOME_NOT_SET`。验证检查失败后没有触发下载。

## apply

`ready → receipt` · `External`

缺少路径和函数绑定时报 `SETUP_EXPECTED_BINDING`。否则用准备好的路径执行所选动作，成功后结束。

- 检查模式调用目标的 `version` 并输出状态、路径和版本。当前实现未检查子进程退出码，启动失败还会把版本填为 `installed`。确认依赖可用时，直接检查回执路径对应程序的 `version` 退出码与输出。
- 安装模式先创建目标目录，再按系统和架构选取 git-bug 0.10.1 的发布文件。支持 macOS 和 Linux 的 x86_64 与 aarch64。先用 curl 下载，失败再用 wget，均失败时报 `DOWNLOAD_FAILED`。Unix 上会尝试设置执行权限。核对 `installed_to`、文件可执行性和实际版本，下载失败时检查目标是否留下部分文件。
