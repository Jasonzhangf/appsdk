use super::bloat_policy::{
    evaluate_bloat, verdict_to_result, DEFAULT_CIRCUIT_PURE_MAX_LOC,
    DEFAULT_FORBIDDEN_FILE_PATTERNS, DEFAULT_MAX_SHELL_RATIO, DEFAULT_MAX_TEST_TO_PROD_RATIO,
    DEFAULT_SHELL_MAX_LOC, DEFAULT_TABLE_MAX_LOC, DEFAULT_TABLE_ROW_BLOCK, DEFAULT_TABLE_ROW_WARN,
    DEFAULT_TEST_OR_SCRIPT_MAX_LOC,
};
use super::reuse_io::{BASELINE_REL_PATH, WAIVERS_REL_PATH};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

pub(crate) const DEFAULT_SHELL_MANIFEST_PATH: &str = ".appsdk/shell-manifest.json";
const CHECKS_TOML_REL_PATH: &str = ".nncode/checks.toml";
const ALLOWED_EFFECTS: &[&str] = &["fs", "net", "process", "env", "sync"];
const SKIP_DIRS: &[&str] = &[
    "target",
    "node_modules",
    ".git",
    "dist",
    "build-control",
    ".appsdk-control",
    "build-contracts",
    "vendor",
    ".cargo",
    ".cache",
    "__pycache__",
    ".venv",
    "out",
    "coverage",
];
const SKIP_FILES: &[&str] = &["Cargo.lock", "package-lock.json", "pnpm-lock.yaml"];
const CODE_EXTS: &[&str] = &["rs", "ts", "tsx", "js", "mjs"];
const SCRIPT_EXTS: &[&str] = &["sh", "py"];
const TOOL_DIR_NAMES: &[&str] = &["tools", "xtask"];

const EFFECT_RULES: &[(&str, &str, &str, &str, &[&str])] = &[
    (
        "no-raw-fs-io-outside-shell-manifest",
        "fs",
        "Restrict raw filesystem I/O to files declared in .appsdk/shell-manifest.json",
        "Move filesystem I/O into a file declared in .appsdk/shell-manifest.json or update the manifest.",
        &[
            "std::fs::$FN($$$ARGS)",
            "fs::write($$$ARGS)",
            "fs::read($$$ARGS)",
            "tokio::fs::$FN($$$ARGS)",
        ],
    ),
    (
        "no-raw-http-client-outside-shell-manifest",
        "net",
        "Restrict raw HTTP/network clients to files declared in .appsdk/shell-manifest.json",
        "Move HTTP/network client calls into a file declared in .appsdk/shell-manifest.json or update the manifest.",
        &["reqwest::$FN($$$ARGS)", "Client::$FN($$$ARGS)"],
    ),
    (
        "no-subprocess-outside-shell-manifest",
        "process",
        "Restrict subprocess spawning to files declared in .appsdk/shell-manifest.json",
        "Move Command::new calls into a file declared in .appsdk/shell-manifest.json or update the manifest.",
        &["Command::new($$$ARGS)"],
    ),
    (
        "no-process-env-mutation-outside-shell-manifest",
        "env",
        "Restrict process env mutations to files declared in .appsdk/shell-manifest.json",
        "Move env mutation calls into a file declared in .appsdk/shell-manifest.json or update the manifest.",
        &[
            "std::env::set_var($$$ARGS)",
            "std::env::remove_var($$$ARGS)",
            "set_var($$$ARGS)",
            "remove_var($$$ARGS)",
        ],
    ),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct BloatFinding {
    pub code: String,
    pub location: String,
    pub detail: String,
}

#[derive(Clone, Debug)]
pub(crate) struct BloatReport {
    pub status: &'static str,
    pub findings_count: usize,
    pub warnings_count: usize,
    pub metrics: Value,
    pub findings: Vec<BloatFinding>,
    pub warnings: Vec<BloatFinding>,
}

impl BloatReport {
    fn not_configured() -> Self {
        Self {
            status: "not_configured",
            findings_count: 0,
            warnings_count: 0,
            metrics: json!({}),
            findings: Vec::new(),
            warnings: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
struct ShellEntry {
    path: String,
    max_loc: usize,
    allowed_effects: BTreeSet<String>,
}

#[derive(Clone, Debug)]
struct BloatConfig {
    zero_debt: bool,
    shell_manifest_rel: String,
    shell_manifest_explicit: bool,
    file_limit_circuit_pure: usize,
    file_limit_table: usize,
    file_limit_shell: usize,
    file_limit_test_or_script: usize,
    max_prod_loc: Option<usize>,
    crate_prod_loc: BTreeMap<String, usize>,
    max_shell_ratio: Option<f64>,
    max_test_to_prod_ratio: Option<f64>,
    max_workspace_crates: Option<usize>,
    max_direct_dependencies: Option<usize>,
    forbidden_file_patterns: Vec<String>,
    forbidden_crates_or_paths: Vec<String>,
    forbidden_deps: Vec<String>,
    table_row_warn: usize,
    table_row_block: usize,
    legacy_baseline_prod_loc: Option<usize>,
    legacy_max_net_prod_loc: Option<isize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileKind {
    Shell,
    Table,
    CircuitPure,
    TestOrScript,
}

#[derive(Clone, Debug)]
struct WorkspaceMember {
    rel_path: String,
    dir_name: String,
    package_name: Option<String>,
    is_tool: bool,
}

#[derive(Default)]
struct CheckFlags {
    zero_debt_baseline_or_waiver: bool,
    file_limit_exceeded: bool,
    budget_cap_exceeded: bool,
    shell_ratio_exceeded: bool,
    test_ratio_exceeded: bool,
    crate_or_dep_cap_exceeded: bool,
    forbidden_filename_pattern: bool,
    non_goal_hit: bool,
    shell_checks_scope_escape: bool,
    table_row_block_exceeded: bool,
    table_row_warn_exceeded: bool,
    legacy_ratchet_exceeded: bool,
}

impl CheckFlags {
    fn as_array(&self) -> [bool; 12] {
        [
            self.zero_debt_baseline_or_waiver,
            self.file_limit_exceeded,
            self.budget_cap_exceeded,
            self.shell_ratio_exceeded,
            self.test_ratio_exceeded,
            self.crate_or_dep_cap_exceeded,
            self.forbidden_filename_pattern,
            self.non_goal_hit,
            self.shell_checks_scope_escape,
            self.table_row_block_exceeded,
            self.table_row_warn_exceeded,
            self.legacy_ratchet_exceeded,
        ]
    }
}

fn normalize_rel_path(raw: &str) -> Result<String, String> {
    let replaced = raw.trim().replace('\\', "/");
    let stripped = replaced.strip_prefix("./").unwrap_or(&replaced);
    let cleaned = stripped.trim_end_matches('/');
    if cleaned.is_empty() {
        return Err("BLOAT_CONFIG_INVALID: empty relative path".into());
    }
    let p = Path::new(cleaned);
    if p.is_absolute()
        || p.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(format!("BLOAT_CONFIG_INVALID: unsafe path '{raw}'"));
    }
    Ok(cleaned.to_string())
}

fn read_opt_num<T>(
    obj: &serde_json::Map<String, Value>,
    key: &str,
    expected: &str,
    parse: impl FnOnce(&serde_json::Number) -> Option<T>,
) -> Result<Option<T>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => parse(n)
            .map(Some)
            .ok_or_else(|| format!("BLOAT_CONFIG_INVALID: '{key}' must be {expected}")),
        Some(_) => Err(format!("BLOAT_CONFIG_INVALID: '{key}' must be {expected}")),
    }
}

fn read_opt_usize(obj: &serde_json::Map<String, Value>, key: &str) -> Result<Option<usize>, String> {
    read_opt_num(obj, key, "a non-negative integer", |n| {
        n.as_u64().and_then(|v| usize::try_from(v).ok())
    })
}

fn read_opt_isize(obj: &serde_json::Map<String, Value>, key: &str) -> Result<Option<isize>, String> {
    read_opt_num(obj, key, "an integer", |n| {
        n.as_i64().and_then(|v| isize::try_from(v).ok())
    })
}

fn read_opt_f64(obj: &serde_json::Map<String, Value>, key: &str) -> Result<Option<f64>, String> {
    read_opt_num(obj, key, "a finite non-negative number", |n| {
        n.as_f64().filter(|v| v.is_finite() && *v >= 0.0)
    })
}

fn read_string_list(obj: &serde_json::Map<String, Value>, key: &str) -> Result<Option<Vec<String>>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        format!("BLOAT_CONFIG_INVALID: '{key}' entries must be non-empty strings")
                    })?;
                out.push(s.to_string());
            }
            Ok(Some(out))
        }
        Some(_) => Err(format!("BLOAT_CONFIG_INVALID: '{key}' must be an array of strings")),
    }
}

