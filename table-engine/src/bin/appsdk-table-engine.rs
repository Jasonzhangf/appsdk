use appsdk_table_engine::decide_json;
use std::io::{self, Read, Write};
use std::process::ExitCode;

fn run() -> Result<(), &'static str> {
    let mut args = std::env::args_os().skip(1);
    if let Some(arg) = args.next() {
        if arg == "--version" && args.next().is_none() {
            return writeln!(
                io::stdout().lock(),
                "{} v1 ({})",
                env!("CARGO_PKG_NAME"),
                env!("CARGO_PKG_VERSION")
            )
            .map_err(|_| "TABLE_OUTPUT_ERROR");
        }
        return Err("TABLE_INVALID_ARGUMENT");
    }
    let mut request = String::new();
    io::stdin()
        .read_to_string(&mut request)
        .map_err(|_| "TABLE_INPUT_ERROR")?;
    let plan = decide_json(&request)?;
    writeln!(io::stdout().lock(), "{plan}").map_err(|_| "TABLE_OUTPUT_ERROR")
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
