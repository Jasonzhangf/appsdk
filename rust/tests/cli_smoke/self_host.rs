use super::*;

#[test]
fn source_tree_is_a_consumer_of_the_same_project_contract() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let out = run_appsdk(&["verify", "."], Some(root));
    assert!(out.status.success(), "{out:?}");
    let receipt: Value = serde_json::from_slice(&out.stdout).unwrap();
    let ledger: Value =
        serde_json::from_slice(&fs::read(root.join(".appsdk/requirements.json")).unwrap()).unwrap();
    assert_eq!(receipt["project_id"], ledger["project_id"]);
    assert_eq!(receipt["requirements_version"], ledger["version"]);
    assert_eq!(receipt["blackbox_test_status"], "configured");
}

#[test]
fn verify_rejects_another_projects_ledger_without_changes() {
    let p = TempProject(temp_dir("foreign-ledger"));
    let root = p.0.to_str().unwrap();
    assert!(run_appsdk(&["init", root], None).status.success());
    let path = p.0.join(".appsdk/requirements.json");
    let data = br#"{"project_id":"foreign","changes":[],"schema_version":1,"version":0}"#;
    fs::write(&path, data).unwrap();
    let result = run_appsdk(&["verify", root], None);
    assert!(!result.status.success(), "{result:?}");
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("REQUIREMENTS_PROJECT_MISMATCH"),
        "{result:?}"
    );
    assert_eq!(fs::read(path).unwrap(), data);
}

