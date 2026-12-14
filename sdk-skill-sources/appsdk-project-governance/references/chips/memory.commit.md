# memory.commit · 在作用域锁内提交记忆变更

`rust/src/operators/memory/governance.rs` 的 `submit_batch` 接收项目路径、全局标记和一批变更。在隔离项目中用 `appsdk memory entry . --category knowledge --id chip-demo --title 示例 --text 首条记录` 验证单条写入。外层命令可将批次回执转换为单条结果。

## lock_and_validate

`changes → checked` · `Write`

校验作用域和路径，创建或打开 `.write.lock`，加锁后按 ID 读取当前有效记录。逐项合并候选、验证分类与修订号，用策略表处理事实、候选规则和审批。相同内容标记为去重。项目作用域在整批处理后按独立 ID 数量检查关系基数，全局作用域跳过项目基数。

成功时转交锁、按文件聚合的候选文本和逐项结果。分类变更会报 `MEMORY_CATEGORY_CHANGE`，修订号冲突会报 `MEMORY_REVISION_MISMATCH`。用整批中的一条冲突记录验证提前终止。目录和锁文件可能已创建，原始 JSONL 应未变。

## commit_raw

`checked → written` · `Write`

只接收完成预检的批次。逐文件原子替换分类 JSONL，携锁转交是否写入和更新列表。全部去重时没有待写文件，`committed` 为 false。缺少预检状态报 `MEMORY_VALIDATION_REQUIRED`。

任一文件写失败就返回错误，跳过索引投影。原子性以文件为单位，多文件批次可能已有部分成功。排查时逐个比对相关分类的原文和 ID，再决定如何恢复。

## project_index

`written → receipt` · `Write`

持锁到本步结束。仅当原文已写入时重建该作用域索引，成功交回 `status=complete`、`committed` 和 `updates`。更新项包含 ID、去重结果、审核状态与修订信息。缺少写入状态报 `MEMORY_COMMIT_REQUIRED`。

`MEMORY_COMMITTED_INDEX_FAILED` 表示原文已经提交。先核对原文，再用 `project-memory index . --rebuild-only` 重建项目索引。全局作用域加 `--global`。随后查询原 ID，确认索引可读且没有重复追加。
