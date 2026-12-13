mod config;
mod operators;
mod skeleton;

fn main() {
    skeleton::dispatch(std::env::args().skip(1).collect());
}
