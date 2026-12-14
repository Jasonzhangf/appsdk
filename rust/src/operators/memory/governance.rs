use super::*;
use std::fs::OpenOptions;

#[derive(Clone, Debug)]
pub(super) struct ReviewRequest {
    pub(super) status: String,
    pub(super) level: i64,
    pub(super) evidence: Vec<String>,
}

#[derive(Clone, Debug)]
pub(super) struct MemoryChange {
    pub(super) allow_approval: bool,
    pub(super) force_rule: bool,
    pub(super) patch: Value,
    pub(super) review: Option<ReviewRequest>,
}

pub(super) fn emit_error(error: MemoryError) -> ! {
    fail(&error.code, &error.message)
}

pub(super) fn submit_change(
    root: &Path,
    global: bool,
    patch: Value,
    review: Option<ReviewRequest>,
    allow_approval: bool,
    force_rule: bool,
) -> Result<Value, MemoryError> {
    let result = submit_batch(
        root,
        global,
        vec![MemoryChange {
            patch,
            review,
            allow_approval,
            force_rule,
        }],
    )?;
    Ok(result["updates"][0].clone())
}

fn invalid(code: &str) -> MemoryError {
    MemoryError::new(
        code,
        code,
        "check the memory ID, scope, category and review evidence",
    )
}

fn review(entry: &mut Value, review: &ReviewRequest) -> Result<(), MemoryError> {
    if review.status != "reviewed"
        || !(1..=3).contains(&review.level)
        || !review.evidence.iter().any(|s| !s.trim().is_empty())
    {
        return Err(invalid("MEMORY_REVIEW_INVALID"));
    }
    entry["memory_level"] = json!(review.level);
    entry["review_status"] = json!(review.status);
    entry["review_evidence"] = json!(review.evidence);
    Ok(())
}

fn approve(entry: &mut Value, approval: &Value, scope: &Value) -> Result<(), MemoryError> {
    let control = &entry["rule_control"];
    let clause = &control["clause"];
    let present = |v: &Value| v.as_str().is_some_and(|s| !s.trim().is_empty());
    if approval["scope"] != *scope
        || approval["entry_id"] != entry["id"]
        || approval["revision"] != control["revision"]
        || approval["role"] != "user"
        || approval["state"] != "approved"
        || !present(&approval["source"])
        || !present(&approval["text"])
    {
        return Err(invalid("MEMORY_RULE_APPROVAL_INVALID"));
    }
    if ![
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
    ]
    .iter()
    .all(|k| match &clause[*k] {
        Value::Array(a) => a.iter().all(present),
        Value::Object(o) => !o.is_empty(),
        v => present(v),
    }) {
        return Err(invalid("MEMORY_RULE_CLAUSE_INCOMPLETE"));
    }
    entry["rule_control"]["approval"] = approval.clone();
    Ok(())
}

struct Candidate<'a> {
    previous: Option<&'a Value>,
    change: MemoryChange,
    scope: &'a Value,
}
type Policy = fn(&Candidate, &mut Value) -> Result<(), MemoryError>;
fn fact(c: &Candidate, entry: &mut Value) -> Result<(), MemoryError> {
    if let Some(r) = &c.change.review {
        review(entry, r)?;
    }
    Ok(())
}
fn candidate(_: &Candidate, entry: &mut Value) -> Result<(), MemoryError> {
    entry["memory_level"] = json!(3);
    entry["review_status"] = json!("unreviewed");
    entry["rule_control"]["approval"] = json!({"state":"pending"});
    Ok(())
}
fn promote(c: &Candidate, entry: &mut Value) -> Result<(), MemoryError> {
    if !c.change.allow_approval || c.previous.is_none() {
        return Err(invalid("MEMORY_RULE_APPROVAL_REQUIRED"));
    }
    let approval = &c.change.patch["rule_control"]["approval"];
    if approval.is_null() {
        return Err(invalid("MEMORY_RULE_APPROVAL_REQUIRED"));
    }
    approve(entry, approval, c.scope)?;
    fact(c, entry)
}
// Rule, new semantic revision, requested promotion. New revisions always start at L3.
const POLICY: &[((bool, bool, bool), Policy)] = &[
    ((false, false, false), fact),
    ((false, false, true), fact),
    ((true, true, false), candidate),
    ((true, true, true), candidate),
    ((true, false, false), fact),
    ((true, false, true), promote),
];

