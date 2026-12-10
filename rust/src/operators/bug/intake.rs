use super::run_git_bug_read;
use super::tracker::{bug_record_matches_identity, query_bug_record};
use crate::skeleton::fail;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) fn bug_intake_string<'a>(input: &'a Value, field: &str, error: &str) -> &'a str {
    input
        .get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| fail(error))
}

pub(super) fn bug_intake_strings(input: &Value, field: &str, error: &str) -> Vec<String> {
    input
        .get(field)
        .and_then(Value::as_array)
        .unwrap_or_else(|| fail(error))
        .iter()
        .map(|value| {
            value
                .as_str()
                .filter(|entry| !entry.trim().is_empty())
                .unwrap_or_else(|| fail(error))
                .to_string()
        })
        .collect()
}

pub(super) fn bug_intake_query(git_bug: &Path, root: &Path, dedup_query: &str) -> (Value, String) {
    let query = format!(
        "git-bug bug {} -f json",
        serde_json::to_string(dedup_query)
            .unwrap_or_else(|_| fail("BUG_INTAKE_DEDUP_QUERY_INVALID"))
    );
    let listed = run_git_bug_read(
        || {
            Command::new(git_bug)
                .args(["bug", dedup_query, "-f", "json"])
                .current_dir(root)
                .output()
        },
        true,
    )
    .unwrap_or_else(|_| fail("GIT_BUG_EXECUTION_FAILED"));
    if !listed.status.success() {
        fail(format!(
            "GIT_BUG_LIST_FAILED:{}",
            String::from_utf8_lossy(&listed.stderr).trim()
        ));
    }
    let records: Value = serde_json::from_slice(&listed.stdout)
        .unwrap_or_else(|_| fail("GIT_BUG_LIST_INVALID_JSON"));
    if !records.is_array() {
        fail("GIT_BUG_LIST_INVALID_JSON");
    }
    (records, query)
}

pub(super) fn bug_intake_record_matches(record: &Value, classification: &str, title: &str) -> bool {
    if record.get("title").and_then(Value::as_str) != Some(title) {
        return false;
    }
    let labels = record
        .get("labels")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut classifications = labels.iter().filter_map(|label| {
        label
            .as_str()
            .and_then(|label| label.strip_prefix("classification:"))
    });
    let Some(existing) = classifications.next() else {
        return true;
    };
    existing == classification && classifications.all(|value| value == existing)
}

pub(super) fn bug_intake_record_classification(record: &Value) -> Option<&str> {
    record
        .get("labels")
        .and_then(Value::as_array)
        .and_then(|labels| {
            labels.iter().find_map(|label| {
                label
                    .as_str()
                    .and_then(|label| label.strip_prefix("classification:"))
            })
        })
}

pub(super) fn bug_intake_record_needs_classification_migration(record: &Value) -> bool {
    record
        .get("labels")
        .and_then(Value::as_array)
        .map(|labels| {
            labels.iter().all(|label| {
                label
                    .as_str()
                    .is_none_or(|label| !label.starts_with("classification:"))
            })
        })
        .unwrap_or(true)
}

