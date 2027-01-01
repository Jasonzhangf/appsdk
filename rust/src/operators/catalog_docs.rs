//! Chip and operator documentation lookup for `appsdk catalog`.

use crate::config::Args;
use crate::skeleton::fail;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn default_refs_root(explicit: Option<PathBuf>) -> PathBuf {
    if let Some(dir) = explicit {
        return dir;
    }
    let repo_candidate = PathBuf::from("sdk-skill-sources/appsdk-project-governance/references");
    if repo_candidate.is_dir() {
        return repo_candidate;
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(".agents/skills/appsdk-project-governance/references")
}

fn list_md_stems(dir: &Path) -> BTreeMap<String, PathBuf> {
    let mut map = BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return map;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("md") {
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                map.insert(stem.to_string(), p);
            }
        }
    }
    map
}

fn split_md_sections(text: &str) -> (&str, Vec<(&str, &str)>) {
    let mut parts = text.split("\n## ");
    let intro = parts.next().unwrap_or("");
    let sections = parts
        .map(|b| {
            let trimmed = b.trim();
            let title = trimmed.lines().next().unwrap_or("").trim();
            (title, trimmed)
        })
        .collect();
    (intro.trim(), sections)
}

pub(crate) fn lookup_chip_doc(
    refs_root: &Path,
    graph: Option<&str>,
    chip: Option<&str>,
) -> Result<String, String> {
    let Some(graph_name) = graph else {
        return std::fs::read_to_string(refs_root.join("chips.md"))
            .map(|s| s.trim().to_string())
            .map_err(|e| format!("failed to read chips.md: {e}"));
    };
    let files = list_md_stems(&refs_root.join("chips"));
    let path = files
        .get(graph_name)
        .ok_or_else(|| "unknown graph name; run without arguments to view index".to_string())?;
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("failed to read {graph_name}: {e}"))?;
    let (intro, sections) = split_md_sections(&text);
    let Some(chip_name) = chip else {
        let names: Vec<&str> = sections.iter().map(|(k, _)| *k).collect();
        return Ok(format!("{intro}\n\n{}", names.join(" → ")));
    };
    sections
        .iter()
        .find(|(k, _)| *k == chip_name)
        .map(|(_, body)| format!("# {graph_name}\n\n## {body}"))
        .ok_or_else(|| {
            let avail: Vec<&str> = sections.iter().map(|(k, _)| *k).collect();
            format!("{graph_name} available steps: {}", avail.join(", "))
        })
}

fn search_category_sections(cat: &str, path: &Path, needle: &str, lines: &mut Vec<String>) {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let (_, sections) = split_md_sections(&text);
    for (name, body) in sections {
        let matched = cat.to_lowercase().contains(needle)
            || name.to_lowercase().contains(needle)
            || body.to_lowercase().contains(needle);
        if !matched {
            continue;
        }
        let sig = body
            .lines()
            .skip(1)
            .map(str::trim)
            .find(|l| l.starts_with("pub "))
            .unwrap_or("");
        if sig.is_empty() {
            lines.push(format!("{cat}.{name}"));
        } else {
            lines.push(format!("{cat}.{name} — {sig}"));
        }
        lines.push(format!("  details: appsdk catalog operator {cat} {name}"));
    }
}

fn search_operator_docs(
    files: &BTreeMap<String, PathBuf>,
    category: Option<&str>,
    operator: Option<&str>,
    full: bool,
    kw: &str,
) -> Result<String, String> {
    if full || operator.is_some() {
        return Err("--search cannot be combined with --full or an operator name".into());
    }
    let needle = kw.trim().to_lowercase();
    if needle.is_empty() {
        return Err("--search keyword must not be empty".into());
    }
    let targets: Vec<(&String, &PathBuf)> = match category {
        Some(cat) => {
            let (k, p) = files
                .get_key_value(cat)
                .ok_or_else(|| format!("unknown category: {cat}"))?;
            vec![(k, p)]
        }
        None => files.iter().collect(),
    };
    let mut lines = Vec::new();
    for (cat, path) in targets {
        search_category_sections(cat, path, &needle, &mut lines);
    }
    if lines.is_empty() {
        Ok(format!("no operator matching '{}'", kw.trim()))
    } else {
        Ok(lines.join("\n"))
    }
}

pub(crate) fn lookup_operator_doc(
    refs_root: &Path,
    category: Option<&str>,
    operator: Option<&str>,
    full: bool,
    search: Option<&str>,
) -> Result<String, String> {
    let files = list_md_stems(&refs_root.join("operators"));
    if let Some(kw) = search {
        return search_operator_docs(&files, category, operator, full, kw);
    }
    let Some(cat) = category else {
        if full || operator.is_some() {
            return Err("category is required with --full or operator name".into());
        }
        return std::fs::read_to_string(refs_root.join("operators.md"))
            .map(|s| s.trim().to_string())
            .map_err(|e| format!("failed to read operators.md: {e}"));
    };
    let path = files
        .get(cat)
        .ok_or_else(|| format!("unknown category: {cat}"))?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("failed to read {cat}: {e}"))?;
    if full {
        if operator.is_some() {
            return Err("--full cannot be combined with an operator name".into());
        }
        return Ok(text.trim().to_string());
    }
    let (intro, sections) = split_md_sections(&text);
    let Some(op_name) = operator else {
        let names: Vec<&str> = sections.iter().map(|(k, _)| *k).collect();
        return Ok(format!("{intro}\n\nOperators: {}", names.join(", ")));
    };
    sections
        .iter()
        .find(|(k, _)| *k == op_name)
        .map(|(_, body)| format!("# {cat}\n\n## {body}"))
        .ok_or_else(|| {
            let avail: Vec<&str> = sections.iter().map(|(k, _)| *k).collect();
            format!("{cat} available operators: {}", avail.join(", "))
        })
}

fn parse_doc_args(
    args: &mut Args,
    allow_operator_flags: bool,
) -> (Vec<String>, PathBuf, bool, Option<String>) {
    let mut pos = Vec::new();
    let mut refs = None;
    let mut full = false;
    let mut search = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--refs" => {
                refs = Some(PathBuf::from(
                    args.next().unwrap_or_else(|| fail("missing --refs")),
                ))
            }
            "--full" if allow_operator_flags => full = true,
            "--search" if allow_operator_flags => {
                search = Some(args.next().unwrap_or_else(|| fail("missing --search")))
            }
            v if v.starts_with('-') => fail(format!("unknown flag: {v}")),
            v => pos.push(v.to_string()),
        }
    }
    (pos, default_refs_root(refs), full, search)
}

fn run_doc_cli(args: &mut Args, allow_operator_flags: bool) {
    let (pos, refs_root, full, search) = parse_doc_args(args, allow_operator_flags);
    let (a, b) = (
        pos.first().map(String::as_str),
        pos.get(1).map(String::as_str),
    );
    let result = if allow_operator_flags {
        lookup_operator_doc(&refs_root, a, b, full, search.as_deref())
    } else {
        lookup_chip_doc(&refs_root, a, b)
    };
    println!("{}", result.unwrap_or_else(|e| fail(e)));
}

pub(super) fn chip_doc_cli(args: &mut Args) {
    run_doc_cli(args, false);
}

pub(super) fn operator_doc_cli(args: &mut Args) {
    run_doc_cli(args, true);
}
