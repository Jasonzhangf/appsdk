# requirements.apply · 提交需求变更

在独立测试项目使用已授权的请求文件运行 `appsdk requirements apply ./demo --input request.json`。相对输入路径以项目根为基准。入口先检查根路径并读取 JSON 对象，读取失败或输入不是对象时不会进入流水线。

执行和账本存储见 `rust/src/operators/requirements.rs`，接线、工具、权限与状态迁移见 `rust/src/operators/requirements/tables.rs`。首次提交、取消、重放和冲突可分别在本页定位。

## load_request

`input → loaded` · `Read`

读取已有账本，重放变更以建立请求索引和每个需求的最新状态。没有账本时读取项目配置，在内存中准备版本 0 的空账本。已有账本还会与存在的项目配置核对。请求的项目 ID 必须匹配。

使用其他项目 ID 应得到 `REQUIREMENTS_PROJECT_MISMATCH`。损坏的历史记录会阻断加载，不能通过首次建账覆盖。

## admit_request

`loaded → admitted` · `Pure`

用工具表解析 `operation`，按 CLI 渠道、角色和操作查权限。当前授权对象须恰有 `role`、`source`、`original_text` 三项，角色为 `user`，来源与原文非空。按所有权关系读取项目和需求 ID，检查请求 ID 和无符号整数 `base_version`。

`create`、`replace` 要求非空 `text`，`revoke`、`cancel` 禁止携带该字段。用缺失授权原文的测试请求确认拒绝，账本未变。通过后传出已解析请求、账本和重放状态。

## decide_request

`admitted → pending` · `Pure`

`cancel` 直接返回 `cancelled=true`，不会撤销已有需求。其他操作若请求 ID 和内容均与历史一致，立即返回 `reused=true` 的原回执。同一请求 ID 配不同内容报 `REQUIREMENTS_REQUEST_CONFLICT`。以上分支均不进入加锁步骤。

新请求按目标需求的当前版本和状态查迁移表。创建使用版本 0，替换可恢复已撤销需求，撤销只适用于有效需求。按不同需求 ID 核算数量，修订与撤销沿用原身份。合法时仅生成候选变更。用过期版本验证 `REQUIREMENTS_BASE_VERSION_CONFLICT`。

## lock_candidate

`pending → locked` · `Write`

仅为候选变更检查锁路径、创建控制目录并打开 `.appsdk-control/requirements.lock`，尝试非阻塞独占锁。成功后将文件句柄与候选一起传递。竞争失败报 `REQUIREMENTS_BUSY`，打开或加锁发生 I/O 错误报 `REQUIREMENTS_LOCK_FAILED`。

验收时让另一个测试进程持有独占锁。确认提交被拒绝、账本版本不变。仅存在锁文件不能证明锁被占用。

## recheck_candidate

`locked → approved` · `Read`

持锁重读账本。快照一致时复核项目绑定并沿用候选。发生变化时重新校验、重放和决策。若同一请求已经提交，直接返回重放回执。遇到版本或请求冲突则退出。只有仍需提交的变更才与最新账本及锁一起组成提交许可。

用并发的同一请求检查最终历史只有一条对应记录。若先收到 `REQUIREMENTS_BUSY`，说明停在上一步，不能据此判定已完成锁内复核。

## commit_change

`approved → receipt` · `Write`

持有许可后向账本追加变更并更新总版本。检查目标路径，使用同目录临时文件写入、同步，再重命名替换，保留已有文件权限。替换失败返回 `REQUIREMENTS_WRITE_FAILED`，并尝试清理临时文件。锁随许可释放。

成功回执含 `reused=false`、请求 ID、需求 ID、状态及版本。用 `appsdk requirements history ./demo` 核对 `version` 对应全项目变更序号，`requirement_version` 对应单个需求的修订序号。再次提交相同请求应复用回执，历史长度不增加。
