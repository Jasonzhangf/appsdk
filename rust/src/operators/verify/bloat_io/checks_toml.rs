use super::config::{load_shell_manifest, normalize_rel_path, DEFAULT_SHELL_MANIFEST_PATH};
use super::toml_scan::{
    collect_toml_array_value, effect_matches, normalize_scope, parse_toml_pattern_texts,
    parse_toml_string_array, parse_toml_string_token, strip_toml_comment, toml_escape_string,
};
use super::{BloatFinding, CheckFlags, ShellEntry};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

const CHECKS_TOML_REL_PATH: &str = ".nncode/checks.toml";

struct EffectRuleSpec {
    id: &'static str,
    effect: &'static str,
    id_needles: &'static [&'static str],
    pat_needles: &'static [&'static str],
    message: &'static str,
    hint: &'static str,
    ast_patterns: &'static [&'static str],
}

// @table:config id=verify.bloat_effect_rules object=BloatGate module=verify
const EFFECT_RULE_SPECS: &[EffectRuleSpec] = &[
    EffectRuleSpec {
        id: "no-raw-fs-io-outside-shell-manifest",
        effect: "fs",
        id_needles: &["raw-fs", "-fs-"],
        pat_needles: &["std::fs::", "fs::write", "fs::read", "tokio::fs::"],
        message: "Restrict raw filesystem I/O to files declared in .appsdk/shell-manifest.json",
        hint: "Move filesystem I/O into a file declared in .appsdk/shell-manifest.json or update the manifest.",
        ast_patterns: &[
            "std::fs::$FN($$$ARGS)",
            "fs::write($$$ARGS)",
            "fs::read($$$ARGS)",
            "tokio::fs::$FN($$$ARGS)",
        ],
    },
    EffectRuleSpec {
        id: "no-raw-http-client-outside-shell-manifest",
        effect: "net",
        id_needles: &["-http-", "-net-"],
        pat_needles: &["reqwest::", "client::"],
        message: "Restrict raw HTTP/network clients to files declared in .appsdk/shell-manifest.json",
        hint: "Move HTTP/network client calls into a file declared in .appsdk/shell-manifest.json or update the manifest.",
        ast_patterns: &["reqwest::$FN($$$ARGS)", "Client::$FN($$$ARGS)"],
    },
    EffectRuleSpec {
        id: "no-subprocess-outside-shell-manifest",
        effect: "process",
        id_needles: &["subprocess", "-process-"],
        pat_needles: &["command::new"],
        message: "Restrict subprocess spawning to files declared in .appsdk/shell-manifest.json",
        hint: "Move Command::new calls into a file declared in .appsdk/shell-manifest.json or update the manifest.",
        ast_patterns: &["Command::new($$$ARGS)"],
    },
    EffectRuleSpec {
        id: "no-process-env-mutation-outside-shell-manifest",
        effect: "env",
        id_needles: &["-env-"],
        pat_needles: &["set_var", "remove_var"],
        message: "Restrict process env mutations to files declared in .appsdk/shell-manifest.json",
        hint: "Move env mutation calls into a file declared in .appsdk/shell-manifest.json or update the manifest.",
        ast_patterns: &[
            "std::env::set_var($$$ARGS)",
            "std::env::remove_var($$$ARGS)",
            "set_var($$$ARGS)",
            "remove_var($$$ARGS)",
        ],
    },
];

struct GovernanceRuleSpec {
    id: &'static str,
    exclude_tests: bool,
    message: &'static str,
    hint: &'static str,
    patterns: &'static [(&'static str, &'static str)],
}

// Non-effect governance rules emitted alongside shell rules; kept separate from
// EFFECT_RULE_SPECS so `rule_effects` never flags them as shell scope escapes.
// @table:config id=verify.bloat_governance_rules object=BloatGate module=verify
const GOVERNANCE_RULE_SPECS: &[GovernanceRuleSpec] = &[
    GovernanceRuleSpec {
        id: "no-placeholder-mock",
        exclude_tests: true,
        message: "Disallow unimplemented stubs and mock symbols in production code.",
        hint: "Implement real logic or return an explicit protocol error.",
        patterns: &[
            ("rust", "todo!($$$ARGS)"),
            ("rust", "unimplemented!($$$ARGS)"),
            ("python", "raise NotImplementedError($$$ARGS)"),
            ("kotlin", "TODO($$$ARGS)"),
        ],
    },
    GovernanceRuleSpec {
        id: "no-internal-test-mock",
        exclude_tests: false,
        message: "Disallow mocking internal operators, chips, FSM, or policy modules in tests.",
        hint: "Mock only external I/O boundaries; exercise real internal modules.",
        patterns: &[
            ("typescript", "vi.mock($$$ARGS)"),
            ("typescript", "jest.mock($$$ARGS)"),
            ("typescript", "sinon.stub($$$ARGS)"),
        ],
    },
];

#[derive(Default)]
struct ChecksRule {
    id: String,
    patterns: Vec<String>,
    allowed_scopes: Vec<String>,
}

