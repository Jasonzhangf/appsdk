use super::config::{load_shell_manifest, normalize_rel_path, DEFAULT_SHELL_MANIFEST_PATH};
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
        id: "no-raw-fs-io-outside-shell-manifest", effect: "fs",
        id_needles: &["raw-fs", "-fs-"],
        pat_needles: &["std::fs::", "fs::write", "fs::read", "tokio::fs::"],
        message: "Restrict raw filesystem I/O to files declared in .appsdk/shell-manifest.json",
        hint: "Move filesystem I/O into a file declared in .appsdk/shell-manifest.json or update the manifest.",
        ast_patterns: &["std::fs::$FN($$$ARGS)", "fs::write($$$ARGS)", "fs::read($$$ARGS)", "tokio::fs::$FN($$$ARGS)"],
    },
    EffectRuleSpec {
        id: "no-raw-http-client-outside-shell-manifest", effect: "net",
        id_needles: &["-http-", "-net-"],
        pat_needles: &["reqwest::", "client::"],
        message: "Restrict raw HTTP/network clients to files declared in .appsdk/shell-manifest.json",
        hint: "Move HTTP/network client calls into a file declared in .appsdk/shell-manifest.json or update the manifest.",
        ast_patterns: &["reqwest::$FN($$$ARGS)", "Client::$FN($$$ARGS)"],
    },
    EffectRuleSpec {
        id: "no-subprocess-outside-shell-manifest", effect: "process",
        id_needles: &["subprocess", "-process-"],
        pat_needles: &["command::new"],
        message: "Restrict subprocess spawning to files declared in .appsdk/shell-manifest.json",
        hint: "Move Command::new calls into a file declared in .appsdk/shell-manifest.json or update the manifest.",
        ast_patterns: &["Command::new($$$ARGS)"],
    },
    EffectRuleSpec {
        id: "no-process-env-mutation-outside-shell-manifest", effect: "env",
        id_needles: &["-env-"],
        pat_needles: &["set_var", "remove_var"],
        message: "Restrict process env mutations to files declared in .appsdk/shell-manifest.json",
        hint: "Move env mutation calls into a file declared in .appsdk/shell-manifest.json or update the manifest.",
        ast_patterns: &["std::env::set_var($$$ARGS)", "std::env::remove_var($$$ARGS)", "set_var($$$ARGS)", "remove_var($$$ARGS)"],
    },
];

fn step_quote_state(
    bytes: &[u8],
    i: &mut usize,
    in_double: &mut bool,
    in_single: &mut bool,
) -> Option<u8> {
    let b = bytes[*i];
    if *in_double {
        if b == b'\\' {
            *i += 2;
            return None;
        }
        *in_double = b != b'"';
        *i += 1;
        return None;
    }
    if *in_single {
        *in_single = b != b'\'';
        *i += 1;
        return None;
    }
    if b == b'"' {
        *in_double = true;
        *i += 1;
        return None;
    }
    if b == b'\'' {
        *in_single = true;
        *i += 1;
        return None;
    }
    *i += 1;
    Some(b)
}

pub(super) fn strip_toml_comment(line: &str) -> String {
    let bytes = line.as_bytes();
    let (mut in_double, mut in_single, mut i) = (false, false, 0);
    while i < bytes.len() {
        let start = i;
        if step_quote_state(bytes, &mut i, &mut in_double, &mut in_single) == Some(b'#') {
            return line[..start].to_string();
        }
    }
    line.to_string()
}

pub(super) fn parse_toml_string_token(raw: &str) -> Option<(String, usize)> {
    let bytes = raw.as_bytes();
    let quote = *bytes.first()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let mut out = String::new();
    let mut i = 1;
    while i < bytes.len() {
        let b = bytes[i];
        if quote == b'"' && b == b'\\' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'\\' => out.push('\\'),
                b'"' => out.push('"'),
                esc => {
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

fn toml_bracket_depth(s: &str) -> isize {
    let bytes = s.as_bytes();
    let (mut in_double, mut in_single, mut depth, mut i) = (false, false, 0isize, 0);
    while i < bytes.len() {
        match step_quote_state(bytes, &mut i, &mut in_double, &mut in_single) {
            Some(b'[') => depth += 1,
            Some(b']') => depth -= 1,
            _ => {}
        }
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

pub(super) fn parse_toml_string_array(raw: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut rest = raw.trim().strip_prefix('[').unwrap_or(raw.trim());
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

pub(super) fn collect_toml_assignments(text: &str) -> Vec<(String, String, String)> {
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
            let initial = v_start.trim();
            let val = if initial.starts_with('[') {
                collect_toml_array_value(&lines, &mut i, initial)
            } else {
                initial.to_string()
            };
            entries.push((section.clone(), k.trim().to_string(), val));
        }
        i += 1;
    }
    entries
}

fn parse_toml_pattern_texts(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = raw.trim().strip_prefix('[').unwrap_or(raw.trim());
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        if rest.is_empty() || rest.starts_with(']') {
            break;
        }
        if rest.starts_with('"') || rest.starts_with('\'') {
            let Some((val, used)) = parse_toml_string_token(rest) else {
                break;
            };
            out.push(val);
            rest = &rest[used..];
            continue;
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
                let v_trim = v.trim_start();
                if let Some((val, used)) = parse_toml_string_token(v_trim) {
                    if matches!(k.trim(), "ast" | "regex" | "pattern") {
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

#[derive(Default)]
struct ChecksRule {
    id: String,
    patterns: Vec<String>,
    allowed_scopes: Vec<String>,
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
            let initial = v_start.trim();
            let val = if initial.starts_with('[') {
                collect_toml_array_value(&lines, &mut i, initial)
            } else {
                initial.to_string()
            };
            match k.trim() {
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
        .filter(|spec| {
            spec.id_needles.iter().any(|n| id_lower.contains(n))
                || pats_lower
                    .iter()
                    .any(|p| spec.pat_needles.iter().any(|n| p.contains(n)))
        })
        .map(|spec| spec.effect)
        .collect()
}

fn normalize_scope(raw: &str) -> String {
    let s = raw.trim().replace('\\', "/");
    let s = s.strip_prefix("./").unwrap_or(&s);
    let s = s.strip_suffix("/**").unwrap_or(s);
    s.strip_suffix("/*")
        .unwrap_or(s)
        .trim_end_matches('/')
        .to_string()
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
    for spec in EFFECT_RULE_SPECS {
        let mut scopes: Vec<String> = manifest
            .iter()
            .filter(|e| e.allowed_effects.contains(spec.effect))
            .map(|e| e.path.clone())
            .collect();
        scopes.sort();

        out.push_str(&format!(
            "\n[[rules]]\nid = \"{}\"\nseverity = \"error\"\nmessage = \"{}\"\nhint = \"{}\"\nexclude_tests = true\npatterns = [\n",
            toml_escape_string(spec.id),
            toml_escape_string(spec.message),
            toml_escape_string(spec.hint)
        ));
        for pat in spec.ast_patterns {
            out.push_str(&format!(
                "  {{ lang = \"rust\", ast = \"{}\" }},\n",
                toml_escape_string(pat)
            ));
        }
        if scopes.is_empty() {
            out.push_str("]\nallowed_scopes = []\n");
        } else {
            out.push_str("]\nallowed_scopes = [\n");
            for s in scopes {
                out.push_str(&format!("  \"{}\",\n", toml_escape_string(&s)));
            }
            out.push_str("]\n");
        }
    }
    Ok(out)
}