pub(super) fn bug_intake_migrate_classification(
    git_bug: &Path,
    root: &Path,
    issue_id: &str,
    classification: &str,
) {
    let label = format!("classification:{}", classification);
    let output = Command::new(git_bug)
        .args(["bug", "label", "new", issue_id, &label])
        .current_dir(root)
        .output()
        .unwrap_or_else(|_| fail("GIT_BUG_EXECUTION_FAILED"));
    if !output.status.success() {
        fail(format!(
            "GIT_BUG_LABEL_FAILED:{}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::Output;

    fn output(code: i32, stdout: &str, stderr: &str) -> Output {
        Output {
            status: std::process::ExitStatus::from_raw(code << 8),
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
        }
    }

    #[test]
    fn read_retries_transient_cache_index_race() {
        let attempts = std::cell::Cell::new(0);
        let result = run_git_bug_read(
            || {
                attempts.set(attempts.get() + 1);
                if attempts.get() == 1 {
                    Ok(output(
                        1,
                        "",
                        "Building cache... \nError: cannot create new index, path already exists\n",
                    ))
                } else {
                    Ok(output(0, "[]\n", ""))
                }
            },
            true,
        )
        .unwrap();
        assert!(result.status.success());
        assert_eq!(attempts.get(), 2);
    }

    #[test]
    fn read_does_not_retry_unrelated_failure() {
        let attempts = std::cell::Cell::new(0);
        let result = run_git_bug_read(
            || {
                attempts.set(attempts.get() + 1);
                Ok(output(1, "", "Error: permission denied\n"))
            },
            true,
        )
        .unwrap();
        assert!(!result.status.success());
        assert_eq!(attempts.get(), 1);
    }
}

pub(super) fn bug_intake_record_id(record: &Value) -> String {
    record
        .get("human_id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .or_else(|| record.get("id").and_then(Value::as_str))
        .unwrap_or_else(|| fail("BUG_INTAKE_RECORD_ID_MISSING"))
        .to_string()
}

pub(super) fn bug_intake_record_body(input: &Value) -> String {
    let contract = serde_json::json!({
        "original_input": input["original_input"],
        "classification": input["classification"],
        "scope": input["scope"],
        "owner": input["owner"],
        "parent_id": input["parent_id"],
        "acceptance": input["acceptance"],
        "status": input["status"],
        "evidence_links": input["evidence_links"]
    });
    let mut body = format!(
        "### Intake Contract\n```json\n{}\n```\n\n### Original Input\n{}\n\nClassification: {}\n\nScope:\n",
        serde_json::to_string_pretty(&contract)
            .unwrap_or_else(|_| fail("BUG_INTAKE_INPUT_INVALID_JSON")),
        bug_intake_string(input, "original_input", "BUG_INTAKE_ORIGINAL_INPUT_MISSING"),
        bug_intake_string(input, "classification", "BUG_INTAKE_CLASSIFICATION_INVALID")
    );
    for item in bug_intake_strings(input, "scope", "BUG_INTAKE_SCOPE_INVALID") {
        body.push_str(&format!("- {}\n", item));
    }
    body.push_str(&format!(
        "\nOwner: {}\nParent: {}\n\nAcceptance:\n",
        bug_intake_string(input, "owner", "BUG_INTAKE_OWNER_MISSING"),
        input
            .get("parent_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .unwrap_or("none")
    ));
    for item in bug_intake_strings(input, "acceptance", "BUG_INTAKE_ACCEPTANCE_INVALID") {
        body.push_str(&format!("- {}\n", item));
    }
    body.push_str(&format!(
        "\nStatus: {}\n\nEvidence links:\n",
        bug_intake_string(input, "status", "BUG_INTAKE_STATUS_MISSING")
    ));
    for item in bug_intake_strings(input, "evidence_links", "BUG_INTAKE_EVIDENCE_LINKS_INVALID") {
        body.push_str(&format!("- {}\n", item));
    }
    body
}

pub(super) fn bug_intake_validate_created(
    root: &Path,
    issue_id: &str,
    title: &str,
    classification: &str,
) -> Value {
    let record = query_bug_record(root, issue_id).unwrap_or_else(|error| fail(error));
    let human_id = record.get("human_id").and_then(Value::as_str);
    let canonical_id = record.get("id").and_then(Value::as_str);
    if human_id != Some(issue_id) {
        fail("BUG_INTAKE_CREATE_ID_MISMATCH");
    }
    if canonical_id.is_some_and(|value| value.is_empty() || !value.starts_with(issue_id)) {
        fail("BUG_INTAKE_CREATE_ID_MISMATCH");
    }
    if record.get("title").and_then(Value::as_str) != Some(title) {
        fail("BUG_INTAKE_CREATE_TITLE_MISMATCH");
    }
    let expected_label = format!("classification:{}", classification);
    let has_classification = record
        .get("labels")
        .and_then(Value::as_array)
        .is_some_and(|labels| {
            labels
                .iter()
                .any(|label| label.as_str() == Some(&expected_label))
        });
    if !has_classification {
        fail("BUG_INTAKE_CREATE_CLASSIFICATION_MISMATCH");
    }
    record
}

pub(super) fn bug_intake_create(
    git_bug: &Path,
    root: &Path,
    input: &Value,
    title: &str,
    classification: &str,
) -> (String, Value) {
    let body = bug_intake_record_body(input);
    let output = Command::new(git_bug)
        .args(["bug", "new", "-t", title, "-m", &body, "--non-interactive"])
        .current_dir(root)
        .output()
        .unwrap_or_else(|_| fail("GIT_BUG_EXECUTION_FAILED"));
    if !output.status.success() {
        fail(format!(
            "GIT_BUG_NEW_FAILED:{}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let bug_id = String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .and_then(|line| {
            line.split_whitespace()
                .find(|part| part.chars().all(|c| c.is_ascii_hexdigit()) && part.len() >= 7)
        })
        .unwrap_or_else(|| fail("GIT_BUG_NEW_ID_MISSING"))
        .to_string();
    let label = format!("classification:{}", classification);
    let output = Command::new(git_bug)
        .args(["bug", "label", "new", &bug_id, &label])
        .current_dir(root)
        .output()
        .unwrap_or_else(|_| fail("GIT_BUG_EXECUTION_FAILED"));
    if !output.status.success() {
        fail(format!(
            "GIT_BUG_LABEL_FAILED:{}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let record = bug_intake_validate_created(root, &bug_id, title, classification);
    (bug_id, record)
}

pub(super) fn bug_intake_reuse(
    git_bug: &Path,
    root: &Path,
    issue_id: &str,
    input: &Value,
    reopen: bool,
) -> (bool, bool) {
    let body = bug_intake_record_body(input);
    let record = query_bug_record(root, issue_id).unwrap_or_else(|error| fail(error));
    let already_recorded = record
        .get("comments")
        .and_then(Value::as_array)
        .is_some_and(|comments| {
            comments.iter().any(|comment| {
                comment
                    .get("message")
                    .and_then(Value::as_str)
                    .is_some_and(|message| message.trim_end() == body.trim_end())
            })
        });
    if !already_recorded {
        let output = Command::new(git_bug)
            .args([
                "bug",
                "comment",
                "new",
                issue_id,
                "-m",
                &body,
                "--non-interactive",
            ])
            .current_dir(root)
            .output()
            .unwrap_or_else(|_| fail("GIT_BUG_EXECUTION_FAILED"));
        if !output.status.success() {
            fail(format!(
                "GIT_BUG_COMMENT_FAILED:{}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
    }
    if reopen {
        let output = Command::new(git_bug)
            .args(["bug", "status", "open", issue_id])
            .current_dir(root)
            .output()
            .unwrap_or_else(|_| fail("GIT_BUG_EXECUTION_FAILED"));
        if !output.status.success() {
            fail(format!(
                "GIT_BUG_REOPEN_FAILED:{}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
    }
    (true, !already_recorded)
}

pub(super) fn bug_intake_input_bytes(root: &Path, input: &str) -> Vec<u8> {
    let input_path = if Path::new(input).is_absolute() {
        PathBuf::from(input)
    } else {
        root.join(input)
    };
    match fs::read(&input_path) {
        Ok(bytes) => bytes,
        Err(_) if input.trim_start().starts_with('{') || input.trim_start().starts_with('[') => {
            input.as_bytes().to_vec()
        }
        Err(_) => fail("BUG_INTAKE_INPUT_READ_FAILED"),
    }
}

pub(super) fn bug_intake(
    git_bug: &Path,
    root: &Path,
    input_arg: &str,
    ensure_identity: &dyn Fn(&Path),
) {
    let input: Value = serde_json::from_slice(&bug_intake_input_bytes(root, input_arg))
        .unwrap_or_else(|_| fail("BUG_INTAKE_INPUT_INVALID_JSON"));
    if input.get("execution_bound").and_then(Value::as_bool) != Some(true) {
        fail("DEVELOPMENT_INTAKE_READ_ONLY_CONVERSATION");
    }
    let classification = bug_intake_string(
        &input,
        "classification",
        "BUG_INTAKE_CLASSIFICATION_INVALID",
    );
    if !matches!(classification, "bug" | "feature") {
        fail("BUG_INTAKE_CLASSIFICATION_INVALID");
    }
    let title = bug_intake_string(&input, "title", "BUG_INTAKE_TITLE_MISSING");
    let dedup_query = bug_intake_string(&input, "dedup_query", "BUG_INTAKE_DEDUP_QUERY_MISSING");
    let _scope = bug_intake_strings(&input, "scope", "BUG_INTAKE_SCOPE_INVALID");
    let _acceptance = bug_intake_strings(&input, "acceptance", "BUG_INTAKE_ACCEPTANCE_INVALID");
    let _evidence_links = bug_intake_strings(
        &input,
        "evidence_links",
        "BUG_INTAKE_EVIDENCE_LINKS_INVALID",
    );
    let _owner = bug_intake_string(&input, "owner", "BUG_INTAKE_OWNER_MISSING");
    let _status = bug_intake_string(&input, "status", "BUG_INTAKE_STATUS_MISSING");

    ensure_identity(root);
    let (mut records, mut triage_query) = bug_intake_query(git_bug, root, dedup_query);
    let existing = records
        .as_array()
        .unwrap()
        .iter()
        .find(|record| bug_intake_record_matches(record, classification, title));
    let (issue_id, deduplicated, created, reopened, appended, triage_mode) = if let Some(record) =
        existing
    {
        let issue_id = bug_intake_record_id(record);
        if bug_intake_record_needs_classification_migration(record) {
            bug_intake_migrate_classification(git_bug, root, &issue_id, classification);
        }
        let reopen = record.get("status").and_then(Value::as_str) != Some("open");
        let (deduplicated, appended) = bug_intake_reuse(git_bug, root, &issue_id, &input, reopen);
        (
            issue_id,
            deduplicated,
            false,
            reopen,
            appended,
            if reopen {
                "reopened_same_record"
            } else {
                "reused"
            },
        )
    } else {
        let (issue_id, _record) = bug_intake_create(git_bug, root, &input, title, classification);
        (issue_id, false, true, false, false, "new_confirmed")
    };
    let (matched_issue_id, matched_title, matched_classification) = if created {
        (None, None, None)
    } else {
        let (current_records, current_query) = bug_intake_query(git_bug, root, dedup_query);
        records = current_records;
        triage_query = current_query;
        let matched = records
            .as_array()
            .unwrap()
            .iter()
            .find(|record| bug_record_matches_identity(record, &issue_id))
            .unwrap_or_else(|| fail("BUG_INTAKE_MATCHED_ISSUE_NOT_IN_RESULT"));
        if !bug_intake_record_matches(matched, classification, title) {
            fail("BUG_INTAKE_MATCHED_RECORD_INVALID");
        }
        let matched_title = matched
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_else(|| fail("BUG_INTAKE_MATCHED_TITLE_MISSING"));
        let matched_classification = bug_intake_record_classification(matched)
            .unwrap_or_else(|| fail("BUG_INTAKE_MATCHED_CLASSIFICATION_MISSING"));
        (
            Some(issue_id.as_str()),
            Some(matched_title),
            Some(matched_classification),
        )
    };
    let bug_triage = serde_json::json!({
        "query_executed": true,
        "query": triage_query,
        "mode": triage_mode,
        "reopened_from_issue_id": if reopened { Some(issue_id.as_str()) } else { None },
        "matched_issue_id": matched_issue_id,
        "matched_title": matched_title,
        "matched_classification": matched_classification,
    });

    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "ok": true,
            "issue_id": issue_id,
            "classification": classification,
            "deduplicated": deduplicated,
            "created": created,
            "reopened": reopened,
            "appended": appended,
            "governed_completion_requires_issue_id": true,
            "bug_triage": bug_triage
        }))
        .unwrap()
    );
}
