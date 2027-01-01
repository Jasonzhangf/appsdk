use super::*;
use serde_json::json;

#[test]
fn rechecking_the_locked_snapshot_preserves_other_writes_and_rechecks_scope() {
    struct Fixture(std::path::PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = Fixture(std::env::temp_dir().join(format!("appsdk-ledger-recheck-{nonce}")));
    let config = root.0.join(".appsdk/project.json");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, r#"{"project_id":"fixture"}"#).unwrap();
    let value = |id: &str, requirement: &str, operation: &str, base: u64| {
        json!({
            "project_id": "fixture", "request_id": id, "requirement_id": requirement,
            "operation": operation, "base_version": base, "text": id,
            "authorization": {"role":"user","source":"fixture","original_text":"test"}
        })
    };
    let apply = |value: &Value| {
        let context = ApplyContext {
            root: &root.0,
            value,
        };
        ApplyContext::pipeline()
            .unwrap()
            .run(&context, ApplyState::Input)
            .unwrap()
    };
    let prepare = |value| {
        let context = ApplyContext {
            root: &root.0,
            value,
        };
        let Continue(loaded) = load_request(&context, ApplyState::Input).unwrap() else {
            panic!()
        };
        let Continue(admitted) = admit_request(&context, loaded).unwrap() else {
            panic!()
        };
        let Continue(ApplyState::Pending(candidate)) = decide_request(&context, admitted).unwrap()
        else {
            panic!()
        };
        candidate
    };
    let finish = |candidate: Candidate<'_>| -> Result<Value, String> {
        let context = ApplyContext {
            root: &root.0,
            value: candidate.request.value,
        };
        let locked = ApplyState::Locked(candidate, lock_ledger(&root.0)?);
        match recheck_candidate(&context, locked)? {
            Break(receipt) => Ok(receipt),
            Continue(approved) => match commit_change(&context, approved)? {
                Break(receipt) => Ok(receipt),
                Continue(_) => panic!(),
            },
        }
    };

    let alpha = value("a1", "alpha", "create", 0);
    let two_writers = prepare(&alpha);
    apply(&value("b1", "beta", "create", 0));
    assert_eq!(finish(two_writers).unwrap()["version"], 2);
    let ledger = read_ledger(&root.0).unwrap().unwrap();
    let state = validate_ledger(&ledger).unwrap();
    assert_eq!(state.current().len(), 2);
    assert_eq!(state.latest("alpha").unwrap()["text"], "a1");
    assert_eq!(state.latest("beta").unwrap()["text"], "b1");

    let update = value("a2", "alpha", "replace", 1);
    let repeated_request = prepare(&update);
    let competing_update = value("a3", "alpha", "replace", 1);
    let stale = prepare(&competing_update);
    let current = apply(&update);
    let original = read_ledger(&root.0).unwrap().unwrap();
    let replay = finish(repeated_request).unwrap();
    assert_eq!(replay["reused"], true);
    assert_eq!(replay["version"], current["version"]);
    assert_eq!(
        finish(stale).unwrap_err(),
        "REQUIREMENTS_BASE_VERSION_CONFLICT"
    );
    assert_eq!(read_ledger(&root.0).unwrap().unwrap(), original);

    let before_scope_change = value("a4", "alpha", "replace", 2);
    let pending = prepare(&before_scope_change);
    apply(&value("a5", "alpha", "replace", 2));
    let original = read_ledger(&root.0).unwrap().unwrap();
    fs::write(&config, r#"{"project_id":"different-project"}"#).unwrap();
    assert_eq!(
        finish(pending).unwrap_err(),
        "REQUIREMENTS_PROJECT_MISMATCH"
    );
    assert_eq!(read_ledger(&root.0).unwrap().unwrap(), original);
}
