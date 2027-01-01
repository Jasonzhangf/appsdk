mod config;
mod operators;
mod skeleton;

fn main() {
    let argv = skeleton::resolve_multicall_argv(std::env::args().collect());
    skeleton::dispatch(argv);
}
