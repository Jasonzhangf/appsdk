use pipeline_runtime::ontology::{compat, flag_lut, fold, fsm, identity, sealed};
use pipeline_runtime::operators::BASE_OPERATORS;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobState {
    Idle,
    Running,
    Done,
}

impl sealed::ObjectStateSpec for JobState {
    const INITIAL: Self = Self::Idle;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobEvent {
    Start,
    Finish,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobAction {
    Spawn,
    Complete,
}

const JOB_TRANSITIONS: &[fsm::TransitionRow<JobState, JobEvent, JobAction>] = &[
    fsm::TransitionRow {
        from: JobState::Idle,
        on: JobEvent::Start,
        to: JobState::Running,
        action: JobAction::Spawn,
    },
    fsm::TransitionRow {
        from: JobState::Running,
        on: JobEvent::Finish,
        to: JobState::Done,
        action: JobAction::Complete,
    },
];

struct JobPolicy;
impl sealed::FsmTransitionPolicy<JobState, JobEvent, JobAction> for JobPolicy {
    fn transitions(&self) -> &'static [fsm::TransitionRow<JobState, JobEvent, JobAction>] {
        JOB_TRANSITIONS
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RouteDecision {
    Allow,
    Deny,
}

const ROUTE_PLA: &[flag_lut::FlagRow<RouteDecision, 2>] = &[
    flag_lut::FlagRow {
        when: [flag_lut::IS, flag_lut::IS],
        out: RouteDecision::Allow,
    },
    flag_lut::FlagRow {
        when: [flag_lut::IS, flag_lut::NOT],
        out: RouteDecision::Deny,
    },
    flag_lut::FlagRow {
        when: [flag_lut::NOT, flag_lut::ANY],
        out: RouteDecision::Deny,
    },
];

struct RoutePolicy;
impl sealed::FlagPlaPolicy<2> for RoutePolicy {
    type Decision = RouteDecision;

    fn pla_rows(&self) -> &'static [flag_lut::FlagRow<Self::Decision, 2>] {
        ROUTE_PLA
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct NodeTag;
impl sealed::IdTag for NodeTag {
    const ERR_CODE: &'static str = "INVALID_NODE_ID";
}

#[derive(Debug, PartialEq, Eq)]
struct DispatchTag;

#[test]
fn sealed_state_fsm_pla_id_and_capability_token_behavior() {
    // Linear FSM progression + fail-closed invalid transition.
    let s0 = sealed::SealedState::<JobState>::init();
    assert_eq!(s0.state(), JobState::Idle);
    let (s1, act1) = sealed::sealed_fsm_transition(&JobPolicy, s0, JobEvent::Start).unwrap();
    assert_eq!(s1.state(), JobState::Running);
    assert_eq!(act1, JobAction::Spawn);
    let (s2, act2) = s1.advance(JOB_TRANSITIONS, JobEvent::Finish).unwrap();
    assert_eq!(s2.state(), JobState::Done);
    assert_eq!(act2, JobAction::Complete);
    assert_eq!(
        sealed::sealed_fsm_transition(&JobPolicy, s2, JobEvent::Start).unwrap_err(),
        "FSM_TRANSITION_NO_MATCH"
    );

    // Flag PLA with opaque payload passthrough.
    let allowed = sealed::decide_flag_pla(
        &RoutePolicy,
        flag_lut::Tagged {
            value: [true, true],
            payload: 42u32,
        },
    )
    .unwrap();
    assert_eq!(allowed.value, RouteDecision::Allow);
    assert_eq!(allowed.payload, 42u32);
    let denied = sealed::decide_flag_pla(
        &RoutePolicy,
        flag_lut::Tagged {
            value: [false, true],
            payload: "req-9",
        },
    )
    .unwrap();
    assert_eq!(denied.value, RouteDecision::Deny);
    assert_eq!(denied.payload, "req-9");

    // SealedId rejects empty, whitespace, ".", "..", "/", "\\", "\0".
    let id = sealed::SealedId::<NodeTag>::parse("node-alpha_1").unwrap();
    assert_eq!(id.as_str(), "node-alpha_1");
    for bad in [
        "", " ", "a b", "a\tb", ".", "..", "a..b", "a/b", "a\\b", "a\0b",
    ] {
        assert_eq!(
            sealed::SealedId::<NodeTag>::parse(bad).unwrap_err(),
            "INVALID_NODE_ID",
            "expected rejection for {bad:?}"
        );
    }

    // Linear CapabilityToken mint/consume + fail-closed rejection.
    assert_eq!(
        sealed::CapabilityToken::<DispatchTag, u64>::mint_when(false, 7, "CAP_DENIED").unwrap_err(),
        "CAP_DENIED"
    );
    let token =
        sealed::CapabilityToken::<DispatchTag, u64>::mint_when(true, 7, "CAP_DENIED").unwrap();
    assert_eq!(*token.payload(), 7);
    assert_eq!(token.consume(), 7);
}

#[test]
fn compat_semver_masks_and_negotiation_behavior() {
    assert_eq!(
        compat::parse_semver_strict("1.2.3").unwrap(),
        compat::SemVer::new(1, 2, 3)
    );
    assert_eq!(
        compat::parse_semver_strict("v2.0.10-rc.1+build.4").unwrap(),
        compat::SemVer::new(2, 0, 10)
    );
    assert!(compat::parse_semver_strict("01.2.3").is_err());
    assert!(compat::parse_semver_strict("1.2").is_err());
    assert_eq!(
        compat::parse_semver_strict(&format!("{}.0.0", u64::from(u32::MAX) + 1)).unwrap_err(),
        "COMPAT_SEMVER_OVERFLOW"
    );

    let catalog = ["stream", "tools", "vision"];
    let mask_all = compat::encode_capability_mask(
        &["stream".into(), "vision".into(), "unknown".into()],
        &catalog,
    );
    assert_eq!(mask_all, 0b101);
    assert_eq!(compat::missing_capabilities_mask(0b111, mask_all), 0b010);
    assert_eq!(compat::missing_capabilities_mask(0b101, mask_all), 0);

    let policy = compat::CompatPolicy {
        protocol_major: 2,
        min_protocol_minor: 1,
        max_protocol_minor: 4,
        min_kernel: compat::SemVer::new(1, 0, 0),
        max_kernel: compat::SemVer::new(1, 9, 9),
        required_capabilities: 0b011,
    };

    assert_eq!(
        compat::negotiate_compat(
            &policy,
            &compat::CompatRequest {
                protocol_major: 2,
                protocol_minor: 3,
                kernel: compat::SemVer::new(1, 5, 0),
                provided_capabilities: 0b111,
            },
        ),
        Ok(compat::CompatVerdict::Compatible)
    );
    assert_eq!(
        compat::negotiate_compat(
            &policy,
            &compat::CompatRequest {
                protocol_major: 1,
                protocol_minor: 3,
                kernel: compat::SemVer::new(1, 5, 0),
                provided_capabilities: 0b111,
            },
        ),
        Ok(compat::CompatVerdict::ProtocolMajorMismatch)
    );
    assert_eq!(
        compat::negotiate_compat(
            &policy,
            &compat::CompatRequest {
                protocol_major: 2,
                protocol_minor: 5,
                kernel: compat::SemVer::new(1, 5, 0),
                provided_capabilities: 0b111,
            },
        ),
        Ok(compat::CompatVerdict::ProtocolMinorUnsupported)
    );
    assert_eq!(
        compat::negotiate_compat(
            &policy,
            &compat::CompatRequest {
                protocol_major: 2,
                protocol_minor: 2,
                kernel: compat::SemVer::new(2, 0, 0),
                provided_capabilities: 0b111,
            },
        ),
        Ok(compat::CompatVerdict::KernelOutOfRange)
    );
    assert_eq!(
        compat::negotiate_compat(
            &policy,
            &compat::CompatRequest {
                protocol_major: 2,
                protocol_minor: 2,
                kernel: compat::SemVer::new(1, 0, 0),
                provided_capabilities: 0b001,
            },
        ),
        Ok(compat::CompatVerdict::MissingCapabilities)
    );

    let inverted_minor = compat::CompatPolicy {
        min_protocol_minor: 5,
        max_protocol_minor: 2,
        ..policy
    };
    let req = compat::CompatRequest {
        protocol_major: 2,
        protocol_minor: 3,
        kernel: compat::SemVer::new(1, 5, 0),
        provided_capabilities: 0b111,
    };
    assert_eq!(
        compat::negotiate_compat(&inverted_minor, &req),
        Err("COMPAT_PROTOCOL_BOUNDS_INVERTED")
    );
    let inverted_kernel = compat::CompatPolicy {
        min_kernel: compat::SemVer::new(2, 0, 0),
        max_kernel: compat::SemVer::new(1, 0, 0),
        ..policy
    };
    assert_eq!(
        compat::negotiate_compat(&inverted_kernel, &req),
        Err("COMPAT_KERNEL_BOUNDS_INVERTED")
    );
}

#[test]
fn fold_pagination_clamp_edge_cases() {
    let policy = fold::PageLimitPolicy {
        default_limit: 2,
        max_limit: 4,
    };
    let items = [10, 20, 30, 40, 50];

    // Zero limit uses default_limit.
    let p_default = fold::paginate_clamped(&policy, &items, 1, 0);
    assert_eq!(p_default.items, &[20, 30]);
    assert_eq!(p_default.limit, 2);
    assert!(p_default.has_more);
    assert_eq!(p_default.next_offset, Some(3));

    // Oversized limit clamps to max_limit.
    let p_max = fold::paginate_clamped(&policy, &items, 0, 999);
    assert_eq!(p_max.items, &[10, 20, 30, 40]);
    assert_eq!(p_max.limit, 4);
    assert_eq!(p_max.next_offset, Some(4));

    // Offset past end clamps cleanly.
    let p_past = fold::clamp_page_query(&policy, 5, u64::MAX, 3);
    assert_eq!(p_past.clamped_offset, 5);
    assert_eq!(p_past.clamped_limit, 3);
    assert!(!p_past.has_more);
    assert_eq!(p_past.next_offset, None);

    // Zero max_limit yields empty non-advancing page.
    let zero_max = fold::PageLimitPolicy {
        default_limit: 10,
        max_limit: 0,
    };
    let p_zero = fold::paginate_clamped(&zero_max, &items, 0, 5);
    assert!(p_zero.items.is_empty());
    assert!(!p_zero.has_more);
    assert_eq!(p_zero.next_offset, None);

    // Default exceeding max is capped at max.
    let cap_default = fold::PageLimitPolicy {
        default_limit: 20,
        max_limit: 3,
    };
    let b_cap = fold::clamp_page_query(&cap_default, 10, 0, 0);
    assert_eq!(b_cap.clamped_limit, 3);
    assert_eq!(b_cap.next_offset, Some(3));
}

#[test]
fn identity_boundary_and_scoped_key_helpers() {
    assert_eq!(
        identity::validate_non_empty_trimmed("  agent-1  ", "EMPTY_ACTOR"),
        Ok("agent-1")
    );
    assert_eq!(
        identity::validate_non_empty_trimmed("   \t\n ", "EMPTY_ACTOR"),
        Err("EMPTY_ACTOR")
    );

    assert_eq!(
        identity::check_external_suffix_boundary("alice.internal", ".internal", true, "FORBIDDEN"),
        Err("FORBIDDEN")
    );
    assert_eq!(
        identity::check_external_suffix_boundary("alice.internal ", ".internal", true, "FORBIDDEN"),
        Err("FORBIDDEN")
    );
    assert_eq!(
        identity::check_external_suffix_boundary("alice.internal", ".internal", false, "FORBIDDEN"),
        Ok(())
    );
    assert_eq!(
        identity::check_external_suffix_boundary("alice.external", ".internal", true, "FORBIDDEN"),
        Ok(())
    );
    assert_eq!(
        identity::check_external_suffix_boundary("alice", "", true, "FORBIDDEN"),
        Ok(())
    );

    assert_eq!(
        identity::split_scoped_key(" prod : api-key:v2 ", ':'),
        Ok(("prod", "api-key:v2"))
    );
    for bad in ["nosep", ":name", "scope:", " :name", "scope:   ", ":"] {
        assert_eq!(
            identity::split_scoped_key(bad, ':'),
            Err("IDENTITY_SCOPED_KEY_INVALID"),
            "expected rejection for {bad:?}"
        );
    }
}

#[test]
fn base_operators_register_all_absorbed_l0_entries() {
    let entries: BTreeSet<(&str, &str)> = BASE_OPERATORS
        .iter()
        .map(|s| (s.category, s.name))
        .collect();
    for expected in [
        ("sealed", "ObjectStateSpec"),
        ("sealed", "SealedState"),
        ("sealed", "FsmTransitionPolicy"),
        ("sealed", "sealed_fsm_transition"),
        ("sealed", "FlagPlaPolicy"),
        ("sealed", "decide_flag_pla"),
        ("sealed", "IdTag"),
        ("sealed", "SealedId"),
        ("sealed", "CapabilityToken"),
        ("compat", "SemVer"),
        ("compat", "parse_semver_strict"),
        ("compat", "encode_capability_mask"),
        ("compat", "missing_capabilities_mask"),
        ("compat", "CompatPolicy"),
        ("compat", "CompatRequest"),
        ("compat", "CompatVerdict"),
        ("compat", "negotiate_compat"),
        ("fold", "PageLimitPolicy"),
        ("fold", "PageQueryBounds"),
        ("fold", "clamp_page_query"),
        ("fold", "paginate_clamped"),
        ("identity", "validate_non_empty_trimmed"),
        ("identity", "check_external_suffix_boundary"),
        ("identity", "split_scoped_key"),
    ] {
        assert!(
            entries.contains(&expected),
            "missing BASE_OPERATORS entry {expected:?}"
        );
    }
}

#[test]
fn crate_root_reexports_match_documented_imports() {
    use pipeline_runtime::compat::{
        encode_capability_mask, missing_capabilities_mask, negotiate_compat, parse_semver_strict,
        CompatPolicy, CompatRequest, CompatVerdict, SemVer,
    };
    use pipeline_runtime::sealed::{
        decide_flag_pla, sealed_fsm_transition, CapabilityToken, FlagPlaPolicy,
        FsmTransitionPolicy, IdTag, ObjectStateSpec, SealedId, SealedState,
    };
    use pipeline_runtime::{
        arith, budget, cmp, compat as root_compat, flag_lut as root_flag_lut, fold as root_fold,
        fsm as root_fsm, geometry, graph, identity as root_identity, logic, lut, mux, parse_gate,
        range, ring_dedup, sealed as root_sealed, timer,
    };

    // Keep all documented crate-root module aliases referenced.
    let _ = (
        arith::min_u32(1, 2),
        budget::fit_pixel_budget(10, 10, 100, 10),
        cmp::eq(1, 1),
        geometry::align_even_u32(3, 2),
        graph::topo_order_cycle_safe::<u32>(&[], &[]).order.len(),
        logic::and(true, true),
        lut::cell_eq::<u32>(None, 1),
        mux::mux2(true, 1, 0),
        parse_gate::contains_any("abc", &["b"]),
        range::revision_expired(1, 1),
        ring_dedup::ring_slot_next(0, 2),
        timer::cooldown_gate(10, None, 5),
        root_fold::clamp_page_query(
            &root_fold::PageLimitPolicy {
                default_limit: 2,
                max_limit: 4,
            },
            5,
            0,
            0,
        )
        .clamped_limit,
        root_identity::validate_non_empty_trimmed("ok", "E").unwrap(),
    );

    let _ = (
        sealed_fsm_transition::<JobPolicy, JobState, JobEvent, JobAction>,
        decide_flag_pla::<RoutePolicy, u32, 2>,
        encode_capability_mask,
        missing_capabilities_mask,
    );
    fn _assert_traits<
        S: ObjectStateSpec,
        E: Copy + PartialEq + 'static,
        A: Copy + 'static,
        P: FsmTransitionPolicy<S, E, A>,
        F: FlagPlaPolicy<2>,
        T: IdTag,
    >() {
    }
    let _ = (
        root_sealed::SealedState::<JobState>::init().state(),
        SealedState::<JobState>::init().state(),
        SealedId::<NodeTag>::parse("root-ok")
            .unwrap()
            .as_str()
            .len(),
        CapabilityToken::<DispatchTag, u8>::mint_when(true, 1, "E")
            .unwrap()
            .consume(),
        root_flag_lut::IS,
        root_fsm::transition_reduce(JOB_TRANSITIONS, JobState::Idle, JobEvent::Start)
            .unwrap()
            .to,
    );

    let v = parse_semver_strict("1.2.3").unwrap();
    let policy = CompatPolicy {
        protocol_major: 1,
        min_protocol_minor: 0,
        max_protocol_minor: 2,
        min_kernel: SemVer::new(1, 0, 0),
        max_kernel: SemVer::new(2, 0, 0),
        required_capabilities: 0,
    };
    let req = CompatRequest {
        protocol_major: 1,
        protocol_minor: 1,
        kernel: v,
        provided_capabilities: 0,
    };
    assert_eq!(
        negotiate_compat(&policy, &req),
        Ok(CompatVerdict::Compatible)
    );
    assert_eq!(
        root_compat::negotiate_compat(&policy, &req),
        Ok(CompatVerdict::Compatible)
    );
}
