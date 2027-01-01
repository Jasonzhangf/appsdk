use super::extract::{extract_workspace_tables, iter_code_files};
use super::markdown::{
    compute_statuses, git_head_short, list_table_files, parse_frontmatter, render_frontmatter,
    utc_now_iso,
};
use super::policy::SECTION_SCHEMAS;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn run_init(root: &Path, force: bool) -> Result<Value, String> {
    let modules_dir = root.join(".tables").join("modules");
    fs::create_dir_all(&modules_dir).map_err(|e| e.to_string())?;
    let index_path = root.join(".tables").join("INDEX.md");
    let mut created = Vec::new();
    if force || !index_path.exists() {
        let mut meta = BTreeMap::new();
        meta.insert("module".to_string(), "index".to_string());
        meta.insert("mode".to_string(), "manual".to_string());
        meta.insert("updated_at".to_string(), utc_now_iso());
        meta.insert("verified_commit".to_string(), git_head_short(root));
        let body = "# Table-Driven Architecture Index\n\n- Overlay tables live under `.tables/modules/`.\n";
        fs::write(&index_path, render_frontmatter(&meta, &[]) + "\n" + body)
            .map_err(|e| e.to_string())?;
        created.push(".tables/INDEX.md".to_string());
    }
    Ok(json!({"ok": true, "root": root.to_string_lossy(), "created": created}))
}

fn check_status_entries(statuses: &[Value], errors: &mut Vec<Value>, warnings: &mut Vec<Value>) {
    for st in statuses {
        let s = st["status"].as_str().unwrap_or("");
        if s == "BROKEN_PATHS" {
            errors.push(json!({
                "code": "BROKEN_SOURCE_PATH",
                "target": st["file"],
                "detail": format!("missing source_paths: {}", st["missing_paths"]),
            }));
        } else if s == "STALE" || s == "UNSTAMPED" {
            warnings.push(json!({
                "code": "STALE_TABLE",
                "target": st["file"],
                "detail": format!("status={s}"),
            }));
        }
    }
}

fn check_kind_duplicates(kind: &str, cols: &[&str], rows: &[Value], errors: &mut Vec<Value>) {
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for r in rows {
        let parts: Vec<String> = cols
            .iter()
            .map(|c| {
                r.get(*c)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase()
            })
            .collect();
        if parts.iter().all(|p| p.is_empty() || p == "-") {
            continue;
        }
        let key = parts.join(":");
        let loc = r
            .get("Source")
            .and_then(Value::as_str)
            .unwrap_or(kind)
            .to_string();
        if let Some(first) = seen.insert(key.clone(), loc.clone()) {
            errors.push(json!({
                "code": "DUPLICATE_TABLE_KEY",
                "target": format!("{kind}:{key}"),
                "detail": format!("duplicate row at {loc} (first at {first})"),
            }));
        }
    }
}

fn check_duplicate_keys(tables: &BTreeMap<String, Vec<Value>>, errors: &mut Vec<Value>) {
    const KEY_SPECS: &[(&str, &[&str])] = &[
        ("objects", &["Object"]),
        ("transitions", &["Object", "From", "Op", "Guard"]),
        ("protocols", &["Direction", "Protocol", "WireKey"]),
        ("permissions", &["Actor", "Channel", "Target"]),
        ("config", &["Key"]),
    ];
    for (kind, cols) in KEY_SPECS {
        if let Some(rows) = tables.get(*kind) {
            check_kind_duplicates(kind, cols, rows, errors);
        }
    }
}

fn check_suspect_state_writes(root: &Path, files: &[PathBuf], warnings: &mut Vec<Value>) {
    for fp in files {
        let Ok(text) = fs::read_to_string(fp) else {
            continue;
        };
        let rel = fp
            .strip_prefix(root)
            .unwrap_or(fp)
            .to_string_lossy()
            .replace('\\', "/");
        if rel.contains("/tests/") || rel.ends_with("_test.rs") {
            continue;
        }
        for (idx, line) in text.lines().enumerate() {
            if line.contains(".status = ") && !line.trim_start().starts_with("//") {
                warnings.push(json!({
                    "code": "SUSPECT_STATE_WRITE",
                    "target": format!("{rel}:{}", idx + 1),
                    "detail": line.trim(),
                }));
            }
        }
    }
}

