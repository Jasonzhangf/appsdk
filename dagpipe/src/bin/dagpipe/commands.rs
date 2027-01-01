//! CLI command dispatch and graph validation/inspection handlers.

use crate::fs_ops::sdk_target;
use crate::install_targets::install_skill;
use crate::installer::install_from_source;
use crate::policy::{self, CommandId};
use pipeline_runtime::{graph_topology, parse_graph_json, Graph};
use std::{fs, path::Path};

pub fn run(args: Vec<String>) -> Result<(), String> {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some(cmd) = policy::resolve_command(&refs) else {
        println!("{}", policy::HELP_TEXT);
        return Err("invalid command".into());
    };
    match cmd {
        CommandId::Version => {
            println!("dagpipe {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        CommandId::Help => {
            println!("{}", policy::HELP_TEXT);
            Ok(())
        }
        CommandId::ModulesList => {
            println!("{}", policy::MODULES_LIST);
            Ok(())
        }
        CommandId::GraphValidate => cmd_validate(refs[2]),
        CommandId::GraphInspect => cmd_inspect(refs[2]),
        CommandId::InstallSource => install_from_source(Path::new(refs[2])),
        CommandId::SkillInstall => install_skill(policy::PACKAGED_SKILL.as_bytes()),
        CommandId::SdkPath => {
            println!(
                "{}",
                policy::render_cargo_path(&sdk_target()?, cfg!(windows))
            );
            Ok(())
        }
    }
}

fn load_graph(path: &str) -> Result<Graph, String> {
    let contents =
        fs::read_to_string(path).map_err(|error| format!("cannot read graph `{path}`: {error}"))?;
    parse_graph_json(&contents).map_err(|error| error.to_string())
}

fn cmd_validate(path: &str) -> Result<(), String> {
    let graph = load_graph(path)?;
    let topology = graph_topology(&graph).map_err(|error| error.to_string())?;
    println!(
        "valid DAG: {}@{} ({} nodes, {} edges, {} waves)",
        graph.id,
        graph.version,
        graph.nodes.len(),
        graph.edges.len(),
        topology.waves.len()
    );
    println!("operator bindings are syntactically present; project compile() remains the authoritative registry/schema/effect gate");
    Ok(())
}

fn cmd_inspect(path: &str) -> Result<(), String> {
    let graph = load_graph(path)?;
    let topology = graph_topology(&graph).map_err(|error| error.to_string())?;
    println!("Graph {}@{}", graph.id, graph.version);
    println!("Operator bindings:");
    for node in &graph.nodes {
        println!(
            "  {} -> {}@{}",
            node.id, node.operator, node.operator_version
        );
    }
    println!("DAG execution waves:");
    for (index, wave) in topology.waves.iter().enumerate() {
        println!("  {}: {}", index + 1, wave.join(", "));
    }
    println!("Edges:");
    for edge in &graph.edges {
        println!("  {} --{}--> {}", edge.from, edge.arc_id, edge.to);
    }
    println!(
        "Note: inspect checks DAG shape only; compile() resolves registered Operators and contracts."
    );
    Ok(())
}
