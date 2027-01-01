use super::*;

#[test]
fn collab_work_role_graphs_are_embedded_single_entry_exit_and_registered() {
    for path in [
        "docs/dagpipe/collab-work-role-registration.graph.json",
        "docs/dagpipe/collab-role-assignment.graph.json",
        "docs/dagpipe/collab-required-review.graph.json",
    ] {
        let (_, source) = embedded_graph_paths()
            .into_iter()
            .find(|(candidate, _)| *candidate == path)
            .expect("work-role operation graph must remain embedded");
        let graph = parse_graph_json(source).unwrap();
        ensure_single_source_single_sink(&graph).unwrap();
        validate_graph_registry(&graph).unwrap();
        let mut unregistered = graph.clone();
        unregistered.nodes[0].operator = "collab.work_roles.unregistered".into();
        assert!(validate_graph_registry(&unregistered).is_err());
    }
}

#[test]
fn desktop_bridge_graphs_are_embedded_and_registered() {
    for path in [
        "docs/dagpipe/collab-desktop-bridge-service.graph.json",
        "docs/dagpipe/collab-desktop-bridge-delivery.graph.json",
    ] {
        let (_, source) = embedded_graph_paths()
            .into_iter()
            .find(|(p, _)| *p == path)
            .unwrap();
        let graph = parse_graph_json(source).unwrap();
        ensure_single_source_single_sink(&graph).unwrap();
        validate_graph_registry(&graph).unwrap();
    }
}

#[test]
fn fix_and_notification_graphs_are_single_source_single_sink() {
    for source in [FIX_LIFECYCLE_GRAPH, NOTIFICATION_LIFECYCLE_GRAPH] {
        let graph = parse_graph_json(source).unwrap();
        ensure_single_source_single_sink(&graph).unwrap();
    }
}

#[test]
fn collab_context_design_graph_is_single_source_single_sink_and_registered() {
    let (_, source) = embedded_graph_paths()
        .into_iter()
        .find(|(path, _)| *path == "docs/dagpipe/collab-context.graph.json")
        .expect("the collab context graph is embedded");
    let graph = parse_graph_json(source).unwrap();
    ensure_single_source_single_sink(&graph).unwrap();
    validate_graph_registry(&graph).unwrap();
}

#[test]
fn name_ownership_and_board_assignment_graphs_are_embedded_and_registered() {
    for (path, expected_id, expected_operators) in [
        (
            "docs/dagpipe/collab-goal-ownership.graph.json",
            "appsdk-collab-goal-ownership",
            vec![
                "appsdk.collab_goal.resolve_owner",
                "appsdk.collab_goal.select_record",
                "appsdk.collab_goal.apply_transition",
                "appsdk.collab_goal.reconcile_schedule",
                "appsdk.collab_goal.emit_result",
            ],
        ),
        (
            "docs/dagpipe/collab-name-ownership.graph.json",
            "appsdk-collab-name-ownership",
            vec![
                "appsdk.collab_name.read_ownership",
                "appsdk.collab_name.classify_resolution",
                "appsdk.collab_name.commit_resolution",
                "appsdk.collab_name.sync_open_assignments",
                "appsdk.collab_name.emit_outcome",
            ],
        ),
        (
            "docs/dagpipe/collab-board-assignment-lifecycle.graph.json",
            "appsdk-collab-board-assignment-lifecycle",
            vec![
                "appsdk.collab_assignment.read_task",
                "appsdk.collab_assignment.classify_source",
                "appsdk.collab_assignment.authorize_target",
                "appsdk.collab_assignment.commit",
                "appsdk.collab_assignment.emit_result",
            ],
        ),
    ] {
        let (_, source) = embedded_graph_paths()
            .into_iter()
            .find(|(embedded_path, _)| *embedded_path == path)
            .unwrap_or_else(|| panic!("{path} is embedded"));
        let graph = parse_graph_json(source).unwrap();
        ensure_single_source_single_sink(&graph).unwrap();
        validate_graph_registry(&graph).unwrap();
        assert_eq!(graph.id, expected_id);
        assert_eq!(
            graph
                .nodes
                .iter()
                .map(|node| node.operator.as_str())
                .collect::<Vec<_>>(),
            expected_operators
        );
    }
}

