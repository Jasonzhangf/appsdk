#[test]
fn zterm_absorbed_range_parse_and_f64_operators() {
    use pipeline_runtime::{arith, parse_gate, range};

    // range::merge_ranges & clip_ranges
    let merged = range::merge_ranges(&[
        range::RangeU32::new(5, 5),
        range::RangeU32::new(10, 8),
        range::RangeU32::new(6, 9),
        range::RangeU32::new(0, 3),
        range::RangeU32::new(3, 4),
        range::RangeU32::new(2, 5),
    ]);
    assert_eq!(
        merged,
        vec![range::RangeU32::new(0, 5), range::RangeU32::new(6, 9)]
    );
    assert_eq!(range::merge_ranges(&[]), vec![]);

    let clipped = range::clip_ranges(
        &[
            range::RangeU32::new(8, 12),
            range::RangeU32::new(0, 4),
            range::RangeU32::new(6, 6),
            range::RangeU32::new(2, 7),
        ],
        range::RangeU32::new(3, 10),
    );
    assert_eq!(
        clipped,
        vec![
            range::RangeU32::new(8, 10),
            range::RangeU32::new(3, 4),
            range::RangeU32::new(3, 7)
        ]
    );
    assert_eq!(
        range::clip_ranges(&[range::RangeU32::new(0, 5)], range::RangeU32::new(5, 5)),
        vec![]
    );

    // parse_gate::parse_ipv4_octets
    assert_eq!(
        parse_gate::parse_ipv4_octets("192.168.0.1"),
        Some([192, 168, 0, 1])
    );
    assert_eq!(parse_gate::parse_ipv4_octets("0.0.0.0"), Some([0, 0, 0, 0]));
    assert_eq!(parse_gate::parse_ipv4_octets("256.0.0.1"), None);
    assert_eq!(parse_gate::parse_ipv4_octets("1.2.3"), None);
    assert_eq!(parse_gate::parse_ipv4_octets("1.2.3.4.5"), None);
    assert_eq!(parse_gate::parse_ipv4_octets(" 1.2.3.4"), None);
    assert_eq!(parse_gate::parse_ipv4_octets("1..3.4"), None);
    assert_eq!(parse_gate::parse_ipv4_octets("0001.2.3.4"), None);
    assert!(parse_gate::ipv4_in_cidr(
        parse_gate::parse_ipv4_octets("10.0.1.9").unwrap(),
        [10, 0, 0, 0],
        16
    ));

    // parse_gate::extract_url_host
    assert_eq!(
        parse_gate::extract_url_host("wss://User:Pass@Example.COM:8443/ws?a=1#frag"),
        Some("example.com".into())
    );
    assert_eq!(
        parse_gate::extract_url_host("http://[::1]:8080/health"),
        Some("::1".into())
    );
    assert_eq!(
        parse_gate::extract_url_host("Host.Local:3000"),
        Some("host.local".into())
    );
    assert_eq!(parse_gate::extract_url_host("host with space:80"), None);
    assert_eq!(parse_gate::extract_url_host("http://[]/"), None);
    assert_eq!(parse_gate::extract_url_host("http://[::1]:abc/"), None);
    assert_eq!(parse_gate::extract_url_host("http://bad host/"), None);
    assert_eq!(parse_gate::extract_url_host("://example.com"), None);

    // parse_gate::split_host_port
    assert_eq!(
        parse_gate::split_host_port("example.com"),
        Some(("example.com", None))
    );
    assert_eq!(
        parse_gate::split_host_port("example.com:8080"),
        Some(("example.com", Some(8080)))
    );
    assert_eq!(parse_gate::split_host_port("[::1]"), Some(("[::1]", None)));
    assert_eq!(
        parse_gate::split_host_port("[::1]:3333"),
        Some(("[::1]", Some(3333)))
    );
    assert_eq!(parse_gate::split_host_port("::1"), Some(("::1", None)));
    assert_eq!(parse_gate::split_host_port("example.com:0"), None);
    assert_eq!(parse_gate::split_host_port("example.com:70000"), None);
    assert_eq!(parse_gate::split_host_port("example.com:abc"), None);
    assert_eq!(parse_gate::split_host_port("[::1]:bad"), None);
    assert_eq!(parse_gate::split_host_port(""), None);

    // parse_gate::parse_duration_ms
    assert_eq!(parse_gate::parse_duration_ms(" 250MS ", 1_000), Ok(250));
    assert_eq!(parse_gate::parse_duration_ms("5s", 1), Ok(5_000));
    assert_eq!(parse_gate::parse_duration_ms("2m", 1), Ok(120_000));
    assert_eq!(parse_gate::parse_duration_ms("3H", 1), Ok(10_800_000));
    assert_eq!(parse_gate::parse_duration_ms("1d", 1), Ok(86_400_000));
    assert_eq!(parse_gate::parse_duration_ms("15", 1_000), Ok(15_000));
    assert_eq!(
        parse_gate::parse_duration_ms("  ", 1_000),
        Err("PARSE_DURATION_EMPTY")
    );
    assert_eq!(
        parse_gate::parse_duration_ms("15", 0),
        Err("PARSE_DURATION_INVALID_UNIT")
    );
    assert_eq!(
        parse_gate::parse_duration_ms("abc", 1_000),
        Err("PARSE_DURATION_INVALID")
    );
    assert_eq!(
        parse_gate::parse_duration_ms("ms", 1_000),
        Err("PARSE_DURATION_INVALID")
    );
    assert_eq!(
        parse_gate::parse_duration_ms("99999999999999999d", 1),
        Err("PARSE_DURATION_OVERFLOW")
    );

    // arith::clamp_f64 & round_decimals_f64
    assert_eq!(arith::clamp_f64(5.0, 0.0, 10.0), 5.0);
    assert_eq!(arith::clamp_f64(f64::NAN, 2.0, 10.0), 2.0);
    assert_eq!(arith::clamp_f64(f64::NEG_INFINITY, 2.0, 10.0), 2.0);
    assert_eq!(arith::clamp_f64(f64::INFINITY, 2.0, 10.0), 10.0);
    assert_eq!(arith::clamp_f64(5.0, 10.0, 2.0), 10.0);

    assert_eq!(
        arith::round_decimals_f64(2.5, 0, arith::RoundMode::HalfAwayFromZero),
        3.0
    );
    assert_eq!(
        arith::round_decimals_f64(-2.5, 0, arith::RoundMode::HalfAwayFromZero),
        -3.0
    );
    assert_eq!(
        arith::round_decimals_f64(2.5, 0, arith::RoundMode::HalfTowardPosInf),
        3.0
    );
    assert_eq!(
        arith::round_decimals_f64(-2.5, 0, arith::RoundMode::HalfTowardPosInf),
        -2.0
    );
    assert_eq!(
        arith::round_decimals_f64(1.235, 2, arith::RoundMode::HalfAwayFromZero),
        1.24
    );
    assert_eq!(
        arith::round_decimals_f64(-0.0, 2, arith::RoundMode::HalfTowardPosInf),
        0.0
    );
    assert!(
        !arith::round_decimals_f64(-0.0, 2, arith::RoundMode::HalfTowardPosInf).is_sign_negative()
    );
    assert_eq!(
        arith::round_decimals_f64(f64::NAN, 2, arith::RoundMode::HalfTowardPosInf),
        0.0
    );
    assert_eq!(
        arith::round_decimals_f64(1.2345678901234, 20, arith::RoundMode::HalfAwayFromZero),
        1.234567890123
    );
}

