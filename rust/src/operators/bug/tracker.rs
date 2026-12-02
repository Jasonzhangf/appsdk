use super::run_git_bug_read;
use serde_json::Value;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) fn locate_git_bug_binary() -> Result<PathBuf, String> {
    if let Ok(path) = env::var("GIT_BUG_BIN") {
        let p = PathBuf::from(path);
        if p.exists() {
            return Ok(p);
        }
    }
    if let Ok(output) = Command::new("which").arg("git-bug").output() {
        if output.status.success() {
            let s = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !s.is_empty() {
                return Ok(PathBuf::from(s));
            }
        }
    }
    if let Ok(home) = env::var("HOME") {
        let p = PathBuf::from(home).join(".local/bin/git-bug");
        if p.exists() {
            return Ok(p);
        }
    }
    Err("GIT_BUG_NOT_FOUND: please run `appsdk setup-deps` to install git-bug".into())
}

pub(super) fn bug_record_matches_identity(record: &Value, issue_id: &str) -> bool {
    record.get("human_id").and_then(Value::as_str) == Some(issue_id)
        || record.get("id").and_then(Value::as_str) == Some(issue_id)
}

pub(super) fn query_bug_record(root: &Path, issue_id: &str) -> Result<Value, String> {
    let git_bug = locate_git_bug_binary()?;
    let run = |dir: &Path| {
        Command::new(&git_bug)
            .args(["bug", "show", issue_id, "-f", "json"])
            .current_dir(dir)
            .output()
    };
    let output = run_git_bug_read(|| run(root), true)
        .map_err(|error| format!("BUG_TRIAGE_QUERY_EXECUTION_FAILED:{error}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if detail.is_empty() {
            format!(
                "BUG_TRIAGE_QUERY_FAILED:{}:exit={}",
                issue_id,
                output.status.code().unwrap_or(-1)
            )
        } else {
            format!("BUG_TRIAGE_QUERY_FAILED:{}:{}", issue_id, detail)
        });
    }
    let record: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("BUG_TRIAGE_QUERY_INVALID_JSON:{}:{error}", issue_id))?;
    if !bug_record_matches_identity(&record, issue_id) {
        return Err(format!("BUG_TRIAGE_QUERY_IDENTITY_MISMATCH:{issue_id}"));
    }
    Ok(record)
}

pub(super) fn git_bug_close_event(root: &Path, record: &Value) -> Option<Value> {
    if record.get("status").and_then(Value::as_str) != Some("closed") {
        return None;
    }
    let bug_id = record.get("id").and_then(Value::as_str)?;
    let ref_name = format!("refs/bugs/{bug_id}^{{commit}}");
    let tip = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "--verify", &ref_name])
            .current_dir(root)
            .output()
            .ok()?
            .stdout,
    )
    .ok()?
    .trim()
    .to_string();
    if tip.is_empty() {
        return None;
    }
    let commit = String::from_utf8(
        Command::new("git")
            .args(["cat-file", "-p", &tip])
            .current_dir(root)
            .output()
            .ok()?
            .stdout,
    )
    .ok()?;
    let tree = commit.lines().find_map(|line| line.strip_prefix("tree "))?;
    let ops_blob = String::from_utf8(
        Command::new("git")
            .args(["ls-tree", "-r", tree])
            .current_dir(root)
            .output()
            .ok()?
            .stdout,
    )
    .ok()?
    .lines()
    .find_map(|line| {
        let mut parts = line.split_whitespace();
        let blob = parts.nth(2)?;
        (parts.next() == Some("ops")).then(|| blob.to_string())
    })?;
    let ops: Value = serde_json::from_slice(
        &Command::new("git")
            .args(["cat-file", "-p", &ops_blob])
            .current_dir(root)
            .output()
            .ok()?
            .stdout,
    )
    .ok()?;
    let close_op = ops.get("ops").and_then(Value::as_array).and_then(|items| {
        items.iter().find(|item| {
            item.get("type").and_then(Value::as_u64) == Some(4)
                && item.get("status").and_then(Value::as_u64) == Some(2)
        })
    })?;
    let comment_id = record
        .get("comments")
        .and_then(Value::as_array)
        .and_then(|comments| comments.last())
        .and_then(|comment| comment.get("id"))
        .and_then(Value::as_str)?;
    Some(serde_json::json!({
        "event_id": tip,
        "action": "close",
        "comment_id": comment_id,
        "producer": {
            "adapter": "appsdk",
            "identity": "appsdk::bug-close"
        },
        "metadata": {
            "bug_id": bug_id,
            "status": "closed",
            "timestamp": close_op.get("timestamp")
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn bug_record_matches_identity_accepts_human_id_or_full_id() {
        let record = json!({"id": "abcdef1234567890", "human_id": "abcdef1"});
        assert!(bug_record_matches_identity(&record, "abcdef1"));
        assert!(bug_record_matches_identity(&record, "abcdef1234567890"));
        assert!(!bug_record_matches_identity(&record, "other"));
    }

    #[test]
    fn real_git_bug_triage_and_close_round_trip() {
        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let Ok(git_bug) = locate_git_bug_binary() else {
            return;
        };
        let repo_guard = TempDirGuard(std::env::temp_dir().join(format!(
            "appsdk-real-git-bug-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
        let repo = &repo_guard.0;
        fs::create_dir_all(repo).unwrap();
        for args in [
            &["init", "-b", "codex/git-bug-e2e"][..],
            &["config", "user.email", "test@example.com"][..],
            &["config", "user.name", "AppSDK Test"][..],
        ] {
            assert!(Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .status()
                .unwrap()
                .success());
        }
        fs::write(repo.join("README.md"), "real git-bug test\n").unwrap();
        assert!(Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["add", "."])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["commit", "-m", "init"])
            .status()
            .unwrap()
            .success());

        // Create a real git-bug user and adopt it non-interactively.
        let user_out = Command::new(&git_bug)
            .args([
                "user",
                "new",
                "--name",
                "AppSDK Test",
                "--email",
                "test@example.com",
                "--non-interactive",
            ])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(
            user_out.status.success(),
            "git-bug user new failed: {}",
            String::from_utf8_lossy(&user_out.stderr)
        );
        let new_bug = Command::new(&git_bug)
            .args([
                "bug",
                "new",
                "--title",
                "Real git-bug integration test",
                "--message",
                "Reproduced via real git-bug CLI",
                "--non-interactive",
            ])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(
            new_bug.status.success(),
            "git-bug bug new failed: {}",
            String::from_utf8_lossy(&new_bug.stderr)
        );
        let stdout = String::from_utf8_lossy(&new_bug.stdout);
        let bug_id = stdout
            .split_whitespace()
            .find(|tok| tok.len() >= 7 && tok.chars().all(|c| c.is_ascii_hexdigit()))
            .expect("git-bug bug new should output a hex bug id")
            .to_string();

        let record = query_bug_record(&repo, &bug_id).expect("query_bug_record must read real bug");
        assert!(bug_record_matches_identity(&record, &bug_id));
        assert_eq!(record["status"].as_str(), Some("open"));
        assert!(git_bug_close_event(&repo, &record).is_none());

        let close_out = Command::new(&git_bug)
            .args(["bug", "status", "close", &bug_id])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(close_out.status.success());
        let closed = query_bug_record(&repo, &bug_id).unwrap();
        assert_eq!(closed["status"].as_str(), Some("closed"));
        let close_event = git_bug_close_event(repo, &closed).expect("close event should exist");
        assert_eq!(close_event["action"], json!("close"));
    }
}