struct MemoryChip {
    policy: pipeline_runtime::ontology::Actions<(bool, bool, bool), Policy>,
    project: pipeline_runtime::ontology::BoundRelation<'static>,
}
fn chip() -> Result<&'static MemoryChip, &'static str> {
    static CHIP: std::sync::OnceLock<Result<MemoryChip, &'static str>> = std::sync::OnceLock::new();
    CHIP.get_or_init(|| {
        let model = crate::config::ontology::model()?;
        let edge = model.relation("Project", "records", "Memory")?;
        Ok(MemoryChip {
            project: edge.bind("forward")?,
            policy: model.actions(edge.to.object, POLICY)?,
        })
    })
    .as_ref()
    .map_err(|e| *e)
}
pub(super) fn bind() -> Result<(), &'static str> {
    chip().map(|_| ())
}
fn prepare(c: &Candidate) -> Result<Value, MemoryError> {
    let patch = &c.change.patch;
    let mut entry = c.previous.cloned().unwrap_or_else(|| json!({}));
    let old_rule = c.previous.is_some_and(cli::is_rule_value);
    if c.change.force_rule && !old_rule {
        return Err(invalid("MEMORY_RULE_NOT_FOUND"));
    }
    let rule = old_rule || cli::is_rule_value(patch);
    for (key, value) in patch
        .as_object()
        .ok_or_else(|| invalid("MEMORY_ENTRY_INVALID"))?
    {
        if !matches!(
            key.as_str(),
            "rule_control"
                | "memory_level"
                | "review_status"
                | "review_evidence"
                | "layer"
                | "level"
                | "memory_review"
                | "detail_path"
        ) {
            entry[key] = value.clone();
        }
    }
    let category = entry.get("category").map_or(Ok("knowledge"), |v| {
        v.as_str().ok_or_else(|| invalid("MEMORY_CATEGORY_INVALID"))
    })?;
    if !CATEGORIES.contains(&category) {
        return Err(invalid("MEMORY_CATEGORY_INVALID"));
    }
    if c.previous
        .is_some_and(|p| p["category"].as_str().unwrap_or("knowledge") != category)
    {
        return Err(invalid("MEMORY_CATEGORY_CHANGE"));
    }
    entry["category"] = json!(category);
    let mut changed = false;
    if rule {
        entry["entry_kind"] = json!("rule");
        let control = &patch["rule_control"];
        if !control.is_null() && !control.is_object() {
            return Err(invalid("MEMORY_RULE_INVALID"));
        }
        if !entry["rule_control"].is_object() {
            entry["rule_control"] = json!({});
        }
        if let Some(clause) = control.get("clause") {
            entry["rule_control"]["clause"] = clause.clone();
        }
        changed = !old_rule
            || c.previous.is_some_and(|p| {
                p["title"] != entry["title"]
                    || entry_text(p) != entry_text(&entry)
                    || p["rule_control"]["clause"] != entry["rule_control"]["clause"]
            });
        let old = c
            .previous
            .and_then(|p| p["rule_control"]["revision"].as_u64())
            .unwrap_or(0);
        let revision = old
            .checked_add(u64::from(changed))
            .ok_or_else(|| invalid("MEMORY_REVISION_OVERFLOW"))?
            .max(1);
        if control
            .get("revision")
            .is_some_and(|v| v.as_u64() != Some(revision))
        {
            return Err(invalid("MEMORY_REVISION_MISMATCH"));
        }
        entry["rule_control"]["revision"] = json!(revision);
    }
    let key = (
        rule,
        changed,
        c.change.review.as_ref().is_some_and(|r| r.level < 3),
    );
    let apply = chip()
        .and_then(|c| c.policy.resolve(&key))
        .map_err(invalid)?;
    apply(c, &mut entry)?;
    Ok(entry)
}

use pipeline_runtime::ontology::{Chip, CompiledChain, Effect, FixedChips};
use std::ops::ControlFlow::{Break, Continue};

