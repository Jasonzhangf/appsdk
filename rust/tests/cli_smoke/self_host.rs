use super::*;

#[test]
fn chip_references_follow_the_installed_skill_layout() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sdk-skill-sources/appsdk-project-governance");
    let out = run_appsdk(&["dagpipe", "inspect"], None);
    assert!(out.status.success());
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(fs::read_to_string(root.join("SKILL.md"))
        .unwrap()
        .contains("(references/chips.md)"));
    let index = fs::read_to_string(root.join("references/chips.md")).unwrap();
    let dir = root.join("references/chips");
    let graphs = report["graphs"].as_array().unwrap();
    assert_eq!(fs::read_dir(&dir).unwrap().count(), graphs.len());
    for graph in graphs {
        let id = graph["id"].as_str().unwrap();
        assert!(index.contains(&format!("(chips/{id}.md)")), "{id}");
        let doc = fs::read_to_string(dir.join(format!("{id}.md"))).unwrap();
        let mut sections = doc.split("\n## ").skip(1);
        for step in report["execution"][id].as_array().unwrap() {
            let name = step["chip"].as_str().unwrap();
            let node = graph["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|n| n["id"] == name)
                .unwrap();
            let section = sections.next().unwrap_or_else(|| panic!("{id}/{name}"));
            assert_eq!(section.lines().next(), Some(name), "{id}");
            let ports = format!(
                "`{} → {}` · `{}`",
                node["inputs"][0].as_str().unwrap(),
                node["output"]["id"].as_str().unwrap(),
                step["effect"].as_str().unwrap()
            );
            assert!(section.contains(&ports), "{id}/{name} expected {ports}");
        }
        assert!(sections.next().is_none(), "{id}");
    }
}

