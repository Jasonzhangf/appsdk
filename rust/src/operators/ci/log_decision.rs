//! Append-only TSV decision logger (`appsdk ci log-decision`).

use super::policy::format_decision_row;
use chrono::Utc;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

const USAGE: &str =
    "USAGE: appsdk ci log-decision <logfile> <phase> <decision> <why> <evidence> <result>";
const HEADER: &str = "ts\tphase\tdecision\twhy\tevidence\tresult\n";

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    if args.len() == 1 && matches!(args[0].as_str(), "-h" | "--help") {
        println!("{USAGE}");
        return Ok(());
    }
    if args.len() != 6 {
        return Err(USAGE.to_string());
    }
    let logfile = Path::new(&args[0]);
    if let Some(parent) = logfile.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create log directory {}: {e}", parent.display()))?;
        }
    }
    let needs_header = fs::metadata(logfile).map(|m| m.len() == 0).unwrap_or(true);
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(logfile)
        .map_err(|e| format!("failed to open logfile {}: {e}", logfile.display()))?;
    if needs_header {
        file.write_all(HEADER.as_bytes())
            .map_err(|e| format!("failed to write header: {e}"))?;
    }
    let ts = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let row = format_decision_row(&ts, &args[1], &args[2], &args[3], &args[4], &args[5]);
    file.write_all(row.as_bytes())
        .map_err(|e| format!("failed to append decision row: {e}"))?;
    Ok(())
}