#[test]
fn inspect_resolves_the_same_bindings_and_graph_as_execution() {
    let output = run_appsdk(&["dagpipe", "inspect"], None);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let routes = report["commands"].as_array().unwrap();
    for key in [
        "version",
        "init",
        "verify",
        "requirements",
        "goal",
        "longhorizon",
        "task",
        "bug",
        "setup-deps",
        "memory",
        "communication",
        "dagpipe",
        "collab",
        "subagent",
        "config",
    ] {
        assert_eq!(
            routes.iter().filter(|row| row["command"] == key).count(),
            1,
            "{key}"
        );
    }
    for graph in report["graphs"].as_array().unwrap() {
        let topology =
            pipeline_runtime::graph_topology(&serde_json::from_value(graph.clone()).unwrap())
                .unwrap();
        let steps = report["execution"][graph["id"].as_str().unwrap()]
            .as_array()
            .unwrap();
        assert_eq!(steps.len(), topology.order.len());
        for (step, name) in steps.iter().zip(topology.order) {
            assert_eq!(step["chip"], name);
            assert!(step["effect"].is_string());
        }
    }
    assert_eq!(
        report["execution"]["requirements.apply"][5]["effect"],
        "Write"
    );
    for id in [
        "appsdk.dispatch",
        "init",
        "memory",
        "verify",
        "memory.commit",
        "requirements.apply",
        "appsdk.goal_commands",
        "goal.store",
        "task.block",
        "communication.dispatch",
        "bug",
        "setup_deps",
    ] {
        assert_eq!(
            report["graphs"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|g| g["id"] == id)
                .count(),
            1,
            "{id}"
        );
    }
    for row in routes {
        assert!(report["objects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["object"] == row["object"]));
        if let Some(via) = row["via"].as_array() {
            assert!(report["relations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|edge| edge["from"] == via[0]
                    && edge["relation"] == via[1]
                    && edge["direction"] == via[2]
                    && edge["to"] == row["object"]));
        }
    }
    assert!(!run_appsdk(&["not-a-chip"], None).status.success());
}

#[test]
fn first_memory_entry_and_legacy_index_use_the_same_source() {
    let p = TempProject(temp_dir("self-memory"));
    let root = p.0.to_str().unwrap();
    let home = p.0.join("index");
    let run = |binary: &str, args: &[&str]| {
        let result = std::process::Command::new(binary)
            .args(args)
            .env("HOME", root)
            .env("PROJECT_MEMORY_HOME", &home)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let sdk = env!("CARGO_BIN_EXE_appsdk");
    let standalone = env!("CARGO_BIN_EXE_project-memory");
    let entry = run(
        sdk,
        &[
            "memory",
            "entry",
            root,
            "--category",
            "knowledge",
            "--id",
            "first",
            "--title",
            "first",
            "--text",
            "first text",
        ],
    );
    assert_eq!(entry["status"], "written");
    let path = p.0.join("memory/knowledge.jsonl");
    let original = fs::read(&path).unwrap();
    let db = fs::read_dir(home.join("projects"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("index.sqlite");
    let changed = rusqlite::Connection::open(&db)
        .unwrap()
        .execute(
            "UPDATE index_profile SET value='0' WHERE key='schema_version'",
            [],
        )
        .unwrap();
    assert_eq!(changed, 1);
    let result = run(standalone, &["verify", root]);
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["schema_version"], result["expected_schema_version"]);
    assert_eq!(run(sdk, &["project-memory", "verify", root]), result);
    assert_eq!(fs::read(path).unwrap(), original);
}

#[test]
fn memory_rejects_conflicts_and_promotes_only_bound_approvals() {
    let p = TempProject(temp_dir("memory-policy"));
    let sdk = env!("CARGO_BIN_EXE_appsdk");
    let mem = env!("CARGO_BIN_EXE_project-memory");
    let run = |bin: &str, args: &[&str], ok: bool| {
        let result = std::process::Command::new(bin)
            .args(args)
            .env("HOME", &p.0)
            .env("PROJECT_MEMORY_HOME", p.0.join("store"))
            .current_dir(&p.0)
            .output()
            .unwrap();
        assert_eq!(result.status.success(), ok, "{args:?} {result:?}");
        if ok {
            serde_json::from_slice::<Value>(&result.stdout).unwrap()
        } else {
            Value::Null
        }
    };
    run(sdk, &["init", "."], true);
    run(
        mem,
        &[
            "entry",
            ".",
            "--id",
            "example",
            "--category",
            "knowledge",
            "--text",
            "private-content",
        ],
        true,
    );
    let raw = p.0.join("memory/knowledge.jsonl");
    let before = fs::read(&raw).unwrap();
    run(
        sdk,
        &[
            "project-memory",
            "entry",
            ".",
            "--id",
            "example",
            "--category",
            "lesson",
            "--text",
            "conflict",
        ],
        false,
    );
    assert_eq!(fs::read(&raw).unwrap(), before);
    assert!(!p.0.join("memory/lesson.jsonl").exists());
    run(
        mem,
        &[
            "promote",
            ".",
            "--id",
            "example",
            "--level",
            "2",
            "--evidence",
            "receipt",
        ],
        true,
    );
    let read = run(sdk, &["memory", "get", "example", "."], true);
    assert_eq!(read["matches"][0]["memory_level"], 2);
    assert_eq!(read["matches"][0]["content"], "private-content");
    run(
        mem,
        &[
            "entry", ".", "--global", "--id", "shared", "--text", "common",
        ],
        true,
    );
    assert_eq!(
        run(sdk, &["memory", "get", "shared", "."], true)["matches"][0]["scope"],
        "global"
    );
    let scope = serde_json::json!({"kind":"project","root":p.0.canonicalize().unwrap()});
    let mut approval = serde_json::json!({"entry_id":"rule","revision":1,"state":"approved","role":"user",
        "scope":scope,"source":"fixture","text":"approve fixture"});
    let entry = serde_json::json!({"id":"rule","entry_kind":"rule","category":"knowledge","title":"sample","content":"fixture",
        "rule_control":{"clause":{"scope":"project","scenario":"verify","trigger":"request","state_before":"pending",
            "state_after":"verified","owner":"project","allowed_actions":["verify"],"forbidden_actions":["delete"],
            "effects":["receipt"],"evidence":["fixture"],"governance":{"operation":"verify"}},"approval":approval}});
    fs::write(p.0.join("entry.json"), entry.to_string()).unwrap();
    assert_eq!(
        run(mem, &["entry", ".", "--input", "entry.json"], true)["approval_applied"],
        false
    );
    let before = fs::read(&raw).unwrap();
    let mut args = vec![
        "promote",
        ".",
        "--id",
        "rule",
        "--level",
        "1",
        "--evidence",
        "receipt",
    ];
    run(mem, &args, false);
    args.extend(["--approval", "approval.json"]);
    approval["revision"] = serde_json::json!(2);
    fs::write(p.0.join("approval.json"), approval.to_string()).unwrap();
    run(mem, &args, false);
    assert_eq!(fs::read(&raw).unwrap(), before);
    approval["revision"] = serde_json::json!(1);
    fs::write(p.0.join("approval.json"), approval.to_string()).unwrap();
    assert_eq!(run(mem, &args, true)["result"]["approval_applied"], true);
    let approved = fs::read(&raw).unwrap();
    assert_eq!(run(mem, &args, true)["result"]["deduplicated"], true);
    assert_eq!(fs::read(&raw).unwrap(), approved);
    assert_eq!(
        run(sdk, &["memory", "get", "rule", "."], true)["matches"][0]["memory_level"],
        1
    );
    let log = fs::read_to_string(p.0.join(".appsdk-control/command-invocations.jsonl")).unwrap();
    assert!(!log.contains("private-content"));
    let rows = log
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect::<Vec<_>>();
    assert!(rows.iter().any(|v| v["command"] == "memory.entry"
        && v["outcome"] == "error"
        && v["error_code"] == "MEMORY_CATEGORY_CHANGE"));
    assert!(rows
        .iter()
        .any(|v| v["command"] == "memory.promote" && v["outcome"] == "success"));
    assert!(rows
        .iter()
        .any(|v| v["command"] == "memory.promote" && v["outcome"] == "error"));
}