#[test]
fn operator_references_cover_every_base_operator() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sdk-skill-sources/appsdk-project-governance");
    let out = run_appsdk(&["dagpipe", "operators"], None);
    assert!(out.status.success(), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let ops = report["operators"].as_array().unwrap();
    assert!(ops.len() >= 168);
    assert_eq!(report["count"].as_u64(), Some(ops.len() as u64));

    assert!(fs::read_to_string(root.join("SKILL.md"))
        .unwrap()
        .contains("(references/operators.md)"));
    assert!(fs::read_to_string(root.join("references/primitives.md"))
        .unwrap()
        .contains("(operators.md)"));
    let index = fs::read_to_string(root.join("references/operators.md")).unwrap();

    let mut by_cat: std::collections::BTreeMap<&str, Vec<&str>> = std::collections::BTreeMap::new();
    for spec in ops {
        let cat = spec["category"].as_str().unwrap();
        let name = spec["name"].as_str().unwrap();
        by_cat.entry(cat).or_default().push(name);
    }

    let dir = root.join("references/operators");
    let actual_files: std::collections::BTreeSet<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    let expected_files: std::collections::BTreeSet<String> =
        by_cat.keys().map(|cat| format!("{cat}.md")).collect();
    assert_eq!(actual_files, expected_files, "operator manual files drift");

    for (cat, expected_names) in &by_cat {
        assert!(index.contains(&format!("(operators/{cat}.md)")), "{cat}");
        let doc = fs::read_to_string(dir.join(format!("{cat}.md"))).unwrap();
        let mut sections = doc.split("\n## ");
        let intro = sections.next().unwrap();
        assert!(
            intro.starts_with(&format!("# {cat} · ")),
            "{cat} intro heading"
        );
        assert!(
            intro.contains("```rust"),
            "{cat} intro missing rust import/sample"
        );

        let mut actual_names = Vec::new();
        for section in sections {
            let name = section.lines().next().unwrap().trim();
            actual_names.push(name);
            assert!(
                section.contains("```rust"),
                "{cat}/{name} missing rust signature/example block"
            );
            assert!(
                section.lines().count() >= 5,
                "{cat}/{name} section too thin"
            );
        }
        assert_eq!(
            &actual_names, expected_names,
            "{cat} section headings must match BASE_OPERATORS in exact order"
        );
    }

    // Filtered CLI queries
    let lut_out = run_appsdk(&["dagpipe", "operators", "--category", "lut"], None);
    assert!(lut_out.status.success(), "{lut_out:?}");
    let lut_json: Value = serde_json::from_slice(&lut_out.stdout).unwrap();
    assert_eq!(lut_json["count"].as_u64(), Some(by_cat["lut"].len() as u64));
    assert!(lut_json["operators"]
        .as_array()
        .unwrap()
        .iter()
        .all(|spec| spec["category"] == "lut"));

    let single_out = run_appsdk(
        &[
            "dagpipe",
            "operators",
            "--category",
            "lut",
            "--name",
            "source_fallback",
        ],
        None,
    );
    assert!(single_out.status.success(), "{single_out:?}");
    let single_json: Value = serde_json::from_slice(&single_out.stdout).unwrap();
    assert_eq!(single_json["count"].as_u64(), Some(1));
    let sig = single_json["operators"][0]["signature"].as_str().unwrap();
    assert!(
        sig.contains("rows:") && sig.contains("key:") && sig.contains("value:"),
        "{sig}"
    );

    let bad_cat = run_appsdk(
        &["dagpipe", "operators", "--category", "does_not_exist"],
        None,
    );
    assert!(!bad_cat.status.success(), "{bad_cat:?}");
    assert!(
        String::from_utf8_lossy(&bad_cat.stderr).contains("UNKNOWN_OPERATOR_CATEGORY"),
        "{bad_cat:?}"
    );

    let q_circuit = run_appsdk(&["dagpipe", "operators", "--query", "circuit"], None);
    assert!(q_circuit.status.success(), "{q_circuit:?}");
    let qc_json: Value = serde_json::from_slice(&q_circuit.stdout).unwrap();
    assert!(qc_json["operators"]
        .as_array()
        .unwrap()
        .iter()
        .any(|spec| spec["name"] == "circuit_breaker_step"));

    let q_page = run_appsdk(&["dagpipe", "operators", "--query", "PAGINATE"], None);
    assert!(q_page.status.success(), "{q_page:?}");
    let qp_json: Value = serde_json::from_slice(&q_page.stdout).unwrap();
    assert!(qp_json["operators"]
        .as_array()
        .unwrap()
        .iter()
        .any(|spec| spec["name"] == "paginate_slice"));

    let q_empty = run_appsdk(
        &["dagpipe", "operators", "--query", "nonexistent_xyz_999"],
        None,
    );
    assert!(q_empty.status.success(), "{q_empty:?}");
    let qe_json: Value = serde_json::from_slice(&q_empty.stdout).unwrap();
    assert_eq!(qe_json["count"].as_u64(), Some(0));
    assert_eq!(qe_json["operators"].as_array().unwrap().len(), 0);
}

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
    assert_eq!(
        receipt["verification_skill"],
        ".agents/skills/verify-appsdk"
    );
    assert_eq!(receipt["verification_skill_status"], "configured");
    assert_eq!(receipt["verification_feature_count"], 3);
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
        "memory",
        "dagpipe",
        "catalog",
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
    let relations = report["relations"].as_array().unwrap();
    for row in routes {
        assert!(report["objects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["object"] == row["object"]));
        if row["command"] == "version" {
            assert!(
                row["via"].is_null(),
                "root version command anchors Distribution"
            );
        } else {
            let via = row["via"].as_array().unwrap_or_else(|| {
                panic!("command {} missing ontology via relation", row["command"])
            });
            assert!(relations.iter().any(|edge| edge["from"] == via[0]
                && edge["relation"] == via[1]
                && edge["direction"] == via[2]
                && edge["to"] == row["object"]));
        }
    }
    for obj in report["objects"].as_array().unwrap() {
        let name = obj["object"].as_str().unwrap();
        assert!(
            relations
                .iter()
                .any(|edge| edge["from"] == name || edge["to"] == name),
            "orphan ontology object without mediating relation: {name}"
        );
    }
    let chips = report["chips"].as_array().unwrap();
    assert_eq!(chips.len(), report["graphs"].as_array().unwrap().len());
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
