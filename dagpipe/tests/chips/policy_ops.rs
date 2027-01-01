#[test]
fn test_copy_free_mux_and_15_new_base_operators() {
    use pipeline_runtime::{cmp, fold, lut, mux, parse_gate, timer};

    // 1. Copy-free mux operators with owned String
    assert_eq!(
        mux::mux_opt(None::<String>, String::from("fallback")),
        "fallback"
    );
    assert_eq!(
        mux::mux_opt(Some(String::from("hit")), String::from("fallback")),
        "hit"
    );
    assert_eq!(
        mux::gate_opt(true, String::from("on")),
        Some(String::from("on"))
    );
    assert_eq!(mux::gate_opt(false, String::from("on")), None);
    assert_eq!(
        mux::demux2(false, String::from("l")),
        (Some(String::from("l")), None)
    );
    assert_eq!(
        mux::demux2(true, String::from("r")),
        (None, Some(String::from("r")))
    );
    assert_eq!(
        mux::select_result(true, String::from("ok"), String::from("err")),
        Ok(String::from("ok"))
    );
    assert_eq!(
        mux::select_result(false, String::from("ok"), String::from("err")),
        Err(String::from("err"))
    );

    // 2. mux::require_some, mux_opt_lazy, mux_result_lazy
    assert_eq!(
        mux::require_some(Some(String::from("v")), "MISSING"),
        Ok(String::from("v"))
    );
    assert_eq!(mux::require_some(None::<String>, "MISSING"), Err("MISSING"));
    assert_eq!(
        mux::mux_opt_lazy(Some(5u32), |v| v * 2, || panic!("unexpected none")),
        10
    );
    assert_eq!(
        mux::mux_opt_lazy(None::<u32>, |_| panic!("unexpected some"), || 7),
        7
    );
    assert_eq!(
        mux::mux_result_lazy(Ok::<u32, &str>(3), |v| v + 4, |_| panic!("unexpected err")),
        7
    );
    assert_eq!(
        mux::mux_result_lazy(
            Err::<u32, &str>("e"),
            |_| panic!("unexpected ok"),
            |e| e.len()
        ),
        1
    );

    // 3. cmp::approx_eq_f64
    assert!(cmp::approx_eq_f64(0.1 + 0.2, 0.3, 1e-9));
    assert!(!cmp::approx_eq_f64(0.1, 0.2, 0.05));
    assert!(!cmp::approx_eq_f64(f64::NAN, 0.0, 1.0));
    assert!(!cmp::approx_eq_f64(f64::INFINITY, f64::INFINITY, 1.0));
    assert!(!cmp::approx_eq_f64(1.0, 1.0, -0.1));

    // 4. lut::lookup_ordered, range_bucket_lut
    let ordered = [(10u32, "high"), (5, "mid"), (0, "low")];
    assert_eq!(
        lut::lookup_ordered(&ordered, |(th, _)| 7 >= *th),
        Ok(&(5, "mid"))
    );
    assert_eq!(
        lut::lookup_ordered(&ordered, |(th, _)| *th > 100),
        Err("TABLE_NO_MATCH")
    );

    let bands = [
        lut::RangeBucketRow {
            min_incl: None,
            max_excl: Some(100u32),
            out: "fast",
        },
        lut::RangeBucketRow {
            min_incl: Some(100),
            max_excl: Some(500),
            out: "normal",
        },
        lut::RangeBucketRow {
            min_incl: Some(1000),
            max_excl: None,
            out: "slow",
        },
    ];
    assert_eq!(lut::range_bucket_lut(&bands, 0), Ok("fast"));
    assert_eq!(lut::range_bucket_lut(&bands, 99), Ok("fast"));
    assert_eq!(lut::range_bucket_lut(&bands, 100), Ok("normal"));
    assert_eq!(
        lut::range_bucket_lut(&bands, 500),
        Err("RANGE_BUCKET_NO_MATCH")
    );
    assert_eq!(lut::range_bucket_lut(&bands, 1000), Ok("slow"));
    let overlap = [
        lut::RangeBucketRow {
            min_incl: Some(0u32),
            max_excl: Some(20),
            out: 1,
        },
        lut::RangeBucketRow {
            min_incl: Some(10),
            max_excl: Some(30),
            out: 2,
        },
    ];
    assert_eq!(
        lut::range_bucket_lut(&overlap, 15),
        Err("TABLE_RULE_AMBIGUOUS")
    );

    // 5. fold::argmin_by, topk_indices_by, paginate_slice
    let scores = [
        ("a", f64::NAN),
        ("b", 2.0),
        ("c", 2.0),
        ("d", f64::NEG_INFINITY),
        ("e", 5.0),
    ];
    assert_eq!(fold::argmin_by(&scores, |x| x.1), Some((1, &("b", 2.0))));
    assert_eq!(fold::argmin_by(&[f64::NAN, f64::INFINITY], |x| *x), None);
    let top_vals = [1.0, f64::INFINITY, 5.0, 5.0, 3.0, f64::NAN];
    assert_eq!(fold::topk_indices_by(&top_vals, 3, |x| *x), vec![2, 3, 4]);
    assert_eq!(
        fold::topk_indices_by(&top_vals, 0, |x| *x),
        Vec::<usize>::new()
    );

    let page = fold::paginate_slice(&[10, 20, 30, 40, 50], 1, 2);
    assert_eq!(page.items, &[20, 30]);
    assert_eq!(page.total, 5);
    assert_eq!(page.offset, 1);
    assert_eq!(page.limit, 2);
    assert!(page.has_more);
    assert_eq!(page.next_offset, Some(3));
    let last = fold::paginate_slice(&[10, 20, 30], 2, usize::MAX);
    assert_eq!(last.items, &[30]);
    assert!(!last.has_more);
    assert_eq!(last.next_offset, None);
    let empty = fold::paginate_slice(&[10, 20], 99, 5);
    assert_eq!(empty.items, &[] as &[i32]);
    assert_eq!(empty.offset, 2);
    assert!(!empty.has_more);

    // 6. timer::deadline_remaining_ms, fixed_window_quota_step, circuit_breaker_step
    assert_eq!(timer::deadline_remaining_ms(750, 1_000), (false, 250));
    assert_eq!(timer::deadline_remaining_ms(1_000, 1_000), (true, 0));
    assert_eq!(timer::deadline_remaining_ms(1_200, 1_000), (true, 0));

    let q_ok = timer::fixed_window_quota_step(200, 0, 1_000, 3, 5, 2);
    assert_eq!(
        q_ok,
        timer::WindowQuotaOut {
            allowed: true,
            next_window_start_ms: 0,
            next_count: 5,
            remaining: 0
        }
    );
    let q_deny = timer::fixed_window_quota_step(300, 0, 1_000, 5, 5, 1);
    assert_eq!(
        q_deny,
        timer::WindowQuotaOut {
            allowed: false,
            next_window_start_ms: 0,
            next_count: 5,
            remaining: 0
        }
    );
    let q_roll = timer::fixed_window_quota_step(1_000, 0, 1_000, 5, 5, 2);
    assert_eq!(
        q_roll,
        timer::WindowQuotaOut {
            allowed: true,
            next_window_start_ms: 1_000,
            next_count: 2,
            remaining: 3
        }
    );
    let q_over = timer::fixed_window_quota_step(1_000, 0, 1_000, 0, 5, 6);
    assert_eq!(
        q_over,
        timer::WindowQuotaOut {
            allowed: false,
            next_window_start_ms: 1_000,
            next_count: 0,
            remaining: 5
        }
    );

    let cfg = timer::CircuitBreakerConfig {
        failure_threshold: 2,
        success_threshold: 2,
        open_timeout_ms: 500,
    };
    let s0 = timer::CircuitBreakerState {
        phase: timer::CircuitState::Closed,
        failure_streak: 0,
        success_streak: 0,
        opened_at_ms: None,
    };
    let r1 = timer::circuit_breaker_step(s0, cfg, timer::CircuitBreakerEvent::Failure, 100);
    assert!(
        r1.allowed && r1.state.phase == timer::CircuitState::Closed && r1.state.failure_streak == 1
    );
    let r2 = timer::circuit_breaker_step(r1.state, cfg, timer::CircuitBreakerEvent::Failure, 200);
    assert!(
        !r2.allowed
            && r2.state.phase == timer::CircuitState::Open
            && r2.state.opened_at_ms == Some(200)
    );
    let r3 = timer::circuit_breaker_step(r2.state, cfg, timer::CircuitBreakerEvent::Tick, 699);
    assert!(!r3.allowed && r3.state.phase == timer::CircuitState::Open);
    let r4 = timer::circuit_breaker_step(r3.state, cfg, timer::CircuitBreakerEvent::Tick, 700);
    assert!(r4.allowed && r4.state.phase == timer::CircuitState::HalfOpen);
    let r5 = timer::circuit_breaker_step(r4.state, cfg, timer::CircuitBreakerEvent::Success, 710);
    assert!(
        r5.allowed
            && r5.state.phase == timer::CircuitState::HalfOpen
            && r5.state.success_streak == 1
    );
    let r6 = timer::circuit_breaker_step(r5.state, cfg, timer::CircuitBreakerEvent::Failure, 720);
    assert!(
        !r6.allowed
            && r6.state.phase == timer::CircuitState::Open
            && r6.state.opened_at_ms == Some(720)
    );
    let r7 = timer::circuit_breaker_step(r6.state, cfg, timer::CircuitBreakerEvent::Tick, 1_220);
    let r8 = timer::circuit_breaker_step(r7.state, cfg, timer::CircuitBreakerEvent::Success, 1_230);
    let r9 = timer::circuit_breaker_step(r8.state, cfg, timer::CircuitBreakerEvent::Success, 1_240);
    assert!(
        r9.allowed && r9.state.phase == timer::CircuitState::Closed && r9.state.failure_streak == 0
    );

    // 7. parse_gate::strip_prefix_gate, split_kv_pair, parse_bounded_u64
    assert_eq!(
        parse_gate::strip_prefix_gate("Bearer tok", "Bearer "),
        Ok("tok")
    );
    assert_eq!(
        parse_gate::strip_prefix_gate("Basic tok", "Bearer "),
        Err("PARSE_PREFIX_MISMATCH")
    );
    assert_eq!(
        parse_gate::split_kv_pair(" host = a=b ", '='),
        Ok(("host", "a=b"))
    );
    assert_eq!(parse_gate::split_kv_pair("empty=", '='), Ok(("empty", "")));
    assert_eq!(
        parse_gate::split_kv_pair("=val", '='),
        Err("PARSE_KV_INVALID")
    );
    assert_eq!(
        parse_gate::split_kv_pair("nosep", '='),
        Err("PARSE_KV_INVALID")
    );
    assert_eq!(parse_gate::parse_bounded_u64(" 42 ", 1, 100), Ok(42));
    assert_eq!(
        parse_gate::parse_bounded_u64("0", 1, 100),
        Err("PARSE_RANGE_EXCEEDED")
    );
    assert_eq!(
        parse_gate::parse_bounded_u64("101", 1, 100),
        Err("PARSE_RANGE_EXCEEDED")
    );
    assert_eq!(
        parse_gate::parse_bounded_u64("abc", 1, 100),
        Err("PARSE_INT_INVALID")
    );
    assert_eq!(
        parse_gate::parse_bounded_u64("99999999999999999999999", 0, u64::MAX),
        Err("PARSE_INT_INVALID")
    );
}

