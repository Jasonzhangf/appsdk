#[test]
fn base_operators_cover_parse_gate_and_helpers() {
    // 6. parse_gate
    {
        use pipeline_runtime::parse_gate::{
            bounds_slice_gate, magic_header_check, prefix_route_lut, PrefixRouteRow,
        };
        let routes = [
            PrefixRouteRow {
                prefix: b"WS:",
                action: "ws",
            },
            PrefixRouteRow {
                prefix: b"MX:",
                action: "mux",
            },
        ];
        assert_eq!(prefix_route_lut(&routes, b"MX:hello"), Ok("mux"));
        assert_eq!(
            prefix_route_lut(&routes, b"??"),
            Err("PARSE_PREFIX_NO_MATCH")
        );
        assert_eq!(bounds_slice_gate(b"abcdef", 2, 3), Ok(&b"cde"[..]));
        assert_eq!(
            bounds_slice_gate(b"abcdef", 4, 4),
            Err("PARSE_BOUNDS_EXCEEDED")
        );
        assert_eq!(
            bounds_slice_gate(b"abc", usize::MAX, 1),
            Err("PARSE_BOUNDS_EXCEEDED")
        );
        assert_eq!(magic_header_check(b"ZTRM\x01", b"ZTRM"), Ok(()));
        assert_eq!(
            magic_header_check(b"BAD!\x01", b"ZTRM"),
            Err("PARSE_MAGIC_MISMATCH")
        );
    }

    // 7. v0.1.0027 additions: HumanAgent + ZTerm audited general L0 operators
    {
        use pipeline_runtime::{arith, fold, geometry, lut, mux, parse_gate};

        // mux owned/lazy/priority_some
        assert_eq!(
            mux::mux2_owned(true, String::from("a"), String::from("b")),
            "a"
        );
        assert_eq!(
            mux::mux2_owned(false, String::from("a"), String::from("b")),
            "b"
        );
        assert_eq!(
            mux::priority_mux_owned(
                [
                    (false, String::from("x")),
                    (true, String::from("y")),
                    (true, String::from("z"))
                ],
                String::from("def")
            ),
            "y"
        );
        fn h_a(x: u32) -> u32 {
            x + 1
        }
        fn h_b(x: u32) -> u32 {
            x + 2
        }
        fn h_def(x: u32) -> u32 {
            x + 9
        }
        assert_eq!(
            mux::priority_mux_lazy(10, [(false, h_a), (true, h_b)], h_def),
            12
        );
        assert_eq!(
            mux::priority_mux_lazy(10, [(false, h_a), (false, h_b)], h_def),
            19
        );
        assert_eq!(
            mux::priority_some([("p1", None::<u32>), ("p2", Some(7)), ("p3", Some(9))]),
            Ok(("p2", 7))
        );
        assert_eq!(
            mux::priority_some([("p1", None::<u32>), ("p2", None)]),
            Err("PRIORITY_NONE_MATCH")
        );
        assert_eq!(
            mux::priority_some_owned([("s1", None::<String>), ("s2", Some(String::from("ok")))]),
            Ok(("s2", String::from("ok")))
        );

        // arith f64 finite-safe + geometry align_even_u32
        assert_eq!(arith::finite_or(Some(3.5), 1.0), 3.5);
        assert_eq!(arith::finite_or(Some(f64::NAN), 1.0), 1.0);
        assert_eq!(arith::finite_or(Some(f64::INFINITY), 1.0), 1.0);
        assert_eq!(arith::positive_finite(Some(2.0)), Some(2.0));
        assert_eq!(arith::positive_finite(Some(0.0)), None);
        assert_eq!(arith::positive_finite(Some(-1.0)), None);
        assert_eq!(arith::positive_finite(Some(f64::NAN)), None);
        assert_eq!(arith::ema_f64(None, 10.0, 0.25), 10.0);
        assert_eq!(arith::ema_f64(Some(10.0), 20.0, 0.25), 12.5);
        assert_eq!(arith::ema_f64(Some(10.0), f64::NAN, 0.25), 10.0);
        assert_eq!(arith::min_latch_f64(None, 5.0, true), Some(5.0));
        assert_eq!(arith::min_latch_f64(Some(5.0), 3.0, true), Some(3.0));
        assert_eq!(
            arith::min_latch_f64(Some(5.0), f64::INFINITY, true),
            Some(5.0)
        );
        assert_eq!(arith::min_latch_f64(Some(5.0), 1.0, false), Some(5.0));
        let fladder = [0.25, 0.5, 0.75, 1.0];
        assert_eq!(arith::ladder_step_down_f64(&fladder, 1.0, 2, 0.25), 0.5);
        assert_eq!(arith::ladder_step_down_f64(&fladder, 0.5, 3, 0.25), 0.25);
        assert_eq!(
            arith::ladder_step_down_f64(&fladder, f64::NAN, 1, 0.25),
            0.25
        );
        assert_eq!(geometry::align_even_u32(1081, 2), 1080);
        assert_eq!(geometry::align_even_u32(1, 2), 2);
        assert_eq!(geometry::align_even_u32(1920, 2), 1920);

        // lut source_fallback, map_key_or, dispatch_ordered
        let sources = [("a", None::<u32>), ("b", Some(42)), ("c", Some(99))];
        assert_eq!(
            lut::source_fallback(&sources, |r| r.0, |r| r.1),
            Ok(("b", 42))
        );
        let empty_sources = [("a", None::<u32>), ("b", None)];
        assert_eq!(
            lut::source_fallback(&empty_sources, |r| r.0, |r| r.1),
            Err("TABLE_NO_MATCH")
        );
        let kv = [("idle", 0u8), ("active", 1u8)];
        assert_eq!(lut::map_key_or(&kv, &"active", 9), Ok(1));
        assert_eq!(lut::map_key_or(&kv, &"unknown", 9), Ok(9));
        let dup_kv = [("a", 1u8), ("a", 2u8)];
        assert_eq!(
            lut::map_key_or(&dup_kv, &"a", 9),
            Err("TABLE_RULE_AMBIGUOUS")
        );
        let dispatch_rows: &[(bool, fn(u32) -> u32)] = &[(false, h_a), (true, h_b), (true, h_def)];
        assert_eq!(
            lut::dispatch_ordered(dispatch_rows, |r| r.0, |r| r.1, 20),
            Ok(22)
        );
        let none_rows: &[(bool, fn(u32) -> u32)] = &[(false, h_a)];
        assert_eq!(
            lut::dispatch_ordered(none_rows, |r| r.0, |r| r.1, 20),
            Err("TABLE_NO_MATCH")
        );

        // fold argmax_by, rank_indices_by
        let items = [(1u8, f64::NAN), (2u8, 3.0), (3u8, 5.0), (4u8, 5.0)];
        assert_eq!(fold::argmax_by(&items, |x| x.1), Some((2, &(3u8, 5.0))));
        assert_eq!(fold::argmax_by(&[(1u8, f64::NAN)], |x| x.1), None);
        let rank_src = [30u32, 10, 20, 10];
        assert_eq!(fold::rank_indices_by(&rank_src, |v| *v), vec![1, 3, 2, 0]);

        // parse_gate ipv4_in_cidr, has_delimited_token
        assert!(parse_gate::ipv4_in_cidr(
            [192, 168, 1, 50],
            [192, 168, 1, 0],
            24
        ));
        assert!(!parse_gate::ipv4_in_cidr(
            [192, 168, 2, 50],
            [192, 168, 1, 0],
            24
        ));
        assert!(parse_gate::ipv4_in_cidr([10, 2, 3, 4], [0, 0, 0, 0], 0));
        assert!(parse_gate::ipv4_in_cidr(
            [100, 64, 1, 2],
            [100, 64, 1, 2],
            32
        ));
        assert!(!parse_gate::ipv4_in_cidr(
            [100, 64, 1, 3],
            [100, 64, 1, 2],
            32
        ));
        let delim = |b: u8| matches!(b, b' ' | b',' | b':' | b';');
        assert!(parse_gate::has_delimited_token(
            "host:192.168.1.5,relay",
            "192.168.1.5",
            delim
        ));
        assert!(!parse_gate::has_delimited_token(
            "host:192.168.1.50,relay",
            "192.168.1.5",
            delim
        ));
        assert!(!parse_gate::has_delimited_token("abc", "", delim));
    }

    // 8. Saturating u64 ratios, deterministic key coalescing, wildcard cell_eq, and UTF-8 text gates
    {
        use pipeline_runtime::{arith, fold, lut, parse_gate};

        // arith: zero-denominator safety & u128 -> u64::MAX saturation
        assert_eq!(arith::safe_ratio_u64(50, 0, 100), 0);
        assert_eq!(arith::safe_ratio_u64(0, 0, 0), 0);
        assert_eq!(arith::safe_ratio_u64(25, 200, 1_000), 125);
        assert_eq!(arith::safe_ratio_u64(u64::MAX, 1, u64::MAX), u64::MAX);
        assert_eq!(arith::safe_ratio_u64(u64::MAX, 2, 4), u64::MAX);
        assert_eq!(arith::safe_percent_u64(10, 0), 0);
        assert_eq!(arith::safe_percent_u64(0, 10), 0);
        assert_eq!(arith::safe_percent_u64(3, 4), 75);
        assert_eq!(arith::safe_percent_u64(500, 100), 100);
        assert_eq!(arith::safe_bps_u64(10, 0), 0);
        assert_eq!(arith::safe_bps_u64(1, 4), 2_500);
        assert_eq!(arith::safe_bps_u64(999, 10), 10_000);

        // lut::cell_eq wildcard vs exact
        assert!(lut::cell_eq(None::<u8>, 7));
        assert!(lut::cell_eq(Some(7u8), 7));
        assert!(!lut::cell_eq(Some(8u8), 7));

        // fold::coalesce_by_key & prioritize_and_take (empty + stable first-seen key order)
        let empty_coalesced: Vec<(&str, u32)> = fold::coalesce_by_key(
            std::iter::empty(),
            |(k, _)| *k,
            |&(k, a), (_, b)| (k, a + b),
        );
        assert!(empty_coalesced.is_empty());
        let coalesced = fold::coalesce_by_key(
            vec![("b", 1u32), ("a", 10), ("b", 2), ("c", 5), ("a", 20)],
            |(k, _)| *k,
            |&(k, prev), (_, next)| (k, prev + next),
        );
        assert_eq!(coalesced, vec![("b", 3), ("a", 30), ("c", 5)]);

        let empty_prio: Vec<u32> = fold::prioritize_and_take(std::iter::empty(), |x| *x > 5, 3);
        assert!(empty_prio.is_empty());
        assert!(fold::prioritize_and_take([1u32, 9, 2, 8], |x| *x >= 8, 0).is_empty());
        assert_eq!(
            fold::prioritize_and_take([1u32, 9, 2, 8, 3, 7], |x| *x >= 7, 4),
            vec![9, 8, 7, 1]
        );

        // parse_gate: first_non_empty, first_non_empty_or, UTF-8 truncate_chars, contains_any
        assert_eq!(parse_gate::first_non_empty(&[]), None);
        assert_eq!(
            parse_gate::first_non_empty(&[None, Some("   "), Some("\t\n")]),
            None
        );
        assert_eq!(
            parse_gate::first_non_empty(&[None, Some("  "), Some(" alpha "), Some("beta")]),
            Some("alpha")
        );
        assert_eq!(
            parse_gate::first_non_empty_or(&[None, Some("   ")], "fallback"),
            "fallback"
        );
        assert_eq!(
            parse_gate::first_non_empty_or(&[Some("  ok  ")], "fallback"),
            "ok"
        );

        assert_eq!(
            parse_gate::truncate_chars("", 0, "..."),
            (String::new(), false)
        );
        assert_eq!(
            parse_gate::truncate_chars("hello", 0, "..."),
            (String::from("..."), true)
        );
        assert_eq!(
            parse_gate::truncate_chars("hello", 5, "..."),
            (String::from("hello"), false)
        );
        assert_eq!(
            parse_gate::truncate_chars("hello", 4, "..."),
            (String::from("hell..."), true)
        );
        let cjk_emoji = "设计🚀评审🧪通过";
        assert_eq!(
            parse_gate::truncate_chars(cjk_emoji, 8, "…"),
            (String::from(cjk_emoji), false)
        );
        assert_eq!(
            parse_gate::truncate_chars(cjk_emoji, 5, "…"),
            (String::from("设计🚀评审…"), true)
        );

        assert!(!parse_gate::contains_any("circuit-pure", &[]));
        assert!(!parse_gate::contains_any("circuit-pure", &["", ""]));
        assert!(parse_gate::contains_any(
            "circuit-pure",
            &["", "pure", "miss"]
        ));
        assert!(!parse_gate::contains_any(
            "circuit-pure",
            &["branch", "match"]
        ));
    }
}

