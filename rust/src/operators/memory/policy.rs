// @chip:circuit-pure
//! Pure policy, scoring, and validation rules for local project-memory.

use serde_json::Value;

pub(crate) const CATEGORIES: [&str; 4] = ["plan", "path", "knowledge", "lesson"];
pub(crate) const MEMORY_SCHEMA_VERSION: i64 = 1;
pub(crate) const SKILL_DESCRIPTION_BASE_SLOTS: usize = 8;

// @table:config id=memory.rule_clause_fields hit=all
pub(crate) const RULE_CLAUSE_FIELDS: &[&str] = &[
    "scope",
    "scenario",
    "trigger",
    "allowed_actions",
    "forbidden_actions",
    "state_before",
    "state_after",
    "effects",
    "owner",
    "evidence",
    "governance",
];

// @table:config id=memory.level_labels hit=unique
pub(crate) const LEVEL_LABELS: &[(i64, &str)] = &[
    (1, "reviewed critical"),
    (2, "reviewed reusable"),
    (3, "new or unreviewed"),
];

// @table:config id=memory.text_fields hit=ordered
pub(crate) const TEXT_FIELDS: &[&str] = &[
    "content",
    "text",
    "summary",
    "lesson",
    "decision",
    "observation",
];

pub(crate) fn is_valid_category(cat: &str) -> bool {
    table_engine::find_rule(&CATEGORIES, |c| *c == cat)
        .ok()
        .flatten()
        .is_some()
}

pub(crate) fn level_label(level: i64) -> &'static str {
    table_engine::find_rule(LEVEL_LABELS, |row| row.0 == level)
        .ok()
        .flatten()
        .map(|row| row.1)
        .unwrap_or("new or unreviewed")
}

pub(crate) fn has_nonempty_review_evidence(value: &Value) -> bool {
    value
        .get("review_evidence")
        .and_then(Value::as_array)
        .is_some_and(|evidence| {
            table_engine::decide(
                evidence,
                table_engine::Mode::Ordered,
                |item| item.as_str().is_some_and(|s| !s.is_empty()),
                |_| Ok(true),
            )
            .is_ok()
        })
}

pub(crate) fn review_status_of(value: &Value) -> &'static str {
    let is_reviewed = value.get("review_status").and_then(Value::as_str) == Some("reviewed")
        && has_nonempty_review_evidence(value);
    is_reviewed.then_some("reviewed").unwrap_or("unreviewed")
}

pub(crate) fn memory_level_of(value: &Value) -> i64 {
    let candidate = value
        .get("memory_level")
        .or_else(|| value.get("level"))
        .or_else(|| value.get("layer"))
        .and_then(Value::as_i64)
        .filter(|level| (1..=3).contains(level))
        .unwrap_or(3);
    (review_status_of(value) == "reviewed")
        .then_some(candidate)
        .unwrap_or(3)
}

pub(crate) fn is_rule_value(value: &Value) -> bool {
    value.get("entry_kind").and_then(Value::as_str) == Some("rule")
        || value
            .get("rule_control")
            .is_some_and(|control| !control.is_null())
}

pub(crate) fn is_nonempty_str(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.trim().is_empty())
}

pub(crate) fn is_review_request_valid(status: &str, level: i64, evidence: &[String]) -> bool {
    status == "reviewed"
        && (1..=3).contains(&level)
        && table_engine::decide(
            evidence,
            table_engine::Mode::Ordered,
            |s| !s.trim().is_empty(),
            |_| Ok(true),
        )
        .is_ok()
}

pub(crate) fn is_approval_envelope_valid(
    approval: &Value,
    entry: &Value,
    scope: &Value,
    revision: &Value,
) -> bool {
    approval["scope"] == *scope
        && approval["entry_id"] == entry["id"]
        && approval["revision"] == *revision
        && approval["role"] == "user"
        && approval["state"] == "approved"
        && is_nonempty_str(&approval["source"])
        && is_nonempty_str(&approval["text"])
}

pub(crate) fn is_clause_field_present(val: &Value) -> bool {
    val.as_array()
        .map(|a| a.iter().all(is_nonempty_str))
        .or_else(|| val.as_object().map(|o| !o.is_empty()))
        .unwrap_or_else(|| is_nonempty_str(val))
}

pub(crate) fn is_clause_complete(clause: &Value) -> bool {
    RULE_CLAUSE_FIELDS
        .iter()
        .all(|k| is_clause_field_present(&clause[*k]))
}

pub(crate) fn is_canonical_repo_source_ref_pure(reference: &str) -> bool {
    let path_part = reference.split('#').next().unwrap_or("");
    let bad_prefix = path_part.is_empty()
        || path_part.starts_with('/')
        || path_part.starts_with('~')
        || path_part.contains("://")
        || path_part.starts_with("memory:");
    let has_bad_comp = std::path::Path::new(path_part).components().any(|c| {
        matches!(
            c,
            std::path::Component::ParentDir
                | std::path::Component::RootDir
                | std::path::Component::Prefix(_)
        )
    });
    !bad_prefix && !has_bad_comp && std::path::Path::new(path_part).extension().is_some()
}

pub(crate) fn markdown_heading(value: &str) -> String {
    value
        .replace('\n', " ")
        .replace('\r', " ")
        .replace('#', "\\#")
}

pub(crate) fn detail_filename(id: &str) -> String {
    id.replace('/', "%2F")
}

pub(crate) fn detail_relative_path(id: &str, level: i64) -> String {
    format!("L{}/{}.md", level, detail_filename(id))
}
