use super::*;

pub(super) fn verify_cli(args: &mut std::iter::Peekable<std::vec::IntoIter<String>>) {
    let root = project_root_or_cwd(args);
    if args.next().is_some() {
        fail("USAGE: appsdk verify [project]");
    }
    verify(&root);
}

pub(super) fn is_help(value: &str) -> bool {
    matches!(value, "help" | "--help" | "-h")
}

pub(super) fn print_cli_help(command: Option<&str>) {
    let usage = match command {
        Some("verify") => "Usage: appsdk verify [project]",
        Some("init") => "Usage: appsdk init [workspace] [--project-root <relative-path>]",
        Some("new") => "Usage: appsdk new [project]",
        Some("requirements") => {
            "Usage: appsdk requirements <show|history|verify> [project]\n       appsdk requirements apply [project] --input <json>"
        }
        Some("memory") | Some("project-memory") => {
            "Usage: appsdk memory <entry|query|get|review|promote|index|export|compact|verify> [project]"
        }
        Some("bug") => "Usage: appsdk bug <intake|new|list|show|comment|close|webui> [options]",
        Some("goal") => "Usage: appsdk goal <apply|subscribe|list|status|cancel|edit|update|prompt> [options]",
        Some("task") => "Usage: appsdk task <block|register|relocate|update|wait|deliver|close|status> [options]",
        Some("dagpipe") => "Usage: appsdk dagpipe <graph|run> [options]",
        _ => CLI_USAGE,
    };
    println!("{usage}\n\nNo project-root environment variable is required.");
}

pub(super) fn project_root_or_cwd<I>(args: &mut std::iter::Peekable<I>) -> PathBuf
where
    I: Iterator<Item = String>,
{
    if args.peek().is_some_and(|value| value.starts_with('-')) {
        PathBuf::from(".")
    } else {
        PathBuf::from(args.next().unwrap_or_else(|| ".".into()))
    }
}

pub(super) fn digest_bytes(bytes: &[u8]) -> String {
    crate::primitives::sha256_bytes(bytes)
}
