use super::governance_io::{preflight, project_index, Pending};
use super::*;
use serde_json::json;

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

pub(super) fn invalid(code: &str) -> MemoryError {
    MemoryError::new(
        code,
        code,
        "check the memory ID, scope, category and review evidence",
    )
}

fn review(entry: &mut Value, review: &ReviewRequest) -> Result<(), MemoryError> {
    if !super::policy::is_review_request_valid(&review.status, review.level, &review.evidence) {
        return Err(invalid("MEMORY_REVIEW_INVALID"));
    }
    entry["memory_level"] = json!(review.level);
    entry["review_status"] = json!(review.status);
    entry["review_evidence"] = json!(review.evidence);
    Ok(())
}

fn approve(entry: &mut Value, approval: &Value, scope: &Value) -> Result<(), MemoryError> {
    let control = &entry["rule_control"];
    if !super::policy::is_approval_envelope_valid(approval, entry, scope, &control["revision"]) {
        return Err(invalid("MEMORY_RULE_APPROVAL_INVALID"));
    }
    if !super::policy::is_clause_complete(&control["clause"]) {
        return Err(invalid("MEMORY_RULE_CLAUSE_INCOMPLETE"));
    }
    entry["rule_control"]["approval"] = approval.clone();
    Ok(())
}

pub(super) struct Candidate<'a> {
    pub(super) previous: Option<&'a Value>,
    pub(super) change: MemoryChange,
    pub(super) scope: &'a Value,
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

pub(super) struct MemoryChip {
    policy: pipeline_runtime::ontology::Actions<(bool, bool, bool), Policy>,
    pub(super) project: pipeline_runtime::ontology::BoundRelation<'static>,
}
pub(super) fn chip() -> Result<&'static MemoryChip, &'static str> {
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
fn copy_patch_fields(patch: &Value, entry: &mut Value) -> Result<(), MemoryError> {
    let obj = patch
        .as_object()
        .ok_or_else(|| invalid("MEMORY_ENTRY_INVALID"))?;
    for (key, value) in obj {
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
    Ok(())
}

fn validate_entry_category(previous: Option<&Value>, entry: &mut Value) -> Result<(), MemoryError> {
    let category = entry.get("category").map_or(Ok("knowledge"), |v| {
        v.as_str().ok_or_else(|| invalid("MEMORY_CATEGORY_INVALID"))
    })?;
    if !CATEGORIES.contains(&category) {
        return Err(invalid("MEMORY_CATEGORY_INVALID"));
    }
    if previous.is_some_and(|p| p["category"].as_str().unwrap_or("knowledge") != category) {
        return Err(invalid("MEMORY_CATEGORY_CHANGE"));
    }
    entry["category"] = json!(category);
    Ok(())
}

fn apply_rule_control(
    previous: Option<&Value>,
    patch: &Value,
    entry: &mut Value,
    old_rule: bool,
) -> Result<bool, MemoryError> {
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
    let changed = !old_rule
        || previous.is_some_and(|p| {
            p["title"] != entry["title"]
                || entry_text(p) != entry_text(entry)
                || p["rule_control"]["clause"] != entry["rule_control"]["clause"]
        });
    let old = previous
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
    Ok(changed)
}

pub(super) fn prepare(c: &Candidate) -> Result<Value, MemoryError> {
    let mut entry = c.previous.cloned().unwrap_or_else(|| json!({}));
    let old_rule = c.previous.is_some_and(super::policy::is_rule_value);
    if c.change.force_rule && !old_rule {
        return Err(invalid("MEMORY_RULE_NOT_FOUND"));
    }
    let rule = old_rule || super::policy::is_rule_value(&c.change.patch);
    copy_patch_fields(&c.change.patch, &mut entry)?;
    validate_entry_category(c.previous, &mut entry)?;
    let changed = if rule {
        apply_rule_control(c.previous, &c.change.patch, &mut entry, old_rule)?
    } else {
        false
    };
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

use pipeline_runtime::ontology::{Chip, Effect, StaticChain};
use std::ops::ControlFlow::{Break, Continue};

struct Scope<'a> {
    root: &'a Path,
    global: bool,
}
enum Batch {
    Input(Vec<MemoryChange>),
    Checked(Pending),
    Written(fs::File, bool, Vec<Value>),
}
pub(super) type Receipt = Result<Value, MemoryError>;

fn step_lock_and_validate(
    scope: &Scope,
    input: Batch,
) -> Result<std::ops::ControlFlow<Receipt, Batch>, String> {
    let Batch::Input(changes) = input else {
        return Err("MEMORY_CHANGES_REQUIRED".into());
    };
    Ok(match preflight(scope.root, scope.global, changes) {
        Ok(p) => Continue(Batch::Checked(p)),
        Err(e) => Break(Err(e)),
    })
}

fn step_commit_raw(
    _: &Scope,
    input: Batch,
) -> Result<std::ops::ControlFlow<Receipt, Batch>, String> {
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
}

fn step_project_index(
    scope: &Scope,
    input: Batch,
) -> Result<std::ops::ControlFlow<Receipt, Batch>, String> {
    let Batch::Written(_lock, committed, updates) = input else {
        return Err("MEMORY_COMMIT_REQUIRED".into());
    };
    Ok(Break(project_index(
        scope.root,
        scope.global,
        committed,
        updates,
    )))
}

#[appsdk_chip_compiler::compile_chips]
fn pipeline<'a>() -> StaticChain<Scope<'a>, Batch, Receipt, 3> {
    StaticChain::<Scope, Batch, Receipt, 3>::bind_chips(
        "memory.commit",
        "changes",
        "receipt",
        [
            Chip::new(
                "lock_and_validate",
                "changes",
                "checked",
                Effect::Write,
                step_lock_and_validate,
            ),
            Chip::new(
                "commit_raw",
                "checked",
                "written",
                Effect::Write,
                step_commit_raw,
            ),
            Chip::new(
                "project_index",
                "written",
                "receipt",
                Effect::Write,
                step_project_index,
            ),
        ],
    )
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