#[test]
fn collab_subagent_command_design_graph_is_single_source_single_sink_and_registered() {
    let (_, source) = embedded_graph_paths()
        .into_iter()
        .find(|(path, _)| *path == "docs/dagpipe/collab-subagent-command.graph.json")
        .expect("the collab subagent command graph is embedded");
    let graph = parse_graph_json(source).unwrap();
    ensure_single_source_single_sink(&graph).unwrap();
    validate_graph_registry(&graph).unwrap();
    assert_eq!(graph.id, "appsdk-collab-subagent-command");
    assert_eq!(
        graph
            .nodes
            .iter()
            .map(|node| node.operator.as_str())
            .collect::<Vec<_>>(),
        vec![
            "appsdk.collab_subagent.parse_request",
            "appsdk.collab_subagent.reconcile_identity",
            "appsdk.collab_subagent.admit_request",
            "appsdk.collab_subagent.apply_action",
            "appsdk.collab_subagent.emit_result",
        ]
    );
}

#[test]
fn collab_peer_lifecycle_design_graph_is_single_source_single_sink_and_registered() {
    let (_, source) = embedded_graph_paths()
        .into_iter()
        .find(|(path, _)| *path == "docs/dagpipe/collab-peer-lifecycle.graph.json")
        .expect("the collab peer lifecycle graph is embedded");
    let graph = parse_graph_json(source).unwrap();
    ensure_single_source_single_sink(&graph).unwrap();
    validate_graph_registry(&graph).unwrap();
    assert_eq!(graph.id, "appsdk-collab-peer-lifecycle");
    assert_eq!(
        graph
            .nodes
            .iter()
            .map(|node| node.operator.as_str())
            .collect::<Vec<_>>(),
        vec![
            "appsdk.collab_peer_lifecycle.receive_request",
            "appsdk.collab_peer_lifecycle.parse_intent",
            "appsdk.collab_peer_lifecycle.admit_request",
            "appsdk.collab_peer_lifecycle.execute_lifecycle_branch",
            "appsdk.collab_peer_lifecycle.readback",
            "appsdk.collab_peer_lifecycle.emit_result",
        ]
    );
}

#[test]
fn collab_host_resource_recovery_design_graph_is_single_source_single_sink_and_registered() {
    let (_, source) = embedded_graph_paths()
        .into_iter()
        .find(|(path, _)| *path == "docs/dagpipe/collab-host-resource-recovery.graph.json")
        .expect("the host resource recovery graph is embedded");
    let graph = parse_graph_json(source).unwrap();
    ensure_single_source_single_sink(&graph).unwrap();
    validate_graph_registry(&graph).unwrap();
    assert_eq!(graph.id, "appsdk-collab-host-resource-recovery");
    assert_eq!(
        graph
            .nodes
            .iter()
            .map(|node| node.operator.as_str())
            .collect::<Vec<_>>(),
        vec![
            "appsdk.collab_host_resource.scan_route_inventory",
            "appsdk.collab_host_resource.classify_route_ownership",
            "appsdk.collab_host_resource.archive_retire_candidates",
            "appsdk.collab_host_resource.rewrite_route_index",
            "appsdk.collab_host_resource.enforce_resource_budget",
            "appsdk.collab_host_resource.publish_recovery_receipt",
        ]
    );
}

