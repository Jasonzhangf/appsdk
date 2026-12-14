use super::*;

fn generated_id(value: &Value) -> String {
    let title = value.get("title").and_then(Value::as_str).unwrap_or("");
    let content = entry_text(value);
    let seed = format!("{}\0{}\0{}", title, content, tags(value).join("\0"));
    format!("memory-{}", &digest(&seed)[7..23])
}

fn ensure_entry_id(mut value: Value) -> Value {
    if value.get("id").and_then(Value::as_str).is_none() {
        value["id"] = Value::String(generated_id(&value));
    }
    value
}

fn with_entry_receipt(mut result: Value, value: &Value, global: bool) -> Value {
    let level = result
        .get("memory_level")
        .and_then(Value::as_i64)
        .unwrap_or_else(|| memory_level(value));
    result["write_mode"] = json!("one_shot");
    result["memory_level"] = json!(level);
    if result.get("review_status").is_none() {
        result["review_status"] = json!(review_status(value));
    }
    if result.get("detail_path").is_none() {
        result["detail_path"] = json!(detail_display_path(global, &entry_id(value), level));
    }
    result
}

fn write_entry_with_review(
    root: &Path,
    global: bool,
    value: Value,
    reviewed: Option<(i64, Vec<String>)>,
) -> Value {
    let review = reviewed.map(|(level, evidence)| governance::ReviewRequest {
        status: "reviewed".into(),
        level,
        evidence,
    });
    match governance::submit_change(root, global, ensure_entry_id(value), review, false, false) {
        Ok(result) => result,
        Err(error) => governance::emit_error(error),
    }
}

fn review_from_value(value: &Value) -> Option<governance::ReviewRequest> {
    let review = value.get("memory_review")?;
    let status = review.get("status").and_then(Value::as_str)?;
    let level = review.get("level").and_then(Value::as_i64)?;
    let evidence = review
        .get("evidence")
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Some(governance::ReviewRequest {
        status: status.to_string(),
        level,
        evidence,
    })
}

pub(super) fn write_entry(root: &Path, global: bool, value: Value) -> Value {
    let review = review_from_value(&value);
    let value = ensure_entry_id(value);
    match governance::submit_change(root, global, value.clone(), review, true, false) {
        Ok(result) => with_entry_receipt(result, &value, global),
        Err(error) => governance::emit_error(error),
    }
}

pub(super) fn write_entries(
    root: &Path,
    global: bool,
    entries: Vec<Value>,
) -> Result<Value, MemoryError> {
    let changes = entries
        .into_iter()
        .map(|value| {
            let review = review_from_value(&value);
            governance::MemoryChange {
                allow_approval: true,
                force_rule: false,
                patch: ensure_entry_id(value),
                review,
            }
        })
        .collect();
    governance::submit_batch(root, global, changes)
}

// Ingest additions before any projection can hide them. Existing IDs remain
// canonical raw history; intentional edits still use the explicit import path.
pub(super) fn import_new_l3(root: &Path, global: bool) -> bool {
    assert_memory_dir(root);
    let existing = effective_entries_for_scope(root, global)
        .iter()
        .map(entry_id)
        .collect::<BTreeSet<_>>();
    let entries = read_selected_details(root, global, true)
        .into_iter()
        .filter(|entry| !existing.contains(&entry_id(entry)))
        .collect::<Vec<_>>();
    // Validate the whole batch before appending or regenerating any detail.
    for entry in &entries {
        assert_id(&entry_id(entry));
        if entry
            .get("category")
            .is_some_and(|value| !value.is_string())
        {
            fail(
                "MEMORY_DETAIL_INVALID",
                "detail metadata category must be a string",
            );
        }
        category(
            entry
                .get("category")
                .and_then(Value::as_str)
                .unwrap_or("knowledge"),
        );
    }
    let changed = !entries.is_empty();
    let changes = entries
        .into_iter()
        .map(|mut entry| {
            entry = ensure_entry_id(entry);
            entry["memory_level"] = json!(3);
            entry["review_status"] = json!("unreviewed");
            entry["review_evidence"] = json!([]);
            entry.as_object_mut().unwrap().remove("memory_review");
            governance::MemoryChange {
                allow_approval: false,
                force_rule: false,
                patch: entry,
                review: None,
            }
        })
        .collect();
    if changed {
        match governance::submit_batch(root, global, changes) {
            Ok(result) if result.get("committed") == Some(&Value::Bool(true)) => true,
            Ok(_) => false,
            Err(error) => governance::emit_error(error),
        }
    } else {
        false
    }
}

fn changed_prefix(result: &Value) -> Vec<Value> {
    result
        .get("updates")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| vec![result.clone()])
}

fn review_changes(updates: Vec<Value>) -> Vec<governance::MemoryChange> {
    updates
        .into_iter()
        .map(|value| {
            let review = value.get("memory_review").and_then(|review| {
                let level = review.get("level").and_then(Value::as_i64)?;
                let evidence = review
                    .get("evidence")
                    .and_then(Value::as_array)?
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect::<Vec<_>>();
                Some(governance::ReviewRequest {
                    status: "reviewed".into(),
                    level,
                    evidence,
                })
            });
            governance::MemoryChange {
                allow_approval: false,
                force_rule: false,
                patch: value,
                review,
            }
        })
        .collect()
}

