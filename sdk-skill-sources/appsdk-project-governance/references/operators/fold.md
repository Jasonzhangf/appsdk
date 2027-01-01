# fold · 表配置多通道归约、极大值选择与保序索引排序

提供声明式通道归约（`fold_lanes`）、布尔切片归约（`fold_bools`）、有限安全极大值选择（`argmax_by`）以及跨 WASM/JSON 保留调用方对象字段的稳定升序索引排序（`rank_indices_by`）。

导入路径：

```rust
use pipeline_runtime::fold::{
    argmax_by, argmin_by, coalesce_by_key, diff_keyed_snapshots, filter_rank_indices, fold_bools,
    fold_lanes, paginate_slice, prioritize_and_take, rank_indices_by, topk_indices_by,
    KeyedDiffEntry, KeyedDiffKind, LaneFold, LaneFoldRule, LaneFoldTable, Lanes, PageSlice,
};
```

完整类型与 Trait 定义：

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaneFold {
    Max,
    Min,
    Sum,       // saturating_add
    CountTrue, // 非零值计数，saturating_add
    AnyTrue,   // 任意非零 -> 1，否则 0
    AllTrue,   // 全部非零 -> 1，否则 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaneFoldRule {
    pub lane: usize,
    pub fold: LaneFold,
}

pub trait LaneFoldTable<const N: usize> {
    fn lane_fold_rows(&self) -> &[LaneFoldRule];
}

pub trait Lanes<const N: usize> {
    fn lanes(&self) -> [u32; N];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageSlice<'a, T> {
    pub items: &'a [T],
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub has_more: bool,
    pub next_offset: Option<usize>,
}
```

分类样本：

```rust
use pipeline_runtime::fold::{fold_lanes, LaneFold, LaneFoldRule, LaneFoldTable, Lanes};

struct Folds<'a>(&'a [LaneFoldRule]);
impl LaneFoldTable<2> for Folds<'_> {
    fn lane_fold_rows(&self) -> &[LaneFoldRule] { self.0 }
}
struct Sample([u32; 2]);
impl Lanes<2> for Sample {
    fn lanes(&self) -> [u32; 2] { self.0 }
}

let cfg = Folds(&[
    LaneFoldRule { lane: 0, fold: LaneFold::Max },
    LaneFoldRule { lane: 1, fold: LaneFold::Sum },
]);
assert_eq!(fold_lanes(&cfg, &[Sample([2, 5]), Sample([9, 7])]), Ok(Some([9, 12])));
```

## LaneFold

```rust
pub enum LaneFold {
    Max,
    Min,
    Sum,
    CountTrue,
    AnyTrue,
    AllTrue,
}
```

单通道归约算子枚举。对于布尔语义算子（`CountTrue`、`AnyTrue`、`AllTrue`），非 `0` 视为 `true`，`0` 视为 `false`，输出 `u32`（`AnyTrue`/`AllTrue` 输出 `0` 或 `1`）。`Sum` 与 `CountTrue` 使用饱和加法 `saturating_add`。

```rust
assert_eq!(fold::fold_bools(&[true, false, true], LaneFold::CountTrue), 2);
```

## fold_lanes

```rust
pub fn fold_lanes<C, T, const N: usize>(
    cold: &C,
    items: &[T],
) -> Result<Option<[u32; N]>, String>
where
    C: LaneFoldTable<N>,
    T: Lanes<N>,
```

先对 `0..N` 每个通道通过 `table_engine::find_rule` 唯一查询归约规则：任一通道重复返回 `Err("TABLE_RULE_AMBIGUOUS".to_string())`，任一通道缺失返回 `Err("LANE_FOLD_NO_MATCH".to_string())`（即使 `items` 为空也会先校验规则表）。校验通过后，`items` 为空返回 `Ok(None)`，否则返回 `Ok(Some([u32; N]))`。

```rust
assert_eq!(fold::fold_lanes::<_, Sample, 2>(&cfg, &[]), Ok(None));
```

## fold_bools

```rust
pub fn fold_bools(wires: &[bool], op: LaneFold) -> u32
```

对布尔切片直接执行指定 `LaneFold` 归约。空切片边界：`LaneFold::AllTrue` 返回 `1`，其余所有变体（含 `AnyTrue`、`CountTrue`、`Sum`、`Max`、`Min`）均返回 `0`。

```rust
assert_eq!(fold::fold_bools(&[false, true, true], LaneFold::CountTrue), 2);
assert_eq!(fold::fold_bools(&[false, false], LaneFold::AnyTrue), 0);
assert_eq!(fold::fold_bools(&[], LaneFold::AllTrue), 1);
```

## argmax_by

```rust
pub fn argmax_by<T, F>(items: &[T], score: F) -> Option<(usize, &T)>
where
    F: Fn(&T) -> f64,