fn parse_bloat_config(config: &Value) -> Result<Option<BloatConfig>, String> {
    let raw_zero = config.get("zero_debt");
    let raw_budget = config.get("bloat_budget");
    if raw_zero.is_none() && raw_budget.is_none() {
        return Ok(None);
    }

    let zero_debt = match raw_zero {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("BLOAT_CONFIG_INVALID: zero_debt must be a boolean".into()),
    };
    if raw_zero.is_some_and(Value::is_null)
        && raw_budget.is_none_or(Value::is_null)
    {
        return Ok(None);
    }

    let empty_map = serde_json::Map::new();
    let budget = match raw_budget {
        None | Some(Value::Null) => &empty_map,
        Some(Value::Object(m)) => m,
        Some(_) => return Err("BLOAT_CONFIG_INVALID: bloat_budget must be an object".into()),
    };

    let (shell_manifest_rel, shell_manifest_explicit) = match budget.get("shell_manifest") {
        None | Some(Value::Null) => (DEFAULT_SHELL_MANIFEST_PATH.to_string(), false),
        Some(Value::String(s)) => (normalize_rel_path(s)?, true),
        Some(_) => {
            return Err("BLOAT_CONFIG_INVALID: bloat_budget.shell_manifest must be a string".into())
        }
    };

    let mut cfg = BloatConfig {
        zero_debt,
        shell_manifest_rel,
        shell_manifest_explicit,
        file_limit_circuit_pure: DEFAULT_CIRCUIT_PURE_MAX_LOC,
        file_limit_table: DEFAULT_TABLE_MAX_LOC,
        file_limit_shell: DEFAULT_SHELL_MAX_LOC,
        file_limit_test_or_script: DEFAULT_TEST_OR_SCRIPT_MAX_LOC,
        max_prod_loc: read_opt_usize(budget, "max_prod_loc")?,
        crate_prod_loc: BTreeMap::new(),
        max_shell_ratio: read_opt_f64(budget, "max_shell_ratio")?.or_else(|| {
            if zero_debt {
                Some(DEFAULT_MAX_SHELL_RATIO)
            } else {
                None
            }
        }),
        max_test_to_prod_ratio: read_opt_f64(budget, "max_test_to_prod_ratio")?.or_else(|| {
            if zero_debt {
                Some(DEFAULT_MAX_TEST_TO_PROD_RATIO)
            } else {
                None
            }
        }),
        max_workspace_crates: read_opt_usize(budget, "max_workspace_crates")?,
        max_direct_dependencies: read_opt_usize(budget, "max_direct_dependencies")?,
        forbidden_file_patterns: read_string_list(budget, "forbidden_file_patterns")?.unwrap_or_else(
            || {
                if zero_debt {
                    DEFAULT_FORBIDDEN_FILE_PATTERNS
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect()
                } else {
                    Vec::new()
                }
            },
        ),
        forbidden_crates_or_paths: Vec::new(),
        forbidden_deps: Vec::new(),
        table_row_warn: DEFAULT_TABLE_ROW_WARN,
        table_row_block: DEFAULT_TABLE_ROW_BLOCK,
        legacy_baseline_prod_loc: read_opt_usize(budget, "baseline_prod_loc")?,
        legacy_max_net_prod_loc: read_opt_isize(budget, "max_net_prod_loc")?,
    };

    if let Some(limits) = budget.get("file_limits") {
        let map = limits.as_object().ok_or_else(|| {
            "BLOAT_CONFIG_INVALID: bloat_budget.file_limits must be an object".to_string()
        })?;
        if let Some(v) = read_opt_usize(map, "circuit_pure")? {
            cfg.file_limit_circuit_pure = v;
        }
        if let Some(v) = read_opt_usize(map, "table")? {
            cfg.file_limit_table = v;
        }
        if let Some(v) = read_opt_usize(map, "shell")? {
            cfg.file_limit_shell = v;
        }
        if let Some(v) = read_opt_usize(map, "test_or_script")? {
            cfg.file_limit_test_or_script = v;
        }
    }

    if let Some(crates) = budget.get("crate_prod_loc") {
        let map = crates.as_object().ok_or_else(|| {
            "BLOAT_CONFIG_INVALID: bloat_budget.crate_prod_loc must be an object".to_string()
        })?;
        for (k, v) in map {
            let limit = v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| {
                format!("BLOAT_CONFIG_INVALID: bloat_budget.crate_prod_loc.{k} must be a non-negative integer")
            })?;
            cfg.crate_prod_loc.insert(normalize_rel_path(k)?, limit);
        }
    }

    if let Some(non_goals) = budget.get("non_goals") {
        let map = non_goals.as_object().ok_or_else(|| {
            "BLOAT_CONFIG_INVALID: bloat_budget.non_goals must be an object".to_string()
        })?;
        cfg.forbidden_crates_or_paths =
            read_string_list(map, "forbidden_crates_or_paths")?.unwrap_or_default();
        cfg.forbidden_deps = read_string_list(map, "forbidden_deps")?.unwrap_or_default();
    }

    if let Some(row_limits) = budget.get("table_row_limits") {
        let map = row_limits.as_object().ok_or_else(|| {
            "BLOAT_CONFIG_INVALID: bloat_budget.table_row_limits must be an object".to_string()
        })?;
        if let Some(v) = read_opt_usize(map, "warn")? {
            cfg.table_row_warn = v;
        }
        if let Some(v) = read_opt_usize(map, "block")? {
            cfg.table_row_block = v;
        }
    }

    if cfg.table_row_warn > cfg.table_row_block {
        return Err(
            "BLOAT_CONFIG_INVALID: bloat_budget.table_row_limits.warn must be <= block".into(),
        );
    }

    Ok(Some(cfg))
}

