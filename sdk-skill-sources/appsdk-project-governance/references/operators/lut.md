# lut · PLA 真值表、有序来源回落与成对动作分发

基于共享 `appsdk-table-engine` 的可编程逻辑阵列（PLA）真值表求值原语。所有查表严格 Fail-Closed：歧义返回 `Err("TABLE_RULE_AMBIGUOUS")`，未命中返回 `Err("TABLE_NO_MATCH")`（`pla_unique` 在底层 `Mode::Unique` 未命中时返回 `table_engine` 错误 `TABLE_RULE_NOT_FOUND` 或 `TABLE_NO_MATCH`；`map_key_or` 仅在无重复且未命中时返回 `default`）。

导入路径：

```rust
use pipeline_runtime::lut::{
    cell_eq, contains_key, dispatch_ordered, enabled_key, lookup_key, lookup_ordered,
    lookup_unique, lookup_value, map_key_or, ordered_rule_decide, pla_ordered, pla_unique,
    range_bucket_lut, source_fallback, RangeBucketRow,
};
```

完整类型定义：

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeBucketRow<K, V: Copy> {
    pub min_incl: Option<K>, // None 表示无下界
    pub max_excl: Option<K>, // None 表示无上界
    pub out: V,
}
```

分类样本：

```rust
use pipeline_runtime::lut;

struct ActionRow {
    code: u8,
    handler: fn(u32) -> u32,
}
fn add_one(x: u32) -> u32 { x + 1 }
fn mul_two(x: u32) -> u32 { x * 2 }

const DISPATCH: &[ActionRow] = &[
    ActionRow { code: 1, handler: add_one },
    ActionRow { code: 2, handler: mul_two },
];

assert_eq!(lut::dispatch_ordered(DISPATCH, |r| r.code == 2, |r| r.handler, 5), Ok(10));
```

## pla_unique

```rust
pub fn pla_unique<R, P, F, O>(rows: &[R], pred: P, map: F) -> Result<O, &'static str>
where
    P: Fn(&R) -> bool,
    F: Fn(&R) -> Result<O, &'static str>,
```

使用 `table_engine::Mode::Unique` 对互斥完备真值表求值。恰有一行命中时调用 `map(row)` 并返回结果；多行命中 Fail-Closed 返回 `Err("TABLE_RULE_AMBIGUOUS")`；零行命中返回 `Err("TABLE_NO_MATCH")`（或底层 `table_engine` 错误码）。

```rust
let rows = [(true, "allow"), (false, "deny")];
assert_eq!(lut::pla_unique(&rows, |(k, _)| *k, |(_, v)| Ok(*v)), Ok("allow"));
```

## pla_ordered

```rust
pub fn pla_ordered<R, P, F, O>(rows: &[R], pred: P, map: F) -> Result<O, &'static str>
where
    P: Fn(&R) -> bool,
    F: Fn(&R) -> Result<O, &'static str>,
```

使用 `table_engine::Mode::Ordered` 按表行声明顺序求值，取首个命中行调用 `map(row)`。零行命中时返回 `Err("TABLE_NO_MATCH")`。注意：`table_engine::decide` 会对所有命中行执行 `map` 后再截断为首项，请保持 `map` 无副作用。

```rust
let rows = [(10u32, "high"), (5, "mid"), (0, "low")];
assert_eq!(lut::pla_ordered(&rows, |(th, _)| 7 >= *th, |(_, label)| Ok(*label)), Ok("mid"));
```

## lookup_unique

```rust
pub fn lookup_unique<'a, R, P>(rows: &'a [R], pred: P) -> Result<&'a R, &'static str>
where
    P: Fn(&R) -> bool,
```

使用 `table_engine::find_rule` 返回唯一命中行的借用引用 `&'a R`，零拷贝零分配。多行命中返回 `Err("TABLE_RULE_AMBIGUOUS")`，零行命中返回 `Err("TABLE_NO_MATCH")`。

```rust
let rows = [("a", 1u8), ("b", 2)];
assert_eq!(lut::lookup_unique(&rows, |(k, _)| *k == "b"), Ok(&("b", 2)));
```

## source_fallback

```rust
pub fn source_fallback<R, K, T, FK, FV>(
    rows: &[R],
    key: FK,
    value: FV,
) -> Result<(K, T), &'static str>
where
    FK: Fn(&R) -> K,
    FV: Fn(&R) -> Option<T>,
```

