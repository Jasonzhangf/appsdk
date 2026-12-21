# fsm · 状态机启用算子投影与确定性转移归约

用于 FSM 状态机能力投影、禁用原因输出和 `(from, on) -> (to, action)` 转移表的唯一化裁决。零 IO、零外部状态，所有转移规则走共享 `table_engine::find_rule` 并在未命中或歧义时 Fail-Closed。

导入路径：

```rust
use pipeline_runtime::fsm::{enabled_ops, transition_reduce, EnabledOp, EnabledOpRow, TransitionOut, TransitionRow};
```

## enabled_ops

```rust
pub fn enabled_ops<S: PartialEq, O: Copy>(
    rows: &[EnabledOpRow<S, O>],
    state: &S,
) -> Vec<EnabledOp<O>>
```

按当前状态投影全部操作：行内 `allowed_states` 包含 `state` 时 `enabled=true`、`disabled_reason=None`；否则 `enabled=false` 并返回该行声明的稳定 `disabled_reason`。输出顺序与输入表一致。

```rust
const OPS: &[fsm::EnabledOpRow<u8, &str>] = &[
    fsm::EnabledOpRow { op: "open", allowed_states: &[0, 1], disabled_reason: "closed" },
    fsm::EnabledOpRow { op: "close", allowed_states: &[1], disabled_reason: "not_open" },
];
let out = fsm::enabled_ops(OPS, &0);
assert!(out[0].enabled && !out[1].enabled);
assert_eq!(out[1].disabled_reason, Some("not_open"));
```

## transition_reduce

```rust
pub fn transition_reduce<S: Copy + PartialEq, E: Copy + PartialEq, A: Copy>(
    rows: &[TransitionRow<S, E, A>],
    from: S,
    on: E,
) -> Result<TransitionOut<S, E, A>, &'static str>
```

在 `TransitionRow` 表中查找唯一匹配的 `(from, on)` 行并返回包含原输入与 `to/action` 的 `TransitionOut`。零匹配返回 `Err("FSM_TRANSITION_NO_MATCH")`；同一 `(from, on)` 出现多行由 `table_engine` 返回歧义错误。

```rust
const T: &[fsm::TransitionRow<u8, u8, &str>] = &[
    fsm::TransitionRow { from: 0, on: 1, to: 1, action: "opened" },
];
let out = fsm::transition_reduce(T, 0, 1).unwrap();
assert_eq!((out.to, out.action), (1, "opened"));
assert_eq!(fsm::transition_reduce(T, 1, 1).unwrap_err(), "FSM_TRANSITION_NO_MATCH");
```