fn load_shell_manifest(
    root: &Path,
    rel_path: &str,
    required: bool,
) -> Result<Vec<ShellEntry>, String> {
    let full = root.join(rel_path);
    if !full.exists() {
        if required {
            return Err(format!("SHELL_MANIFEST_MISSING: {}", full.display()));
        }
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(&full)
        .map_err(|e| format!("SHELL_MANIFEST_READ_FAILED: {}: {e}", full.display()))?;
    let val: Value = serde_json::from_str(&raw)
        .map_err(|e| format!("SHELL_MANIFEST_PARSE_FAILED: {}: {e}", full.display()))?;
    let files = val
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("SHELL_MANIFEST_INVALID: {}: missing 'files' array", full.display()))?;

    let mut out = Vec::with_capacity(files.len());
    let mut seen = BTreeSet::new();
    for (idx, item) in files.iter().enumerate() {
        let obj = item.as_object().ok_or_else(|| {
            format!("SHELL_MANIFEST_INVALID: files[{idx}] must be an object")
        })?;
        let path_raw = obj
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("SHELL_MANIFEST_INVALID: files[{idx}].path must be a string"))?;
        let norm = normalize_rel_path(path_raw)?;
        if !seen.insert(norm.clone()) {
            return Err(format!("SHELL_MANIFEST_INVALID: duplicate path '{norm}'"));
        }
        let max_loc = obj
            .get("max_loc")
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
            .filter(|v| *v > 0)
            .ok_or_else(|| {
                format!("SHELL_MANIFEST_INVALID: files[{idx}].max_loc must be a positive integer")
            })?;
        let effects_arr = obj
            .get("allowed_effects")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                format!("SHELL_MANIFEST_INVALID: files[{idx}].allowed_effects must be an array")
            })?;
        let mut allowed_effects = BTreeSet::new();
        for eff_val in effects_arr {
            let eff = eff_val.as_str().map(str::trim).ok_or_else(|| {
                format!("SHELL_MANIFEST_INVALID: files[{idx}].allowed_effects items must be strings")
            })?;
            if !ALLOWED_EFFECTS.contains(&eff) {
                return Err(format!(
                    "SHELL_MANIFEST_INVALID: files[{idx}] unknown effect '{eff}' (allowed: {})",
                    ALLOWED_EFFECTS.join("|")
                ));
            }
            allowed_effects.insert(eff.to_string());
        }
        let reason_ok = obj
            .get("reason")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        if !reason_ok {
            return Err(format!(
                "SHELL_MANIFEST_INVALID: files[{idx}].reason must be a non-empty string"
            ));
        }
        let disk_path = root.join(&norm);
        if !disk_path.is_file() {
            return Err(format!(
                "SHELL_MANIFEST_ENTRY_MISSING: listed path does not exist: {norm}"
            ));
        }
        out.push(ShellEntry {
            path: norm,
            max_loc,
            allowed_effects,
        });
    }
    Ok(out)
}

fn strip_toml_comment(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut in_double = false;
    let mut in_single = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_double {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_double = false;
            }
        } else if in_single {
            if b == b'\'' {
                in_single = false;
            }
        } else if b == b'"' {
            in_double = true;
        } else if b == b'\'' {
            in_single = true;
        } else if b == b'#' {
            return line[..i].to_string();
        }
        i += 1;
    }
    line.to_string()
}

fn parse_toml_string_token(raw: &str) -> Option<(String, usize)> {
    let bytes = raw.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let quote = bytes[0];
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let mut out = String::new();
    let mut i = 1;
    while i < bytes.len() {
        let b = bytes[i];
        if quote == b'"' && b == b'\\' && i + 1 < bytes.len() {
            let esc = bytes[i + 1];
            match esc {
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'\\' => out.push('\\'),
                b'"' => out.push('"'),
                _ => {
                    out.push('\\');
                    out.push(esc as char);
                }
            }
            i += 2;
            continue;
        }
        if b == quote {
            return Some((out, i + 1));
        }
        let ch = raw[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }
    None
}

fn parse_toml_string_array(raw: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut rest = raw.trim();
    if let Some(after) = rest.strip_prefix('[') {
        rest = after;
    }
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        if rest.is_empty() || rest.starts_with(']') {
            break;
        }
        if let Some((val, used)) = parse_toml_string_token(rest) {
            items.push(val);
            rest = &rest[used..];
        } else if let Some(next_comma) = rest.find([',', ']']) {
            rest = &rest[next_comma..];
            if rest.starts_with(']') {
                break;
            }
        } else {
            break;
        }
    }
    items
}

fn collect_toml_assignments(text: &str) -> Vec<(String, String, String)> {
    // Returns (section_header, key, value_raw_including_multiline_array).
    let mut entries = Vec::new();
    let mut section = String::new();
    let lines: Vec<String> = text.lines().map(strip_toml_comment).collect();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed.to_string();
            i += 1;
            continue;
        }
        if let Some((k, v_start)) = trimmed.split_once('=') {
            let key = k.trim().to_string();
            let mut val = v_start.trim().to_string();
            if val.starts_with('[') && !val.contains(']') {
                let mut buf = val;
                while i + 1 < lines.len() {
                    i += 1;
                    let part = lines[i].trim();
                    buf.push(' ');
                    buf.push_str(part);
                    if part.contains(']') {
                        break;
                    }
                }
                val = buf;
            }
            entries.push((section.clone(), key, val));
        }
        i += 1;
    }
    entries
}

fn parse_cargo_package_name(cargo_toml: &Path) -> Option<String> {
    let text = fs::read_to_string(cargo_toml).ok()?;
    for (sec, key, val) in collect_toml_assignments(&text) {
        if sec == "[package]" && key == "name" {
            if let Some((name, _)) = parse_toml_string_token(&val) {
                return Some(name);
            }
        }
    }
    None
}

fn is_tool_member(rel_path: &str, pkg_name: Option<&str>) -> bool {
    let first = rel_path.split('/').next().unwrap_or("");
    if TOOL_DIR_NAMES.contains(&first) {
        return true;
    }
    let dir_name = rel_path.rsplit('/').next().unwrap_or(rel_path);
    let check_name = |name: &str| {
        let lower = name.to_ascii_lowercase();
        lower == "xtask" || lower.ends_with("-tool") || lower.ends_with("-tools")
    };
    check_name(dir_name) || pkg_name.is_some_and(check_name)
}

fn parse_workspace_members(root: &Path) -> Vec<WorkspaceMember> {
    let cargo_path = root.join("Cargo.toml");
    let Ok(text) = fs::read_to_string(&cargo_path) else {
        return Vec::new();
    };
    let mut patterns = Vec::new();
    let mut excludes = Vec::new();
    for (sec, key, val) in collect_toml_assignments(&text) {
        if sec == "[workspace]" && key == "members" {
            patterns.extend(parse_toml_string_array(&val));
        } else if sec == "[workspace]" && key == "exclude" {
            excludes.extend(parse_toml_string_array(&val));
        }
    }
    let mut rels = BTreeSet::new();
    for pat in patterns {
        let norm = pat.trim().replace('\\', "/");
        let norm = norm.strip_prefix("./").unwrap_or(&norm).trim_end_matches('/');
        if let Some(prefix) = norm.strip_suffix("/*") {
            let parent = root.join(prefix);
            if let Ok(entries) = fs::read_dir(&parent) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_dir() && p.join("Cargo.toml").is_file() {
                        if let Ok(rel) = p.strip_prefix(root) {
                            rels.insert(rel.to_string_lossy().replace('\\', "/"));
                        }
                    }
                }
            }
        } else if !norm.is_empty() {
            rels.insert(norm.to_string());
        }
    }
    let exclude_set: BTreeSet<String> = excludes
        .into_iter()
        .map(|e| e.trim().replace('\\', "/").trim_end_matches('/').to_string())
        .collect();
    rels.into_iter()
        .filter(|r| !exclude_set.contains(r))
        .map(|rel_path| {
            let dir_name = rel_path.rsplit('/').next().unwrap_or(&rel_path).to_string();
            let package_name = parse_cargo_package_name(&root.join(&rel_path).join("Cargo.toml"));
            let is_tool = is_tool_member(&rel_path, package_name.as_deref());
            WorkspaceMember {
                rel_path,
                dir_name,
                package_name,
                is_tool,
            }
        })
        .collect()
}

