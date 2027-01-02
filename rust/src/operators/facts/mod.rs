//! Shared source-fact data contract and extractors produced by AST/scanner layers
//! and consumed by governance gates (`verify`, `reuse`, `bloat`, `catalog`, netlist).

pub mod comments;
pub mod lexical;
mod lexical_ts;
pub mod mask;
pub mod model;
pub(crate) mod placeholder_policy;
pub(crate) mod placeholder_scan;
pub mod policy;
pub mod rust_ast;
mod rust_exprs;
mod rust_tokens;
pub mod scan;
#[cfg(test)]
mod tests;
pub mod tokenize;
mod tokenize_norm;
