# task.block · 提交阻塞并输出回执

`rust/src/operators/goal/task.rs` 负责向 Collab 提交阻塞，再向当前 CLI 调用方报告结果。示例 `appsdk task block demo-1 --reason "等待测试数据" --json` 会改变任务状态，仅对已授权的测试任务使用。排障时可用隔离的 Collab 测试替身记录参数与退出码。

## collab_block

`request → blocked` · `External`

对应 Rust 函数 `apply`。进入流水线前，`block` 读取任务 ID，将 `--reason`、`-m` 或 `--next` 归为原因，另存 `--json` 输出选项。缺少 ID 返回用法，原因选项缺值报 `MISSING_REASON_ARG`。

仅接受 `Receipt::Request`，否则返回 `TASK_EXPECTED_REQUEST`。在项目根目录执行 `collab task block <id>`，有原因时追加 `--next <原因>`。启动失败报 `COLLAB_UNAVAILABLE`。非成功退出时输出 `COLLAB_TASK_BLOCK_FAILED` 和可用诊断，登记失败并沿用子进程退出码，无退出码时取 1。

成功时裁去标准输出两端空白，作为 `Receipt::Blocked` 交给下一步。核验失败场景应只看到一次外部调用，且没有成功回执。

## notice

`blocked → receipt` · `External`

仅接受阻塞回执，否则报 `TASK_EXPECTED_BLOCK_RECEIPT`。本步向标准输出写入说明，不再调用 Collab。文本模式仅在结果非空时附加原始结果。JSON 模式包含 `task_id`、`status=blocked`、`reason`、字符串 `collab_result`、规则和提醒，随后以 `Break(())` 结束。

核验时比较 JSON 中的任务 ID、原因和 Collab 输出。固定字段 `reminders_stopped=false` 不证明提醒服务的实时状态。通知是否送达、接收人是否确认，仍需从实际通知渠道核对。