fn parse_dep_name(raw_key: &str) -> String {
    let trimmed = raw_key.trim();
    if let Some((quoted, _)) = parse_toml_string_token(trimmed) {
        return quoted;
    }
    trimmed.split('.').next().unwrap_or(trimmed).trim().to_string()
}

fn collect_direct_deps(root: &Path) -> (usize, BTreeSet<String>) {
    let mut direct_cargo = BTreeSet::new();
    let mut all_deps = BTreeSet::new();
    let cargo_path = root.join("Cargo.toml");
    if let Ok(text) = fs::read_to_string(&cargo_path) {
        for (sec, key, _) in collect_toml_assignments(&text) {
            let name = parse_dep_name(&key);
            if name.is_empty() {
                continue;
            }
            if sec == "[workspace.dependencies]" || sec == "[dependencies]" {
                direct_cargo.insert(name.clone());
                all_deps.insert(name);
            } else if sec == "[dev-dependencies]" || sec == "[build-dependencies]" {
                all_deps.insert(name);
            }
        }
    }

    let mut direct_npm = BTreeSet::new();
    let pkg_path = root.join("package.json");
    if let Ok(text) = fs::read_to_string(&pkg_path) {
        if let Ok(val) = serde_json::from_str::<Value>(&text) {
            if let Some(deps) = val.get("dependencies").and_then(Value::as_object) {
                for k in deps.keys() {
                    direct_npm.insert(k.clone());
                    all_deps.insert(k.clone());
                }
            }
            if let Some(deps) = val.get("devDependencies").and_then(Value::as_object) {
                for k in deps.keys() {
                    all_deps.insert(k.clone());
                }
            }
        }
    }

    (direct_cargo.len() + direct_npm.len(), all_deps)
}

fn collect_workspace_member_deps(root: &Path, members: &[WorkspaceMember], all_deps: &mut BTreeSet<String>) {
    for member in members {
        let cargo_path = root.join(&member.rel_path).join("Cargo.toml");
        if let Ok(text) = fs::read_to_string(&cargo_path) {
            for (sec, key, _) in collect_toml_assignments(&text) {
                if sec == "[dependencies]"
                    || sec == "[dev-dependencies]"
                    || sec == "[build-dependencies]"
                {
                    let name = parse_dep_name(&key);
                    if !name.is_empty() {
                        all_deps.insert(name);
                    }
                }
            }
        }
    }
}

fn is_verify_skill_script(rel: &str) -> bool {
    if let Some(rest) = rel.strip_prefix(".agents/skills/") {
        let mut parts = rest.splitn(3, '/');
        if let (Some(skill), Some("scripts"), Some(_)) = (parts.next(), parts.next(), parts.next()) {
            return skill.starts_with("verify-");
        }
    }
    false
}

fn is_script_path(rel: &str) -> bool {
    rel.starts_with("scripts/") || rel.contains("/scripts/") || is_verify_skill_script(rel)
}

const TEST_FILE_SUFFIXES: &[&str] = &[
    "_test.rs",
    "_tests.rs",
    ".test.ts",
    ".test.tsx",
    ".test.js",
    ".test.mjs",
    ".spec.ts",
    ".spec.tsx",
    ".spec.js",
    ".spec.mjs",
];

fn is_test_or_script_path(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    lower.starts_with("tests/")
        || lower.contains("/tests/")
        || TEST_FILE_SUFFIXES.iter().any(|s| name.ends_with(s))
        || is_script_path(&lower)
}

fn should_scan_file(rel: &str, name: &str) -> bool {
    if SKIP_FILES.contains(&name) {
        return false;
    }
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    CODE_EXTS.contains(&ext.as_str())
        || (SCRIPT_EXTS.contains(&ext.as_str()) && is_script_path(rel))
}

fn walk_bloat_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if meta.is_dir() {
            if SKIP_DIRS.contains(&name) {
                continue;
            }
            walk_bloat_files(root, &path, out);
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if should_scan_file(&rel, name) {
                out.push(path);
            }
        }
    }
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    fn rec(p: &[char], t: &[char], pi: usize, ti: usize) -> bool {
        if pi == p.len() {
            return ti == t.len();
        }
        match p[pi] {
            '*' => {
                rec(p, t, pi + 1, ti) || (ti < t.len() && rec(p, t, pi, ti + 1))
            }
            '?' => ti < t.len() && rec(p, t, pi + 1, ti + 1),
            '[' => {
                if ti >= t.len() {
                    return false;
                }
                let mut j = pi + 1;
                let mut matched = false;
                while j < p.len() && p[j] != ']' {
                    if j + 2 < p.len() && p[j + 1] == '-' && p[j + 2] != ']' {
                        if t[ti] >= p[j] && t[ti] <= p[j + 2] {
                            matched = true;
                        }
                        j += 3;
                    } else {
                        if t[ti] == p[j] {
                            matched = true;
                        }
                        j += 1;
                    }
                }
                j < p.len() && matched && rec(p, t, j + 1, ti + 1)
            }
            ch => ti < t.len() && t[ti] == ch && rec(p, t, pi + 1, ti + 1),
        }
    }
    rec(&p, &t, 0, 0)
}

fn name_matches_non_goal(needle: &str, candidate: &str) -> bool {
    let n = needle.to_ascii_lowercase();
    let c = candidate.to_ascii_lowercase();
    if c == n {
        return true;
    }
    let stem = c.split('.').next().unwrap_or(&c);
    if stem == n {
        return true;
    }
    stem.split(['-', '_']).any(|tok| tok == n)
}

fn path_matches_non_goal(term: &str, rel_path: &str) -> bool {
    let norm = term.trim().replace('\\', "/").to_ascii_lowercase();
    let norm = norm.strip_prefix("./").unwrap_or(&norm).trim_end_matches('/');
    let rel_lower = rel_path.to_ascii_lowercase();
    if norm.contains('/') {
        rel_lower == norm
            || rel_lower.starts_with(&format!("{norm}/"))
            || rel_lower.ends_with(&format!("/{norm}"))
            || rel_lower.contains(&format!("/{norm}/"))
    } else {
        rel_lower
            .split('/')
            .any(|seg| name_matches_non_goal(norm, seg))
    }
}