fn apply_rule_assignment(
    rule: &mut ChecksRule,
    key: &str,
    v_start: &str,
    lines: &[String],
    i: &mut usize,
) {
    let initial = v_start.trim();
    let val = if initial.starts_with('[') {
        collect_toml_array_value(lines, i, initial)
    } else {
        initial.to_string()
    };
    match key.trim() {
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

fn parse_checks_toml(text: &str) -> Vec<ChecksRule> {
    let mut rules = Vec::new();
    let mut current: Option<ChecksRule> = None;
    let lines: Vec<String> = text.lines().map(strip_toml_comment).collect();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed == "[[rules]]" {
            rules.extend(current.take());
            current = Some(ChecksRule::default());
        } else if trimmed.starts_with('[') && trimmed.ends_with(']') {
            rules.extend(current.take());
        } else if let (Some(rule), Some((k, v_start))) = (current.as_mut(), trimmed.split_once('='))
        {
            apply_rule_assignment(rule, k, v_start, &lines, &mut i);
        }
        i += 1;
    }
    rules.extend(current);
    rules
}

fn rule_effects(rule: &ChecksRule) -> BTreeSet<&'static str> {
    let id_lower = rule.id.to_ascii_lowercase();
    let pats_lower: Vec<String> = rule
        .patterns
        .iter()
        .map(|p| p.to_ascii_lowercase())
        .collect();
    EFFECT_RULE_SPECS
        .iter()
        .filter(|spec| effect_matches(&id_lower, &pats_lower, spec.id_needles, spec.pat_needles))
        .map(|spec| spec.effect)
        .collect()
}

fn scope_covered_by_manifest(
    scope: &str,
    required_effects: &BTreeSet<&'static str>,
    manifest: &[ShellEntry],
) -> bool {
    let norm = normalize_scope(scope);
    !norm.is_empty()
        && manifest.iter().any(|entry| {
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

pub(super) fn cross_check_nncode_checks(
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
        let eff_list: Vec<&str> = effects.iter().copied().collect();
        for scope in &rule.allowed_scopes {
            if !scope_covered_by_manifest(scope, &effects, manifest) {
                flags.shell_checks_scope_escape = true;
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

fn append_rule_toml(
    out: &mut String,
    id: &str,
    message: &str,
    hint: &str,
    exclude_tests: bool,
    patterns: &[(&str, &str)],
    scopes: &[String],
) {
    out.push_str(&format!(
        "\n[[rules]]\nid = \"{}\"\nseverity = \"error\"\nmessage = \"{}\"\nhint = \"{}\"\nexclude_tests = {exclude_tests}\npatterns = [\n",
        toml_escape_string(id),
        toml_escape_string(message),
        toml_escape_string(hint),
    ));
    for (lang, pat) in patterns {
        out.push_str(&format!(
            "  {{ lang = \"{lang}\", ast = \"{}\" }},\n",
            toml_escape_string(pat)
        ));
    }
    out.push_str("]\n");
    if scopes.is_empty() {
        out.push_str("allowed_scopes = []\n");
    } else {
        out.push_str("allowed_scopes = [\n");
        for s in scopes {
            out.push_str(s);
        }
        out.push_str("]\n");
    }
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
    for spec in EFFECT_RULE_SPECS {
        let mut scopes: Vec<String> = manifest
            .iter()
            .filter(|e| e.allowed_effects.contains(spec.effect))
            .map(|e| format!("  \"{}\",\n", toml_escape_string(&e.path)))
            .collect();
        scopes.sort();
        let pats: Vec<(&str, &str)> = spec.ast_patterns.iter().map(|p| ("rust", *p)).collect();
        append_rule_toml(
            &mut out,
            spec.id,
            spec.message,
            spec.hint,
            true,
            &pats,
            &scopes,
        );
    }
    for spec in GOVERNANCE_RULE_SPECS {
        append_rule_toml(
            &mut out,
            spec.id,
            spec.message,
            spec.hint,
            spec.exclude_tests,
            spec.patterns,
            &[],
        );
    }
    Ok(out)
}

pub(crate) fn audit_placeholders(root: &Path) -> Result<Value, String> {
    let zero_debt = crate::skeleton::project::try_read_project_config(root)
        .ok()
        .and_then(|c| c.get("zero_debt").and_then(Value::as_bool))
        .unwrap_or(false);
    let mut paths = Vec::new();
    super::scanner::walk_bloat_files(root, root, false, &mut paths);
    let mut findings = Vec::new();
    let mut by_kind: std::collections::BTreeMap<&'static str, usize> =
        std::collections::BTreeMap::new();
    for path in paths {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let is_test = crate::operators::netlist::scanner::is_test_path(&rel);
        if super::scanner::is_test_or_script_path(&rel) && !is_test {
            continue;
        }
        for f in
            crate::operators::facts::placeholder_scan::scan_file_placeholders(&rel, &text, is_test)
        {
            *by_kind.entry(f.kind).or_insert(0) += 1;
            findings.push(f);
        }
    }
    let status = if findings.is_empty() {
        "clean"
    } else {
        "findings"
    };
    Ok(serde_json::json!({
        "status": status,
        "root": root.to_string_lossy(),
        "zero_debt": zero_debt,
        "findings_count": findings.len(),
        "by_kind": by_kind,
        "findings": findings,
    }))
}
