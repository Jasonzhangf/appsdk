// @chip:circuit-pure
//! Cycle-safe deterministic DAG topological ordering and weighted longest-path DP.

use std::collections::{BTreeMap, BTreeSet};

/// Result of cycle-safe Kahn topological ordering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopoOrder<Id> {
    pub order: Vec<Id>,
    pub cycle_node_ids: Vec<Id>,
}

/// Result of deterministic longest weighted path relaxation over a graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeightedPathResult<Id> {
    pub node_ids: Vec<Id>,
    pub edges: Vec<(Id, Id)>,
    pub total_weight: u128,
    pub cycle_node_ids: Vec<Id>,
}

/// Cycle-safe deterministic Kahn topological sort.
/// Deduplicates nodes/edges, ignores self-loops and unknown endpoints, pops smallest ready `Id`
/// first, and appends remaining cycle/downstream nodes sorted ascending in `cycle_node_ids`.
pub fn topo_order_cycle_safe<Id: Clone + Ord>(nodes: &[Id], edges: &[(Id, Id)]) -> TopoOrder<Id> {
    let node_set: BTreeSet<Id> = nodes.iter().cloned().collect();
    let mut adj: BTreeMap<Id, BTreeSet<Id>> = node_set
        .iter()
        .map(|id| (id.clone(), BTreeSet::new()))
        .collect();
    let mut indegree: BTreeMap<Id, usize> =
        node_set.iter().map(|id| (id.clone(), 0usize)).collect();
    edges
        .iter()
        .filter(|(from, to)| from != to && node_set.contains(from) && node_set.contains(to))
        .for_each(|(from, to)| {
            let inserted = adj
                .get_mut(from)
                .is_some_and(|targets| targets.insert(to.clone()));
            inserted.then(|| {
                indegree.get_mut(to).map(|deg| *deg = deg.saturating_add(1));
            });
        });
    let mut ready: BTreeSet<Id> = indegree
        .iter()
        .filter_map(|(id, &deg)| (deg == 0).then(|| id.clone()))
        .collect();
    let mut order: Vec<Id> = Vec::with_capacity(node_set.len());
    let mut placed: BTreeSet<Id> = BTreeSet::new();
    (0..node_set.len())
        .try_for_each(|_| {
            let u = ready.pop_first().ok_or(())?;
            placed.insert(u.clone());
            order.push(u.clone());
            adj.get(&u).into_iter().flatten().for_each(|v| {
                indegree.get_mut(v).map(|deg| {
                    *deg = deg.saturating_sub(1);
                    (*deg == 0).then(|| ready.insert(v.clone()));
                });
            });
            Ok::<(), ()>(())
        })
        .ok();
    let cycle_node_ids: Vec<Id> = node_set
        .into_iter()
        .filter(|id| !placed.contains(id))
        .collect();
    order.extend(cycle_node_ids.iter().cloned());
    TopoOrder {
        order,
        cycle_node_ids,
    }
}

fn build_unique_adj<Id: Clone + Ord>(
    unique_nodes: &[Id],
    weight_by_id: &BTreeMap<Id, u64>,
    edges: &[(Id, Id)],
) -> BTreeMap<Id, BTreeSet<Id>> {
    let mut adj: BTreeMap<Id, BTreeSet<Id>> = unique_nodes
        .iter()
        .map(|id| (id.clone(), BTreeSet::new()))
        .collect();
    edges
        .iter()
        .filter(|(from, to)| {
            from != to && weight_by_id.contains_key(from) && weight_by_id.contains_key(to)
        })
        .for_each(|(from, to)| {
            adj.get_mut(from).map(|targets| targets.insert(to.clone()));
        });
    adj
}

fn relax_longest_path<Id: Clone + Ord>(
    order: &[Id],
    weight_by_id: &BTreeMap<Id, u64>,
    adj: &BTreeMap<Id, BTreeSet<Id>>,
) -> (BTreeMap<Id, u128>, BTreeMap<Id, Option<Id>>) {
    let pos: BTreeMap<Id, usize> = order
        .iter()
        .enumerate()
        .map(|(idx, id)| (id.clone(), idx))
        .collect();
    let mut dp: BTreeMap<Id, u128> = order
        .iter()
        .map(|id| (id.clone(), u128::from(weight_by_id[id])))
        .collect();
    let mut prev: BTreeMap<Id, Option<Id>> = order.iter().map(|id| (id.clone(), None)).collect();
    order.iter().for_each(|u| {
        let base = dp[u];
        let u_pos = pos[u];
        adj.get(u)
            .into_iter()
            .flatten()
            .filter(|v| pos[*v] > u_pos)
            .for_each(|v| {
                let cand = base.saturating_add(u128::from(weight_by_id[v]));
                (cand > dp[v]).then(|| {
                    dp.insert(v.clone(), cand);
                    prev.insert(v.clone(), Some(u.clone()));
                });
            });
    });
    (dp, prev)
}

fn backtrack_path<Id: Clone + Ord>(
    end_id: Id,
    prev: &BTreeMap<Id, Option<Id>>,
    max_steps: usize,
) -> (Vec<Id>, Vec<(Id, Id)>) {
    let mut rev_nodes = Vec::new();
    let mut rev_edges = Vec::new();
    let mut cur = Some(end_id);
    (0..=max_steps)
        .try_for_each(|_| {
            let u = cur.take().ok_or(())?;
            rev_nodes.push(u.clone());
            let parent = prev.get(&u).cloned().flatten();
            parent
                .as_ref()
                .map(|p| rev_edges.push((p.clone(), u.clone())));
            cur = parent;
            Ok::<(), ()>(())
        })
        .ok();
    rev_nodes.reverse();
    rev_edges.reverse();
    (rev_nodes, rev_edges)
}

/// Deterministic longest weighted path DP using `u128` saturating addition over
/// [`topo_order_cycle_safe`]. Ties prefer earlier topological predecessor during relaxation
/// and smallest end `Id` when selecting the winning path.
pub fn longest_weighted_path<Id: Clone + Ord>(
    nodes: &[(Id, u64)],
    edges: &[(Id, Id)],
) -> WeightedPathResult<Id> {
    let weight_by_id: BTreeMap<Id, u64> = nodes.iter().map(|(id, w)| (id.clone(), *w)).collect();
    let unique_nodes: Vec<Id> = weight_by_id.keys().cloned().collect();
    let topo = topo_order_cycle_safe(&unique_nodes, edges);
    let adj = build_unique_adj(&unique_nodes, &weight_by_id, edges);
    let (dp, prev) = relax_longest_path(&topo.order, &weight_by_id, &adj);
    let end_opt = topo
        .order
        .iter()
        .max_by(|a, b| dp[*a].cmp(&dp[*b]).then_with(|| b.cmp(a)))
        .cloned();
    end_opt.map_or(
        WeightedPathResult {
            node_ids: Vec::new(),
            edges: Vec::new(),
            total_weight: 0,
            cycle_node_ids: topo.cycle_node_ids.clone(),
        },
        |end_id| {
            let total_weight = dp[&end_id];
            let (node_ids, path_edges) = backtrack_path(end_id, &prev, unique_nodes.len());
            WeightedPathResult {
                node_ids,
                edges: path_edges,
                total_weight,
                cycle_node_ids: topo.cycle_node_ids,
            }
        },
    )
}