fn count_table_rows_in_array(bytes: &[u8], open_bracket: usize, is_rust: bool) -> usize {
    let n = bytes.len();
    let mut i = open_bracket + 1;
    let mut depth_bracket = 1usize;
    let mut depth_brace = 0usize;
    let mut depth_paren = 0usize;
    let mut count = 0usize;
    let mut has_token = false;

    while i < n && depth_bracket > 0 {
        let b = bytes[i];
        // Line comment
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            i += 2;
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < n && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(n);
            continue;
        }
        // Rust raw string
        if is_rust
            && b == b'r'
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
            && i + 1 < n
            && (bytes[i + 1] == b'"' || bytes[i + 1] == b'#')
        {
            let mut j = i + 1;
            let mut hashes = 0usize;
            while j < n && bytes[j] == b'#' {
                hashes += 1;
                j += 1;
            }
            if j < n && bytes[j] == b'"' {
                if depth_bracket == 1 && depth_brace == 0 && depth_paren == 0 {
                    has_token = true;
                }
                j += 1;
                while j < n {
                    if bytes[j] == b'"' && (0..hashes).all(|k| bytes.get(j + 1 + k) == Some(&b'#'))
                    {
                        j += 1 + hashes;
                        break;
                    }
                    j += 1;
                }
                i = j;
                continue;
            }
        }
        // String literals
        if b == b'"' || (!is_rust && (b == b'\'' || b == b'`')) {
            if depth_bracket == 1 && depth_brace == 0 && depth_paren == 0 {
                has_token = true;
            }
            let q = b;
            i += 1;
            while i < n {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == q {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        // Rust char literal
        if is_rust && b == b'\'' && i + 2 < n && bytes[i + 2] == b'\'' {
            if depth_bracket == 1 && depth_brace == 0 && depth_paren == 0 {
                has_token = true;
            }
            i += 3;
            continue;
        }
        match b {
            b'[' => {
                if depth_bracket == 1 && depth_brace == 0 && depth_paren == 0 {
                    has_token = true;
                }
                depth_bracket += 1;
            }
            b']' => {
                depth_bracket -= 1;
                if depth_bracket == 0 {
                    if has_token {
                        count += 1;
                    }
                    break;
                }
            }
            b'{' => {
                if depth_bracket == 1 && depth_brace == 0 && depth_paren == 0 {
                    has_token = true;
                }
                depth_brace += 1;
            }
            b'}' => depth_brace = depth_brace.saturating_sub(1),
            b'(' => {
                if depth_bracket == 1 && depth_brace == 0 && depth_paren == 0 {
                    has_token = true;
                }
                depth_paren += 1;
            }
            b')' => depth_paren = depth_paren.saturating_sub(1),
            b',' if depth_bracket == 1 && depth_brace == 0 && depth_paren == 0 => {
                if has_token {
                    count += 1;
                    has_token = false;
                }
            }
            c if !c.is_ascii_whitespace()
                && depth_bracket == 1
                && depth_brace == 0
                && depth_paren == 0 =>
            {
                has_token = true;
            }
            _ => {}
        }
        i += 1;
    }
    count
}

fn scan_table_row_counts(rel: &str, text: &str, is_rust: bool) -> Vec<(usize, String, usize)> {
    let mut results = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let bytes = text.as_bytes();
    let mut offsets = Vec::with_capacity(lines.len());
    let mut pos = 0usize;
    for line in text.split_inclusive('\n') {
        offsets.push(pos);
        pos += line.len();
    }
    if offsets.len() < lines.len() {
        offsets.push(pos);
    }
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        let is_comment = trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with('*');
        if !is_comment || !trimmed.contains("@table:") {
            continue;
        }
        let table_tag = trimmed
            .split("@table:")
            .nth(1)
            .and_then(|s| s.split_whitespace().next())
            .unwrap_or("table");
        let start = offsets.get(idx + 1).copied().unwrap_or(bytes.len());
        let search_end = (start + 4096).min(bytes.len());
        let window = &text[start..search_end];
        let mut cursor = 0usize;
        let mut found_bracket = None;
        while let Some(eq) = window[cursor..].find('=') {
            let eq_pos = cursor + eq;
            let after_eq = window[eq_pos + 1..].trim_start();
            let ws_len = window[eq_pos + 1..].len() - after_eq.len();
            let val_pos = eq_pos + 1 + ws_len;
            if after_eq.starts_with("&[") {
                found_bracket = Some(start + val_pos + 1);
                break;
            } else if after_eq.starts_with("checked(&[") {
                found_bracket = Some(start + val_pos + "checked(&".len());
                break;
            } else if after_eq.starts_with('[') {
                found_bracket = Some(start + val_pos);
                break;
            } else if after_eq.starts_with("=[") || after_eq.starts_with('=') {
                // Skip `==` comparison operator
                cursor = eq_pos + 2;
                continue;
            }
            // Also check for non-array `= ... ;` so we stop scanning past unrelated const
            if window[eq_pos..].contains(';') && !window[eq_pos..].contains('[') {
                break;
            }
            cursor = eq_pos + 1;
        }
        if let Some(open) = found_bracket {
            let rows = count_table_rows_in_array(bytes, open, is_rust);
            results.push((idx + 1, format!("{rel}:{}:@table:{table_tag}", idx + 1), rows));
        }
    }
    results
}

#[derive(Default)]
struct ChecksRule {
    id: String,
    patterns: Vec<String>,
    allowed_scopes: Vec<String>,
}

fn toml_bracket_depth(s: &str) -> isize {
    let bytes = s.as_bytes();
    let mut in_double = false;
    let mut in_single = false;
    let mut depth = 0isize;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_double {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_double = false;
            }
        } else if in_single {
            if b == b'\'' {
                in_single = false;
            }
        } else if b == b'"' {
            in_double = true;
        } else if b == b'\'' {
            in_single = true;
        } else if b == b'[' {
            depth += 1;
        } else if b == b']' {
            depth -= 1;
        }
        i += 1;
    }
    depth
}

fn collect_toml_array_value(lines: &[String], idx: &mut usize, initial: &str) -> String {
    let mut buf = initial.to_string();
    let mut depth = toml_bracket_depth(&buf);
    while depth > 0 && *idx + 1 < lines.len() {
        *idx += 1;
        let part = lines[*idx].trim();
        depth += toml_bracket_depth(part);
        buf.push(' ');
        buf.push_str(part);
    }
    buf
}

fn parse_toml_pattern_texts(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = raw.trim();
    if let Some(after) = rest.strip_prefix('[') {
        rest = after;
    }
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        if rest.is_empty() || rest.starts_with(']') {
            break;
        }
        if rest.starts_with('"') || rest.starts_with('\'') {
            if let Some((val, used)) = parse_toml_string_token(rest) {
                out.push(val);
                rest = &rest[used..];
                continue;
            }
            break;
        }
        if let Some(after_brace) = rest.strip_prefix('{') {
            rest = after_brace;
            loop {
                rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
                if rest.is_empty() {
                    break;
                }
                if let Some(after_close) = rest.strip_prefix('}') {
                    rest = after_close;
                    break;
                }
                let Some((k, v)) = rest.split_once('=') else {
                    break;
                };
                let key = k.trim();
                let v_trim = v.trim_start();
                if let Some((val, used)) = parse_toml_string_token(v_trim) {
                    if matches!(key, "ast" | "regex" | "pattern") {
                        out.push(val);
                    }
                    rest = &v_trim[used..];
                } else if let Some(pos) = v_trim.find([',', '}']) {
                    rest = &v_trim[pos..];
                } else {
                    break;
                }
            }
            continue;
        }
        if let Some(pos) = rest.find([',', ']']) {
            rest = &rest[pos..];
            if rest.starts_with(']') {
                break;
            }
        } else {
            break;
        }
    }
    out
}