#[test]
fn generic_policy_operators_fail_closed_and_classify() {
    use pipeline_runtime::operators::{budget, fsm, identity, lut, range, ring_dedup};

    // lut::ordered_rule_decide falls back only when no row matches.
    let rows = [("fast", 1u8), ("slow", 2u8)];
    let decided = lut::ordered_rule_decide(
        &rows,
        |(key, _)| *key == "slow",
        |(_, value)| Ok(*value),
        9u8,
    )
    .unwrap();
    assert_eq!(decided, 2);
    let fallback = lut::ordered_rule_decide(
        &rows,
        |(key, _)| *key == "missing",
        |(_, value)| Ok(*value),
        9u8,
    )
    .unwrap();
    assert_eq!(fallback, 9);

    // fsm enabled projection + fail-closed transition reduction.
    const OPS: &[fsm::EnabledOpRow<u8, &str>] = &[
        fsm::EnabledOpRow {
            op: "open",
            allowed_states: &[0, 1],
            disabled_reason: "closed",
        },
        fsm::EnabledOpRow {
            op: "close",
            allowed_states: &[1],
            disabled_reason: "not_open",
        },
    ];
    let enabled = fsm::enabled_ops(OPS, &0);
    assert!(enabled[0].enabled);
    assert!(!enabled[1].enabled);
    assert_eq!(enabled[1].disabled_reason, Some("not_open"));
    const TRANSITIONS: &[fsm::TransitionRow<u8, u8, &str>] = &[fsm::TransitionRow {
        from: 0,
        on: 1,
        to: 1,
        action: "opened",
    }];
    let out = fsm::transition_reduce(TRANSITIONS, 0, 1).unwrap();
    assert_eq!((out.to, out.action), (1, "opened"));
    assert_eq!(
        fsm::transition_reduce(TRANSITIONS, 1, 1).unwrap_err(),
        "FSM_TRANSITION_NO_MATCH"
    );

    // range assembly, gap detection, revision expiry.
    let chunks = [range::RangeU32::new(0, 2), range::RangeU32::new(2, 5)];
    assert_eq!(
        range::assemble_contiguous(&chunks, range::RangeU32::new(0, 5)),
        Ok(range::RangeU32::new(0, 5))
    );
    assert_eq!(
        range::assemble_contiguous(
            &[range::RangeU32::new(0, 2), range::RangeU32::new(3, 5)],
            range::RangeU32::new(0, 5)
        ),
        Err("RANGE_GAP")
    );
    assert_eq!(
        range::first_gap(
            &[range::RangeU32::new(0, 2), range::RangeU32::new(4, 6)],
            range::RangeU32::new(0, 6)
        ),
        Some(range::RangeU32::new(2, 4))
    );
    assert_eq!(
        range::first_gap(&[range::RangeU32::new(0, 6)], range::RangeU32::new(0, 6)),
        None
    );
    assert!(range::revision_expired(3, 3));
    assert!(range::revision_expired(4, 3));
    assert!(!range::revision_expired(3, 4));

    // identity canonicalization and lookup.
    const ALIASES: &[identity::AliasRow] = &[identity::AliasRow {
        alias: "ZTerm Desktop",
        canonical: "zterm",
    }];
    assert_eq!(
        identity::canonical_key("  ZTERM DESKTOP ", ALIASES).unwrap(),
        "zterm"
    );
    assert_eq!(identity::canonical_key("  MyApp ", &[]).unwrap(), "myapp");
    assert!(identity::key_eq(" Foo ", "foo"));
    assert_eq!(
        identity::find_key_index(&["alpha", "Beta"], "  beta "),
        Some(1)
    );
    assert_eq!(identity::find_key_index(&["alpha"], "gamma"), None);

    // budget scaling and unique tier selection.
    assert_eq!(budget::fit_pixel_budget(1920, 1080, 0, 1280), (1280, 720));
    assert_eq!(budget::fit_pixel_budget(100, 50, 0, 0), (100, 50));
    let tiers = [
        budget::TierRow {
            min_metric: 0,
            max_metric: Some(10),
            tier: "low",
        },
        budget::TierRow {
            min_metric: 11,
            max_metric: Some(50),
            tier: "mid",
        },
        budget::TierRow {
            min_metric: 51,
            max_metric: None,
            tier: "high",
        },
    ];
    assert_eq!(budget::select_tier(&tiers, 0).unwrap(), "low");
    assert_eq!(budget::select_tier(&tiers, 51).unwrap(), "high");
    assert_eq!(budget::select_tier(&tiers, 60).unwrap(), "high");
    assert!(budget::select_tier::<&'static str>(&[], 5).is_err());

    // idempotent marker classification precedence.
    assert_eq!(
        ring_dedup::idempotent_marker_classify("  ", Some("a"), Some("b")),
        ring_dedup::MarkerClass::Empty
    );
    assert_eq!(
        ring_dedup::idempotent_marker_classify(" a ", Some("a"), Some("b")),
        ring_dedup::MarkerClass::Echo
    );
    assert_eq!(
        ring_dedup::idempotent_marker_classify("b", Some("a"), Some("b")),
        ring_dedup::MarkerClass::Duplicate
    );
    assert_eq!(
        ring_dedup::idempotent_marker_classify("c", Some("a"), Some("b")),
        ring_dedup::MarkerClass::New
    );
}
