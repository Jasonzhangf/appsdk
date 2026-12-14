# communication.dispatch · 为 JSON 请求绑定唯一处理器

在已初始化的隔离项目执行 `appsdk communication . --json '{"op":"status"}'`。入口 `rust/src/operators/communication/mod.rs` 解析 JSON 并打开存储，`rust/src/operators/communication/store_events.rs` 负责分发。简写 `appsdk communication capabilities` 会直接返回能力列表，验证本链时应使用项目加 JSON 的入口。

## load_operation

`input → operation` · `Pure`

输入持有可变存储引用和原始请求。按字符串 `op` 查询绑定到 Communication 对象的 `OPERATION_RULES`。例如 `register-agent` 与 `register_agent` 指向同一处理器。该步只记录选中规则或错误，然后继续传递状态。

缺失或非字符串的操作报 `operation_missing`，未知字符串报 `unknown_operation`，动作表绑定失败报 `operation_table_invalid`。用空对象和未知操作各验证一次，确认两种错误可区分且均未进入业务处理器。

## execute_operation

`operation → result` · `External`

仅当规则选择成功时，将原存储和原请求交给已绑定函数。读操作可直接返回状态，写操作由具体处理器解析业务字段并执行。选择阶段的错误原样返回。若内部状态从未装载过操作，返回 `communication_pipeline_invalid`。本步在成功和失败时都结束本链。

验证成功时核对 JSON 结果。分发失败时，CLI 会另行尝试记录错误事件，记录失败还会附带次级错误。核对业务状态和投递记录时应区分错误审计与业务写入。发送操作的受理回执不能单独证明目标已消费。