fn parse_checks_toml(text: &str) -> Vec<ChecksRule> {
    let mut rules = Vec::new();
    let mut current: Option<ChecksRule> = None;
    let lines: Vec<String> = text.lines().map(strip_toml_comment).collect();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }
        if trimmed == "[[rules]]" {
            if let Some(r) = current.take() {
                rules.push(r);
            }
            current = Some(ChecksRule::default());
            i += 1;
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if let Some(r) = current.take() {
                rules.push(r);
            }
            i += 1;
            continue;
        }
        if let Some(rule) = current.as_mut() {
            if let Some((k, v_start)) = trimmed.split_once('=') {
                let key = k.trim();
                let initial = v_start.trim();
                let val = if initial.starts_with('[') {
                    collect_toml_array_value(&lines, &mut i, initial)
                } else {
                    initial.to_string()
                };
                match key {
                    "id" => {
                        if let Some((id, _)) = parse_toml_string_token(&val) {
                            rule.id = id;
                        }
                    }
                    "patterns" => rule.patterns = parse_toml_pattern_texts(&val),
                    "allowed_scopes" => rule.allowed_scopes = parse_toml_string_array(&val),
                    _ => {}
                }
            }
        }
        i += 1;
    }
    if let Some(r) = current {
        rules.push(r);
    }
    rules
}

fn rule_effects(rule: &ChecksRule) -> BTreeSet<&'static str> {
    let mut effects = BTreeSet::new();
    let id_lower = rule.id.to_ascii_lowercase();
    let pats_lower: Vec<String> = rule.patterns.iter().map(|p| p.to_ascii_lowercase()).collect();
    let has_pat = |needles: &[&str]| {
        pats_lower
            .iter()
            .any(|p| needles.iter().any(|n| p.contains(n)))
    };

    if id_lower.contains("raw-fs")
        || id_lower.contains("-fs-")
        || has_pat(&["std::fs::", "fs::write", "fs::read", "tokio::fs::"])
    {
        effects.insert("fs");
    }
    if id_lower.contains("-http-")
        || id_lower.contains("-net-")
        || has_pat(&["reqwest::", "client::"])
    {
        effects.insert("net");
    }
    if id_lower.contains("subprocess")
        || id_lower.contains("-process-")
        || has_pat(&["command::new"])
    {
        effects.insert("process");
    }
    if id_lower.contains("-env-") || has_pat(&["set_var", "remove_var"]) {
        effects.insert("env");
    }
    effects
}

fn normalize_scope(raw: &str) -> String {
    let s = raw.trim().replace('\\', "/");
    let s = s.strip_prefix("./").unwrap_or(&s);
    let s = s.strip_suffix("/**").unwrap_or(s);
    let s = s.strip_suffix("/*").unwrap_or(s);
    s.trim_end_matches('/').to_string()
}

fn scope_covered_by_manifest(
    scope: &str,
    required_effects: &BTreeSet<&'static str>,
    manifest: &[ShellEntry],
) -> bool {
    let norm = normalize_scope(scope);
    if norm.is_empty() {
        return false;
    }
    manifest.iter().any(|entry| {
        let path_match = entry.path == norm
            || norm.ends_with(&format!("/{}", entry.path))
            || ((norm.contains('/') || norm.contains('.'))
                && entry.path.ends_with(&format!("/{norm}")));
        path_match
            && required_effects
                .iter()
                .all(|eff| entry.allowed_effects.contains(*eff))
    })
}

fn cross_check_nncode_checks(
    root: &Path,
    manifest: &[ShellEntry],
    findings: &mut Vec<BloatFinding>,
    flags: &mut CheckFlags,
) {
    let checks_path = root.join(CHECKS_TOML_REL_PATH);
    if !checks_path.is_file() {
        return;
    }
    let Ok(text) = fs::read_to_string(&checks_path) else {
        flags.shell_checks_scope_escape = true;
        findings.push(BloatFinding {
            code: "BLOAT_SHELL_CHECKS_SCOPE_ESCAPE".into(),
            location: CHECKS_TOML_REL_PATH.into(),
            detail: "unable to read .nncode/checks.toml".into(),
        });
        return;
    };
    for rule in parse_checks_toml(&text) {
        let effects = rule_effects(&rule);
        if effects.is_empty() {
            continue;
        }
        for scope in &rule.allowed_scopes {
            if !scope_covered_by_manifest(scope, &effects, manifest) {
                flags.shell_checks_scope_escape = true;
                let eff_list: Vec<&str> = effects.iter().copied().collect();
                findings.push(BloatFinding {
                    code: "BLOAT_SHELL_CHECKS_SCOPE_ESCAPE".into(),
                    location: format!("{CHECKS_TOML_REL_PATH}:{}", rule.id),
                    detail: format!(
                        "allowed_scopes entry '{scope}' is not covered by shell-manifest.json with effect(s) [{}]",
                        eff_list.join(", ")
                    ),
                });
            }
        }
    }
}