有序来源优先级回落选择器（基于 `table_engine::Mode::Ordered`）：按 `rows` 顺序找出首个 `value(row)` 为 `Some(v)` 的行，返回 `Ok((key(row), v))`。全部为 `None` 时 Fail-Closed 返回 `Err("TABLE_NO_MATCH")`。调用方无需先拼临时 `Vec`。注意：底层 `Mode::Ordered` 会对匹配行执行两次 `value(r)` 并遍历全部匹配行后再截断首项，请确保 `value` 纯净且无副作用/低开销。

```rust
let sources = [("env", None::<&str>), ("file", Some("cfg")), ("default", Some("def"))];
assert_eq!(lut::source_fallback(&sources, |r| r.0, |r| r.1), Ok(("file", "cfg")));
assert_eq!(lut::source_fallback(&[("env", None::<&str>)], |r| r.0, |r| r.1), Err("TABLE_NO_MATCH"));
```

## map_key_or

```rust
pub fn map_key_or<K: PartialEq, V: Copy>(
    rows: &[(K, V)],
    key: &K,
    default: V,
) -> Result<V, &'static str>
```

唯一键值映射查找（基于 `table_engine::find_rule`）。恰有一行匹配返回 `Ok(val)`；零行匹配返回 `Ok(default)`；若表内存在重复键则 Fail-Closed 返回 `Err("TABLE_RULE_AMBIGUOUS")`。

```rust
let rows = [("fast", 1u8), ("slow", 2u8)];
assert_eq!(lut::map_key_or(&rows, &"fast", 0), Ok(1));
assert_eq!(lut::map_key_or(&rows, &"unknown", 0), Ok(0));
```

## dispatch_ordered

```rust
pub fn dispatch_ordered<R, I, O, P, H>(
    rows: &[R],
    pred: P,
    pick_handler: H,
    input: I,
) -> Result<O, &'static str>
where
    P: Fn(&R) -> bool,
    H: Fn(&R) -> fn(I) -> O,
```

把谓词与纯归约函数指针绑定在同一张表行内，防止规则表与 handler 数组顺序漂移。按 `Mode::Ordered` 选出首个命中行的函数指针并只调用该 handler 一次；零行命中返回 `Err("TABLE_NO_MATCH")`。

```rust
fn inc(x: u32) -> u32 { x + 1 }
let rows = [(true, inc as fn(u32) -> u32), (false, |x| x)];
assert_eq!(lut::dispatch_ordered(&rows, |r| r.0, |r| r.1, 41), Ok(42));
```

## cell_eq

```rust
pub fn cell_eq<T: PartialEq>(rule_cell: Option<T>, actual: T) -> bool
```

PLA 规则单元格通配/精确相等门：`rule_cell == None` 时视为通配符恒返回 `true`；`Some(expected)` 时返回 `expected == actual`。用于消除表谓词中的 `Option` 分支匹配。

```rust
assert!(lut::cell_eq(None::<u8>, 7));
assert!(lut::cell_eq(Some(7u8), 7));
assert!(!lut::cell_eq(Some(8u8), 7));
```

## ordered_rule_decide

```rust
pub fn ordered_rule_decide<R, P, F, T>(
    rows: &[R],
    pred: P,
    map: F,
    fallback: T,
) -> Result<T, &'static str>
where
    P: Fn(&R) -> bool,
    F: Fn(&R) -> Result<T, &'static str>,
```

按 `Mode::Ordered` 执行有序规则表，取首个命中行并调用 `map` 返回业务结果；没有任何行命中时返回显式 `fallback`。表歧义、映射错误仍 Fail-Closed 原样返回错误。用于消除“有序规则 + 兜底值”重复分支。

```rust
let rows = [("fast", 1u8), ("slow", 2u8)];
let decided = lut::ordered_rule_decide(&rows, |(k, _)| *k == "slow", |(_, v)| Ok(*v), 9);
assert_eq!(decided, Ok(2));
let fallback = lut::ordered_rule_decide(&rows, |(k, _)| *k == "none", |(_, v)| Ok(*v), 9);
assert_eq!(fallback, Ok(9));
```

## lookup_ordered

```rust
pub fn lookup_ordered<'a, R, P>(rows: &'a [R], pred: P) -> Result<&'a R, &'static str>
where
    P: Fn(&R) -> bool,
```

按声明顺序通过 `table_engine::Mode::Ordered` 返回首个命中行的零拷贝借用引用 `&'a R`。零行命中时 Fail-Closed 返回 `Err("TABLE_NO_MATCH")`。