pub(crate) fn run_audit(root: &Path, check_code: bool) -> Value {
    let files = iter_code_files(root, None);
    let extracted = extract_workspace_tables(root, &files);
    let statuses = compute_statuses(root);
    let mut errors: Vec<Value> = extracted.parse_errors;
    let mut warnings: Vec<Value> = Vec::new();
    check_status_entries(&statuses, &mut errors, &mut warnings);
    check_duplicate_keys(&extracted.tables, &mut errors);
    if check_code {
        check_suspect_state_writes(root, &files, &mut warnings);
    }
    json!({
        "ok": errors.is_empty(),
        "errors": errors,
        "warnings": warnings,
        "statuses": statuses,
    })
}

fn push_table_mermaid(
    tables: &BTreeMap<String, Vec<Value>>,
    key: &str,
    lines: &mut Vec<String>,
    render_row: fn(&Value) -> Option<String>,
) -> bool {
    let Some(rows) = tables.get(key) else {
        return false;
    };
    let mut emitted = false;
    for row in rows {
        if let Some(line) = render_row(row) {
            lines.push(line);
            emitted = true;
        }
    }
    emitted
}

fn render_relation_edge(r: &Value) -> Option<String> {
    let fr = r["From"].as_str().unwrap_or("");
    let to = r["To"].as_str().unwrap_or("");
    let lbl = r["Relation"].as_str().unwrap_or("rel");
    (!fr.is_empty() && !to.is_empty())
        .then(|| format!("    {} -->|\"{lbl}\"| {}", m_id(fr), m_id(to)))
}

fn render_object_node(o: &Value) -> Option<String> {
    let name = o["Object"].as_str().or(o["name"].as_str()).unwrap_or("");
    (!name.is_empty()).then(|| format!("    {}[\"{name}\"]", m_id(name)))
}

fn render_objects_mermaid(tables: &BTreeMap<String, Vec<Value>>) -> String {
    let mut lines = vec!["```mermaid".to_string(), "flowchart TD".to_string()];
    let emitted = push_table_mermaid(tables, "relations", &mut lines, render_relation_edge)
        | push_table_mermaid(tables, "objects", &mut lines, render_object_node);
    if !emitted {
        lines.push("    EMPTY[\"No objects/relations\"]".to_string());
    }
    lines.push("```".to_string());
    lines.join("\n")
}

fn render_fsm_mermaid(tables: &BTreeMap<String, Vec<Value>>, obj_filter: &str) -> String {
    let mut lines = vec!["```mermaid".to_string(), "stateDiagram-v2".to_string()];
    let mut emitted = false;
    if let Some(trs) = tables.get("transitions") {
        for tr in trs {
            let obj = tr["Object"].as_str().unwrap_or("Entity");
            if !obj_filter.is_empty() && !obj.eq_ignore_ascii_case(obj_filter) {
                continue;
            }
            let (fr, to) = (
                tr["From"].as_str().unwrap_or(""),
                tr["To"].as_str().unwrap_or(""),
            );
            let op = tr["Op"].as_str().unwrap_or("step");
            if !fr.is_empty() && !to.is_empty() {
                lines.push(format!("    {} --> {}: \"{op}\"", m_id(fr), m_id(to)));
                emitted = true;
            }
        }
    }
    if !emitted {
        lines.push("    state \"No transitions\" as EMPTY".to_string());
    }
    lines.push("```".to_string());
    lines.join("\n")
}

fn render_events_mermaid(tables: &BTreeMap<String, Vec<Value>>) -> String {
    let mut lines = vec!["```mermaid".to_string(), "flowchart LR".to_string()];
    if let Some(evs) = tables.get("events") {
        for e in evs {
            let name = e["Event"]
                .as_str()
                .or(e["name"].as_str())
                .unwrap_or("event");
            lines.push(format!("    {}[\"{name}\"]", m_id(name)));
        }
    }
    lines.push("```".to_string());
    lines.join("\n")
}