fn review_result(root: &Path, updates: Vec<Value>, run_id: &str) -> Value {
    let result = match governance::submit_batch(root, false, review_changes(updates)) {
        Ok(result) => result,
        Err(error) => governance::emit_error(error),
    };
    json!({
        "status":"multiple_updates",
        "run_id":run_id,
        "checked":true,
        "review_recorded":true,
        "promotion_applied":false,
        "reason":"user_approval_required",
        "updates":changed_prefix(&result),
        "index_updated":true
    })
}

fn open_index(root: &Path, global: bool, path: &Path) -> Connection {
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

fn open_scope(root: &Path, global: bool) -> Connection {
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
    let rows = statement.query_map(params![pattern], |row| {
        let tags_json: String = row.get(4)?;
        Ok(json!({
            "id": row.get::<_, String>(0)?, "category": row.get::<_, String>(1)?,
            "title": row.get::<_, String>(2)?, "content": row.get::<_, String>(3)?,
            "tags": serde_json::from_str::<Value>(&tags_json).unwrap_or(json!([])),
            "importance": row.get::<_, i64>(5)?, "layer": row.get::<_, i64>(6)?,
            "memory_level": row.get::<_, i64>(6)?,
            "review_status": row.get::<_, String>(8)?,
            "detail_path": row.get::<_, String>(9)?,
            "updated_at": row.get::<_, String>(7)?, "scope": if global { "global" } else { "project" }
        }))
    }).unwrap_or_else(|_| fail("MEMORY_QUERY_FAILED", "use a plain-text query"));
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
        .query_map([], |row| {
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
                "review_status": row.get::<_, String>(8)?,
                "detail_path": row.get::<_, String>(9)?,
                "updated_at": row.get::<_, String>(7)?,
                "scope": if global { "global" } else { "project" }
            }))
        })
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
            wanted
                .iter()
                .all(|wanted| actual.iter().any(|tag| tag == wanted))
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
        let id = entry["id"].as_str().unwrap();
        let scope = entry["scope"].as_str().unwrap();
        let key = (scope.to_string(), id.to_string());
        if let Some(position) = positions.get(&key).copied() {
            let result = results[position].as_object_mut().unwrap();
            let sources = result
                .get_mut("match_sources")
                .unwrap()
                .as_array_mut()
                .unwrap();
            if !sources.iter().any(|value| value == source) {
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

fn query(root: &Path, text: &str, wanted_tags: &[String]) -> Value {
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
    let project = filter_tags(query_scope(root, false, text), wanted_tags);
    let global = filter_tags(query_scope(root, true, text), wanted_tags);
    let mut all = project.clone();
    all.extend(global.clone());
    let lesson_matches = all
        .iter()
        .filter(|entry| entry["category"] == "lesson")
        .cloned()
        .collect::<Vec<_>>();
    let anchors = indexed
        .iter()
        .filter(|entry| entry["layer"] == 1)
        .cloned()
        .collect::<Vec<_>>();
    let mut results = Vec::new();
    let mut positions = BTreeMap::new();
    merge_query_matches(&mut results, &mut positions, &anchors, "anchors");
    merge_query_matches(&mut results, &mut positions, &exact, "exact");
    merge_query_matches(&mut results, &mut positions, &all, "category");
    merge_query_matches(&mut results, &mut positions, &lesson_matches, "lesson");
    merge_query_matches(&mut results, &mut positions, &all, "keyword");
    let mut matched_ids = exact
        .iter()
        .filter_map(|entry| entry.get("id").and_then(Value::as_str))
        .map(ToOwned::to_owned)
        .collect::<BTreeSet<_>>();
    matched_ids.extend(
        all.iter()
            .filter_map(|entry| entry.get("id").and_then(Value::as_str))
            .map(ToOwned::to_owned),
    );
    let mut edges = edge_scope(root, false);
    edges.extend(edge_scope(root, true));
    let related = edges
        .into_iter()
        .filter(|edge| {
            edge.get("from_id")
                .and_then(Value::as_str)
                .is_some_and(|id| matched_ids.contains(id))
                || edge
                    .get("to_id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| matched_ids.contains(id))
        })
        .collect::<Vec<_>>();
    let declared_related = related
        .iter()
        .filter(|edge| edge["relation"] == "declared")
        .cloned()
        .collect::<Vec<_>>();
    let semantic_related = related
        .iter()
        .filter(|edge| {
            edge["relation"] == "candidate_semantic" || edge["relation"] == "accepted_semantic"
        })
        .cloned()
        .collect::<Vec<_>>();
    let mut categories = CATEGORIES
        .iter()
        .map(|category| (*category).to_string())
        .collect::<BTreeSet<_>>();
    let mut tags = BTreeSet::new();
    for entry in &all {
        if let Some(cat) = entry["category"].as_str() {
            categories.insert(cat.to_string());
        }
        if let Some(values) = entry["tags"].as_array() {
            for tag in values.iter().filter_map(Value::as_str) {
                tags.insert(tag.to_string());
            }
        }
    }
    let next_queries = categories
        .into_iter()
        .chain(tags)
        .take(8)
        .map(Value::String)
        .collect::<Vec<_>>();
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

fn is_canonical_repo_source_ref(reference: &str) -> bool {
    let path_part = reference.split('#').next().unwrap_or("");
    if path_part.is_empty()
        || path_part.starts_with('/')
        || path_part.starts_with('~')
        || path_part.contains("://")
        || path_part.starts_with("memory:")
    {
        return false;
    }
    let path = Path::new(path_part);
    if path.components().any(|component| {
        matches!(
            component,
            std::path::Component::ParentDir
                | std::path::Component::RootDir
                | std::path::Component::Prefix(_)
        )
    }) {
        return false;
    }
    path.extension().is_some()
}

fn markdown_heading_slugs(contents: &str) -> BTreeSet<String> {
    let mut slugs = BTreeSet::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut fence: Option<(char, usize)> = None;
    for line in contents.lines() {
        let leading_spaces = line.bytes().take_while(|b| *b == b' ').count();
        if leading_spaces > 3 {
            continue;
        }
        let candidate = &line[leading_spaces..];
        if candidate.starts_with('\t') {
            continue;
        }
        if let Some((fc, open_len)) = fence {
            if candidate.starts_with(fc) {
                let count = candidate.chars().take_while(|&c| c == fc).count();
                if count >= open_len && candidate[count..].trim().is_empty() {
                    fence = None;
                }
            }
            continue;
        }
        if candidate.starts_with("```") || candidate.starts_with("~~~") {
            let fc = candidate.chars().next().unwrap();
            let count = candidate.chars().take_while(|&c| c == fc).count();
            if fc == '~' || !candidate[count..].contains('`') {
                fence = Some((fc, count));
            }
            continue;
        }
        let hashes = candidate.chars().take_while(|&c| c == '#').count();
        if !(1..=6).contains(&hashes) {
            continue;
        }
        let rest = &candidate[hashes..];
        if !rest.starts_with(' ') && !rest.starts_with('\t') {
            continue;
        }
        let heading = rest.trim().trim_end_matches('#').trim();
        let mut base = String::new();
        for ch in heading.chars() {
            if ch == ' ' {
                base.push('-');
            } else if ch == '-' || ch == '_' || ch.is_alphanumeric() {
                for lower in ch.to_lowercase() {
                    base.push(lower);
                }
            }
        }
        if base.is_empty() {
            continue;
        }
        let count = counts.entry(base.clone()).or_insert(0);
        let slug = if *count == 0 {
            base
        } else {
            format!("{base}-{}", *count)
        };
        *count += 1;
        slugs.insert(slug);
    }
    slugs
}

fn resolve_source_refs(root: &Path, id: &str, source_refs: &[String]) -> Option<Value> {
    let canonical = source_refs
        .iter()
        .filter(|reference| is_canonical_repo_source_ref(reference))
        .collect::<Vec<_>>();
    if canonical.is_empty() {
        return None;
    }
    let mut resolved = Vec::new();
    let mut stale = Vec::new();
    for reference in canonical {
        let (rel_path, anchor) = reference
            .split_once('#')
            .map_or((reference.as_str(), None), |(path, anchor)| {
                (path, Some(anchor))
            });
        let target = root.join(rel_path);
        if !target.is_file() {
            stale.push(json!({
                "diagnostic": "stale-reference",
                "id": id,
                "ref": reference,
                "path": rel_path,
                "anchor": anchor,
                "status": "stale-reference",
                "reason": "missing target file"
            }));
            continue;
        }
        if let Some(anchor_name) = anchor {
            let is_markdown = Path::new(rel_path)
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
            if is_markdown {
                let anchor_found = fs::read_to_string(&target)
                    .map(|text| markdown_heading_slugs(&text).contains(anchor_name))
                    .unwrap_or(false);
                if !anchor_found {
                    stale.push(json!({
                        "diagnostic": "stale-reference",
                        "id": id,
                        "ref": reference,
                        "path": rel_path,
                        "anchor": anchor_name,
                        "status": "stale-reference",
                        "reason": "missing target anchor"
                    }));
                    continue;
                }
            }
        }
        resolved.push(json!({
            "id": id,
            "ref": reference,
            "path": rel_path,
            "anchor": anchor,
            "status": "resolved"
        }));
    }
    Some(json!({
        "status": if stale.is_empty() { "resolved" } else { "stale-reference" },
        "resolved_refs": resolved,
        "stale_references": stale
    }))
}

fn get(root: &Path, id: &str) -> Value {
    assert_id(id);
    let mut matches = Vec::new();
    let mut has_canonical_refs = false;
    let mut all_stale = Vec::new();
    for global in [false, true] {
        let connection = open_scope(root, global);
        let mut statement = connection.prepare("SELECT id,category,title,content,tags_json,source_refs_json,importance,layer,created_at,updated_at,review_status,detail_path FROM memory_nodes WHERE id=?1").unwrap();
        let value = statement.query_row(params![id], |row| {
            let tags_json: String = row.get(4)?;
            let refs_json: String = row.get(5)?;
            Ok(json!({"id":row.get::<_,String>(0)?,"category":row.get::<_,String>(1)?,"title":row.get::<_,String>(2)?,"content":row.get::<_,String>(3)?,"tags":serde_json::from_str::<Value>(&tags_json).unwrap_or(json!([])),"source_refs":serde_json::from_str::<Value>(&refs_json).unwrap_or(json!([])),"importance":row.get::<_,i64>(6)?,"layer":row.get::<_,i64>(7)?,"memory_level":row.get::<_,i64>(7)?,"created_at":row.get::<_,String>(8)?,"updated_at":row.get::<_,String>(9)?,"review_status":row.get::<_,String>(10)?,"detail_path":row.get::<_,String>(11)?,"scope":if global {"global"} else {"project"}}))
        }).optional().unwrap();
        if let Some(mut value) = value {
            if !global {
                let source_refs = refs(&value);
                if let Some(resolution) = resolve_source_refs(root, id, &source_refs) {
                    has_canonical_refs = true;
                    if let Some(items) =
                        resolution.get("stale_references").and_then(Value::as_array)
                    {
                        all_stale.extend(items.iter().cloned());
                    }
                    value["source_navigation"] = resolution;
                }
            }
            matches.push(value);
        }
    }
    if has_canonical_refs {
        json!({
            "id": id,
            "matches": matches,
            "navigation_status": if all_stale.is_empty() { "resolved" } else { "stale-reference" },
            "stale_references": all_stale
        })
    } else {
        json!({"id": id, "matches": matches})
    }
}

fn review(root: &Path, run_id: &str) -> Value {
    assert_id(run_id);
    let collab_home = collab_home_dir();
    let path = collab_home.join("runs").join(run_id).join("notes.jsonl");
    if !path.is_file() {
        fail(
            "MEMORY_RUN_NOT_FOUND",
            "provide a completed run ID with notes.jsonl",
        );
    }
    let mut updates = Vec::new();
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|_| fail("MEMORY_RUN_INVALID", "repair the run notes"));
    for (index, line) in text.lines().enumerate() {
        let note: Value = serde_json::from_str(line)
            .unwrap_or_else(|_| fail("MEMORY_RUN_INVALID", "repair the run notes JSONL"));
        let Some(memory) = note.get("memory").or_else(|| note.get("memory_update")) else {
            continue;
        };
        let mut value = memory.clone();
        let cat = value
            .get("category")
            .and_then(Value::as_str)
            .or_else(|| note.get("category").and_then(Value::as_str))
            .unwrap_or("lesson");
        category(cat);
        value["category"] = Value::String(cat.to_string());
        if value.get("id").is_none() {
            value["id"] = Value::String(format!("{}-{}", run_id, index + 1));
        }
        if value.get("source_refs").is_none() {
            value["source_refs"] = json!([format!(
                "{}/runs/{}/notes.jsonl#{}",
                collab_home_display(),
                run_id,
                index + 1
            )]);
        }
        let review = note
            .get("memory_review")
            .or_else(|| memory.get("memory_review"));
        if let Some(review) = review {
            let status = review.get("status").and_then(Value::as_str);
            let level = review.get("level").and_then(Value::as_i64);
            let evidence = review
                .get("evidence")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(ToOwned::to_owned)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if status == Some("reviewed") && matches!(level, Some(1 | 2)) && !evidence.is_empty() {
                value["memory_review"] =
                    json!({"status":"reviewed","level":level,"evidence":evidence});
            }
        }
        updates.push(value);
    }
    if updates.is_empty() {
        return json!({"status":"no_update","run_id":run_id,"checked":true,"reason":"no explicit memory candidates in run notes","index_updated":false});
    }
    review_result(root, updates, run_id)
}

fn read_json_object(path: &str, code: &str, next: &str) -> Value {
    let text = fs::read_to_string(path).unwrap_or_else(|_| fail(code, next));
    let value: Value = serde_json::from_str(&text).unwrap_or_else(|_| fail(code, next));
    if value.is_object() {
        value
    } else {
        fail(code, next)
    }
}

pub(super) fn is_rule_value(value: &Value) -> bool {
    value.get("entry_kind").and_then(Value::as_str) == Some("rule")
        || value
            .get("rule_control")
            .is_some_and(|control| !control.is_null())
}

fn promote_with_approval(
    root: &Path,
    global: bool,
    id: &str,
    level: i64,
    evidence: Vec<String>,
    approval: Option<Value>,
) -> Value {
    assert_id(id);
    if !matches!(level, 1 | 2) || evidence.is_empty() {
        fail(
            "MEMORY_REVIEW_INVALID",
            "use level 1 or 2 with at least one review evidence reference",
        );
    }
    let current = effective_entries_for_scope(root, global)
        .into_iter()
        .find(|entry| entry_id(entry) == id)
        .unwrap_or_else(|| {
            fail(
                "MEMORY_ENTRY_NOT_FOUND",
                "query or create the memory before promotion",
            )
        });
    if !is_rule_value(&current) {
        let review = json!({"status":"reviewed","level":level,"evidence":evidence});
        let next = json!({
            "id": id,
            "category": current.get("category").cloned().unwrap_or_else(|| json!("knowledge")),
            "memory_review": review,
        });
        return json!({
            "status":"reviewed",
            "id":id,
            "level":level,
            "result":write_entry_with_review(root, global, next, Some((level, evidence)))
        });
    }
    let mut patch = json!({
        "id": id,
        "memory_review": {"status":"reviewed","level":level,"evidence":evidence},
    });
    if let Some(approval) = approval {
        patch["rule_control"] = json!({"approval": approval});
    }
    let result = match governance::submit_change(
        root,
        global,
        patch,
        Some(governance::ReviewRequest {
            status: "reviewed".into(),
            level,
            evidence,
        }),
        true,
        true,
    ) {
        Ok(result) => result,
        Err(error) => governance::emit_error(error),
    };
    json!({"status":"reviewed","id":id,"level":level,"result":result})
}

pub(super) fn compact(root: &Path) -> Value {
    let entries = effective_entries_for_scope(root, false);
    let mut counts = BTreeMap::new();
    for category in CATEGORIES {
        counts.insert(
            category,
            entries
                .iter()
                .filter(|entry| entry.get("category").and_then(Value::as_str) == Some(category))
                .count(),
        );
    }
    let index = sync_index(root, false);
    json!({"accepted":true,"compressed":true,"raw_sources_retained":true,"tag_union_preserved":true,"source_events_unchanged":true,"categories":counts,"index":index})
}

fn verify(root: &Path) -> Value {
    let mut scopes = Vec::new();
    let mut ok = true;
    let mut project_schema_version = None;
    for global in [false, true] {
        if import_new_l3(root, global) {
            sync_index(root, global);
        }
        let path = db_path(root, global);
        let expected_entries = effective_entries_for_scope(root, global);
        let expected_digest = source_digest(root, global);
        let Some(connection) = path.is_file().then(|| open_index(root, global, &path)) else {
            let empty_scope = expected_entries.is_empty();
            ok &= empty_scope;
            scopes.push(json!({"scope":if global {"global"} else {"project"},"status":if empty_scope {"absent"} else {"missing"},"nodes":0,"fts_entries":0,"expected_nodes":expected_entries.len(),"source_consistent":empty_scope,"schema_version":Value::Null,"expected_schema_version":MEMORY_SCHEMA_VERSION,"schema_version_consistent":Value::Null}));
            continue;
        };
        let nodes: i64 = connection
            .query_row("SELECT count(*) FROM memory_nodes", [], |row| row.get(0))
            .unwrap();
        let fts: i64 = connection
            .query_row("SELECT count(*) FROM fts_entries", [], |row| row.get(0))
            .unwrap();
        let recorded_digest: Option<String> = connection
            .query_row(
                "SELECT value FROM index_profile WHERE key='source_digest'",
                [],
                |row| row.get(0),
            )
            .optional()
            .unwrap();
        let schema_version = connection
            .query_row(
                "SELECT value FROM index_profile WHERE key='schema_version'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .unwrap()
            .and_then(|value| value.parse::<i64>().ok());
        let schema_version_consistent = schema_version == Some(MEMORY_SCHEMA_VERSION);
        if !global {
            project_schema_version = schema_version;
        }
        let profile: Option<String> = connection
            .query_row(
                "SELECT value FROM index_profile WHERE key='query_order'",
                [],
                |row| row.get(0),
            )
            .optional()
            .unwrap();
        let source_consistent = recorded_digest.as_deref() == Some(expected_digest.as_str())
            && nodes == expected_entries.len() as i64
            && fts == expected_entries.len() as i64;
        ok &= source_consistent && schema_version_consistent;
        scopes.push(json!({"scope":if global {"global"} else {"project"},"status":if source_consistent && schema_version_consistent {"ready"} else {"stale"},"nodes":nodes,"fts_entries":fts,"expected_nodes":expected_entries.len(),"source_digest":expected_digest,"indexed_source_digest":recorded_digest,"source_consistent":source_consistent,"schema_version":schema_version,"expected_schema_version":MEMORY_SCHEMA_VERSION,"schema_version_consistent":schema_version_consistent,"query_order":profile}));
    }
    json!({"ok":ok,"schema_version":project_schema_version,"expected_schema_version":MEMORY_SCHEMA_VERSION,"scopes":scopes,"categories":CATEGORIES,"semantic_backend":"wemm-adapter","semantic_status":"candidate-only","vector_backend":"sqlite-vec-compatible schema"})
}

fn run_notes(_root: &Path, run_id: &str) -> (PathBuf, Vec<Value>) {
    assert_id(run_id);
    let path = collab_home_dir()
        .join("runs")
        .join(run_id)
        .join("notes.jsonl");
    if !path.is_file() {
        fail(
            "MEMORY_RUN_NOT_FOUND",
            "provide a run ID with notes.jsonl before re-entry",
        );
    }
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|_| fail("MEMORY_RUN_INVALID", "repair the run notes"));
    let notes = text
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| {
            serde_json::from_str(line).unwrap_or_else(|_| {
                fail(
                    "MEMORY_RUN_INVALID",
                    &format!("repair run notes JSONL line {}", index + 1),
                )
            })
        })
        .collect();
    (path, notes)
}

fn reentry(root: &Path, run_id: &str) -> Value {
    let (notes_path, notes) = run_notes(root, run_id);
    let migration = read_migration_record(root);
    let migration_status = migration
        .as_ref()
        .and_then(|record| record.get("status"))
        .and_then(Value::as_str)
        .unwrap_or("missing");
    let migration_ready = migration_status == "complete";
    let index_path = db_path(root, false);
    let index_rebuilt = !index_path.is_file();
    if index_rebuilt {
        let _ = sync_index(root, false);
    }
    let last_note = notes.last().cloned().unwrap_or_else(|| json!({}));
    let mut resume_from = serde_json::Map::new();
    for key in [
        "node_id", "step_id", "event_id", "status", "stage", "result",
    ] {
        if let Some(value) = last_note.get(key) {
            resume_from.insert(key.to_string(), value.clone());
        }
    }
    if resume_from.is_empty() && !last_note.is_object() {
        resume_from.insert("last_note".into(), last_note.clone());
    }
    let mut next_queries = vec!["plan", "path", "knowledge", "lesson"]
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>();
    for key in ["node_id", "step_id", "status", "stage"] {
        if let Some(value) = last_note.get(key).and_then(Value::as_str) {
            if !next_queries.iter().any(|query| query == value) {
                next_queries.push(value.to_string());
            }
        }
    }
    next_queries.truncate(8);
    let status = if migration_ready { "ready" } else { "blocked" };
    let next = if migration_ready {
        json!("query the returned anchors, then expand with next_queries")
    } else {
        json!("project-memory migrate [project] and re-enter with the same run ID")
    };
    json!({
        "status": status,
        "run_id": run_id,
        "notes": notes_path,
        "notes_count": notes.len(),
        "resume_from": Value::Object(resume_from),
        "last_note": last_note,
        "migration": {
            "status": migration_status,
            "ready": migration_ready,
            "record": migration.as_ref().and_then(|record| record.get("migration_id")).cloned()
        },
        "index": {"path": index_path, "rebuilt": index_rebuilt},
        "next_queries": next_queries,
        "next": next,
        "preserves_run_id": true
    })
}

#[cfg(test)]
#[test]
fn memory_route_controls_execution_and_rejects_conflicts() {
    let request = || State::Request(vec!["entry".into()]);
    let rules: &[Rule] = &[("entry", parse_help)];
    assert!(pipeline().run(&rules, request()).unwrap()["commands"].is_array());
    let conflict: &[Rule] = &[("entry", parse_entry), ("entry", parse_help)];
    assert_eq!(
        pipeline().run(&conflict, request()).unwrap_err(),
        "TABLE_RULE_AMBIGUOUS"
    );
}

fn parse_root(args: &mut Vec<String>) -> PathBuf {
    let root = if args.first().is_some_and(|arg| !arg.starts_with('-')) {
        PathBuf::from(args.remove(0))
    } else {
        PathBuf::from(".")
    };
    crate::skeleton::command_invocation::project(&root);
    root
}

use pipeline_runtime::ontology::{bind_chips, Chip, CompiledChain, Effect};
use std::ops::ControlFlow::{self, Break, Continue};

type Action = Box<dyn FnOnce() -> Value>;
type Parser = fn(Vec<String>) -> Action;
type Rule = (&'static str, Parser);
type Rules = &'static [Rule];
const COMMANDS: Rules = &[
    ("entry", parse_entry),
    ("query", parse_query),
    ("get", parse_get),
    ("review", parse_review),
    ("promote", parse_promote),
    ("migrate", parse_migrate),
    ("import", parse_import),
    ("reentry", parse_reentry),
    ("resume", parse_reentry),
    ("index", parse_index),
    ("export", parse_index),
    ("compact", parse_compact),
    ("verify", parse_verify),
    ("help", parse_help),
    ("--help", parse_help),
    ("-h", parse_help),
];
const USAGE: &str = "select entry, query, get, review, promote, migrate, import, reentry, index, export, compact, or verify";

enum State {
    Request(Vec<String>),
    Selected(Parser, Vec<String>),
    Prepared(Action),
}
type StepResult = Result<ControlFlow<Value, State>, String>;
const BAD_ORDER: &str = "MEMORY_INVALID_STEP_ORDER";

fn select(rules: &Rules, state: State) -> StepResult {
    let State::Request(mut args) = state else {
        return Err(BAD_ORDER.into());
    };
    let command = args.first().ok_or("MEMORY_USAGE")?;
    let (key, parser) = table_engine::find_rule(rules, |(key, _)| *key == command)?
        .ok_or("MEMORY_COMMAND_UNKNOWN")?;
    crate::skeleton::command_invocation::begin(format!("memory.{key}"));
    args.remove(0);
    Ok(Continue(State::Selected(*parser, args)))
}

fn prepare(_: &Rules, state: State) -> StepResult {
    let State::Selected(parser, args) = state else {
        return Err(BAD_ORDER.into());
    };
    Ok(Continue(State::Prepared(parser(args))))
}

fn execute(_: &Rules, state: State) -> StepResult {
    let State::Prepared(action) = state else {
        return Err(BAD_ORDER.into());
    };
    Ok(Break(action()))
}

fn pipeline() -> CompiledChain<Rules, State, Value, 3> {
    bind_chips::<Rules, State, Value, 3>(
        "memory",
        "request",
        "receipt",
        [
            Chip::new(
                "select_command",
                "request",
                "selected",
                Effect::Pure,
                select,
            ),
            Chip::new(
                "parse_arguments",
                "selected",
                "prepared",
                Effect::Read,
                prepare,
            ),
            Chip::new(
                "execute_command",
                "prepared",
                "receipt",
                Effect::External,
                execute,
            ),
        ],
    )
    .unwrap_or_else(|error| fail("MEMORY_PIPELINE_INVALID", &error.to_string()))
}

#[allow(dead_code)]
pub(crate) fn graph() -> pipeline_runtime::Graph {
    pipeline().graph().clone()
}
pub fn run(args: &mut impl Iterator<Item = String>) {
    crate::config::ontology::model()
        .and_then(|model| {
            model
                .relation("Project", "records", "Memory")?
                .check("forward", 1)
        })
        .unwrap_or_else(|e| fail(e, "check the Memory binding"));
    let receipt = pipeline()
        .run(&COMMANDS, State::Request(args.collect()))
        .unwrap_or_else(|error| fail(&error, USAGE));
    output(&receipt);
}

fn parse_entry(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    let mut value = serde_json::Map::new();
    let mut global = false;
    let mut input = None;
    let mut index = 0;
    while index < values.len() {
        let option = values[index].as_str();
        match option {
            "--global" => {
                global = true;
                index += 1;
            }
            "--input" => {
                input = values.get(index + 1).cloned();
                index += 2;
            }
            "--id" | "--category" | "--title" | "--text" | "--content" | "--importance"
            | "--tag" => {
                let arg = values.get(index + 1).cloned().unwrap_or_else(|| {
                    fail("MEMORY_USAGE", "provide a value after the entry option")
                });
                let key = option.trim_start_matches('-');
                if key == "tag" {
                    let tags = value
                        .entry("tags")
                        .or_insert_with(|| json!([]))
                        .as_array_mut()
                        .unwrap();
                    tags.push(Value::String(arg));
                } else if key == "text" || key == "content" {
                    value.insert("content".into(), Value::String(arg));
                } else if key == "importance" {
                    value.insert(
                        key.into(),
                        Value::Number(arg.parse::<i64>().unwrap_or(0).into()),
                    );
                } else {
                    value.insert(key.into(), Value::String(arg));
                }
                index += 2;
            }
            _ => fail(
                "MEMORY_USAGE",
                "use --id --category --title --text --tag [--global] or --input <entry.json>",
            ),
        }
    }
    if input.is_some() && !value.is_empty() {
        fail(
            "MEMORY_USAGE",
            "use either entry flags or --input, not both",
        );
    }
    let entry = if let Some(input) = input {
        read_json_object(
            &input,
            "MEMORY_ENTRY_INVALID",
            "provide a structured JSON entry object",
        )
    } else {
        Value::Object(value)
    };
    Box::new(move || write_entry(&root, global, entry))
}
fn parse_query(values: Vec<String>) -> Action {
    let mut text_parts = Vec::new();
    let mut wanted_tags = Vec::new();
    let mut query_root = None;
    let mut index = 0;
    while index < values.len() {
        if values[index] == "--tag" {
            wanted_tags.push(
                values
                    .get(index + 1)
                    .cloned()
                    .unwrap_or_else(|| fail("MEMORY_USAGE", "provide a value after --tag")),
            );
            index += 2;
        } else if !values[index].starts_with('-') {
            if text_parts.is_empty() {
                text_parts.push(values[index].clone());
            } else if query_root.is_none() {
                query_root = Some(PathBuf::from(&values[index]));
            } else {
                fail("MEMORY_USAGE", "use query [text] [--tag <tag>] [project]");
            }
            index += 1;
        } else {
            fail("MEMORY_USAGE", "use query [text] [--tag <tag>] [project]");
        }
    }
    if (text_parts.is_empty() || text_parts[0].trim().is_empty()) && wanted_tags.is_empty() {
        fail("MEMORY_QUERY_EMPTY", "provide text or at least one --tag");
    }
    let text = text_parts.first().cloned().unwrap_or_default();
    let root = query_root.unwrap_or_else(|| PathBuf::from("."));
    crate::skeleton::command_invocation::project(&root);
    Box::new(move || query(&root, &text, &wanted_tags))
}
fn parse_get(values: Vec<String>) -> Action {
    let id = values
        .first()
        .cloned()
        .unwrap_or_else(|| fail("MEMORY_USAGE", "provide a memory ID"));
    let query_root = values
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    if values.len() > 2 {
        fail(
            "MEMORY_USAGE",
            "use project-memory get <memory-id> [project]",
        );
    }
    crate::skeleton::command_invocation::project(&query_root);
    Box::new(move || get(&query_root, &id))
}
fn parse_review(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    let mut run_id = None;
    let mut index = 0;
    while index < values.len() {
        if values[index] == "--run" {
            run_id = values.get(index + 1).cloned();
            index += 2;
        } else {
            fail("MEMORY_USAGE", "use --run <run-id>");
        }
    }
    let run_id = run_id.unwrap_or_else(|| fail("MEMORY_USAGE", "provide --run <run-id>"));
    Box::new(move || review(&root, &run_id))
}
fn parse_promote(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    let mut id = None;
    let mut level = None;
    let mut evidence = Vec::new();
    let mut approval = None;
    let mut global = false;
    let mut index = 0;
    while index < values.len() {
        match values[index].as_str() {
                    "--id" | "--level" | "--evidence" | "--approval" => {
                        let arg = values.get(index + 1).cloned().unwrap_or_else(|| {
                            fail("MEMORY_USAGE", "provide a value after the promote option")
                        });
                        match values[index].as_str() {
                            "--id" => id = Some(arg),
                            "--level" => level = Some(arg.parse::<i64>().unwrap_or(0)),
                            "--evidence" => evidence.push(arg),
                            "--approval" => approval = Some(arg),
                            _ => unreachable!(),
                        }
                        index += 2;
                    }
                    "--global" => {
                        global = true;
                        index += 1;
                    }
                    _ => fail(
                        "MEMORY_USAGE",
                        "use promote --id <id> --level <1|2> --evidence <ref> [--approval <file>] [--global]",
                    ),
                }
    }
    let approval = approval.map(|path| {
        read_json_object(
            &path,
            "MEMORY_APPROVAL_INVALID",
            "provide a structured approval JSON object",
        )
    });
    let id = id.unwrap_or_else(|| fail("MEMORY_USAGE", "provide --id"));
    Box::new(move || {
        promote_with_approval(&root, global, &id, level.unwrap_or(0), evidence, approval)
    })
}
fn parse_migrate(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    if !values.is_empty() {
        fail("MEMORY_USAGE", "use project-memory migrate [project]");
    }
    Box::new(move || migration(&root))
}
fn parse_import(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    let mut global = false;
    for value in &values {
        if value == "--global" {
            global = true;
        } else {
            fail(
                "MEMORY_USAGE",
                "use project-memory import [project] [--global]",
            );
        }
    }
    Box::new(move || import_details(&root, global))
}
fn parse_reentry(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    let mut run_id = None;
    let mut explicit_root = None;
    let mut index = 0;
    while index < values.len() {
        if values[index] == "--run" {
            run_id = values.get(index + 1).cloned();
            index += 2;
        } else if !values[index].starts_with('-') && explicit_root.is_none() {
            explicit_root = Some(PathBuf::from(&values[index]));
            index += 1;
        } else {
            fail("MEMORY_USAGE", "use reentry [project] --run <run-id>");
        }
    }
    let run_id = run_id.unwrap_or_else(|| fail("MEMORY_USAGE", "provide --run <run-id>"));
    let root = explicit_root.unwrap_or(root);
    crate::skeleton::command_invocation::project(&root);
    Box::new(move || reentry(&root, &run_id))
}
fn parse_index(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    let rebuild_only = values.iter().any(|value| value == "--rebuild-only");
    let global = values.iter().any(|value| value == "--global");
    if !values.is_empty()
        && !(rebuild_only
            && values
                .iter()
                .all(|value| value == "--rebuild-only" || value == "--global"))
    {
        fail(
            "MEMORY_USAGE",
            "use project-memory index|export [project] [--global] [--rebuild-only]",
        );
    }
    Box::new(move || {
        if rebuild_only {
            let value = sync_index_rebuild_only(&root, global)
                .unwrap_or_else(|error| governance::emit_error(error));
            let scope = if global { "global" } else { "project" };
            json!({(scope): value})
        } else {
            json!({"project":sync_index(&root, false),"global":sync_index(&root, true)})
        }
    })
}
fn parse_compact(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    if !values.is_empty() {
        fail("MEMORY_USAGE", "use project-memory compact [project]");
    }
    Box::new(move || compact(&root))
}
fn parse_verify(mut values: Vec<String>) -> Action {
    let root = parse_root(&mut values);
    if !values.is_empty() {
        fail("MEMORY_USAGE", "use project-memory verify [project]");
    }
    Box::new(move || verify(&root))
}
fn parse_help(_: Vec<String>) -> Action {
    Box::new(
        || json!({"commands":["entry","query","get","review","promote","migrate","import","reentry","index","export","compact","verify"],"query_order":["level 1 titles","exact ID","category/tag","declared relations/graph","lesson references","FTS5/tag","RAG candidates","importance","updated_at"],"query_hint":"project-memory query --tag <tag> [text] [project]; open detail_path directly; use export to render legacy/raw entries as Markdown; use import after intentionally editing an exported detail"}),
    )
}
