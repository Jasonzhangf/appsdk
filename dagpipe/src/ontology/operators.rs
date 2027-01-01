// @chip:circuit-pure
//! Zero-IO, domain-agnostic L0 base operator library (18 categories, 192 operators).
//!
//! Provides combinational logic gates (`logic`), multiplexers (`mux`),
//! comparators (`cmp`), arithmetic / register primitives (`arith`), PLA
//! truth-table lookup (`lut`) backed by the single shared `appsdk-table-engine`,
//! boolean fact-vector lookup (`flag_lut`), batch lane/collection folds (`fold`),
//! timing/quota/circuit-breaker primitives (`timer`), ring dedup/hysteresis
//! (`ring_dedup`), integer geometry (`geometry`), boundary framing/text gates
//! (`parse_gate`), FSM projection/reduction (`fsm`), contiguous half-open ranges
//! (`range`), canonical identity keys (`identity`), pixel/tier budgets (`budget`),
//! cycle-safe DAG ordering / weighted critical paths (`graph`), linear sealed
//! states/IDs/capability tokens (`sealed`), and SemVer/capability compatibility
//! negotiation (`compat`).
//!
//! Most operators are zero-heap; only explicit `Vec`/`String`-returning
//! operators (`fold::{rank_indices_by, topk_indices_by, coalesce_by_key,
//! prioritize_and_take}`, `parse_gate::truncate_chars`, `fsm::enabled_ops`,
//! `identity::canonical_key`, and `sealed::SealedId::parse`) allocate.
//!
//! Every policy circuit across AppSDK consumers should compose these base
//! operators with `@table:decisions` / `@table:transitions` tables rather than
//! authoring ad-hoc branching logic.

pub use super::compat_ops as compat;
pub use super::sealed_ops as sealed;

#[path = "ops/arith.rs"]
pub mod arith;
#[path = "ops/budget.rs"]
pub mod budget;
#[path = "ops/catalog.rs"]
mod catalog;
#[path = "ops/cmp.rs"]
pub mod cmp;
#[path = "ops/flag_lut.rs"]
pub mod flag_lut;
#[path = "ops/fold_core.rs"]
mod fold_core;
#[path = "ops/fold_ext.rs"]
mod fold_ext;
#[path = "ops/fsm.rs"]
pub mod fsm;
#[path = "ops/geometry.rs"]
pub mod geometry;
#[path = "ops/graph.rs"]
pub mod graph;
#[path = "ops/identity.rs"]
pub mod identity;
#[path = "ops/logic.rs"]
pub mod logic;
#[path = "ops/lut.rs"]
pub mod lut;
#[path = "ops/mux.rs"]
pub mod mux;
#[path = "ops/parse_gate.rs"]
mod parse_gate_core;
#[path = "ops/parse_net.rs"]
mod parse_net;
#[path = "ops/range.rs"]
pub mod range;
#[path = "ops/ring_dedup.rs"]
pub mod ring_dedup;
#[path = "ops/timer.rs"]
pub mod timer;

pub use catalog::{BaseOperatorSpec, BASE_OPERATORS};

/// Table-configured batch lane reductions, pagination, and keyed snapshot diffs.
pub mod fold {
    pub use super::fold_core::*;
    pub use super::fold_ext::*;
}

/// Zero-copy boundary framing gates, network/duration/path/SemVer parsers, and template rendering.
pub mod parse_gate {
    pub use super::parse_gate_core::*;
    pub use super::parse_net::*;
}
