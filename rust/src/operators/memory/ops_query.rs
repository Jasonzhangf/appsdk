//! Query, exact-lookup, and Markdown source-reference resolution for project-memory.

use super::ops_write::import_new_l3;
use super::source_refs::resolve_source_refs;
use super::{
    assert_id, db_path, fail, governance, init_schema, refs, source_digest, sync_index,
    sync_index_rebuild_only, tags, valid_id, CATEGORIES, MEMORY_SCHEMA_VERSION,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub(super) fn open_index(root: &Path, global: bool, path: &Path) -> Connection {
    let connection = Connection::open(path)
        .unwrap_or_else(|_| fail("MEMORY_INDEX_OPEN_FAILED", "run project-memory index"));
    init_schema(&connection);
    let version: Option<String> = connection
        .query_row(
            "SELECT value FROM index_profile WHERE key='schema_version'",
            [],
            |row| row.get(0),
        )
        .optional()
        .unwrap_or_else(|_| fail("MEMORY_INDEX_PROFILE_INVALID", "repair index_profile"));
    match version.as_deref().map(str::parse::<i64>).transpose() {
        Ok(Some(v)) if v == MEMORY_SCHEMA_VERSION => (),
        Ok(None | Some(0)) => {
            sync_index_rebuild_only(root, global).unwrap_or_else(|e| governance::emit_error(e));
        }
        _ => fail(
            "MEMORY_INDEX_VERSION_UNSUPPORTED",
            "check the installed project-memory version",
        ),
    }
    connection
}

pub(super) fn open_scope(root: &Path, global: bool) -> Connection {
    import_new_l3(root, global);
    let path = db_path(root, global);
    if !path.is_file() {
        let _ = sync_index(root, global);
    }
    let connection = open_index(root, global, &path);
    let recorded = connection
        .query_row(
            "SELECT value FROM index_profile WHERE key='source_digest'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .unwrap();
    let expected = source_digest(root, global);
    if recorded.as_deref() != Some(expected.as_str()) {
        drop(connection);
        let _ = sync_index(root, global);
        return Connection::open(path)
            .unwrap_or_else(|_| fail("MEMORY_INDEX_OPEN_FAILED", "run project-memory index"));
    }
    connection
}

fn node_row_to_json(row: &rusqlite::Row<'_>, global: bool) -> rusqlite::Result<Value> {
    let tags_json: String = row.get(4)?;
    Ok(json!({
        "id": row.get::<_, String>(0)?,
        "category": row.get::<_, String>(1)?,
        "title": row.get::<_, String>(2)?,
        "content": row.get::<_, String>(3)?,
        "tags": serde_json::from_str::<Value>(&tags_json).unwrap_or(json!([])),
        "importance": row.get::<_, i64>(5)?,
        "layer": row.get::<_, i64>(6)?,
        "memory_level": row.get::<_, i64>(6)?,
        "updated_at": row.get::<_, String>(7)?,
        "review_status": row.get::<_, String>(8)?,
        "detail_path": row.get::<_, String>(9)?,
        "scope": if global { "global" } else { "project" }
    }))
}

fn query_scope(root: &Path, global: bool, query: &str) -> Vec<Value> {
    if query.trim().is_empty() {
        return all_scope(root, global);
    }
    let connection = open_scope(root, global);
    let pattern = query
        .split_whitespace()
        .map(|token| format!("{}*", token.replace('*', "").replace('"', "")))
        .collect::<Vec<_>>()
        .join(" ");
    let mut statement = connection
        .prepare(
            "SELECT n.id,n.category,n.title,n.content,n.tags_json,n.importance,n.layer,n.updated_at,n.review_status,n.detail_path
             FROM memory_nodes n JOIN fts_entries f ON f.id=n.id
             WHERE fts_entries MATCH ?1 ORDER BY n.importance DESC,n.updated_at DESC LIMIT 50",
        )
        .unwrap();
    let rows = statement
        .query_map(params![pattern], |row| node_row_to_json(row, global))
        .unwrap_or_else(|_| fail("MEMORY_QUERY_FAILED", "use a plain-text query"));
    rows.filter_map(Result::ok).collect()
}

fn all_scope(root: &Path, global: bool) -> Vec<Value> {
    let connection = open_scope(root, global);
    let mut statement = connection
        .prepare(
            "SELECT id,category,title,content,tags_json,importance,layer,updated_at,review_status,detail_path
             FROM memory_nodes ORDER BY importance DESC,updated_at DESC LIMIT 50",
        )
        .unwrap();
    let rows = statement
        .query_map([], |row| node_row_to_json(row, global))
        .unwrap_or_else(|_| fail("MEMORY_QUERY_FAILED", "repair the memory index"));
    rows.filter_map(Result::ok).collect()
}

fn edge_scope(root: &Path, global: bool) -> Vec<Value> {
    let connection = open_scope(root, global);
    let mut statement = connection
        .prepare(
            "SELECT from_id,to_id,relation,edge_type,source,score,model_revision FROM memory_edges",
        )
        .unwrap();
    let rows = statement
        .query_map([], |row| {
            Ok(json!({
                "from_id": row.get::<_, String>(0)?,
                "to_id": row.get::<_, String>(1)?,
                "relation": row.get::<_, String>(2)?,
                "type": row.get::<_, String>(3)?,
                "source": row.get::<_, String>(4)?,
                "score": row.get::<_, Option<f64>>(5)?,
                "model_revision": row.get::<_, Option<String>>(6)?
            }))
        })
        .unwrap_or_else(|_| fail("MEMORY_QUERY_FAILED", "repair the memory relation index"));
    rows.filter_map(Result::ok).collect()
}

fn filter_tags(entries: Vec<Value>, wanted: &[String]) -> Vec<Value> {
    if wanted.is_empty() {
        return entries;
    }
    entries
        .into_iter()
        .filter(|entry| {
            let actual = tags(entry);
            wanted.iter().all(|w| actual.iter().any(|t| t == w))
        })
        .collect()
}

fn merge_query_matches(
    results: &mut Vec<Value>,
    positions: &mut BTreeMap<(String, String), usize>,
    matches: &[Value],
    source: &str,
) {
    for entry in matches {
        let key = (
            entry["scope"].as_str().unwrap().to_string(),
            entry["id"].as_str().unwrap().to_string(),
        );
        if let Some(pos) = positions.get(&key).copied() {
            let result = results[pos].as_object_mut().unwrap();
            let sources = result
                .get_mut("match_sources")
                .unwrap()
                .as_array_mut()
                .unwrap();
            if !sources.iter().any(|v| v == source) {
                sources.push(Value::String(source.to_string()));
            }
            for (field, value) in entry.as_object().unwrap() {
                result.entry(field.clone()).or_insert_with(|| value.clone());
            }
        } else {
            let mut result = entry.clone();
            result["match_sources"] = json!([source]);
            positions.insert(key, results.len());
            results.push(result);
        }
    }
}

fn collect_related_edges(root: &Path, exact: &[Value], all: &[Value]) -> (Vec<Value>, Vec<Value>) {
    let matched_ids: BTreeSet<String> = exact
        .iter()
        .chain(all.iter())
        .filter_map(|e| e.get("id").and_then(Value::as_str))
        .map(ToOwned::to_owned)
        .collect();
    let mut edges = edge_scope(root, false);
    edges.extend(edge_scope(root, true));
    let related: Vec<Value> = edges
        .into_iter()
        .filter(|e| {
            e.get("from_id")
                .and_then(Value::as_str)
                .is_some_and(|id| matched_ids.contains(id))
                || e.get("to_id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| matched_ids.contains(id))
        })
        .collect();
    let declared = related
        .iter()
        .filter(|e| e["relation"] == "declared")
        .cloned()
        .collect();
    let semantic = related
        .iter()
        .filter(|e| e["relation"] == "candidate_semantic" || e["relation"] == "accepted_semantic")
        .cloned()
        .collect();
    (declared, semantic)
}

fn build_next_queries(all: &[Value]) -> Vec<Value> {
    let mut categories: BTreeSet<String> = CATEGORIES.iter().map(|c| (*c).to_string()).collect();
    let mut seen_tags = BTreeSet::new();
    for entry in all {
        if let Some(cat) = entry["category"].as_str() {
            categories.insert(cat.to_string());
        }
        seen_tags.extend(
            entry["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned),
        );
    }
    categories
        .into_iter()
        .chain(seen_tags)
        .take(8)
        .map(Value::String)
        .collect()
}

pub(super) fn query(root: &Path, text: &str, wanted_tags: &[String]) -> Value {
    let mut indexed = all_scope(root, false);
    indexed.extend(all_scope(root, true));
    let exact = if valid_id(text) {
        get(root, text)
            .get("matches")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let exact = filter_tags(exact, wanted_tags);
    let mut all = filter_tags(query_scope(root, false, text), wanted_tags);
    all.extend(filter_tags(query_scope(root, true, text), wanted_tags));
    let lesson_matches: Vec<Value> = all
        .iter()
        .filter(|e| e["category"] == "lesson")
        .cloned()
        .collect();
    let anchors: Vec<Value> = indexed
        .iter()
        .filter(|e| e["layer"] == 1)
        .cloned()
        .collect();
    let (mut results, mut positions) = (Vec::new(), BTreeMap::new());
    merge_query_matches(&mut results, &mut positions, &anchors, "anchors");
    merge_query_matches(&mut results, &mut positions, &exact, "exact");
    merge_query_matches(&mut results, &mut positions, &all, "category");
    merge_query_matches(&mut results, &mut positions, &lesson_matches, "lesson");
    merge_query_matches(&mut results, &mut positions, &all, "keyword");
    let (declared_related, semantic_related) = collect_related_edges(root, &exact, &all);
    let next_queries = build_next_queries(&all);
    json!({
        "query": text,
        "tags": wanted_tags,
        "results": results,
        "declared_related": declared_related,
        "semantic_related": semantic_related,
        "semantic_backend": {"name":"WeMM-Embedding", "status":"candidate-only", "reason":"inference adapter is not configured"},
        "open_details": "use the detail_path returned for each match",
        "next_queries": next_queries
    })
}

fn query_node_by_id(root: &Path, global: bool, id: &str) -> Option<Value> {
    let scope = if global { "global" } else { "project" };
    let connection = open_scope(root, global);
    let mut statement = connection
        .prepare("SELECT id,category,title,content,tags_json,source_refs_json,importance,layer,created_at,updated_at,review_status,detail_path FROM memory_nodes WHERE id=?1")
        .unwrap();
    statement
        .query_row(params![id], |row| {
            let tags_json: String = row.get(4)?;
            let refs_json: String = row.get(5)?;
            Ok(json!({"id":row.get::<_,String>(0)?,"category":row.get::<_,String>(1)?,"title":row.get::<_,String>(2)?,"content":row.get::<_,String>(3)?,"tags":serde_json::from_str::<Value>(&tags_json).unwrap_or(json!([])),"source_refs":serde_json::from_str::<Value>(&refs_json).unwrap_or(json!([])),"importance":row.get::<_,i64>(6)?,"layer":row.get::<_,i64>(7)?,"memory_level":row.get::<_,i64>(7)?,"created_at":row.get::<_,String>(8)?,"updated_at":row.get::<_,String>(9)?,"review_status":row.get::<_,String>(10)?,"detail_path":row.get::<_,String>(11)?,"scope":scope}))
        })
        .optional()
        .unwrap()
}

fn attach_source_refs(
    root: &Path,
    id: &str,
    value: &mut Value,
    has_canonical_refs: &mut bool,
    all_stale: &mut Vec<Value>,
) {
    let source_refs = refs(value);
    if let Some(resolution) = resolve_source_refs(root, id, &source_refs) {
        *has_canonical_refs = true;
        if let Some(items) = resolution.get("stale_references").and_then(Value::as_array) {
            all_stale.extend(items.iter().cloned());
        }
        value["source_navigation"] = resolution;
    }
}

pub(super) fn get(root: &Path, id: &str) -> Value {
    assert_id(id);
    let mut matches = Vec::new();
    let mut has_canonical_refs = false;
    let mut all_stale = Vec::new();
    for global in [false, true] {
        let Some(mut value) = query_node_by_id(root, global, id) else {
            continue;
        };
        if !global {
            attach_source_refs(
                root,
                id,
                &mut value,
                &mut has_canonical_refs,
                &mut all_stale,
            );
        }
        matches.push(value);
    }
    if has_canonical_refs {
        let status = if all_stale.is_empty() {
            "resolved"
        } else {
            "stale-reference"
        };
        json!({"id":id,"matches":matches,"navigation_status":status,"stale_references":all_stale})
    } else {
        json!({"id":id,"matches":matches})
    }
}
