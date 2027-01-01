//! Markdown index projection generator (`memory/index.md`).

use super::policy::{detail_relative_path, level_label, markdown_heading};
use super::{
    atomic_write_result, entry_id, home_dir, memory_dir, memory_level, tags, MemoryError,
    CATEGORIES, SKILL_DESCRIPTION_BASE_SLOTS,
};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn append_level_section(text: &mut String, entries: &[Value], level: i64) {
    text.push_str(&format!("## Level {} — {}\n\n", level, level_label(level)));
    let mut count = 0;
    for entry in entries.iter().filter(|entry| memory_level(entry) == level) {
        let id = entry_id(entry);
        let title = entry.get("title").and_then(Value::as_str).unwrap_or(&id);
        let detail = detail_relative_path(&id, level);
        let entry_tags = tags(entry);
        let tag_str = if entry_tags.is_empty() {
            "_none_".to_string()
        } else {
            entry_tags
                .into_iter()
                .map(|tag| format!("`{tag}`"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        text.push_str(&format!(
            "### {}\n- tags: {}\n- details: [{}]({})\n\n",
            markdown_heading(title),
            tag_str,
            detail,
            detail
        ));
        count += 1;
    }
    if count == 0 {
        text.push_str("_Empty._\n\n");
    }
}

fn append_skill_candidates(text: &mut String, entries: &[Value]) {
    text.push_str("## Skill description candidates\n\n");
    text.push_str(
        "Base budget: 8 lines. Copy the compact lines into the project Skill `description` after manual architecture deduplication. Fill level 1 first; use level 2, then level 3, only for remaining slots.\n\n",
    );
    let mut candidate_count = 0;
    let selected = (1..=3)
        .flat_map(|level| {
            entries
                .iter()
                .filter(move |entry| memory_level(entry) == level)
                .map(move |entry| (level, entry))
        })
        .take(SKILL_DESCRIPTION_BASE_SLOTS);
    for (level, entry) in selected {
        let id = entry_id(entry);
        let title = entry.get("title").and_then(Value::as_str).unwrap_or(&id);
        let kind = entry
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or("knowledge");
        let entry_tags = tags(entry);
        let tag_text = if entry_tags.is_empty() {
            "no-tag".to_string()
        } else {
            entry_tags.join(",")
        };
        text.push_str(&format!(
            "- L{}: {} ({}) [{}] -> {}\n",
            level,
            markdown_heading(title),
            kind,
            tag_text,
            detail_relative_path(&id, level)
        ));
        candidate_count += 1;
    }
    if candidate_count == 0 {
        text.push_str("- _No reviewed or searchable entries yet._\n");
    }
    text.push('\n');
}

pub(super) fn write_memory_index(
    root: &Path,
    global: bool,
    entries: &[Value],
) -> Result<PathBuf, MemoryError> {
    let path = if global {
        home_dir().join("global/index.md")
    } else {
        memory_dir(root).join("index.md")
    };
    let mut text = String::from("# Memory Index\n\n");
    text.push_str(
        "Index stores short titles, tags, and detail paths. Open the linked Markdown detail for content.\n\n",
    );
    text.push_str("## Raw sources\n\n");
    for category in CATEGORIES {
        text.push_str(&format!(
            "- [{}]({}.jsonl)\n",
            category[..1].to_uppercase() + &category[1..],
            category
        ));
    }
    text.push('\n');
    for level in 1..=3 {
        append_level_section(&mut text, entries, level);
    }
    append_skill_candidates(&mut text, entries);
    atomic_write_result(&path, &text)?;
    Ok(path)
}
