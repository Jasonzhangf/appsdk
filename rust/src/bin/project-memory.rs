#[path = "../skeleton/command_invocation.rs"]
pub(crate) mod command_invocation;
#[path = "../operators/memory/mod.rs"]
mod memory;
#[path = "../config/ontology.rs"]
pub(crate) mod ontology;
#[path = "../skeleton/platform.rs"]
pub(crate) mod platform;
#[path = "../skeleton/primitives.rs"]
mod primitives;
mod config {
    pub(crate) use super::ontology;
}
mod skeleton {
    pub(crate) use super::primitives;
    pub(crate) use super::{command_invocation, platform};
}

fn main() {
    memory::run(&mut std::env::args().skip(1));
    skeleton::command_invocation::finish(None);
}
