#[path = "dagpipe/backup.rs"]
mod backup;
#[path = "dagpipe/commands.rs"]
mod commands;
#[path = "dagpipe/fs_ops.rs"]
mod fs_ops;
#[path = "dagpipe/install_targets.rs"]
mod install_targets;
#[path = "dagpipe/installer.rs"]
mod installer;
#[path = "dagpipe/policy.rs"]
mod policy;
#[path = "dagpipe/sha256.rs"]
mod sha256;

#[cfg(test)]
#[path = "dagpipe/tests.rs"]
mod tests;

fn main() {
    if let Err(error) = commands::run(std::env::args().skip(1).collect()) {
        eprintln!("dagpipe: {error}");
        std::process::exit(2);
    }
}
