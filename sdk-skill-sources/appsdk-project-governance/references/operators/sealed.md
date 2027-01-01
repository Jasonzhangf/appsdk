# sealed · 线性状态容器、校验型 ID 与能力令牌

提供不可复制/不可反序列化的线性状态容器（`SealedState`）、冷策略驱动的 FSM 与 Flag PLA 入口（`sealed_fsm_transition` / `decide_flag_pla`）、防路径穿越强类型 ID（`SealedId`）以及线性 `#[must_use]` 能力令牌（`CapabilityToken`）。

导入路径：

```rust
use pipeline_runtime::sealed::{
    decide_flag_pla, sealed_fsm_transition, CapabilityToken, FlagPlaPolicy, FsmTransitionPolicy,
    IdTag, ObjectStateSpec, SealedId, SealedState,
};
```

分类样本：

```rust
use pipeline_runtime::{fsm, sealed};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State { Idle, Ready }
impl sealed::ObjectStateSpec for State { const INITIAL: Self = Self::Idle; }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event { Arm }
const ROWS: &[fsm::TransitionRow<State, Event, &'static str>] = &[
    fsm::TransitionRow { from: State::Idle, on: Event::Arm, to: State::Ready, action: "armed" },
];
let s0 = sealed::SealedState::<State>::init();
let (s1, act) = s0.advance(ROWS, Event::Arm).unwrap();
assert_eq!((s1.state(), act), (State::Ready, "armed"));
```

## ObjectStateSpec

```rust
pub trait ObjectStateSpec: Copy + PartialEq + Eq + 'static {
    const INITIAL: Self;
}
```

将状态枚举绑定到其唯一初始态 `INITIAL`，供 `SealedState::init()` 使用。

## SealedState

```rust
pub struct SealedState<S: ObjectStateSpec> { /* private state: S */ }
impl<S: ObjectStateSpec> SealedState<S> {
    pub const fn init() -> Self;
    pub fn state(&self) -> S;
    pub fn advance<E: Copy + PartialEq, A: Copy>(
        self,
        rows: &[fsm::TransitionRow<S, E, A>],
        event: E,
    ) -> Result<(Self, A), &'static str>;
}
```

线性不透明状态容器。刻意不实现 `Clone`、`Copy`、`Deserialize` 与 `Default`，强制调用方通过 `fsm::transition_reduce` 推进状态。无效或歧义转移 Fail-Closed 返回错误。

## FsmTransitionPolicy

```rust
pub trait FsmTransitionPolicy<
    S: ObjectStateSpec,
    E: Copy + PartialEq + 'static,
    A: Copy + 'static,
> {
    fn transitions(&self) -> &'static [fsm::TransitionRow<S, E, A>];
}
```

冷策略 Trait，为单个受管对象提供静态 `TransitionRow` 切片。

## sealed_fsm_transition

```rust
pub fn sealed_fsm_transition<C, S, E, A>(
    cold: &C,
    state: SealedState<S>,
    event: E,
) -> Result<(SealedState<S>, A), String>
```

通过 `FsmTransitionPolicy` 提供的静态转移表推进线性 `SealedState`；失败返回 `Err(String)`（如 `"FSM_TRANSITION_NO_MATCH"`）。

## FlagPlaPolicy

```rust
pub trait FlagPlaPolicy<const N: usize> {
    type Decision: Copy + 'static;
    fn pla_rows(&self) -> &'static [flag_lut::FlagRow<Self::Decision, N>];
}
```

冷策略 Trait，为布尔事实向量 PLA 查表提供静态 `FlagRow` 规则切片。

## decide_flag_pla

```rust
pub fn decide_flag_pla<C, P, const N: usize>(
    cold: &C,
    input: flag_lut::Tagged<[bool; N], P>,
) -> Result<flag_lut::Tagged<C::Decision, P>, String>
```

复用 `flag_lut::decide_flag_row` 对固定宽度布尔事实向量做唯一行匹配，原样透传不透明载荷 `P`。

## IdTag

```rust
pub trait IdTag {
    const ERR_CODE: &'static str;
}
```

为强类型 `SealedId<Tag>` 指定解析失败时返回的静态错误码。

## SealedId

```rust
pub struct SealedId<Tag> { /* private inner: String */ }
impl<Tag: IdTag> SealedId<Tag> {
    pub fn parse(raw: &str) -> Result<Self, &'static str>;
    pub fn as_str(&self) -> &str;
}
```

校验型标识符（无 `Deserialize`/`Default`）。拒绝空串、任何空白字符、`.`、`..`、`/`、`\` 与 `\0`，失败返回 `Tag::ERR_CODE`。

## CapabilityToken

```rust
#[must_use]
pub struct CapabilityToken<Tag, Payload> { /* private payload: Payload */ }
impl<Tag, Payload> CapabilityToken<Tag, Payload> {
    pub fn mint_when(allowed: bool, payload: Payload, err: &'static str) -> Result<Self, &'static str>;
    pub fn payload(&self) -> &Payload;
    pub fn consume(self) -> Payload;
}
```

线性单次消费能力令牌。刻意不实现 `Clone`、`Copy`、`Deserialize` 与 `Default`；`allowed == false` 时 Fail-Closed 返回 `Err(err)`。