#[test]
fn humanagent_absorbed_fsm_timer_graph_parse_and_fold_operators() {
    use pipeline_runtime::{fold, fsm, graph, ontology, parse_gate, timer};

    // 1. fsm::ontology_transition_eval & ontology_enabled_ops
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum St {
        Idle,
        Active,
    }
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Ev {
        Start,
        Stop,
    }
    fn guard_allow(ok: &bool) -> Result<(), &'static str> {
        if *ok {
            Ok(())
        } else {
            Err("GUARD_BLOCKED")
        }
    }
    const OBJS: &[ontology::ObjectRule] = &[ontology::ObjectRule::new(
        "Job", "id", "mem", "view", "sys", true,
    )];
    const RULES: &[ontology::TransitionRule<St, Ev, bool>] = &[
        ontology::TransitionRule {
            from: St::Idle,
            op: Ev::Start,
            to: St::Active,
            guard: guard_allow,
        },
        ontology::TransitionRule {
            from: St::Active,
            op: Ev::Stop,
            to: St::Idle,
            guard: guard_allow,
        },
    ];
    let model = ontology::Ontology::load(OBJS, &[]).unwrap();
    let table = model.transitions("Job", RULES).unwrap();
    let deny = |_, _| "NOT_ALLOWED";
    assert_eq!(
        fsm::ontology_transition_eval(&table, St::Idle, Ev::Start, &true, deny),
        Ok(St::Active)
    );
    assert_eq!(
        fsm::ontology_transition_eval(&table, St::Idle, Ev::Start, &false, deny),
        Err("GUARD_BLOCKED")
    );
    assert_eq!(
        fsm::ontology_transition_eval(&table, St::Idle, Ev::Stop, &true, deny),
        Err("NOT_ALLOWED")
    );
    let projected =
        fsm::ontology_enabled_ops(&table, St::Idle, &[Ev::Start, Ev::Stop], &true, deny);
    assert_eq!(
        projected[0],
        fsm::EnabledOp {
            op: Ev::Start,
            enabled: true,
            disabled_reason: None
        }
    );
    assert_eq!(
        projected[1],
        fsm::EnabledOp {
            op: Ev::Stop,
            enabled: false,
            disabled_reason: Some("NOT_ALLOWED")
        }
    );

    // 2. timer::time_window & bucket_start_ms
    assert_eq!(
        timer::time_window(1_200, 1_000, 500, true),
        timer::TimeWindowOut {
            elapsed_ms: 200,
            remaining_ms: 300,
            expired: false
        }
    );
    assert_eq!(
        timer::time_window(900, 1_000, 500, true),
        timer::TimeWindowOut {
            elapsed_ms: 0,
            remaining_ms: 500,
            expired: false
        }
    );
    assert_eq!(
        timer::time_window(1_500, 1_000, 500, true),
        timer::TimeWindowOut {
            elapsed_ms: 500,
            remaining_ms: 0,
            expired: true
        }
    );
    assert!(timer::time_window(1_000, 1_000, 0, true).expired);
    assert!(!timer::time_window(1_000, 1_000, 0, false).expired);

    assert_eq!(
        timer::bucket_start_ms(3_720_000, 3_600_000, 0),
        Ok(3_600_000)
    );
    assert_eq!(timer::bucket_start_ms(-100, 1_000, 0), Ok(-1_000));
    assert_eq!(
        timer::bucket_start_ms(3_600_000, 86_400_000, 8 * 3_600_000),
        Ok(-8 * 3_600_000)
    );
    assert_eq!(timer::bucket_start_ms(0, 0, 0), Err("TIMER_BUCKET_INVALID"));
    assert_eq!(
        timer::bucket_start_ms(i64::MIN, 1_000, -1),
        Err("TIMER_BUCKET_OVERFLOW")
    );

    // 3. graph::topo_order_cycle_safe & longest_weighted_path
    let dag = graph::topo_order_cycle_safe(
        &["c", "a", "b"],
        &[
            ("a", "b"),
            ("a", "c"),
            ("a", "b"),
            ("a", "a"),
            ("a", "missing"),
        ],
    );
    assert_eq!(dag.order, vec!["a", "b", "c"]);
    assert!(dag.cycle_node_ids.is_empty());
    let cyc = graph::topo_order_cycle_safe(
        &["a", "b", "c", "d"],
        &[("a", "b"), ("b", "c"), ("c", "b"), ("c", "d")],
    );
    assert_eq!(cyc.order, vec!["a", "b", "c", "d"]);
    assert_eq!(cyc.cycle_node_ids, vec!["b", "c", "d"]);

    assert_eq!(
        graph::longest_weighted_path::<&str>(&[], &[]),
        graph::WeightedPathResult {
            node_ids: vec![],
            edges: vec![],
            total_weight: 0,
            cycle_node_ids: vec![]
        }
    );
    let wp = graph::longest_weighted_path(
        &[("a", 2), ("b", 5), ("c", 5), ("d", 1)],
        &[("a", "b"), ("a", "c"), ("b", "d"), ("c", "d")],
    );
    assert_eq!(wp.node_ids, vec!["a", "b", "d"]);
    assert_eq!(wp.edges, vec![("a", "b"), ("b", "d")]);
    assert_eq!(wp.total_weight, 8);
    assert!(wp.cycle_node_ids.is_empty());
    let tie = graph::longest_weighted_path(&[("z", 5), ("m", 5)], &[]);
    assert_eq!(tie.node_ids, vec!["m"]);

    // 4. parse_gate::normalize_rel_path, path_within_prefixes, parse_semver_core, split_chunks, reassemble_chunks
    assert_eq!(
        parse_gate::normalize_rel_path(" .\\./src//ops///mod.rs/ "),
        "src/ops/mod.rs"
    );
    assert_eq!(parse_gate::normalize_rel_path("/"), "/");
    assert_eq!(parse_gate::normalize_rel_path("./"), "");
    assert!(parse_gate::path_within_prefixes(
        "src/lib.rs",
        &Vec::<String>::new(),
        true
    ));
    assert!(!parse_gate::path_within_prefixes(
        "src/lib.rs",
        &Vec::<String>::new(),
        false
    ));
    assert!(parse_gate::path_within_prefixes(
        ".\\src\\a.rs",
        &["src"],
        false
    ));
    assert!(!parse_gate::path_within_prefixes(
        "src2/a.rs",
        &["src"],
        false
    ));
    assert!(parse_gate::path_within_prefixes("src", &["src/"], false));

    assert_eq!(
        parse_gate::parse_semver_core(" v1.2.3-rc1+build.9 "),
        Ok((1, 2, 3))
    );
    assert_eq!(parse_gate::parse_semver_core("V0.10.2"), Ok((0, 10, 2)));
    assert_eq!(
        parse_gate::parse_semver_core("1.2"),
        Err("PARSE_SEMVER_INVALID")
    );
    assert_eq!(
        parse_gate::parse_semver_core("1.2.3.4"),
        Err("PARSE_SEMVER_INVALID")
    );
    assert_eq!(
        parse_gate::parse_semver_core("1.x.3"),
        Err("PARSE_SEMVER_INVALID")
    );
    assert_eq!(
        parse_gate::parse_semver_core("999999999999999999999.0.0"),
        Err("PARSE_SEMVER_OVERFLOW")
    );

    assert_eq!(
        parse_gate::split_chunks(b"abcdefg", 3),
        Ok(vec![&b"abc"[..], &b"def"[..], &b"g"[..]])
    );
    assert_eq!(parse_gate::split_chunks(b"", 4), Ok(Vec::<&[u8]>::new()));
    assert_eq!(
        parse_gate::split_chunks(b"abc", 0),
        Err("PARSE_CHUNK_SIZE_INVALID")
    );
    assert_eq!(
        parse_gate::reassemble_chunks(&[Some(&b"ab"[..]), Some(&b"cd"[..])]),
        Ok(b"abcd".to_vec())
    );
    assert_eq!(
        parse_gate::reassemble_chunks(&[Some(&b"ab"[..]), None]),
        Err("PARSE_CHUNK_MISSING")
    );

    // 5. fold::filter_rank_indices & diff_keyed_snapshots
    let rows = [
        ("b", 20u32, true),
        ("a", 10, false),
        ("c", 10, true),
        ("d", 10, true),
    ];
    assert_eq!(
        fold::filter_rank_indices(&rows, |r| r.2, |r| r.1),
        vec![2, 3, 0]
    );
    let diff = fold::diff_keyed_snapshots(
        &[("same", 1), ("mod", 1), ("rem", 1)],
        &[("same", 1), ("mod", 2), ("add", 1)],
    );
    assert_eq!(
        diff,
        vec![
            fold::KeyedDiffEntry {
                key: "add",
                kind: fold::KeyedDiffKind::Added
            },
            fold::KeyedDiffEntry {
                key: "mod",
                kind: fold::KeyedDiffKind::Modified
            },
            fold::KeyedDiffEntry {
                key: "rem",
                kind: fold::KeyedDiffKind::Removed
            },
        ]
    );

    // 6. fold::keyed_diff_status_letter & parse_gate::image_mime_for_ext
    assert_eq!(
        fold::keyed_diff_status_letter(fold::KeyedDiffKind::Added, false),
        Ok("A")
    );
    assert_eq!(
        fold::keyed_diff_status_letter(fold::KeyedDiffKind::Added, true),
        Ok("D")
    );
    assert_eq!(
        fold::keyed_diff_status_letter(fold::KeyedDiffKind::Modified, false),
        Ok("M")
    );
    assert_eq!(
        fold::keyed_diff_status_letter(fold::KeyedDiffKind::Modified, true),
        Ok("D")
    );
    assert_eq!(
        fold::keyed_diff_status_letter(fold::KeyedDiffKind::Removed, false),
        Ok("R")
    );
    assert_eq!(
        fold::keyed_diff_status_letter(fold::KeyedDiffKind::Removed, true),
        Ok("R")
    );
    assert_eq!(parse_gate::image_mime_for_ext(" png "), Some("image/png"));
    assert_eq!(parse_gate::image_mime_for_ext(".PNG"), Some("image/png"));
    assert_eq!(parse_gate::image_mime_for_ext("jpg"), Some("image/jpeg"));
    assert_eq!(parse_gate::image_mime_for_ext("JPEG"), Some("image/jpeg"));
    assert_eq!(parse_gate::image_mime_for_ext("webp"), Some("image/webp"));
    assert_eq!(parse_gate::image_mime_for_ext("gif"), Some("image/gif"));
    assert_eq!(parse_gate::image_mime_for_ext("bmp"), None);
}
