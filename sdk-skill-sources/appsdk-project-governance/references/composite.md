# 类型化端口与复合 Chip

当每一步成功时只产生下一步输入，失败时停止，用 `#[compile_chips(typed)]`。先查[现有流水线](chips.md)，已有函数或子图满足契约就直接连接。需要在链中提前成功返回时，读[显式状态接口](primitives.md)。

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
