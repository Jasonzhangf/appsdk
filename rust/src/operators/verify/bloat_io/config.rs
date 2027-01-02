use super::{BloatConfig, ShellEntry};
use crate::operators::verify::bloat_policy::{
    DEFAULT_CIRCUIT_PURE_MAX_LOC, DEFAULT_FORBIDDEN_FILE_PATTERNS, DEFAULT_MAX_SHELL_RATIO,
    DEFAULT_MAX_TEST_TO_PROD_RATIO, DEFAULT_SHELL_MAX_LOC, DEFAULT_TABLE_MAX_LOC,
    DEFAULT_TABLE_ROW_BLOCK, DEFAULT_TABLE_ROW_WARN, DEFAULT_TEST_OR_SCRIPT_MAX_LOC,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path};

pub(super) const DEFAULT_SHELL_MANIFEST_PATH: &str = ".appsdk/shell-manifest.json";
const ALLOWED_EFFECTS: &[&str] = &["fs", "net", "process", "env", "sync"];

pub(super) fn normalize_rel_path(raw: &str) -> Result<String, String> {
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

pub(super) fn dir_prefix(config: &Value, key: &str) -> Option<String> {
    config
        .get(key)
        .and_then(Value::as_str)
        .and_then(|s| normalize_rel_path(s).ok())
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

fn read_opt_usize(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<usize>, String> {
    read_opt_num(obj, key, "a non-negative integer", |n| {
        n.as_u64().and_then(|v| usize::try_from(v).ok())
    })
}

fn read_opt_isize(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<isize>, String> {
    read_opt_num(obj, key, "an integer", |n| {
        n.as_i64().and_then(|v| isize::try_from(v).ok())
    })
}

fn read_opt_f64(obj: &serde_json::Map<String, Value>, key: &str) -> Result<Option<f64>, String> {
    read_opt_num(obj, key, "a finite non-negative number", |n| {
        n.as_f64().filter(|v| v.is_finite() && *v >= 0.0)
    })
}

fn read_string_list(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<Vec<String>>, String> {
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
        Some(_) => Err(format!(
            "BLOAT_CONFIG_INVALID: '{key}' must be an array of strings"
        )),
    }
}

fn read_opt_bool(obj: &serde_json::Map<String, Value>, key: &str) -> Result<Option<bool>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("BLOAT_CONFIG_INVALID: '{key}' must be a boolean")),
    }
}

fn parse_shell_manifest_field(
    budget: &serde_json::Map<String, Value>,
) -> Result<(String, bool), String> {
    match budget.get("shell_manifest") {
        None | Some(Value::Null) => Ok((DEFAULT_SHELL_MANIFEST_PATH.to_string(), false)),
        Some(Value::String(s)) => Ok((normalize_rel_path(s)?, true)),
        Some(_) => Err("BLOAT_CONFIG_INVALID: bloat_budget.shell_manifest must be a string".into()),
    }
}

fn apply_file_limits(
    budget: &serde_json::Map<String, Value>,
    cfg: &mut BloatConfig,
) -> Result<(), String> {
    let Some(limits) = budget.get("file_limits") else {
        return Ok(());
    };
    let map = limits.as_object().ok_or_else(|| {
        "BLOAT_CONFIG_INVALID: bloat_budget.file_limits must be an object".to_string()
    })?;
    for (key, slot) in [
        ("circuit_pure", &mut cfg.file_limit_circuit_pure),
        ("table", &mut cfg.file_limit_table),
        ("shell", &mut cfg.file_limit_shell),
        ("test_or_script", &mut cfg.file_limit_test_or_script),
    ] {
        if let Some(v) = read_opt_usize(map, key)? {
            *slot = v;
        }
    }
    Ok(())
}

fn apply_budget_sections(
    budget: &serde_json::Map<String, Value>,
    cfg: &mut BloatConfig,
) -> Result<(), String> {
    apply_file_limits(budget, cfg)?;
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
    Ok(())
}

fn apply_table_row_limits(
    budget: &serde_json::Map<String, Value>,
    cfg: &mut BloatConfig,
) -> Result<(), String> {
    if let Some(row_limits) = budget.get("table_row_limits") {
        let map = row_limits.as_object().ok_or_else(|| {
            "BLOAT_CONFIG_INVALID: bloat_budget.table_row_limits must be an object".to_string()
        })?;
        cfg.table_row_warn = read_opt_usize(map, "warn")?.unwrap_or(cfg.table_row_warn);
        cfg.table_row_block = read_opt_usize(map, "block")?.unwrap_or(cfg.table_row_block);
    }
    if cfg.table_row_warn > cfg.table_row_block {
        return Err(
            "BLOAT_CONFIG_INVALID: bloat_budget.table_row_limits.warn must be <= block".into(),
        );
    }
    Ok(())
}

fn build_base_config(
    budget: &serde_json::Map<String, Value>,
    zero_debt: bool,
) -> Result<BloatConfig, String> {
    let (shell_manifest_rel, shell_manifest_explicit) = parse_shell_manifest_field(budget)?;
    Ok(BloatConfig {
        zero_debt,
        shell_manifest_rel,
        shell_manifest_explicit,
        file_limit_circuit_pure: DEFAULT_CIRCUIT_PURE_MAX_LOC,
        file_limit_table: DEFAULT_TABLE_MAX_LOC,
        file_limit_shell: DEFAULT_SHELL_MAX_LOC,
        file_limit_test_or_script: DEFAULT_TEST_OR_SCRIPT_MAX_LOC,
        max_prod_loc: read_opt_usize(budget, "max_prod_loc")?,
        crate_prod_loc: BTreeMap::new(),
        max_shell_ratio: read_opt_f64(budget, "max_shell_ratio")?
            .or_else(|| zero_debt.then_some(DEFAULT_MAX_SHELL_RATIO)),
        max_test_to_prod_ratio: read_opt_f64(budget, "max_test_to_prod_ratio")?
            .or_else(|| zero_debt.then_some(DEFAULT_MAX_TEST_TO_PROD_RATIO)),
        max_workspace_crates: read_opt_usize(budget, "max_workspace_crates")?,
        max_direct_dependencies: read_opt_usize(budget, "max_direct_dependencies")?,
        max_zero_effect_shell_entries: read_opt_usize(budget, "max_zero_effect_shell_entries")?,
        forbidden_file_patterns: read_string_list(budget, "forbidden_file_patterns")?
            .unwrap_or_else(|| {
                zero_debt
                    .then(|| {
                        DEFAULT_FORBIDDEN_FILE_PATTERNS
                            .iter()
                            .map(|s| (*s).into())
                            .collect()
                    })
                    .unwrap_or_default()
            }),
        forbidden_crates_or_paths: Vec::new(),
        forbidden_deps: Vec::new(),
        forbidden_non_rust_business_files: read_opt_bool(
            budget,
            "forbidden_non_rust_business_files",
        )?
        .unwrap_or(false),
        table_row_warn: DEFAULT_TABLE_ROW_WARN,
        table_row_block: DEFAULT_TABLE_ROW_BLOCK,
        legacy_baseline_prod_loc: read_opt_usize(budget, "baseline_prod_loc")?,
        legacy_max_net_prod_loc: read_opt_isize(budget, "max_net_prod_loc")?,
    })
}

pub(super) fn parse_bloat_config(config: &Value) -> Result<Option<BloatConfig>, String> {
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
    if raw_zero.is_some_and(Value::is_null) && raw_budget.is_none_or(Value::is_null) {
        return Ok(None);
    }
    let empty_map = serde_json::Map::new();
    let budget = match raw_budget {
        None | Some(Value::Null) => &empty_map,
        Some(Value::Object(m)) => m,
        Some(_) => return Err("BLOAT_CONFIG_INVALID: bloat_budget must be an object".into()),
    };
    let mut cfg = build_base_config(budget, zero_debt)?;
    apply_budget_sections(budget, &mut cfg)?;
    apply_table_row_limits(budget, &mut cfg)?;
    Ok(Some(cfg))
}

fn parse_allowed_effects(
    obj: &serde_json::Map<String, Value>,
    idx: usize,
) -> Result<BTreeSet<String>, String> {
    let arr = obj
        .get("allowed_effects")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            format!("SHELL_MANIFEST_INVALID: files[{idx}].allowed_effects must be an array")
        })?;
    let mut allowed_effects = BTreeSet::new();
    for eff_val in arr {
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
    Ok(allowed_effects)
}

