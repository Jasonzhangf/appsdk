#[path = "global_state_helpers.rs"]
mod global_state_helpers;
#[path = "global_state_impl.rs"]
mod global_state_impl;
#[path = "global_state_impl_part2.rs"]
mod global_state_impl_part2;
#[path = "global_state_models.rs"]
mod global_state_models;

pub(crate) use global_state_helpers::*;
pub use global_state_models::*;

#[cfg(test)]
#[path = "global_state_tests.rs"]
mod tests;