fn toml_escape_string(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

pub(crate) fn emit_shell_rules(root: &Path) -> Result<String, String> {
    let manifest_rel = match crate::skeleton::project::try_read_project_config(root) {
        Ok(cfg) => cfg
            .get("bloat_budget")
            .and_then(|b| b.get("shell_manifest"))
            .and_then(Value::as_str)
            .map(normalize_rel_path)
            .transpose()?
            .unwrap_or_else(|| DEFAULT_SHELL_MANIFEST_PATH.to_string()),
        Err(_) => DEFAULT_SHELL_MANIFEST_PATH.to_string(),
    };
    let manifest = load_shell_manifest(root, &manifest_rel, true)?;

    let mut out = String::from(
        "# Generated by `appsdk verify --emit-shell-rules` from shell-manifest.json\nuse_defaults = true\n",
    );
    for (id, effect, message, hint, patterns) in EFFECT_RULES {
        let mut scopes: Vec<String> = manifest
            .iter()
            .filter(|e| e.allowed_effects.contains(*effect))
            .map(|e| e.path.clone())
            .collect();
        scopes.sort();

        out.push_str("\n[[rules]]\n");
        out.push_str(&format!("id = \"{}\"\n", toml_escape_string(id)));
        out.push_str("severity = \"error\"\n");
        out.push_str(&format!("message = \"{}\"\n", toml_escape_string(message)));
        out.push_str(&format!("hint = \"{}\"\n", toml_escape_string(hint)));
        out.push_str("exclude_tests = true\n");
        out.push_str("patterns = [\n");
        for pat in *patterns {
            out.push_str(&format!(
                "  {{ lang = \"rust\", ast = \"{}\" }},\n",
                toml_escape_string(pat)
            ));
        }
        out.push_str("]\n");
        if scopes.is_empty() {
            out.push_str("allowed_scopes = []\n");
        } else {
            let scope_items: Vec<String> = scopes
                .iter()
                .map(|s| format!("  \"{}\",", toml_escape_string(s)))
                .collect();
            out.push_str("allowed_scopes = [\n");
            out.push_str(&scope_items.join("\n"));
            out.push_str("\n]\n");
        }
    }
    Ok(out)
}

fn dir_prefix(config: &Value, key: &str) -> Option<String> {
    config
        .get(key)
        .and_then(Value::as_str)
        .and_then(|s| normalize_rel_path(s).ok())
}

pub(crate) fn inspect_and_decide(root: &Path, config: &Value) -> Result<BloatReport, String> {
    let Some(cfg) = parse_bloat_config(config)? else {
        return Ok(BloatReport::not_configured());
    };

    let manifest = load_shell_manifest(root, &cfg.shell_manifest_rel, cfg.shell_manifest_explicit)?;
    let shell_map: BTreeMap<&str, &ShellEntry> =
        manifest.iter().map(|e| (e.path.as_str(), e)).collect();

    let mut flags = CheckFlags::default();
    let mut findings = Vec::new();
    let mut warnings = Vec::new();

    if cfg.zero_debt {
        if root.join(BASELINE_REL_PATH).exists() {
            flags.zero_debt_baseline_or_waiver = true;
            findings.push(BloatFinding {
                code: "BLOAT_ZERO_DEBT_BASELINE_OR_WAIVER".into(),
                location: BASELINE_REL_PATH.into(),
                detail: "reuse baseline file is forbidden when zero_debt=true".into(),
            });
        }
        if root.join(WAIVERS_REL_PATH).exists() {
            flags.zero_debt_baseline_or_waiver = true;
            findings.push(BloatFinding {
                code: "BLOAT_ZERO_DEBT_BASELINE_OR_WAIVER".into(),
                location: WAIVERS_REL_PATH.into(),
                detail: "reuse waivers file is forbidden when zero_debt=true".into(),
            });
        }
    }

    let workspace_members = parse_workspace_members(root);
    let (direct_dep_count, mut all_deps) = collect_direct_deps(root);
    collect_workspace_member_deps(root, &workspace_members, &mut all_deps);

    let declared_dirs: Vec<String> = ["skeleton", "operators", "config"]
        .iter()
        .filter_map(|k| dir_prefix(config, k))
        .collect();

    let mut file_paths = Vec::new();
    walk_bloat_files(root, root, &mut file_paths);

    let mut prod_loc = 0usize;
    let mut shell_prod_loc = 0usize;
    let mut runtime_prod_loc = 0usize;
    let mut test_loc = 0usize;
    let mut crate_loc_accum: BTreeMap<String, usize> = BTreeMap::new();
    let mut prod_files_locs: Vec<(String, usize)> = Vec::new();
    let mut non_goal_seen = BTreeSet::new();

    let inline_waiver_tag = concat!("@reuse:", "waiver");

    for path in file_paths {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let loc = text.lines().count();

        if cfg.zero_debt
            && !rel.starts_with("docs/")
            && text.to_ascii_lowercase().contains(inline_waiver_tag)
        {
            flags.zero_debt_baseline_or_waiver = true;
            findings.push(BloatFinding {
                code: "BLOAT_ZERO_DEBT_BASELINE_OR_WAIVER".into(),
                location: rel.clone(),
                detail: "inline reuse waiver tag is forbidden when zero_debt=true".into(),
            });
        }

        for pattern in &cfg.forbidden_file_patterns {
            if glob_match(pattern, file_name) {
                flags.forbidden_filename_pattern = true;
                findings.push(BloatFinding {
                    code: "BLOAT_FORBIDDEN_FILENAME_PATTERN".into(),
                    location: rel.clone(),
                    detail: format!("filename '{file_name}' matches forbidden pattern '{pattern}'"),
                });
            }
        }

        for ng in &cfg.forbidden_crates_or_paths {
            if path_matches_non_goal(ng, &rel) && non_goal_seen.insert(format!("path:{ng}:{rel}")) {
                flags.non_goal_hit = true;
                findings.push(BloatFinding {
                    code: "BLOAT_NON_GOAL_HIT".into(),
                    location: rel.clone(),
                    detail: format!("path matches forbidden non-goal '{ng}'"),
                });
            }
        }

        let shell_entry = shell_map.get(rel.as_str()).copied();
        let kind = if shell_entry.is_some() {
            FileKind::Shell
        } else if is_test_or_script_path(&rel) {
            FileKind::TestOrScript
        } else if text.contains("@table:") {
            FileKind::Table
        } else {
            FileKind::CircuitPure
        };

        let tier_limit = match kind {
            FileKind::Shell => cfg.file_limit_shell,
            FileKind::Table => cfg.file_limit_table,
            FileKind::CircuitPure => cfg.file_limit_circuit_pure,
            FileKind::TestOrScript => cfg.file_limit_test_or_script,
        };
        if loc > tier_limit {
            flags.file_limit_exceeded = true;
            findings.push(BloatFinding {
                code: "BLOAT_FILE_LIMIT_EXCEEDED".into(),
                location: rel.clone(),
                detail: format!("{kind:?} file has {loc} LOC, limit is {tier_limit}"),
            });
        }
        if let Some(entry) = shell_entry {
            if loc > entry.max_loc {
                flags.file_limit_exceeded = true;
                findings.push(BloatFinding {
                    code: "BLOAT_FILE_LIMIT_EXCEEDED".into(),
                    location: rel.clone(),
                    detail: format!(
                        "shell manifest file has {loc} LOC, manifest max_loc is {}",
                        entry.max_loc
                    ),
                });
            }
        }

        match kind {
            FileKind::TestOrScript => {
                test_loc += loc;
            }
            FileKind::Shell | FileKind::Table | FileKind::CircuitPure => {
                prod_loc += loc;
                if kind == FileKind::Shell {
                    shell_prod_loc += loc;
                }
                let in_declared = declared_dirs
                    .iter()
                    .any(|d| rel == *d || rel.starts_with(&format!("{d}/")));
                let in_non_tool_ws = workspace_members
                    .iter()
                    .any(|m| !m.is_tool && rel.starts_with(&format!("{}/", m.rel_path)));
                if in_declared || in_non_tool_ws {
                    runtime_prod_loc += loc;
                }
                for m in &workspace_members {
                    if rel.starts_with(&format!("{}/", m.rel_path)) {
                        *crate_loc_accum.entry(m.dir_name.clone()).or_insert(0) += loc;
                        if m.rel_path != m.dir_name {
                            *crate_loc_accum.entry(m.rel_path.clone()).or_insert(0) += loc;
                        }
                    }
                }
                prod_files_locs.push((rel.clone(), loc));

                let is_rust = rel.ends_with(".rs");
                for (_line, loc_ref, row_count) in scan_table_row_counts(&rel, &text, is_rust) {
                    if row_count > cfg.table_row_block {
                        flags.table_row_block_exceeded = true;
                        findings.push(BloatFinding {
                            code: "BLOAT_TABLE_ROW_LIMIT_EXCEEDED".into(),
                            location: loc_ref,
                            detail: format!(
                                "table has {row_count} rows, block limit is {}",
                                cfg.table_row_block
                            ),
                        });
                    } else if row_count > cfg.table_row_warn {
                        flags.table_row_warn_exceeded = true;
                        warnings.push(BloatFinding {
                            code: "BLOAT_TABLE_ROW_WARN".into(),
                            location: loc_ref,
                            detail: format!(
                                "table has {row_count} rows, warn threshold is {}",
                                cfg.table_row_warn
                            ),
                        });
                    }
                }
            }
        }
    }

    if runtime_prod_loc == 0 {
        runtime_prod_loc = prod_loc;
    }

    // Check non-goal crates & deps
    for ng in &cfg.forbidden_crates_or_paths {
        for m in &workspace_members {
            let pkg = m.package_name.as_deref().unwrap_or("");
            if path_matches_non_goal(ng, &m.rel_path)
                || name_matches_non_goal(ng, &m.dir_name)
                || (!pkg.is_empty() && name_matches_non_goal(ng, pkg))
            {
                if non_goal_seen.insert(format!("crate:{ng}:{}", m.rel_path)) {
                    flags.non_goal_hit = true;
                    findings.push(BloatFinding {
                        code: "BLOAT_NON_GOAL_HIT".into(),
                        location: m.rel_path.clone(),
                        detail: format!("workspace crate matches forbidden non-goal '{ng}'"),
                    });
                }
            }
        }
    }
    for dep_ng in &cfg.forbidden_deps {
        let lower_ng = dep_ng.to_ascii_lowercase();
        for dep in &all_deps {
            if dep.to_ascii_lowercase() == lower_ng {
                flags.non_goal_hit = true;
                findings.push(BloatFinding {
                    code: "BLOAT_NON_GOAL_HIT".into(),
                    location: "Cargo.toml/package.json".into(),
                    detail: format!("dependency '{dep}' matches forbidden non-goal '{dep_ng}'"),
                });
            }
        }
    }

    // Budget caps
    if let Some(max_prod) = cfg.max_prod_loc {
        if prod_loc > max_prod {
            flags.budget_cap_exceeded = true;
            findings.push(BloatFinding {
                code: "BLOAT_BUDGET_CAP_EXCEEDED".into(),
                location: ".appsdk/project.json".into(),
                detail: format!("prod_loc={prod_loc} exceeds max_prod_loc={max_prod}"),
            });
        }
    }
    for (crate_key, limit) in &cfg.crate_prod_loc {
        let actual = crate_loc_accum.get(crate_key).copied().unwrap_or_else(|| {
            prod_files_locs
                .iter()
                .filter(|(rel, _)| {
                    rel.starts_with(&format!("{crate_key}/"))
                        || rel.starts_with(&format!("crates/{crate_key}/"))
                })
                .map(|(_, loc)| *loc)
                .sum()
        });
        if actual > *limit {
            flags.budget_cap_exceeded = true;
            findings.push(BloatFinding {
                code: "BLOAT_BUDGET_CAP_EXCEEDED".into(),
                location: crate_key.clone(),
                detail: format!("crate '{crate_key}' has {actual} prod LOC, limit is {limit}"),
            });
        }
    }

    // Ratios
    let shell_ratio = if runtime_prod_loc > 0 {
        shell_prod_loc as f64 / runtime_prod_loc as f64
    } else {
        0.0
    };
    if let Some(max_sr) = cfg.max_shell_ratio {
        if runtime_prod_loc > 0 && shell_ratio > max_sr + 1e-12 {
            flags.shell_ratio_exceeded = true;
            findings.push(BloatFinding {
                code: "BLOAT_SHELL_RATIO_EXCEEDED".into(),
                location: cfg.shell_manifest_rel.clone(),
                detail: format!(
                    "shell_ratio={shell_ratio:.4} ({shell_prod_loc}/{runtime_prod_loc}) exceeds max_shell_ratio={max_sr:.4}"
                ),
            });
        }
    }

    let test_to_prod_ratio = if prod_loc > 0 {
        test_loc as f64 / prod_loc as f64
    } else {
        0.0
    };
    if let Some(max_tr) = cfg.max_test_to_prod_ratio {
        if prod_loc > 0 && test_to_prod_ratio > max_tr + 1e-12 {
            flags.test_ratio_exceeded = true;
            findings.push(BloatFinding {
                code: "BLOAT_TEST_RATIO_EXCEEDED".into(),
                location: ".appsdk/project.json".into(),
                detail: format!(
                    "test_to_prod_ratio={test_to_prod_ratio:.4} ({test_loc}/{prod_loc}) exceeds max_test_to_prod_ratio={max_tr:.4}"
                ),
            });
        }
    }

    // Workspace crate & direct dependency caps
    let ws_crate_count = workspace_members.len();
    if let Some(max_crates) = cfg.max_workspace_crates {
        if ws_crate_count > max_crates {
            flags.crate_or_dep_cap_exceeded = true;
            findings.push(BloatFinding {
                code: "BLOAT_CRATE_OR_DEP_CAP_EXCEEDED".into(),
                location: "Cargo.toml".into(),
                detail: format!(
                    "workspace_crates={ws_crate_count} exceeds max_workspace_crates={max_crates}"
                ),
            });
        }
    }
    if let Some(max_deps) = cfg.max_direct_dependencies {
        if direct_dep_count > max_deps {
            flags.crate_or_dep_cap_exceeded = true;
            findings.push(BloatFinding {
                code: "BLOAT_CRATE_OR_DEP_CAP_EXCEEDED".into(),
                location: "Cargo.toml/package.json".into(),
                detail: format!(
                    "direct_dependencies={direct_dep_count} exceeds max_direct_dependencies={max_deps}"
                ),
            });
        }
    }

    // Legacy ratchet (when zero_debt=false and baseline/net cap is configured)
    if !cfg.zero_debt {
        if let (Some(base), Some(net_cap)) = (cfg.legacy_baseline_prod_loc, cfg.legacy_max_net_prod_loc)
        {
            let net = prod_loc as isize - base as isize;
            if net > net_cap {
                flags.legacy_ratchet_exceeded = true;
                findings.push(BloatFinding {
                    code: "BLOAT_LEGACY_RATCHET_EXCEEDED".into(),
                    location: ".appsdk/project.json".into(),
                    detail: format!(
                        "net_prod_loc={net} ({prod_loc} - {base}) exceeds max_net_prod_loc={net_cap}"
                    ),
                });
            }
        }
    }

    cross_check_nncode_checks(root, &manifest, &mut findings, &mut flags);

    let outcome = evaluate_bloat(flags.as_array())?;
    let detail = if outcome.is_ok {
        String::new()
    } else {
        let msgs: Vec<String> = findings
            .iter()
            .map(|f| format!("[{}] {}: {}", f.code, f.location, f.detail))
            .collect();
        format!(
            "bloat_status={} findings={} warnings={}; {}",
            outcome.status,
            findings.len(),
            warnings.len(),
            msgs.join(" || ")
        )
    };
    let status = verdict_to_result(outcome, detail)?;

    let metrics = json!({
        "zero_debt": cfg.zero_debt,
        "prod_loc": prod_loc,
        "runtime_prod_loc": runtime_prod_loc,
        "shell_prod_loc": shell_prod_loc,
        "test_loc": test_loc,
        "shell_ratio": shell_ratio,
        "test_to_prod_ratio": test_to_prod_ratio,
        "workspace_crates": ws_crate_count,
        "direct_dependencies": direct_dep_count,
        "shell_manifest_entries": manifest.len(),
    });

    Ok(BloatReport {
        status,
        findings_count: findings.len(),
        warnings_count: warnings.len(),
        metrics,
        findings,
        warnings,
    })
}
