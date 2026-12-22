# graph · 环安全 DAG 拓扑排序与加权关键路径 DP

提供确定性 Kahn 拓扑排序（自动去重节点/边、忽略自环与未知端点、显式返回环节点）与基于 `u128` 饱和加法的加权最长路径回溯。零业务字段、零 IO。

导入路径与类型定义：

```rust
use pipeline_runtime::graph::{
    longest_weighted_path, topo_order_cycle_safe, TopoOrder, WeightedPathResult,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopoOrder<Id> {
    pub order: Vec<Id>,
    pub cycle_node_ids: Vec<Id>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeightedPathResult<Id> {
    pub node_ids: Vec<Id>,
    pub edges: Vec<(Id, Id)>,
    pub total_weight: u128,
    pub cycle_node_ids: Vec<Id>,
}
```

确定性决胜规则：
- 就绪队列使用 `BTreeSet<Id>`，每次弹出最小 `Id`（与输入顺序无关）。
- 残余成环节点及被环阻塞的下游节点按升序追加至 `order` 尾部，并同时写入 `cycle_node_ids` 由调用方裁决报错或降级。
- 最长路径松弛严格使用 `cand > dp[v]`（平局保留拓扑序更靠前的前驱），终点按 `(total_weight 降序, Id 升序)` 选取。

分类样本：

```rust
use pipeline_runtime::graph::{longest_weighted_path, topo_order_cycle_safe};

let topo = topo_order_cycle_safe(&["c", "a", "b"], &[("a", "b"), ("a", "c")]);
assert_eq!(topo.order, vec!["a", "b", "c"]);
assert!(topo.cycle_node_ids.is_empty());

let path = longest_weighted_path(
    &[("a", 2), ("b", 5), ("c", 3), ("d", 1)],
    &[("a", "b"), ("a", "c"), ("b", "d"), ("c", "d")],
);
assert_eq!((path.node_ids, path.total_weight), (vec!["a", "b", "d"], 8));
```

## topo_order_cycle_safe

```rust
pub fn topo_order_cycle_safe<Id: Clone + Ord>(
    nodes: &[Id],
    edges: &[(Id, Id)],
) -> TopoOrder<Id>
```

对有向图执行环安全确定性 Kahn 拓扑排序。重复节点/边自动去重，自环（`from == to`）与端点不在 `nodes` 内的边自动忽略。无环时 `cycle_node_ids` 为空；有环时所有未排入的节点按升序写入 `cycle_node_ids` 并追加至 `order` 末尾。

```rust
let cyc = graph::topo_order_cycle_safe(&["a", "b", "c"], &[("a", "b"), ("b", "c"), ("c", "b")]);
assert_eq!(cyc.order, vec!["a", "b", "c"]);
assert_eq!(cyc.cycle_node_ids, vec!["b", "c"]);
```

## longest_weighted_path

```rust
pub fn longest_weighted_path<Id: Clone + Ord>(
    nodes: &[(Id, u64)],
    edges: &[(Id, Id)],
) -> WeightedPathResult<Id>
```

在 `topo_order_cycle_safe` 给出的拓扑序上执行加权最长路径 DP（使用 `u128::saturating_add` 防溢出，仅松弛前向边 `pos[v] > pos[u]`）。空图返回空路径与 `total_weight = 0`。重复节点 ID 以最后一次权重为准。调用方可根据返回的 `cycle_node_ids` 决定是否 Fail-Closed 拒绝成环图。

```rust
let wp = graph::longest_weighted_path(
    &[("a", 2), ("b", 5), ("c", 5), ("d", 1)],
    &[("a", "b"), ("a", "c"), ("b", "d"), ("c", "d")],
);
assert_eq!(wp.node_ids, vec!["a", "b", "d"]);
assert_eq!(wp.edges, vec![("a", "b"), ("b", "d")]);
assert_eq!(wp.total_weight, 8);
```