```

确定性极大值选择器。自动跳过所有非有限分数（`NaN`、`±Inf`）；严格使用 `s > bs` 更新，因此分数并列时最先出现的索引胜出（first index wins ties）。空切片或全部得分非有限时返回 `None`。

```rust
let items = [("a", f64::NAN), ("b", 3.0), ("c", 3.0), ("d", 1.0)];
assert_eq!(fold::argmax_by(&items, |x| x.1), Some((1, &("b", 3.0))));
```

## rank_indices_by

```rust
pub fn rank_indices_by<T, K, F>(items: &[T], key: F) -> Vec<usize>
where
    K: Ord,
    F: Fn(&T) -> K,
```

基于 Rust 稳定排序 `sort_by` 的升序索引排序。返回 `items` 的下标排列 `Vec<usize>`（不拷贝或修改原元素，相等键保持原相对顺序），适合在 WASM/JS 边界保留调用方扩展对象字段。注：本算子会分配长度为 `items.len()` 的 `Vec<usize>`。

```rust
let items = [30, 10, 20, 10];
assert_eq!(fold::rank_indices_by(&items, |x| *x), vec![1, 3, 2, 0]);
```

## coalesce_by_key

```rust
pub fn coalesce_by_key<T, K, KeyFn, MergeFn>(
    items: impl IntoIterator<Item = T>,
    key_fn: KeyFn,
    merge_fn: MergeFn,
) -> Vec<T>
where
    K: Ord,
    KeyFn: FnMut(&T) -> K,
    MergeFn: FnMut(&T, T) -> T,
```

按首次出现键顺序（first-seen key order）保序去重与合并归约。遇到重复键时调用 `merge_fn(&existing, incoming)` 原位更新首次出现槽位，不改变键相对顺序；空迭代器返回空 `Vec`。

```rust
let merged = fold::coalesce_by_key(
    vec![("b", 1u32), ("a", 10), ("b", 2)],
    |(k, _)| *k,
    |&(k, prev), (_, next)| (k, prev + next),
);
assert_eq!(merged, vec![("b", 3), ("a", 10)]);
```

## prioritize_and_take

```rust
pub fn prioritize_and_take<T, PredFn>(
    items: impl IntoIterator<Item = T>,
    is_primary: PredFn,
    limit: usize,
) -> Vec<T>
where
    PredFn: FnMut(&T) -> bool,
```

稳定双层优先级分区并截断至最多 `limit` 项：`is_primary(&item) == true` 的主集合按原顺序排在前，次集合按原顺序紧随其后。`limit == 0` 或空输入返回空 `Vec`。

```rust
assert_eq!(
    fold::prioritize_and_take([1u32, 9, 2, 8, 7], |x| *x >= 7, 4),
    vec![9, 8, 7, 1]
);
```

## argmin_by

```rust
pub fn argmin_by<T, F>(items: &[T], score: F) -> Option<(usize, &T)>
where
    F: Fn(&T) -> f64,
```

确定性极小值选择器。跳过非有限分数（`NaN`、`±Inf`）；严格使用 `s < bs` 更新，并列时最先出现的索引胜出。空切片或全非有限返回 `None`。

```rust
let items = [("a", f64::NAN), ("b", 2.0), ("c", 2.0), ("d", 5.0)];
assert_eq!(fold::argmin_by(&items, |x| x.1), Some((1, &("b", 2.0))));
```

## topk_indices_by

```rust
pub fn topk_indices_by<T, F>(items: &[T], k: usize, score: F) -> Vec<usize>
where
    F: Fn(&T) -> f64,
