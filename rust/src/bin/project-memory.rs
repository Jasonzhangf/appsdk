#[path = "../operators/memory/mod.rs"]
mod memory;
#[path = "../skeleton/primitives.rs"]
mod primitives;
mod skeleton {
    pub(crate) use super::primitives;
}

fn main() {
    memory::run(&mut std::env::args().skip(1));
}