#[test]
fn graph_manifest_covers_every_embedded_graph_and_validate_reports_contracted_designs() {
    let result = validate_graph_contracts().unwrap();
    let graph_ids = result["graphs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|graph| graph["id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert!(graph_ids.contains(&"appsdk-fix-lifecycle"));
    assert!(graph_ids.contains(&"appsdk-notification-object"));
    assert!(graph_ids.contains(&"appsdk-collab-name-ownership"));
    assert!(graph_ids.contains(&"appsdk-collab-board-assignment-lifecycle"));
    assert!(graph_ids.contains(&"appsdk-collab-subagent-command"));
    assert!(graph_ids.contains(&"appsdk-collab-stewardship-patrol"));
    assert!(graph_ids.contains(&"appsdk-collab-peer-lifecycle"));
    assert!(graph_ids.contains(&"appsdk-collab-appserver-route-repair"));
    assert!(graph_ids.contains(&"appsdk-collab-subscription-lifecycle"));
    assert!(graph_ids.contains(&"appsdk-collab-notification-consumption"));
    assert!(result["compiled_registry"].as_bool().unwrap());
    assert!(result["manifest"]["graphs"].as_array().unwrap().len() == embedded_graph_paths().len());
    let graph = |id: &str| {
        result["graphs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|graph| graph["id"] == id)
            .unwrap()
    };
    assert_eq!(
        graph("appsdk-notification-object")["binding_kind"],
        "executable"
    );
    assert_eq!(
        graph("appsdk-collab-name-ownership")["binding_kind"],
        "design"
    );
}

#[test]
fn rex_and_federation_graphs_compile_with_project_operator_registry() {
    for source in [
        include_str!(concat!(
            env!("OUT_DIR"),
            "/assets/docs/dagpipe/collab-rex-adaptor.graph.json"
        )),
        include_str!(concat!(
            env!("OUT_DIR"),
            "/assets/docs/dagpipe/collab-federation.graph.json"
        )),
    ] {
        let graph = parse_graph_json(source).unwrap();
        ensure_single_source_single_sink(&graph).unwrap();
        validate_graph_registry(&graph).unwrap();

        let mut invalid = graph;
        invalid.nodes[0].operator = "appsdk.unregistered_transport_operator".to_owned();
        let error = validate_graph_registry(&invalid).unwrap_err();
        assert!(
            error.starts_with("DAGPIPE_DESIGN_GRAPH_OPERATOR_SCOPE_INVALID:"),
            "{error}"
        );
    }
}

#[test]
fn validate_graph_registry_rejects_design_operator_on_non_design_graph() {
    let source = include_str!(concat!(
        env!("OUT_DIR"),
        "/assets/docs/dagpipe/collab-context.graph.json"
    ));
    let mut graph = parse_graph_json(source).unwrap();
    graph.id = "appsdk-collab-unknown-design".to_owned();

    let error = validate_graph_registry(&graph).unwrap_err();

    assert!(
        error.starts_with(
            "DAGPIPE_DESIGN_OPERATOR_GRAPH_SCOPE_INVALID:appsdk-collab-unknown-design"
        ),
        "{error}"
    );
}

#[test]
fn validate_graph_contracts_detects_duplicate_manifest_entries() {
    let mut manifest: Value = serde_json::from_str(DAGPIPE_GRAPH_MANIFEST).unwrap();
    manifest["graphs"][1]["path"] = manifest["graphs"][0]["path"].clone();
    let error = validate_graph_contracts_with_manifest(&manifest.to_string()).unwrap_err();
    assert!(
        error.starts_with("DAGPIPE_GRAPH_MANIFEST_DUPLICATE_PATH:"),
        "{error}"
    );

    let mut manifest: Value = serde_json::from_str(DAGPIPE_GRAPH_MANIFEST).unwrap();
    manifest["graphs"][1]["id"] = manifest["graphs"][0]["id"].clone();
    let error = validate_graph_contracts_with_manifest(&manifest.to_string()).unwrap_err();
    assert!(
        error.starts_with("DAGPIPE_GRAPH_MANIFEST_DUPLICATE_ID:"),
        "{error}"
    );
}

#[test]
fn validate_graph_contracts_rejects_embedded_path_mismatch() {
    let mut manifest: Value = serde_json::from_str(DAGPIPE_GRAPH_MANIFEST).unwrap();
    manifest["graphs"][0]["path"] = json!("docs/dagpipe/not-embedded.graph.json");
    let error = validate_graph_contracts_with_manifest(&manifest.to_string()).unwrap_err();
    assert!(
        error.starts_with("DAGPIPE_GRAPH_MANIFEST_MISSING_SOURCE:"),
        "{error}"
    );
}

#[test]
fn validate_graph_registry_rejects_design_operator_on_executable_graph() {
    let mut graph = parse_graph_json(FIX_LIFECYCLE_GRAPH).unwrap();
    graph.nodes[0].operator = design_graph_operator_names()[0].to_owned();
    let error = validate_graph_registry(&graph).unwrap_err();
    assert!(
        error.starts_with("DAGPIPE_DESIGN_OPERATOR_GRAPH_SCOPE_INVALID:appsdk-fix-lifecycle"),
        "{error}"
    );
}

#[test]
fn single_source_single_sink_rejects_fan_out() {
    let mut graph = parse_graph_json(NOTIFICATION_LIFECYCLE_GRAPH).unwrap();
    graph.nodes[0].inputs = vec![
        graph.nodes[0].inputs[0].clone(),
        "notification_draft".to_owned(),
    ];
    let error = ensure_single_source_single_sink(&graph).unwrap_err();
    assert!(error.starts_with("DAGPIPE_NODE_MUST_HAVE_SINGLE_INPUT"));
}

#[test]
fn single_source_single_sink_rejects_multiple_graph_outputs() {
    let mut graph = parse_graph_json(FIX_LIFECYCLE_GRAPH).unwrap();
    graph.outputs.push("candidate_state".to_owned());
    let error = ensure_single_source_single_sink(&graph).unwrap_err();
    assert!(error.starts_with("DAGPIPE_GRAPH_MUST_BE_SINGLE_SOURCE_SINGLE_SINK"));
}

#[test]
fn single_source_single_sink_rejects_unbound_or_unconsumed_outputs() {
    let mut graph = parse_graph_json(FIX_LIFECYCLE_GRAPH).unwrap();
    graph.outputs = vec!["missing_state".to_owned()];
    let error = ensure_single_source_single_sink(&graph).unwrap_err();
    assert!(error.starts_with("DAGPIPE_GRAPH_OUTPUT_UNBOUND"));

    let mut graph = parse_graph_json(FIX_LIFECYCLE_GRAPH).unwrap();
    graph.nodes.last_mut().unwrap().inputs[0] = "orphan_state".to_owned();
    let error = ensure_single_source_single_sink(&graph).unwrap_err();
    assert!(error.starts_with("DAGPIPE_ARC_UNCONSUMED"));
}

#[test]
fn single_source_single_sink_rejects_cycle_that_passes_local_shape_checks() {
    let graph = parse_graph_json(
        r#"{
          "id": "cycle",
          "version": "0.1.0",
          "inputs": [{"id": "source_arc", "schema": "Any"}],
          "nodes": [
            {"id": "a", "operator": "x", "operator_version": "1", "inputs": ["arc_b"],
             "output": {"id": "arc_a", "schema": "Any"},
             "input_selector": {"include": [], "exclude": [], "predicate": null},
             "output_selector": {"include": [], "exclude": [], "predicate": null},
             "iterator": "Whole"},
            {"id": "b", "operator": "y", "operator_version": "1", "inputs": ["arc_a"],
             "output": {"id": "arc_b", "schema": "Any"},
             "input_selector": {"include": [], "exclude": [], "predicate": null},
             "output_selector": {"include": [], "exclude": [], "predicate": null},
             "iterator": "Whole"}
          ],
          "edges": [
            {"from": "a", "to": "b", "arc_id": "arc_a"},
            {"from": "b", "to": "a", "arc_id": "arc_b"}
          ],
          "outputs": ["arc_a"]
        }"#,
    )
    .unwrap();
    let error = ensure_single_source_single_sink(&graph).unwrap_err();
    assert!(
        error.starts_with("DAGPIPE_GRAPH_TOPOLOGY_INVALID"),
        "{error}"
    );
    assert!(error.contains("cycle"), "{error}");
}

#[test]
fn single_source_single_sink_rejects_edge_arc_endpoint_mismatch() {
    // Passes the local per-node/per-ARC shape checks: every node has one
    // input, every produced ARC is consumed, and the declared output is
    // bound. Only the shared topology validator rejects the edge whose
    // `arc_id` is not the source node's output.
    let graph = parse_graph_json(
        r#"{
          "id": "endpoint_mismatch",
          "version": "0.1.0",
          "inputs": [{"id": "source_arc", "schema": "Any"}],
          "nodes": [
            {"id": "a", "operator": "x", "operator_version": "1", "inputs": ["source_arc"],
             "output": {"id": "arc_a", "schema": "Any"},
             "input_selector": {"include": [], "exclude": [], "predicate": null},
             "output_selector": {"include": [], "exclude": [], "predicate": null},
             "iterator": "Whole"},
            {"id": "b", "operator": "y", "operator_version": "1", "inputs": ["arc_a"],
             "output": {"id": "arc_b", "schema": "Any"},
             "input_selector": {"include": [], "exclude": [], "predicate": null},
             "output_selector": {"include": [], "exclude": [], "predicate": null},
             "iterator": "Whole"},
            {"id": "c", "operator": "z", "operator_version": "1", "inputs": ["arc_b"],
             "output": {"id": "arc_c", "schema": "Any"},
             "input_selector": {"include": [], "exclude": [], "predicate": null},
             "output_selector": {"include": [], "exclude": [], "predicate": null},
             "iterator": "Whole"}
          ],
          "edges": [
            {"from": "a", "to": "b", "arc_id": "arc_b"}
          ],
          "outputs": ["arc_c"]
        }"#,
    )
    .unwrap();
    let error = ensure_single_source_single_sink(&graph).unwrap_err();
    assert!(
        error.starts_with("DAGPIPE_GRAPH_TOPOLOGY_INVALID"),
        "{error}"
    );
}
