//! Native Rust asset & multicall installer (`appsdk install-assets`).

pub(crate) mod fs_ops;
pub(crate) mod policy;

use crate::config::Args;
use crate::skeleton::fail;
use fs_ops::{install_assets, InstallConfig};
use std::path::PathBuf;

const USAGE: &str = "\
USAGE: appsdk install-assets [options]

Options:
  --source <dir>       AppSDK repo root containing sdk-skill-sources/ and chips/sealed/ (default: .)
  --prefix <dir>       Base install prefix (sets bin/skills/chips defaults under prefix)
  --bin-dir <dir>      Directory for multicall symlinks (default: $HOME/.local/bin)
  --skills-dir <dir>   Directory for installed SDK skills (default: $HOME/.agents/skills)
  --chips-dir <dir>    Parent directory for sealed chips (default: $HOME/.local/share/appsdk/chips)
  --target-bin <path>  Canonical appsdk executable path for symlinks (default: current exe)
  --skip-skills        Skip installing SDK skills
  --skip-chips         Skip installing sealed WASM chips
  --skip-links         Skip creating multicall symlinks
  --json               Emit JSON receipt (default)";

fn parse_install_config(args: &[String]) -> Result<Option<InstallConfig>, String> {
    let (mut source_root, mut prefix) = (PathBuf::from("."), None);
    let (mut bin_dir, mut skills_dir, mut chips_dir, mut target_bin) = (None, None, None, None);
    let (mut skip_skills, mut skip_chips, mut skip_links) = (false, false, false);
    let mut i = 0usize;
    while i < args.len() {
        let take = |idx: &mut usize| -> Result<PathBuf, String> {
            *idx += 1;
            args.get(*idx)
                .map(PathBuf::from)
                .ok_or_else(|| USAGE.to_string())
        };
        match args[i].as_str() {
            "-h" | "--help" => return Ok(None),
            "--source" => source_root = take(&mut i)?,
            "--prefix" => prefix = Some(take(&mut i)?),
            "--bin-dir" => bin_dir = Some(take(&mut i)?),
            "--skills-dir" => skills_dir = Some(take(&mut i)?),
            "--chips-dir" => chips_dir = Some(take(&mut i)?),
            "--target-bin" => target_bin = Some(take(&mut i)?),
            "--skip-skills" => skip_skills = true,
            "--skip-chips" => skip_chips = true,
            "--skip-links" => skip_links = true,
            "--json" => {}
            _ => return Err(USAGE.to_string()),
        }
        i += 1;
    }
    Ok(Some(resolve_install_config(
        source_root,
        prefix,
        bin_dir,
        skills_dir,
        chips_dir,
        target_bin,
        (skip_skills, skip_chips, skip_links),
    )))
}

fn resolve_install_config(
    source_root: PathBuf,
    prefix: Option<PathBuf>,
    bin_dir: Option<PathBuf>,
    skills_dir: Option<PathBuf>,
    chips_dir: Option<PathBuf>,
    target_bin: Option<PathBuf>,
    (skip_skills, skip_chips, skip_links): (bool, bool, bool),
) -> InstallConfig {
    let home = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    let base = prefix.unwrap_or(home);
    let resolved_bin = bin_dir.unwrap_or_else(|| base.join(".local/bin"));
    let resolved_target = target_bin
        .unwrap_or_else(|| std::env::current_exe().unwrap_or_else(|_| resolved_bin.join("appsdk")));
    InstallConfig {
        source_root,
        bin_dir: resolved_bin,
        skills_dir: skills_dir.unwrap_or_else(|| base.join(".agents/skills")),
        chips_dir: chips_dir.unwrap_or_else(|| base.join(".local/share/appsdk/chips")),
        target_binary: resolved_target,
        skip_skills,
        skip_chips,
        skip_links,
    }
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let bound =
        crate::config::ontology::bound_relation("Distribution", "installs", "Install", "forward")
            .map_err(str::to_owned)?;
    let Some(cfg) = parse_install_config(args)? else {
        println!("{USAGE}");
        return Ok(());
    };
    let surfaces =
        usize::from(!cfg.skip_links) + usize::from(!cfg.skip_skills) + usize::from(!cfg.skip_chips);
    bound.check_count(surfaces).map_err(str::to_owned)?;
    let receipt = install_assets(&cfg)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&receipt).unwrap_or_default()
    );
    Ok(())
}

pub(crate) fn install_cli(args: &mut Args) {
    let argv: Vec<String> = args.collect();
    if let Err(err) = run(&argv) {
        fail(err);
    }
}
