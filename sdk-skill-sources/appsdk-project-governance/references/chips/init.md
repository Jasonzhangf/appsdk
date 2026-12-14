# init · 初始化项目

用 `appsdk init ./demo` 在测试工作区补齐项目骨架。实现见 `rust/src/operators/init.rs`，配置读取与测试命令状态见 `rust/src/skeleton/project.rs`。定位问题时先分清文件计划生成和实际写入两个阶段。

## prepare

`request → prepared` · `Read`

检查目标项目的 `.appsdk/project.json`。已有文件时读取并解析，保存配置和存在标记。缺失时在内存中生成默认配置，按测试入口表识别 Cargo 项目或含非空测试脚本的 npm 项目，未命中时测试命令为 `null`。配置读取或解析失败会终止。

在已有自定义测试命令的项目重复初始化，核对命令仍为原值。新项目可分别用 `Cargo.toml` 和无测试脚本的 `package.json` 检查识别结果。

## validate

`prepared → checked` · `Read`

先判定 `blackbox_test_command` 状态，再列出缺失文件。只有新项目才加入配置文件。根目录的 `AGENTS.md` 和 `src/skeleton`、`src/operators`、`src/config` 下的 `README.md` 只补缺项。目标类型不符或父路径不是目录时立即停止。

在临时项目中把 `src/config` 设为普通文件，确认初始化拒绝，原文件未改，也没有提前创建配置或其他模板。

## write_files

`checked → written` · `Write`

依次创建父目录，使用 `create_new` 独占创建计划中的文件，再写入内容。全部成功后传递测试命令状态。预检后若出现同名文件，创建会失败，不会覆盖已有文件。写入中途失败可能留下已完成的文件，应按报错路径核对实际落盘范围。

验收时保留自定义 `AGENTS.md` 再执行一次初始化，检查自定义内容未变，缺失模板已补齐。

## produce_receipt

`written → receipt` · `Pure`

仅接受写入完成状态，返回 `status=initialized`、`project_root`、配置路径 `config` 和 `blackbox_test_status`。顺序错误报 `INIT_INVALID_STEP_ORDER`。核对回执中的根目录和实际配置文件，再运行 `appsdk verify ./demo`。初始化不会执行项目测试。
