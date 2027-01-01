//! Markdown detail parsing helpers for project-memory.

use super::{fail, DETAIL_END_MARKER, DETAIL_MARKER_PREFIX};
use serde_json::{json, Value};

fn parse_code_values(value: &str) -> Vec<String> {
    value
        .split('`')
        .enumerate()
        .filter(|(index, _)| index % 2 == 1)
        .map(|(_, value)| value.to_string())
        .filter(|value| !value.is_empty())
        .collect()
}

fn parse_metadata_marker(text: &str) -> Option<Value> {
    let first = text.lines().next()?;
    let json_text = first
        .strip_prefix(DETAIL_MARKER_PREFIX)
        .and_then(|value| value.strip_suffix(" -->"))?;
    let value: Value = serde_json::from_str(json_text).unwrap_or_else(|_| {
        fail(
            "MEMORY_DETAIL_INVALID",
            "repair the project-memory metadata marker",
        )
    });
    if !value.is_object() {
        fail(
            "MEMORY_DETAIL_INVALID",
            "project-memory metadata must be a JSON object",
        );
    }
    Some(value)
}

fn extract_heading(text: &str) -> (String, usize) {
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let line_text = line
            .strip_suffix('\n')
            .unwrap_or(line)
            .trim_end_matches('\r');
        if let Some(title) = line_text.strip_prefix("# ") {
            return (title.replace("\\#", "#"), offset + line.len());
        }
        offset += line.len();
    }
    fail(
        "MEMORY_DETAIL_INVALID",
        "add a Markdown level-one title to the detail file",
    )
}

fn find_body_end<'a>(text: &'a str, body_start: usize) -> (usize, Option<&'a str>) {
    let marked_end = text[body_start..]
        .split_inclusive('\n')
        .scan(body_start, |offset, line| {
            let line_start = *offset;
            *offset += line.len();
            Some((line_start, line))
        })
        .find_map(|(line_start, line)| {
            let line_text = line
                .strip_suffix('\n')
                .unwrap_or(line)
                .trim_end_matches('\r');
            (line_text == DETAIL_END_MARKER).then_some(line_start)
        });
    if let Some(end) = marked_end {
        return (end, None);
    }
    let remainder = &text[body_start..];
    let separator = remainder.find("\n---\n").unwrap_or_else(|| {
        fail(
            "MEMORY_DETAIL_UNSUPPORTED",
            "use an exported project-memory detail or migrate the raw JSONL source",
        )
    });
    (
        body_start + separator,
        Some(&remainder[separator + "\n---\n".len()..]),
    )
}

fn apply_footer_line(value: &mut Value, line: &str) {
    let Some((key, raw)) = line
        .strip_prefix("- ")
        .and_then(|rest| rest.split_once(": "))
    else {
        return;
    };
    let parsed = match key {
        "id" => parse_code_values(raw).into_iter().next().map(Value::String),
        "tags" | "source_refs" => Some(Value::Array(
            parse_code_values(raw)
                .into_iter()
                .map(Value::String)
                .collect(),
        )),
        "memory_level" => raw
            .trim()
            .parse::<i64>()
            .ok()
            .map(|l| Value::Number(l.into())),
        "review_status" => Some(Value::String(raw.trim_matches('`').to_string())),
        _ => None,
    };
    if let Some(v) = parsed {
        value[key] = v;
    }
}

fn normalize_body_content(
    text: &str,
    body_start: usize,
    body_end: usize,
    has_footer: bool,
) -> String {
    let mut content = text[body_start..body_end].to_string();
    if content.starts_with('\n') {
        content.remove(0);
    }
    if has_footer {
        content = content.trim_end_matches('\n').to_string();
    } else if content.ends_with('\n') {
        content.pop();
    }
    if content.is_empty() {
        fail(
            "MEMORY_ENTRY_CONTENT_REQUIRED",
            "add non-empty Markdown detail content",
        );
    }
    content
}

pub(super) fn parse_detail_text(text: &str) -> Value {
    let metadata = parse_metadata_marker(text);
    let (title, body_start) = extract_heading(text);
    let (body_end, legacy_footer) = find_body_end(text, body_start);
    let content = normalize_body_content(text, body_start, body_end, legacy_footer.is_some());
    let mut value = metadata.unwrap_or_else(|| json!({}));
    if let Some(footer) = legacy_footer {
        for line in footer.lines() {
            apply_footer_line(&mut value, line);
        }
    }
    if value.get("id").and_then(Value::as_str).is_none() {
        fail(
            "MEMORY_DETAIL_INVALID",
            "exported detail metadata must contain an id",
        );
    }
    value["title"] = Value::String(title);
    value["content"] = Value::String(content);
    value
}
