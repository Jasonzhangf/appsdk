# goal.store · 按归属和项目基数写入目标

`rust/src/operators/goal/longhorizon.rs` 的 `goal_record_write` 将候选记录、已绑定的 Project → Goal 关系和当前作用域送入本链。调用示例为 `appsdk goal subscribe --goal ./goal.md --json`。这会申请真实订阅，只在已授权的隔离项目中使用。单测可直接验证写入边界。

## bind_owner

`candidate → authorized` · `Write`

仅接受 `Write::Candidate`，否则返回 `GOAL_EXPECTED_CANDIDATE`。共享引擎先核对记录的 `owner` 与当前作用域，缺失或不符均报 `GOAL_RECORD_OWNER_MISMATCH`。随后按关系约束选择核算范围。

- `0..*` 跳过项目计数和计数锁。
- 需要核算时，检查路径边界，创建或打开 `.appsdk-control/goals/.population.lock` 并独占加锁。跨应用和 owner 读取项目记录与旧版单文件，按 `goal_id` 去重后计入候选。旧记录可由目标路径恢复标识。目录链接、读取失败或基数越界会阻止后续写入。

输出 `Write::Authorized`，随记录转交可选的文件锁。此步可能创建目录和锁文件，拒绝时应核对目标记录没有改变。用 `bounded_goal_writes_are_serialized_across_apps_and_owners` 验证上限为 1 时不同 ID 并发写入只有一个成功，同一 ID 可更新。

## persist

`authorized → receipt` · `Write`

缺少授权状态时报 `GOAL_EXPECTED_AUTHORIZATION`。复制候选，写入 `record_source=owner-scoped` 及当前项目、应用和会话标识。拒绝空白或缺失的 `goal_id`。在目标记录目录中先写暂存 JSON，再重命名为正式文件，计数锁一直持有到本步退出。

成功返回 `Break(())`。目录创建、序列化、写入和重命名都可能报错。重命名失败会尝试删除暂存文件。核验时按同一 owner、应用和 ID 读取正式记录，检查作用域字段及旧值是否如预期保留或替换。外部订阅状态需另查订阅回执。
