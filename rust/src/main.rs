mod config;
mod operators;
mod skeleton;
mod table_engine;

fn main() {
    skeleton::dispatch(std::env::args().skip(1).collect());
}
