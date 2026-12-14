use pipeline_runtime::{ontology::*, *};
use serde_json::json;

#[test]
fn ownership_binds_once_and_reuses_dynamic_keys() {
    let a = ObjectRule::new(
        "Workspace",
        "workspace",
        "workspace.json",
        "-",
        "workspace",
        false,
    );
    let b = ObjectRule::new("Task", "task", "tasks.json", "-", "tasks", true);
    let mut edge = RelationRule {
        from: "Workspace",
        relation: "owns",
        to: "Task",
        direction: "downward",
        cardinality: "0..*",
    };
    let chip = Ownership::bind(&a, &edge, &b).unwrap();
    for n in ["one", "two"] {
        let x = json!({"workspace":"p","task":n});
        assert_eq!(chip.keys(&x), Ok(("p", n)));
    }
    assert!(chip.keys(&json!({"workspace":"p"})).is_err());
    assert!(Ownership::bind(&b, &edge, &a).is_err());
    edge.cardinality = "1..1";
    assert!(Ownership::bind(&a, &edge, &b).is_err());
    edge.cardinality = "0..*";
    let objects = [a, b];
    assert!(Ownership::load(&objects, &[], "Workspace", "Task").is_err());
    assert!(Ownership::load(&objects, std::slice::from_ref(&edge), "Workspace", "Task").is_ok());
    let duplicate = RelationRule { ..edge };
    assert_eq!(
        Ownership::load(&objects, &[edge, duplicate], "Workspace", "Task").unwrap_err(),
        "TABLE_RULE_AMBIGUOUS"
    );
}

#[test]
fn graph_cannot_elide_or_reorder_required_semantics() {
    let g = parse_graph_json(include_str!(
        "../../contracts/dagpipe/notification.graph.json"
    ))
    .unwrap();
    let steps = g
        .nodes
        .iter()
        .map(|n| (n.operator.as_str(), n.operator_version.as_str()))
        .collect::<Vec<_>>();
    let spec = ObjectFlow {
        input: "notification_object",
        output: "notification_terminal",
        steps: &steps,
    };
    spec.validate(&g).unwrap();
    let mut bad = g.clone();
    bad.nodes[1].operator = bad.nodes[0].operator.clone();
    assert!(spec.validate(&bad).is_err());
    let mut bad = g.clone();
    bad.nodes[0].output_selector.exclude.insert("events".into());
    assert!(spec.validate(&bad).is_err());
    let mut bad = g.clone();
    bad.nodes.remove(0);
    bad.edges.remove(0);
    bad.nodes[0].inputs = g.nodes[0].inputs.clone();
    graph_topology(&bad).unwrap();
    assert!(spec.validate(&bad).is_err());
}

#[test]
fn typed_chain_is_ordered_by_ports_and_rejects_missing_links() {
    use std::ops::ControlFlow::{Break, Continue};
    let add: table_engine::Step<(), i32, i32> = |_, v| Ok(Continue(v + 1));
    let double: table_engine::Step<(), i32, i32> = |_, v| Ok(Continue(v * 2));
    let finish: table_engine::Step<(), i32, i32> = |_, v| Ok(Break(v));
    let rows = [
        ("save", "checked", "done", finish),
        ("double", "sum", "checked", double),
        ("add", "input", "sum", add),
    ];
    let plan = bind_chain("sample", "input", "done", rows).unwrap();
    assert_eq!(
        graph_topology(plan.graph()).unwrap().order,
        ["add", "double", "save"]
    );
    assert_eq!(plan.run(&(), 2).unwrap(), 6);
    assert_eq!(plan.run(&(), 3).unwrap(), 8);
    let swapped = bind_chain(
        "sample",
        "input",
        "done",
        [
            rows[0],
            ("double", "input", "sum", double),
            ("add", "sum", "checked", add),
        ],
    )
    .unwrap();
    assert_eq!(swapped.run(&(), 2).unwrap(), 5);
    assert!(bind_chain("sample", "input", "done", [rows[0]]).is_err());
    assert!(bind_chain("sample", "input", "done", [rows[0], rows[0]]).is_err());
}
