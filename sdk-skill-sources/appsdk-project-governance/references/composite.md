# 类型化端口与复合 Chip

当每一步成功时只产生下一步输入，失败时停止，用 `#[compile_chips(typed)]`。先查[现有流水线](chips.md)，已有函数或子图满足契约就直接连接。需要在链中提前成功返回时，读[显式状态接口](primitives.md)。Chip 的标准封装、表输入优先、跨边界共享内存与吸收规则见[Chip 算子规格](chip-spec.md)。

## 1. 接口

- 基本操作 `TypedChip<C, I, O>` 是 `fn(&C, I) -> Result<O, String>`。C 是借用的上下文，I 只消费一次。业务错误码需要保持专用类型时，可把业务 Result 作为 O，并明确下游如何处理。例如[通信分发](chips/communication.dispatch.md)只在选择成功后调用处理器。
- 复合模块的工厂返回 `impl CompositeChip<C, I, O>`。调用方用 `run(&context, input)`，只依赖输入输出和错误语义。用 `inspect()` 核对当前层的正常执行顺序。要看子图时单独调用子模块的 `inspect()`。
- 构建期先按端口名排序，再检查前一步产出能否直接交给下一步。若业务含义不同但都用 String，请用独立类型表达，例如[任务阻塞](chips/task.block.md)的 BlockedReceipt。类型系统无法区分两个相同类型的不同业务含义。
- 命令分发用 `catalog::bind_command` 共享命令词提取和一次查表。帮助、别名、未知动作的业务裁决仍由对应的 Catalog 或 Actions 及其调用方负责。

## 2. 可运行的嵌套示例

使用同一安装目录。Cargo 依赖 `pipeline_runtime` 的路径指向 SDK 根目录，`appsdk-chip-compiler` 指向其下的 `src/chip-compiler`。把下面代码放进独立消费者的 `src/main.rs`，运行 `cargo run`。

```rust
use appsdk_chip_compiler::compile_chips;
use pipeline_runtime::ontology::{Chip, CompositeChip, Effect, StaticChain};

struct Count(usize);

#[compile_chips(typed)]
fn measure() -> impl CompositeChip<(), String, Count> {
    StaticChain::bind_chips("measure", "raw", "size", [
        Chip::new("count", "clean", "size", Effect::Pure,
                  |_, s: String| Ok(Count(s.chars().count()))),
        Chip::new("trim", "raw", "clean", Effect::Pure, |_, s: String| {
            let text = s.trim();
            if text.is_empty() { return Err("empty".into()); }
            Ok(text.to_owned())
        }),
    ])
}

#[compile_chips(typed)]
fn report() -> impl CompositeChip<(), String, String> {
    StaticChain::bind_chips("report", "text", "message", [
        Chip::new("measure", "text", "n", Effect::Pure,
                  |ctx, text| measure().run(ctx, text)),
        Chip::new("render", "n", "message", Effect::Pure,
                  |_, n: Count| Ok(n.0.to_string())),
    ])
}

fn main() {
    assert_eq!(report().run(&(), " 测试 ".into()), Ok("2".into()));
    assert_eq!(report().run(&(), "  ".into()), Err("empty".into()));
    assert_eq!(report().inspect().execution[0].chip, "measure");
    assert_eq!(measure().inspect().execution[0].chip, "trim");
}
```

## 3. 反例与验收

只把渲染函数的 `|_, n: Count| Ok(n.0.to_string())` 改成 `|_, n: usize| Ok(n.to_string())`。端口名保持不变。执行 `cargo check` 应收到类型不匹配错误。恢复原函数后重新运行。子图内部步骤顺序、父图边界和失败时的业务副作用分别验证。效果标注由声明者维护，不能单独证明实际读写权限。

## 4. 内存与零拷贝约束

`#[compile_chips(typed)]` 将链上全部中间端口打包为 `enum __ChipWire<Port0..PortN>`，并通过 `StaticChain` 里的函数指针数组逐步按值 move。编写或审查处理长上下文、批量数据或高频热路径的 Chip 链时，遵循以下规则（触发条件：涉及长上下文/大载荷/高频热路径的 Chip 设计或审查；owner：对应算子作者与独立 Reviewer；跨语言共享内存与吸收规则见[Chip 算子规格 §4](chip-spec.md#4-指针输入零拷贝与共享内存数据面)及[§6](chip-spec.md#6-后续吸收规则absorption-lifecycle)）：

1. **只读大对象走借用或共享句柄**：链路内只读的大体积事实（长历史、配置、表、静态前缀、工具 schema）放进借用上下文 `&C`、带生命周期借用 `Port<'a>` 或 `Arc<T>`；调用 `run(&context, input)` 前禁止为凑 owned `Request` 对大集合或大文本执行 `.clone()`。
2. **可变大缓冲走所有权 move 与原地变更**：需要追加、过滤或截断的大缓冲区（如消息列表、日志切片）按所有权 move 进链、在算子内原地变更后再 move 返回，禁止每步重新分配整份 `Vec` 或 `String`。
3. **控制中间 Port 栈体积与链长**：中间 Port 只保留紧凑元数据与指针/句柄（大结构体改走 `&C`、`Box<T>` 或 `Arc<T>`，建议单 Port 控制在约 128 字节内），避免每个节点搬运大块栈枚举；单条 `StaticChain` 按独立契约保持短链（通常 2–4 步），不为微小字段变换硬拆节点。
4. **冷热路径分离与跨调用共享**：会话或作用域内不变的大块产物（如静态提示词、索引、编译表）在冷路径构建一次并缓存为 `Arc<T>` 供并发任务零拷贝共享；热路径步进只做增量追加与增量估算，禁止每步重拼全量历史。
5. **编码与输出直写序列化**：协议或外部输出 Chip 用借用结构体（持有 `&'a str` / `&'a [T]`）直写目标缓冲，禁止先深拷贝拼装整棵 `serde_json::Value` DOM 再二次序列化。
6. **验收核对**：核对调用入口无大对象 `.clone()`、无大 Port 内嵌整份快照、热路径无每步全量重拼、编码无中间 DOM 复制；必要时用 `std::mem::size_of` 单测或大载荷基准验证。
