# flag_lut · 固定宽度布尔事实向量 PLA 查表

把一组 1-bit 布尔事实 `[bool; N]` 映射为唯一行输出 `O`，并通过 `Tagged<V, P>` 原样透传业务载荷 `P`，让领域数据结构完全留在 L0 算子之外。底层唯一调用 `table_engine::find_rule`，歧义返回 `Err("TABLE_RULE_AMBIGUOUS".to_string())`，未命中返回 `Err("FLAG_ROW_NO_MATCH".to_string())`。

导入路径：

```rust
use pipeline_runtime::flag_lut::{
    decide_flag_row, FlagRow, FlagRowPolicy, FlagRowTable, Tagged, ANY, IS, NOT,
};
```

完整类型、常量与 Trait 定义：

```rust
pub const IS: Option<bool> = Some(true);
pub const NOT: Option<bool> = Some(false);
pub const ANY: Option<bool> = None;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tagged<V, P> {
    pub value: V,
    pub payload: P,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlagRow<O, const N: usize> {
    pub when: [Option<bool>; N],
    pub out: O,
}

pub trait FlagRowTable<const N: usize> {
    type Out: Copy;
    fn flag_rows(&self) -> &[FlagRow<Self::Out, N>];
}

#[derive(Debug, Clone, Copy)]
pub struct FlagRowPolicy<'a, O, const N: usize> {
    pub rules: &'a [FlagRow<O, N>],
}
// FlagRowPolicy<'_, O, N> 实现 FlagRowTable<N>（当 O: Copy）
// 并提供快捷方法：
// pub fn decide(&self, facts: [bool; N]) -> Result<O, String>
```

分类样本：

```rust
use pipeline_runtime::flag_lut::{decide_flag_row, FlagRow, FlagRowPolicy, Tagged, ANY, IS, NOT};

const RULES: &[FlagRow<u8, 2>] = &[
    FlagRow { when: [IS,  NOT], out: 10 },
    FlagRow { when: [NOT, ANY], out: 20 },
];
let policy = FlagRowPolicy { rules: RULES };
assert_eq!(policy.decide([true, false]), Ok(10));
assert_eq!(policy.decide([false, true]), Ok(20));
assert_eq!(policy.decide([true, true]), Err("FLAG_ROW_NO_MATCH".into()));
let tagged = decide_flag_row(&policy, Tagged { value: [true, false], payload: 99u32 }).unwrap();
assert_eq!(tagged, Tagged { value: 10, payload: 99 });
```

## FlagRow

```rust
pub struct FlagRow<O, const N: usize> {
    pub when: [Option<bool>; N],
    pub out: O,
}
```

单条布尔向量真值表行。`when` 每个槽位使用 `IS`（必须为 `true`）、`NOT`（必须为 `false`）或 `ANY`（通配忽略）；`out` 为命中后的强类型输出（调用 `decide_flag_row` 时要求 `O: Copy`）。

```rust
let row = FlagRow { when: [IS, NOT, ANY], out: 1u8 };
```

## FlagRowPolicy

```rust
pub struct FlagRowPolicy<'a, O, const N: usize> {
    pub rules: &'a [FlagRow<O, N>],
}
impl<O: Copy, const N: usize> FlagRowPolicy<'_, O, N> {
    pub fn decide(&self, facts: [bool; N]) -> Result<O, String>;
}
```

持有单个 `FlagRow` 规则切片的冷策略包装，自动实现 `FlagRowTable<N>`。无业务载荷时直接调用 `policy.decide(facts)`；有透传载荷时传给 `decide_flag_row(&policy, tagged)`。

```rust
let policy = FlagRowPolicy { rules: &[FlagRow { when: [IS, ANY], out: true }] };
assert_eq!(policy.decide([true, false]), Ok(true));
```

## Tagged

```rust
pub struct Tagged<V, P> {
    pub value: V,
    pub payload: P,
}
```

值与不透明透传载荷的包装结构，用于在不向 L0 泄漏领域类型的前提下携带请求上下文或主键。`Tagged<[bool; 8], [u32; 8]>` 尺寸 <= 64 字节。

```rust
let req = Tagged { value: [true, false], payload: "req-1" };
```

## decide_flag_row

```rust
pub fn decide_flag_row<C, P, const N: usize>(
    cold: &C,
    facts: Tagged<[bool; N], P>,
) -> Result<Tagged<C::Out, P>, String>
where
    C: FlagRowTable<N>,
```

使用 `table_engine::find_rule` 对 `cold.flag_rows()` 做唯一行匹配。规则行所有槽位均为通配或等于对应 `facts.value[i]` 时命中。恰有一行命中时返回 `Ok(Tagged { value: row.out, payload: facts.payload })`；多行重叠返回 `Err("TABLE_RULE_AMBIGUOUS".to_string())`；零行命中返回 `Err("FLAG_ROW_NO_MATCH".to_string())`。

```rust
let out = decide_flag_row(&policy, Tagged { value: [true, false], payload: 7u32 })?;
assert_eq!(out.payload, 7u32);
```