pub(crate) fn render_dag(
    tables: &BTreeMap<String, Vec<Value>>,
    view: &str,
    obj_filter: &str,
) -> String {
    let mut sections = Vec::new();
    if matches!(view, "objects" | "all") {
        sections.push(render_objects_mermaid(tables));
    }
    if matches!(view, "fsm" | "all") {
        sections.push(render_fsm_mermaid(tables, obj_filter));
    }
    if matches!(view, "events" | "all") {
        sections.push(render_events_mermaid(tables));
    }
    sections.join("\n\n") + "\n"
}

fn m_id(raw: &str) -> String {
    let s: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        "N".to_string()
    } else {
        s
    }
}

pub(crate) fn run_discover(root: &Path, subpaths: Option<&[String]>) -> Value {
    let files = iter_code_files(root, subpaths);
    let mut enums = Vec::new();
    let mut seen = BTreeSet::new();
    for fp in &files {
        let Ok(text) = fs::read_to_string(fp) else {
            continue;
        };
        let rel = fp
            .strip_prefix(root)
            .unwrap_or(fp)
            .to_string_lossy()
            .replace('\\', "/");
        for (idx, line) in text.lines().enumerate() {
            let t = line.trim();
            if let Some(rest) = t
                .strip_prefix("pub enum ")
                .or_else(|| t.strip_prefix("enum "))
            {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !name.is_empty() && seen.insert(format!("{rel}:{name}")) {
                    enums.push(json!({"name": name, "source": format!("{rel}:{}", idx + 1)}));
                }
            }
        }
    }
    json!({"ok": true, "root": root.to_string_lossy(), "enums": enums, "schemas": SECTION_SCHEMAS.len()})
}

pub(crate) fn run_stamp(root: &Path, files: &[String]) -> Result<Value, String> {
    let now = utc_now_iso();
    let commit = {
        let h = git_head_short(root);
        if h.is_empty() {
            "none".to_string()
        } else {
            h
        }
    };
    let targets: Vec<PathBuf> = if files.is_empty() {
        list_table_files(root)
    } else {
        files
            .iter()
            .map(|f| {
                let p = PathBuf::from(f);
                if p.is_absolute() {
                    p
                } else {
                    root.join(p)
                }
            })
            .collect()
    };
    let mut stamped = Vec::new();
    for fp in targets {
        if !fp.is_file() {
            return Err(format!("TABLE_FILE_NOT_FOUND: {}", fp.display()));
        }
        let text = fs::read_to_string(&fp).map_err(|e| e.to_string())?;
        let (mut meta, source_paths, body) = parse_frontmatter(&text);
        let stem = fp.file_stem().and_then(|s| s.to_str()).unwrap_or("module");
        meta.entry("module".to_string())
            .or_insert_with(|| stem.to_string());
        meta.entry("mode".to_string())
            .or_insert_with(|| "manual".to_string());
        meta.insert("updated_at".to_string(), now.clone());
        meta.insert("verified_commit".to_string(), commit.clone());
        let out = render_frontmatter(&meta, &source_paths) + "\n" + body.trim_start_matches('\n');
        fs::write(&fp, out).map_err(|e| e.to_string())?;
        stamped.push(
            fp.strip_prefix(root)
                .unwrap_or(&fp)
                .to_string_lossy()
                .replace('\\', "/"),
        );
    }
    Ok(json!({"ok": true, "updated_at": now, "verified_commit": commit, "stamped": stamped}))
}

pub(crate) fn filter_tables(
    tables: &BTreeMap<String, Vec<Value>>,
    obj: &str,
    module: &str,
    kind: &str,
    op: &str,
) -> BTreeMap<String, Vec<Value>> {
    let mut out = BTreeMap::new();
    for (k, rows) in tables {
        if !kind.is_empty() && !k.eq_ignore_ascii_case(kind) {
            continue;
        }
        let matched: Vec<Value> = rows
            .iter()
            .filter(|r| {
                let s = r.to_string().to_ascii_lowercase();
                (obj.is_empty() || s.contains(&obj.to_ascii_lowercase()))
                    && (module.is_empty() || s.contains(&module.to_ascii_lowercase()))
                    && (op.is_empty() || s.contains(&op.to_ascii_lowercase()))
            })
            .cloned()
            .collect();
        if !matched.is_empty() {
            out.insert(k.clone(), matched);
        }
    }
    out
}
