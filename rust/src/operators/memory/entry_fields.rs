//! Entry field extractors and edge parsers for project-memory.

use super::{assert_id, fail, TEXT_FIELDS};
use serde_json::Value;

pub(super) fn str_field<'a>(value: &'a Value, key: &str, default: &'a str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or(default)
}

pub(super) fn category_of(value: &Value) -> &str {
    str_field(value, "category", "knowledge")
}

pub(super) fn str_array_field(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|vs| {
            vs.iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

fn extract_string_list(value: &Value, keys: &[&str]) -> Vec<String> {
    let mut out = keys
        .iter()
        .find_map(|key| value.get(*key).map(|_| *key))
        .map(|key| str_array_field(value, key))
        .unwrap_or_default();
    out.sort();
    out.dedup();
    out
}

pub(super) fn tags(value: &Value) -> Vec<String> {
    extract_string_list(value, &["tags"])
}

pub(super) fn refs(value: &Value) -> Vec<String> {
    extract_string_list(value, &["source_refs", "sources"])
}

pub(super) fn entry_id(value: &Value) -> String {
    value
        .get("id")
        .or_else(|| value.get("memory_id"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| fail("MEMORY_ENTRY_ID_REQUIRED", "declare id or memory_id"))
        .to_string()
}

pub(super) fn entry_text(value: &Value) -> String {
    for key in TEXT_FIELDS {
        if let Some(text) = value
            .get(key)
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
        {
            return text.to_string();
        }
    }
    fail("MEMORY_ENTRY_CONTENT_REQUIRED", "declare content or text")
}

pub(super) fn edge_values(value: &Value) -> Vec<(String, String, Option<f64>, Option<String>)> {
    let mut edges = Vec::new();
    for (key, relation) in [
        ("related_ids", "declared"),
        ("relations", "declared"),
        ("semantic_relations", "candidate_semantic"),
    ] {
        let Some(values) = value.get(key).and_then(Value::as_array) else {
            continue;
        };
        for related in values {
            let (target, edge_type, score, model_revision) = if let Some(target) = related.as_str()
            {
                (target.to_string(), "related_to".to_string(), None, None)
            } else {
                let target = related
                    .get("to_id")
                    .or_else(|| related.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| fail("MEMORY_EDGE_INVALID", "declare a target memory ID"))
                    .to_string();
                (
                    target,
                    related
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("related_to")
                        .to_string(),
                    related.get("score").and_then(Value::as_f64),
                    related
                        .get("model_revision")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned),
                )
            };
            assert_id(&target);
            edges.push((
                target,
                format!("{relation}:{edge_type}"),
                score,
                model_revision.or_else(|| {
                    (relation == "candidate_semantic").then(|| "unconfigured".to_string())
                }),
            ));
        }
    }
    edges
}