```

有限安全、确定性的 Top-K 降序下标选择器。跳过非有限分数，按数值降序、数值并列（含 `-0.0` 与 `0.0`）按小下标优先。`k == 0` 返回空 `Vec`（分配 `Vec` 存储结果）。

```rust
let items = [1.0, f64::INFINITY, 5.0, 5.0, 3.0];
assert_eq!(fold::topk_indices_by(&items, 3, |x| *x), vec![2, 3, 4]);
```

## paginate_slice

```rust
pub fn paginate_slice<T>(items: &[T], offset: usize, limit: usize) -> PageSlice<'_, T>
```

防溢出的确定性切片分页选择器（零拷贝、零堆分配）。`offset` 超过长度时钳位至 `total`；`start.saturating_add(limit)` 防溢出；仅当 `limit > 0 && end < total` 时 `has_more = true` 且 `next_offset = Some(end)`；`limit == 0` 不推进游标，返回空页且 `has_more = false`、`next_offset = None`。

```rust
let page = fold::paginate_slice(&[10, 20, 30, 40, 50], 1, 2);
assert_eq!(page.items, &[20, 30]);
assert_eq!(page.next_offset, Some(3));
```

## PageLimitPolicy

```rust
pub struct PageLimitPolicy {
    pub default_limit: u32,
    pub max_limit: u32,
}
```

分页默认条数与硬上限策略结构。`requested_limit == 0` 时回落到 `default_limit`；`max_limit == 0` 时强制返回空页（`clamped_limit = 0`）。

## PageQueryBounds

```rust
pub struct PageQueryBounds {
    pub total_items: u64,
    pub clamped_offset: u64,
    pub clamped_limit: u32,
    pub has_more: bool,
    pub next_offset: Option<u64>,
}
```

`clamp_page_query` 返回的钳位后分页边界与游标续页元数据。

## clamp_page_query

```rust
pub fn clamp_page_query(
    policy: &PageLimitPolicy,
    total_items: u64,
    requested_offset: u64,
    requested_limit: u32,
) -> PageQueryBounds
```

防溢出地将请求 `offset`/`limit` 钳位到 `policy` 与 `total_items` 范围内，并计算 `has_more` 与 `next_offset`。

## paginate_clamped

```rust
pub fn paginate_clamped<'a, T>(
    policy: &PageLimitPolicy,
    items: &'a [T],
    offset: usize,
    limit: usize,
) -> PageSlice<'a, T>
```

先调用 `clamp_page_query` 钳位分页参数，再复用 `paginate_slice` 返回零拷贝分页切片。

## filter_rank_indices

```rust
pub fn filter_rank_indices<T, P, K, F>(items: &[T], keep: P, key: F) -> Vec<usize>
where
    P: FnMut(&T) -> bool,
    K: Ord,
    F: FnMut(&T) -> K,
```

先按 `keep` 谓词过滤元素下标，再按 `key` 稳定升序排列返回 `Vec<usize>`（相等键保留原始相对顺序）。

```rust
let rows = [("b", 20u32, true), ("a", 10, false), ("c", 10, true), ("d", 10, true)];
assert_eq!(fold::filter_rank_indices(&rows, |r| r.2, |r| r.1), vec![2, 3, 0]);
```

## KeyedDiffKind

```rust
pub enum KeyedDiffKind {
    Added,
    Modified,
    Removed,
}
pub struct KeyedDiffEntry<K> {
    pub key: K,
    pub kind: KeyedDiffKind,
}
```

键值快照差异分类枚举与条目结构，供 `diff_keyed_snapshots` 返回；工作区状态字母可直接用 `keyed_diff_status_letter` 映射。

```rust
assert_ne!(fold::KeyedDiffKind::Added, fold::KeyedDiffKind::Removed);
```

## diff_keyed_snapshots

```rust
pub fn diff_keyed_snapshots<K: Clone + Ord, V: PartialEq>(
    before: &[(K, V)],
    after: &[(K, V)],
) -> Vec<KeyedDiffEntry<K>>
```

计算两个键控快照间的有序增删改差异，忽略未变更项。单侧存在重复键时后项覆盖前项；结果按键升序排列。

```rust
let diff = fold::diff_keyed_snapshots(&[("same", 1), ("mod", 1), ("rem", 1)], &[("same", 1), ("mod", 2), ("add", 1)]);
assert_eq!(diff.len(), 3);
```

## keyed_diff_status_letter

```rust
pub fn keyed_diff_status_letter(
    kind: KeyedDiffKind,
    current_deleted: bool,
) -> Result<&'static str, &'static str>
```

将键值快照差异分类与当前删除态经 `table_engine` 唯一映射为 Git 风格工作区状态字母：`Removed` 始终 `R`；`Added` 当前已删除为 `D`、否则 `A`；`Modified` 当前已删除为 `D`、否则 `M`。无匹配或重复行 fail-closed。

```rust
assert_eq!(fold::keyed_diff_status_letter(fold::KeyedDiffKind::Added, false), Ok("A"));
assert_eq!(fold::keyed_diff_status_letter(fold::KeyedDiffKind::Modified, true), Ok("D"));
```