#[test]
fn test_finite_safe_f64_telemetry_operators() {
    use pipeline_runtime::arith::{self, CounterDeltaMode};

    // counter_delta_f64: finite guard and explicit negative-delta policy
    assert_eq!(
        arith::counter_delta_f64(Some(15.0), Some(10.0), CounterDeltaMode::Raw),
        Some(5.0)
    );
    assert_eq!(
        arith::counter_delta_f64(Some(8.0), Some(10.0), CounterDeltaMode::Raw),
        Some(-2.0)
    );
    assert_eq!(
        arith::counter_delta_f64(Some(8.0), Some(10.0), CounterDeltaMode::ClampZero),
        Some(0.0)
    );
    assert_eq!(
        arith::counter_delta_f64(Some(8.0), Some(10.0), CounterDeltaMode::DropNegative),
        None
    );
    assert_eq!(
        arith::counter_delta_f64(Some(f64::NAN), Some(10.0), CounterDeltaMode::Raw),
        None
    );
    assert_eq!(
        arith::counter_delta_f64(Some(10.0), Some(f64::INFINITY), CounterDeltaMode::Raw),
        None
    );
    assert_eq!(
        arith::counter_delta_f64(None, Some(10.0), CounterDeltaMode::Raw),
        None
    );

    // rate_per_sec_f64: floors elapsed window, scales units, fails closed on invalid windows
    assert_eq!(
        arith::rate_per_sec_f64(Some(100.0), 500.0, 200.0, 8.0),
        Some(1600.0)
    );
    assert_eq!(
        arith::rate_per_sec_f64(Some(100.0), 100.0, 200.0, 8.0),
        Some(4000.0)
    );
    assert_eq!(arith::rate_per_sec_f64(Some(100.0), 0.0, 200.0, 8.0), None);
    assert_eq!(
        arith::rate_per_sec_f64(Some(100.0), f64::NAN, 200.0, 8.0),
        None
    );
    assert_eq!(arith::rate_per_sec_f64(Some(100.0), 500.0, -1.0, 8.0), None);
    assert_eq!(
        arith::rate_per_sec_f64(Some(100.0), 500.0, 200.0, f64::INFINITY),
        None
    );
    assert_eq!(
        arith::rate_per_sec_f64(Some(f64::NAN), 500.0, 200.0, 8.0),
        None
    );

    // ratio_f64: positive finite denominator guard
    assert_eq!(arith::ratio_f64(Some(25.0), Some(100.0)), Some(0.25));
    assert_eq!(arith::ratio_f64(Some(25.0), Some(0.0)), None);
    assert_eq!(arith::ratio_f64(Some(25.0), Some(-1.0)), None);
    assert_eq!(arith::ratio_f64(None, Some(100.0)), None);
    assert_eq!(arith::ratio_f64(Some(f64::INFINITY), Some(100.0)), None);

    // mean_scaled_f64: optional per-count mean with finite scale
    assert_eq!(
        arith::mean_scaled_f64(Some(250.0), Some(4.0), 1.0),
        Some(62.5)
    );
    assert_eq!(
        arith::mean_scaled_f64(Some(250.0), Some(4.0), 1000.0),
        Some(62_500.0)
    );
    assert_eq!(arith::mean_scaled_f64(Some(250.0), Some(0.0), 1.0), None);
    assert_eq!(arith::mean_scaled_f64(Some(250.0), None, 1.0), None);
    assert_eq!(
        arith::mean_scaled_f64(Some(250.0), Some(4.0), f64::NAN),
        None
    );
}