fn parse_shell_entry(
    root: &Path,
    idx: usize,
    item: &Value,
    seen: &mut BTreeSet<String>,
) -> Result<ShellEntry, String> {
    let obj = item
        .as_object()
        .ok_or_else(|| format!("SHELL_MANIFEST_INVALID: files[{idx}] must be an object"))?;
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
    let allowed_effects = parse_allowed_effects(obj, idx)?;
    let reason_ok = obj
        .get("reason")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    if !reason_ok {
        return Err(format!(
            "SHELL_MANIFEST_INVALID: files[{idx}].reason must be a non-empty string"
        ));
    }
    if !root.join(&norm).is_file() {
        return Err(format!(
            "SHELL_MANIFEST_ENTRY_MISSING: listed path does not exist: {norm}"
        ));
    }
    Ok(ShellEntry {
        path: norm,
        max_loc,
        allowed_effects,
    })
}

pub(super) fn load_shell_manifest(
    root: &Path,
    rel_path: &str,
    required: bool,
) -> Result<Vec<ShellEntry>, String> {
    let full = root.join(rel_path);
    if !full.exists() {
        return if required {
            Err(format!("SHELL_MANIFEST_MISSING: {}", full.display()))
        } else {
            Ok(Vec::new())
        };
    }
    let raw = fs::read_to_string(&full)
        .map_err(|e| format!("SHELL_MANIFEST_READ_FAILED: {}: {e}", full.display()))?;
    let val: Value = serde_json::from_str(&raw)
        .map_err(|e| format!("SHELL_MANIFEST_PARSE_FAILED: {}: {e}", full.display()))?;
    let files = val.get("files").and_then(Value::as_array).ok_or_else(|| {
        format!(
            "SHELL_MANIFEST_INVALID: {}: missing 'files' array",
            full.display()
        )
    })?;
    let mut seen = BTreeSet::new();
    files
        .iter()
        .enumerate()
        .map(|(idx, item)| parse_shell_entry(root, idx, item, &mut seen))
        .collect()
}