```rust
let rows = [(10u32, "high"), (5, "mid"), (0, "low")];
assert_eq!(lut::lookup_ordered(&rows, |(th, _)| 7 >= *th), Ok(&(5, "mid")));
```

## range_bucket_lut

```rust
pub fn range_bucket_lut<K: PartialOrd, V: Copy>(
    rows: &[RangeBucketRow<K, V>],
    value: K,
) -> Result<V, &'static str>
```

通过 `table_engine::find_rule` 在左闭右开区间表 `[min_incl, max_excl)` 中唯一分桶（泛型 `K: PartialOrd`；若只需 `u64` 闭区间指标档位，优先复用 `budget::select_tier`）。区间重叠返回 `Err("TABLE_RULE_AMBIGUOUS")`，落入未覆盖空隙返回 `Err("RANGE_BUCKET_NO_MATCH")`。

```rust
let bands = [
    RangeBucketRow { min_incl: None, max_excl: Some(100u32), out: "fast" },
    RangeBucketRow { min_incl: Some(100), max_excl: None, out: "slow" },
];
assert_eq!(lut::range_bucket_lut(&bands, 99), Ok("fast"));
assert_eq!(lut::range_bucket_lut(&bands, 100), Ok("slow"));
```

## contains_key

```rust
pub fn contains_key<K: PartialEq, V>(rows: &[(K, V)], key: &K) -> Result<bool, &'static str>
```

通过 `table_engine::find_rule` 做唯一键成员查询。命中返回 `Ok(true)`，未命中返回 `Ok(false)`；若表内存在重复键则 Fail-Closed 返回 `Err("TABLE_RULE_AMBIGUOUS")`。

```rust
let rows = [("a", 1u8), ("b", 2)];
assert_eq!(lut::contains_key(&rows, &"a"), Ok(true));
assert_eq!(lut::contains_key(&rows, &"c"), Ok(false));
```

## enabled_key

```rust
pub fn enabled_key<K: PartialEq>(rows: &[(K, bool)], key: &K) -> Result<bool, &'static str>
```

通过 `table_engine::find_rule` 查询 `(key, bool)` 表中指定键是否启用。按键匹配而非按 `(key, true)` 过滤，确保重复冲突行（如 `[("x", true), ("x", false)]`）Fail-Closed 返回 `Err("TABLE_RULE_AMBIGUOUS")`。未命中返回 `Ok(false)`。

```rust
let flags = [("on", true), ("off", false)];
assert_eq!(lut::enabled_key(&flags, &"on"), Ok(true));
assert_eq!(lut::enabled_key(&flags, &"off"), Ok(false));
assert_eq!(lut::enabled_key(&flags, &"missing"), Ok(false));
```

## lookup_value

```rust
pub fn lookup_value<K: PartialEq, V: Copy>(
    rows: &[(K, V)],
    key: &K,
) -> Result<Option<V>, &'static str>
```

通过 `table_engine::find_rule` 按键查找可拷贝值。恰有一行匹配返回 `Ok(Some(v))`，零行匹配返回 `Ok(None)`，重复键 Fail-Closed 返回 `Err("TABLE_RULE_AMBIGUOUS")`。需要显式默认值时复用 `lut::map_key_or`。

```rust
let aliases = [("openai", "openai_chat"), ("responses", "responses")];
assert_eq!(lut::lookup_value(&aliases, &"openai"), Ok(Some("openai_chat")));
assert_eq!(lut::lookup_value(&aliases, &"missing"), Ok(None));
```

## lookup_key

```rust
pub fn lookup_key<'a, K, V: PartialEq>(
    rows: &'a [(K, V)],
    target: &V,
) -> Result<Option<&'a K>, &'static str>
```

通过 `table_engine::find_rule` 按值反向查找键引用 `&'a K`（零拷贝）。恰有一行匹配返回 `Ok(Some(key))`，零行匹配返回 `Ok(None)`，多个键映射到同一 `target` 时 Fail-Closed 返回 `Err("TABLE_RULE_AMBIGUOUS")`。

```rust
let aliases = [("openai", "openai_chat"), ("responses", "responses")];
assert_eq!(lut::lookup_key(&aliases, &"openai_chat"), Ok(Some(&"openai")));
assert_eq!(lut::lookup_key(&aliases, &"unknown"), Ok(None));
```