struct Scope<'a> {
    root: &'a Path,
    global: bool,
}
struct Pending {
    lock: fs::File,
    files: BTreeMap<PathBuf, String>,
    updates: Vec<Value>,
}
enum Batch {
    Input(Vec<MemoryChange>),
    Checked(Pending),
    Written(fs::File, bool, Vec<Value>),
}
type Receipt = Result<Value, MemoryError>;
fn pipeline<'a>() -> CompiledChain<Scope<'a>, Batch, Receipt, 3> {
    static PLAN: FixedChips<3> = FixedChips::new();
    PLAN.bind_chips::<Scope, Batch, Receipt>(
        "memory.commit",
        "changes",
        "receipt",
        [
            Chip::new(
                "lock_and_validate",
                "changes",
                "checked",
                Effect::Write,
                |scope, input| {
                    let Batch::Input(changes) = input else {
                        return Err("MEMORY_CHANGES_REQUIRED".into());
                    };
                    Ok(match preflight(scope.root, scope.global, changes) {
                        Ok(p) => Continue(Batch::Checked(p)),
                        Err(e) => Break(Err(e)),
                    })
                },
            ),
            Chip::new(
                "commit_raw",
                "checked",
                "written",
                Effect::Write,
                |_, input| {
                    let Batch::Checked(Pending {
                        lock,
                        files,
                        updates,
                    }) = input
                    else {
                        return Err("MEMORY_VALIDATION_REQUIRED".into());
                    };
                    let committed = !files.is_empty();
                    for (path, text) in files {
                        if let Err(e) = atomic_write_result(&path, &text) {
                            return Ok(Break(Err(e)));
                        }
                    }
                    Ok(Continue(Batch::Written(lock, committed, updates)))
                },
            ),
            Chip::new(
                "project_index",
                "written",
                "receipt",
                Effect::Write,
                |scope, input| {
                    let Batch::Written(_lock, committed, updates) = input else {
                        return Err("MEMORY_COMMIT_REQUIRED".into());
                    };
                    Ok(Break(project_index(
                        scope.root,
                        scope.global,
                        committed,
                        updates,
                    )))
                },
            ),
        ],
    )
    .unwrap_or_else(|e| fail("MEMORY_PIPELINE_INVALID", &e.to_string()))
}
#[allow(dead_code)]
pub(crate) fn graph() -> pipeline_runtime::ontology::Inspection {
    bind().unwrap_or_else(|e| fail(e, "check the Memory binding"));
    pipeline().inspect()
}
pub(super) fn submit_batch(root: &Path, global: bool, changes: Vec<MemoryChange>) -> Receipt {
    pipeline()
        .run(&Scope { root, global }, Batch::Input(changes))
        .map_err(|e| invalid(&e))?
}
fn preflight(
    root: &Path,
    global: bool,
    changes: Vec<MemoryChange>,
) -> Result<Pending, MemoryError> {
    let io = |e: std::io::Error| {
        MemoryError::new("MEMORY_WRITE_FAILED", e.to_string(), "check memory storage")
    };
    if !global {
        assert_memory_dir(root);
    }
    let base = std::path::absolute(scope_dir(root, global)).map_err(io)?;
    let lock_path = base.join(".write.lock");
    let anchor =
        std::path::absolute(if global { home_dir() } else { root.to_owned() }).map_err(io)?;
    crate::skeleton::platform::validate_contained_path(&anchor, &lock_path)
        .map_err(|_| invalid("MEMORY_SOURCE_SYMLINK"))?;
    fs::create_dir_all(&base).map_err(io)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path)
        .map_err(io)?;
    lock.lock().map_err(io)?;
    let canonical = anchor.canonicalize().map_err(io)?;
    let scope = if global {
        json!({"kind":"global","home":canonical})
    } else {
        json!({"kind":"project","root":canonical})
    };
    let mut current: BTreeMap<_, _> = effective_entries_for_scope(root, global)
        .into_iter()
        .map(|v| (entry_id(&v), v))
        .collect();
    let mut files = BTreeMap::new();
    let mut updates = Vec::new();
    for change in changes {
        let id = entry_id(&change.patch);
        assert_id(&id);
        let previous = current.get(&id);
        let entry = prepare(&Candidate {
            previous,
            change,
            scope: &scope,
        })?;
        let deduplicated = previous == Some(&entry);
        if !deduplicated {
            let path = base.join(format!("{}.jsonl", entry["category"].as_str().unwrap()));
            crate::skeleton::platform::validate_contained_path(&anchor, &path)
                .map_err(|_| invalid("MEMORY_SOURCE_SYMLINK"))?;
            let text = match files.entry(path) {
                std::collections::btree_map::Entry::Occupied(file) => file.into_mut(),
                std::collections::btree_map::Entry::Vacant(file) => {
                    let text = match fs::read_to_string(file.key()) {
                        Ok(text) => text,
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                        Err(e) => return Err(io(e)),
                    };
                    file.insert(text)
                }
            };
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&entry.to_string());
            text.push('\n');
        }
        updates.push(json!({"id":id,"deduplicated":deduplicated,"status":if deduplicated{"deduplicated"}else{"written"},
            "memory_level":memory_level(&entry),"review_status":review_status(&entry),
            "revision":entry["rule_control"]["revision"],"approval_applied":entry["rule_control"]["approval"]["state"]=="approved"}));
        current.insert(id, entry);
    }
    if !global {
        chip()
            .and_then(|c| c.project.check_count(current.len()))
            .map_err(invalid)?;
    }
    Ok(Pending {
        lock,
        files,
        updates,
    })
}
fn project_index(root: &Path, global: bool, committed: bool, updates: Vec<Value>) -> Receipt {
    if committed {
        sync_index_rebuild_only(root, global).map_err(|e| {
            MemoryError::new(
                "MEMORY_COMMITTED_INDEX_FAILED",
                e.message,
                "run project-memory index --rebuild-only",
            )
        })?;
    }
    Ok(json!({"status":"complete","committed":committed,"updates":updates}))
}
