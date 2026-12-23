use pipeline_runtime::ontology::*;
use std::{
    cell::Cell,
    ops::ControlFlow::{Break, Continue},
};

const OBJECTS: &[ObjectRule] = &[
    ObjectRule::new("Draft", "id", "drafts", "-", "writer", true),
    ObjectRule::new("Review", "review_id", "reviews", "-", "editor", false),
];
const LINKS: &[RelationRule] = &[RelationRule {
    from: "Draft",
    relation: "requires",
    to: "Review",
    direction: "forward",
    cardinality: "1..2",
}];

type Publish = TransitionRule<u8, u8, bool>;
const PUBLISH: Publish = Publish {
    from: 0,
    op: 1,
    to: 2,
    guard: |approved| gate::require(*approved, "unapproved"),
};

#[test]
fn load_rejects_ambiguous_or_unbound_declarations() {
    assert_eq!(
        Ontology::load(
            OBJECTS,
            &[RelationRule { ..LINKS[0] }, RelationRule { ..LINKS[0] }]
        )
        .err(),
        Some("TABLE_RULE_AMBIGUOUS")
    );
    assert!(Ontology::load(&OBJECTS[..1], LINKS).is_err());
    assert!(Ontology::load(
        OBJECTS,
        &[RelationRule {
            cardinality: "2..1",
            ..LINKS[0]
        }]
    )
    .is_err());
    let model = Ontology::load(OBJECTS, LINKS).unwrap();
    assert!(model.transitions("Review", &[PUBLISH]).is_err());
    assert_eq!(
        model.transitions("Draft", &[PUBLISH, PUBLISH]).err(),
        Some("TABLE_RULE_AMBIGUOUS")
    );
    assert!(model.relation("Review", "requires", "Draft").is_err());
}

#[test]
fn publish_consumer() {
    let model = Ontology::load(OBJECTS, LINKS).unwrap();
    let link = model.relation("Draft", "requires", "Review").unwrap();
    let states = model.transitions("Draft", &[PUBLISH]).unwrap();
    let writes = Cell::new(0);
    type Input = (usize, bool, u8);
    type Context<'a> = (
        &'a Relation<'a>,
        &'a Transitions<'a, u8, u8, bool>,
        &'a Cell<usize>,
    );
    let chips: [Chip<Context, Input, u8>; 2] = [
        Chip::new(
            "commit",
            "checked",
            "result",
            Effect::Write,
            |(_, _, writes), (_, _, state)| {
                writes.set(writes.get() + 1);
                Ok(Break(state))
            },
        ),
        Chip::new(
            "check",
            "request",
            "checked",
            Effect::Pure,
            |(link, states, _), (count, approved, state)| {
                link.check("forward", count)?;
                let next = states.transition(state, 1, &approved)?;
                Ok(Continue((count, approved, next)))
            },
        ),
    ];
    let plan = bind_chips("publish", "request", "result", chips).unwrap();
    assert_eq!(plan.effect("commit"), Some(Effect::Write));
    let ctx = (link, &states, &writes);
    assert!(link.check("reverse", 1).is_err());
    for bad in [(0, true, 0), (3, true, 0), (1, false, 0), (1, true, 2)] {
        assert!(plan.run(&ctx, bad).is_err());
    }
    assert_eq!(writes.get(), 0);
    for count in [1, 2] {
        assert_eq!(plan.run(&ctx, (count, true, 0)), Ok(2));
    }
    assert_eq!(writes.get(), 2);
    let changed = [Publish { to: 3, ..PUBLISH }];
    let revised = model.transitions("Draft", &changed).unwrap();
    assert_eq!(plan.run(&(link, &revised, &writes), (1, true, 0)), Ok(3));
}

#[test]
fn typed_gates_compose_without_running_rejected_paths() {
    let parse = gate::compose(|x: &str| x.parse::<u8>(), |x| Ok(u16::from(x) * 2));
    assert_eq!(parse("150"), Ok(300));
    assert!(parse("300").is_err());
    assert_eq!(
        gate::select(false, String::from("x"), |_| panic!(), String::into_bytes),
        b"x"
    );
}

#[test]
fn bound_actions_reject_conflicts_and_check_instance_counts_before_effects() {
    let model = Ontology::load(OBJECTS, LINKS).unwrap();
    type Action = fn(&Cell<u8>);
    let set: Action = |v| v.set(1);
    let rows = [("publish", set)];
    let calls = Cell::new(0);
    assert!(model.actions("Review", &rows).is_err());
    assert!(model.actions("Draft", &[rows[0], rows[0]]).is_err());
    let actions = model.actions("Draft", &rows).unwrap();
    assert!(actions.resolve(&"missing").is_err());
    let edge = model.relation("Draft", "requires", "Review").unwrap();
    assert!(edge.bind("reverse").is_err());
    let bound = edge.bind("forward").unwrap();
    for ids in [vec![], vec![1, 2, 3]] {
        assert!(bound.check_count(ids.len()).is_err());
    }
    assert_eq!(calls.get(), 0);
    bound.check_count(2).unwrap();
    actions.resolve(&"publish").unwrap()(&calls);
    assert_eq!(calls.get(), 1);
}

#[test]
fn only_a_matching_model_can_bind_the_selected_chip() {
    use pipeline_runtime::catalog::{checked, resolve, Operation};
    const ROWS: &[Operation<u32, u32>] = checked(&[Operation::new(
        "review",
        &["check"],
        "Review",
        Some(("Draft", "requires", "forward")),
        "review",
        |input| input + 1,
    )]);
    let row = resolve(ROWS, "check").unwrap().unwrap();
    let disconnected = Ontology::load(OBJECTS, &[]).unwrap();
    assert!(matches!(
        row.bind(&disconnected),
        Err("ONTOLOGY_RELATION_MISSING")
    ));
    let model = Ontology::load(OBJECTS, LINKS).unwrap();
    let bound = row.bind(&model).unwrap();
    assert_eq!(bound.command(), "review");
    assert_eq!(bound.invoke(41), 42);
}

#[test]
fn fixed_plan_reuses_topology_without_capturing_request_borrows() {
    static PLAN: FixedChips<2> = FixedChips::new();
    fn bind<'a>(
        wire: &'static str,
    ) -> Result<CompiledChain<(), &'a str, usize, 2>, pipeline_runtime::CompileError> {
        PLAN.bind_chips(
            "len",
            "start",
            "end",
            [
                Chip::new("finish", wire, "end", Effect::Read, |_, s: &str| {
                    Ok(Break(s.len()))
                }),
                Chip::new("trim", "start", "value", Effect::Pure, |_, s| {
                    Ok(Continue(s.trim()))
                }),
            ],
        )
    }
    let first = bind("value").unwrap();
    let text = String::from(" abc ");
    assert_eq!(first.run(&(), &text), Ok(3));
    let next = bind("value").unwrap();
    assert!(std::ptr::eq(first.graph(), next.graph()));
    assert_eq!(next.run(&(), " x "), Ok(1));
    assert!(bind("start").is_err());
    assert_eq!(first.effect("finish"), Some(Effect::Read));
}

#[test]
fn nested_gates_consume_owned_values_and_stop_on_error() {
    let suffix = String::from("!");
    let append = gate::compose(move |s: String| Ok(s + &suffix), |s| Ok(s.len()));
    let parse = gate::compose(
        |s: &str| s.strip_prefix('@').map(String::from).ok_or("missing"),
        append,
    );
    assert_eq!(parse("@x"), Ok(2));
    let stop = gate::compose(
        |()| Err::<(), _>("first"),
        gate::compose(|()| panic!(), |(): ()| Ok(())),
    );
    assert_eq!(stop(()), Err("first"));
}

#[test]
fn catalog_binds_all_routes_before_any_command_can_run() {
    use pipeline_runtime::catalog::{Catalog, Operation};
    let rows = [
        Operation::new("draft", &["d"], "Draft", None, "draft", |n: u8| n + 1),
        Operation::new(
            "review",
            &[],
            "Review",
            Some(("Draft", "requires", "forward")),
            "review",
            |n| n,
        ),
    ];
    let disconnected = Ontology::load(OBJECTS, &[]).unwrap();
    assert_eq!(
        Catalog::bind(&rows, &disconnected).err(),
        Some("ONTOLOGY_RELATION_MISSING")
    );
    let model = Ontology::load(OBJECTS, LINKS).unwrap();
    let catalog = Catalog::bind(&rows, &model).unwrap();
    assert!(catalog.resolve("unknown").is_none());
    assert_eq!(catalog.resolve("d").unwrap().command(), "draft");
    assert_eq!(catalog.resolve("draft").unwrap().invoke(2), 3);
    let mut duplicate = rows;
    duplicate[1].aliases = &["d"];
    assert_eq!(
        Catalog::bind(&duplicate, &model).err(),
        Some("TABLE_RULE_AMBIGUOUS")
    );
}

#[test]
#[ignore = "manual release-mode timing, no CI threshold"]
fn binding_cost() {
    use std::{hint::black_box, time::Instant};
    fn chips() -> [Chip<'static, (), u64, u64>; 2] {
        [
            Chip::new("double", "mid", "out", Effect::Pure, |_, x| {
                Ok(Break(x * 2))
            }),
            Chip::new("add", "in", "mid", Effect::Pure, |_, x| Ok(Continue(x + 1))),
        ]
    }
    fn time(label: &str, f: impl Fn(u64) -> u64) {
        let mut samples = [0u128; 7];
        for sample in &mut samples {
            let start = Instant::now();
            let sum: u64 = (0..20000).map(|x| black_box(f(black_box(x)))).sum();
            *sample = start.elapsed().as_nanos();
            assert_eq!(sum, 400020000);
        }
        samples.sort();
        println!("{label}: {:.2} ns/op", samples[3] as f64 / 20000.);
    }
    let slot = FixedChips::new();
    let plan = slot.bind_chips("calc", "in", "out", chips()).unwrap();
    time("direct", |x| (x + 1) * 2);
    time("run", |x| black_box(&plan).run(&(), x).unwrap());
    time("warm bind + run", |x| {
        slot.bind_chips("calc", "in", "out", chips())
            .unwrap()
            .run(&(), x)
            .unwrap()
    });
    time("cold bind + run", |x| {
        FixedChips::new()
            .bind_chips("calc", "in", "out", chips())
            .unwrap()
            .run(&(), x)
            .unwrap()
    });
    time("dynamic bind + run", |x| {
        bind_chips("calc", "in", "out", chips())
            .unwrap()
            .run(&(), x)
            .unwrap()
    });
}

#[test]
fn command_binding_distinguishes_absent_empty_and_unmatched_without_consuming_the_tail() {
    use pipeline_runtime::catalog::bind_command;
    let empty = std::iter::empty::<String>();
    let (name, row, _) = bind_command(empty, |_| panic!("no token to look up"));
    assert_eq!((name, row), (None, None::<()>));
    for key in ["", "unknown", "alias"] {
        let mut calls = 0;
        let (name, row, tail) = bind_command(
            [key, "--help", "arg"].map(String::from).into_iter(),
            |word| {
                calls += 1;
                (word == "alias").then_some(42)
            },
        );
        assert_eq!(calls, 1);
        assert_eq!(name.as_deref(), Some(key));
        assert_eq!(row, (key == "alias").then_some(42));
        assert_eq!(tail.collect::<Vec<_>>(), ["--help", "arg"]);
    }
}

#[test]
fn base_operators_cover_logic_gates_mux_cmp_arith_and_pla_lut() {
    use pipeline_runtime::ontology::{arith, cmp, logic, lut, mux};

    // Full truth tables for all 2-input gates and 1-input NOT
    assert!(logic::not(false));
    assert!(!logic::not(true));
    for a in [false, true] {
        for b in [false, true] {
            assert_eq!(logic::and(a, b), a && b);
            assert_eq!(logic::or(a, b), a || b);
            assert_eq!(logic::nand(a, b), !(a && b));
            assert_eq!(logic::nor(a, b), !(a || b));
            assert_eq!(logic::xor(a, b), a ^ b);
            assert_eq!(logic::xnor(a, b), a == b);
            assert_eq!(logic::implies(a, b), !a || b);
        }
    }
    assert!(logic::and3(true, true, true));
    assert!(!logic::and3(true, false, true));
    assert!(logic::and4(true, true, true, true));
    assert!(!logic::and4(true, true, true, false));
    assert!(logic::or3(false, true, false));
    assert!(!logic::or3(false, false, false));
    assert!(logic::or4(false, false, false, true));
    assert!(!logic::or4(false, false, false, false));
    assert!(logic::all(&[true, true]));
    assert!(!logic::all(&[true, false]));
    assert!(logic::any(&[false, true]));
    assert!(logic::none(&[false, false]));

    let mut bus: logic::SignalBus<4> = logic::SignalBus::new();
    bus.set(0, true);
    bus.set(2, true);
    assert!(bus.get(0));
    assert!(!bus.get(1));
    assert_eq!(bus.to_u64(), 0b0101);
    assert!(bus.and_mask(0b0101));
    assert!(!bus.and_mask(0b0111));
    assert!(bus.or_mask(0b0011));
    assert!(!bus.or_mask(0b1010));

    // Multiplexers & gating
    assert_eq!(mux::mux2(true, 10, 20), 10);
    assert_eq!(mux::mux2(false, 10, 20), 20);
    assert_eq!(mux::mux2_lazy(true, 7, |x| x + 1, |_| panic!()), 8);
    assert_eq!(mux::mux4(false, false, 0, 1, 2, 3), 0);
    assert_eq!(mux::mux4(false, true, 0, 1, 2, 3), 1);
    assert_eq!(mux::mux4(true, false, 0, 1, 2, 3), 2);
    assert_eq!(mux::mux4(true, true, 0, 1, 2, 3), 3);
    assert_eq!(mux::mux_opt(Some(42), 99), 42);
    assert_eq!(mux::mux_opt(None, 99), 99);
    assert_eq!(mux::gate_opt(true, 42), Some(42));
    assert_eq!(mux::gate_opt(false, 42), None);
    assert_eq!(mux::priority_mux([(false, 1), (true, 2), (true, 3)], 9), 2);
    assert_eq!(mux::priority_mux([(false, 1), (false, 2)], 9), 9);

    // Comparators
    assert!(cmp::eq(5, 5));
    assert!(cmp::ne(5, 6));
    assert!(cmp::lt(4, 5));
    assert!(cmp::le(5, 5));
    assert!(cmp::gt(6, 5));
    assert!(cmp::ge(5, 5));
    assert!(cmp::in_range_incl(5, 1, 5));
    assert!(!cmp::in_range_half_open(5, 1, 5));
    assert!(cmp::in_range_half_open(4, 1, 5));
    assert!(cmp::elapsed_ge(3_000, 0, 3_000));
    assert!(!cmp::elapsed_ge(2_999, 0, 3_000));
    assert!(cmp::is_some(&Some(1)));
    assert!(cmp::is_none(&None::<u32>));

    // Arithmetic, EMA, latches, streak, and ladders
    assert_eq!(arith::clamp_u32(150, 10, 100), 100);
    assert_eq!(arith::clamp_u64(5, 10, 100), 10);
    assert_eq!(arith::min_u32(3, 9), 3);
    assert_eq!(arith::max_u32(3, 9), 9);
    assert_eq!(arith::min_u64(3, 9), 3);
    assert_eq!(arith::max_u64(3, 9), 9);
    assert_eq!(
        arith::scale_ratio_u32(4_000_000, 85, 100, 0, 500_000, 8_000_000),
        3_400_000
    );
    assert_eq!(
        arith::scale_ratio_u32(1_000_000, 105, 100, 50_000, 500_000, 2_000_000),
        1_100_000
    );
    assert_eq!(arith::ema_u64(None, 1000, 7, 8), 1000);
    assert_eq!(arith::ema_u64(Some(1000), 1800, 7, 8), 1100);
    assert_eq!(arith::streak_step(2, true, false), 3);
    assert_eq!(arith::streak_step(2, true, true), 0);
    assert_eq!(arith::streak_step(2, false, false), 2);
    assert_eq!(arith::latch_u64(None, 50, true), Some(50));
    assert_eq!(arith::latch_u64(Some(50), 99, true), Some(50));
    assert_eq!(arith::latch_u64(Some(50), 99, false), None);
    assert_eq!(arith::min_latch_u32(None, 400, true), Some(400));
    assert_eq!(arith::min_latch_u32(Some(400), 600, true), Some(400));
    assert_eq!(arith::min_latch_u32(Some(400), 300, true), Some(300));
    assert_eq!(arith::min_latch_u32(Some(400), 100, false), Some(400));

    let ladder = [5, 10, 20, 30, 60];
    assert_eq!(arith::ladder_step_up(&ladder, 20, 60), 30);
    assert_eq!(arith::ladder_step_up(&ladder, 20, 25), 20);
    assert_eq!(arith::ladder_step_down(&ladder, 60, 2, 10), 20);
    assert_eq!(arith::ladder_step_down(&ladder, 20, 3, 10), 10);

    // PLA truth-table lookups backed by appsdk-table-engine (fail-closed)
    let unique_rows = [(0u8, "zero"), (1u8, "one")];
    assert_eq!(
        lut::pla_unique(&unique_rows, |r| r.0 == 1, |r| Ok(r.1)),
        Ok("one")
    );
    assert_eq!(
        lut::pla_unique(&unique_rows, |r| r.0 == 9, |r| Ok(r.1)),
        Err("TABLE_NO_MATCH")
    );
    let ambig_rows = [(1u8, "a"), (1u8, "b")];
    assert_eq!(
        lut::pla_unique(&ambig_rows, |r| r.0 == 1, |r| Ok(r.1)),
        Err("TABLE_RULE_AMBIGUOUS")
    );
    assert_eq!(
        lut::pla_ordered(&ambig_rows, |r| r.0 == 1, |r| Ok(r.1)),
        Ok("a")
    );
    assert_eq!(
        lut::pla_ordered(&ambig_rows, |r| r.0 == 9, |r| Ok(r.1)),
        Err("TABLE_NO_MATCH")
    );
    assert_eq!(
        lut::lookup_unique(&unique_rows, |r| r.0 == 0),
        Ok(&(0u8, "zero"))
    );
    assert_eq!(
        lut::lookup_unique(&unique_rows, |r| r.0 == 9),
        Err("TABLE_NO_MATCH")
    );
    assert_eq!(
        lut::lookup_unique(&ambig_rows, |r| r.0 == 1),
        Err("TABLE_RULE_AMBIGUOUS")
    );

    // Crate-root re-exports and extended gates (nand3, nor3, enable, demux2, require, select_result)
    assert!(!pipeline_runtime::logic::nand3(true, true, true));
    assert!(pipeline_runtime::logic::nand3(true, false, true));
    assert!(pipeline_runtime::logic::nor3(false, false, false));
    assert!(!pipeline_runtime::logic::nor3(false, true, false));
    assert!(pipeline_runtime::logic::enable(true, true));
    assert!(!pipeline_runtime::logic::enable(false, true));
    assert_eq!(pipeline_runtime::mux::demux2(false, 7u8), (Some(7), None));
    assert_eq!(pipeline_runtime::mux::demux2(true, 7u8), (None, Some(7)));
    assert_eq!(pipeline_runtime::mux::require(true, "E"), Ok(()));
    assert_eq!(pipeline_runtime::mux::require(false, "E"), Err("E"));
    assert_eq!(pipeline_runtime::mux::select_result(true, 1u8, "E"), Ok(1));
    assert_eq!(
        pipeline_runtime::mux::select_result(false, 1u8, "E"),
        Err("E")
    );

    // Public catalog non-empty and unique per (category, name)
    let ops = pipeline_runtime::operators::BASE_OPERATORS;
    assert!(ops.len() >= 168);
    let mut seen = std::collections::BTreeSet::new();
    let mut cats = std::collections::BTreeSet::new();
    for spec in ops {
        assert!(
            seen.insert((spec.category, spec.name)),
            "duplicate operator spec: {:?}",
            spec
        );
        cats.insert(spec.category);
    }
    for required in [
        "logic",
        "mux",
        "cmp",
        "arith",
        "lut",
        "flag_lut",
        "fold",
        "timer",
        "ring_dedup",
        "geometry",
        "parse_gate",
        "graph",
    ] {
        assert!(cats.contains(required), "missing category {required}");
    }

    // 1. flag_lut (Tagged, FlagRow, FlagRowPolicy, decide_flag_row, port sizes <= 64B)
    {
        use pipeline_runtime::flag_lut::{
            decide_flag_row, FlagRow, FlagRowPolicy, Tagged, ANY, IS, NOT,
        };
        const { assert!(std::mem::size_of::<Tagged<[bool; 8], [u32; 8]>>() <= 64) };
        let rules = [
            FlagRow {
                when: [IS, NOT],
                out: 10u8,
            },
            FlagRow {
                when: [NOT, ANY],
                out: 20u8,
            },
        ];
        let policy = FlagRowPolicy { rules: &rules };
        assert_eq!(policy.decide([true, false]), Ok(10));
        assert_eq!(policy.decide([false, true]), Ok(20));
        assert_eq!(policy.decide([false, false]), Ok(20));
        assert_eq!(policy.decide([true, true]), Err("FLAG_ROW_NO_MATCH".into()));
        let tagged = decide_flag_row(
            &policy,
            Tagged {
                value: [true, false],
                payload: 99u32,
            },
        )
        .unwrap();
        assert_eq!(
            tagged,
            Tagged {
                value: 10,
                payload: 99
            }
        );
        let ambig = [
            FlagRow {
                when: [IS, ANY],
                out: 1u8,
            },
            FlagRow {
                when: [ANY, IS],
                out: 2u8,
            },
        ];
        assert_eq!(
            FlagRowPolicy { rules: &ambig }.decide([true, true]),
            Err("TABLE_RULE_AMBIGUOUS".into())
        );
    }

    // 2. fold (Max, Min, Sum, CountTrue, AnyTrue, AllTrue, empty batch)
    {
        use pipeline_runtime::fold::{
            fold_bools, fold_lanes, LaneFold, LaneFoldRule, LaneFoldTable, Lanes,
        };
        struct Folds<'a>(&'a [LaneFoldRule]);
        impl LaneFoldTable<6> for Folds<'_> {
            fn lane_fold_rows(&self) -> &[LaneFoldRule] {
                self.0
            }
        }
        struct Row([u32; 6]);
        impl Lanes<6> for Row {
            fn lanes(&self) -> [u32; 6] {
                self.0
            }
        }
        let rules = [
            LaneFoldRule {
                lane: 0,
                fold: LaneFold::Max,
            },
            LaneFoldRule {
                lane: 1,
                fold: LaneFold::Min,
            },
            LaneFoldRule {
                lane: 2,
                fold: LaneFold::Sum,
            },
            LaneFoldRule {
                lane: 3,
                fold: LaneFold::CountTrue,
            },
            LaneFoldRule {
                lane: 4,
                fold: LaneFold::AnyTrue,
            },
            LaneFoldRule {
                lane: 5,
                fold: LaneFold::AllTrue,
            },
        ];
        let cfg = Folds(&rules);
        assert_eq!(fold_lanes::<_, Row, 6>(&cfg, &[]), Ok(None));
        let batch = [
            Row([2, 8, 5, 1, 0, 1]),
            Row([9, 3, 7, 5, 1, 1]),
            Row([4, 6, 3, 0, 0, 0]),
        ];
        assert_eq!(fold_lanes(&cfg, &batch), Ok(Some([9, 3, 15, 2, 1, 0])));
        assert_eq!(fold_bools(&[false, true, true], LaneFold::CountTrue), 2);
        assert_eq!(fold_bools(&[false, false], LaneFold::AnyTrue), 0);
        assert_eq!(fold_bools(&[], LaneFold::AllTrue), 1);
    }

    // 3. timer (cooldown, retry_backoff_fold, heartbeat_timeout, debounce_latch, token_bucket)
    {
        use pipeline_runtime::timer::{
            cooldown_gate, debounce_latch, heartbeat_timeout_gate, retry_backoff_fold,
            token_bucket_step, RetryBackoffOut, RetryBackoffRow,
        };
        assert!(cooldown_gate(100, None, 50));
        assert!(!cooldown_gate(120, Some(100), 50));
        assert!(cooldown_gate(150, Some(100), 50));
        let bands = [
            RetryBackoffRow {
                min_attempt: 1,
                max_attempt: Some(3),
                action: "retry",
                base_delay_ms: 100,
                multiplier_num: 2,
                multiplier_den: 1,
                max_delay_ms: 350,
            },
            RetryBackoffRow {
                min_attempt: 4,
                max_attempt: None,
                action: "give_up",
                base_delay_ms: 0,
                multiplier_num: 1,
                multiplier_den: 1,
                max_delay_ms: 0,
            },
        ];
        assert_eq!(
            retry_backoff_fold(&bands, 1),
            Ok(RetryBackoffOut {
                action: "retry",
                delay_ms: 100
            })
        );
        assert_eq!(
            retry_backoff_fold(&bands, 2),
            Ok(RetryBackoffOut {
                action: "retry",
                delay_ms: 200
            })
        );
        assert_eq!(
            retry_backoff_fold(&bands, 3),
            Ok(RetryBackoffOut {
                action: "retry",
                delay_ms: 350
            })
        );
        assert_eq!(
            retry_backoff_fold(&bands, 5),
            Ok(RetryBackoffOut {
                action: "give_up",
                delay_ms: 0
            })
        );
        assert_eq!(retry_backoff_fold(&bands, 0), Err("RETRY_BACKOFF_NO_MATCH"));
        assert_eq!(heartbeat_timeout_gate(1_000, 900, 500, 2, 3), (false, 0));
        assert_eq!(heartbeat_timeout_gate(2_000, 900, 500, 2, 3), (true, 3));
        assert_eq!(debounce_latch(100, true, None, 200), (false, Some(100)));
        assert_eq!(debounce_latch(300, true, Some(100), 200), (true, Some(100)));
        assert_eq!(debounce_latch(350, false, Some(100), 200), (false, None));
        let ok_tb = token_bucket_step(10, 500, 20, 25, 15);
        assert!(ok_tb.allowed && ok_tb.next_tokens == 5 && ok_tb.deficit == 0);
        let deny_tb = token_bucket_step(2, 100, 10, 20, 10);
        assert!(!deny_tb.allowed && deny_tb.next_tokens == 3 && deny_tb.deficit == 7);
    }

    // 4. ring_dedup
    {
        use pipeline_runtime::ring_dedup::{
            idempotent_seen_check, ring_slot_next, watermark_hysteresis_gate,
        };
        let ring = [Some(10u32), None, Some(25u32)];
        assert!(idempotent_seen_check(&ring, &25));
        assert!(!idempotent_seen_check(&ring, &99));
        assert!(watermark_hysteresis_gate(false, 80, 30, 80));
        assert!(watermark_hysteresis_gate(true, 50, 30, 80));
        assert!(!watermark_hysteresis_gate(true, 30, 30, 80));
        assert!(!watermark_hysteresis_gate(false, 50, 30, 80));
        assert_eq!(ring_slot_next(2, 3), 0);
        assert_eq!(ring_slot_next(0, 0), 0);
    }

    // 5. geometry
    {
        use pipeline_runtime::geometry::{
            aspect_fit_rect, clamp_rect_inside, grid_pack_cells, norm_to_rect_px, RectI32,
        };
        let bounds = RectI32 {
            x: 100,
            y: 50,
            w: 800,
            h: 600,
        };
        assert_eq!(norm_to_rect_px(0, 10_000, bounds), (100, 649));
        assert_eq!(norm_to_rect_px(5_000, 5_000, bounds), (499, 349));
        assert_eq!(
            clamp_rect_inside(
                RectI32 {
                    x: 900,
                    y: 10,
                    w: 200,
                    h: 700
                },
                bounds
            ),
            RectI32 {
                x: 700,
                y: 50,
                w: 200,
                h: 600
            }
        );
        let cell = grid_pack_cells(5, 3, 320, 180, 10, 20);
        assert_eq!(
            (cell.col, cell.row, cell.rect.x, cell.rect.y),
            (2, 1, 650, 200)
        );
        let fit = aspect_fit_rect(
            1920,
            1080,
            RectI32 {
                x: 0,
                y: 0,
                w: 800,
                h: 600,
            },
        );
        assert_eq!(
            fit,
            RectI32 {
                x: 0,
                y: 75,
                w: 800,
                h: 450
            }
        );
    }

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

#[test]
fn operator_edge_case_regressions_are_overflow_and_boundary_safe() {
    use pipeline_runtime::{arith, budget, fold, geometry, parse_gate, ring_dedup, timer};

    // Inverted clamp bounds collapse to lo instead of panicking.
    assert_eq!(arith::clamp_u32(5, 10, 3), 10);
    assert_eq!(arith::clamp_u64(5, 10, 3), 10);

    // Widened ratio/EMA arithmetic must not lose precision to intermediate saturation.
    assert_eq!(
        arith::scale_ratio_u32(u32::MAX, u64::MAX, u64::MAX, 0, 0, 4_000_000_000),
        4_000_000_000
    );
    assert_eq!(arith::ema_u64(Some(u64::MAX), 0, 2, 2), u64::MAX);
    assert_eq!(arith::ema_u64(Some(u64::MAX), 0, 3, 2), u64::MAX);

    // Zero page limit never claims more pages with the same offset.
    let zero = fold::paginate_slice(&[1, 2, 3], 1, 0);
    assert_eq!(zero.items, &[] as &[i32]);
    assert_eq!(zero.offset, 1);
    assert!(!zero.has_more);
    assert_eq!(zero.next_offset, None);

    // Backoff uses widened stepping, preserves early max clamping, and stops on no progress.
    let frac = [timer::RetryBackoffRow {
        min_attempt: 0,
        max_attempt: None,
        action: "retry",
        base_delay_ms: 1_000,
        multiplier_num: 1,
        multiplier_den: 2,
        max_delay_ms: 350,
    }];
    assert_eq!(
        timer::retry_backoff_fold(&frac, 2),
        Ok(timer::RetryBackoffOut {
            action: "retry",
            delay_ms: 350
        })
    );
    let wide = [timer::RetryBackoffRow {
        min_attempt: 0,
        max_attempt: None,
        action: "retry",
        base_delay_ms: 10_000_000_000_000_000_000,
        multiplier_num: 2,
        multiplier_den: 2,
        max_delay_ms: u64::MAX,
    }];
    assert_eq!(
        timer::retry_backoff_fold(&wide, 1),
        Ok(timer::RetryBackoffOut {
            action: "retry",
            delay_ms: 10_000_000_000_000_000_000
        })
    );
    let steady = [timer::RetryBackoffRow {
        min_attempt: 0,
        max_attempt: None,
        action: "retry",
        base_delay_ms: 5,
        multiplier_num: 1,
        multiplier_den: 1,
        max_delay_ms: 100,
    }];
    assert_eq!(
        timer::retry_backoff_fold(&steady, 1_000_000),
        Ok(timer::RetryBackoffOut {
            action: "retry",
            delay_ms: 5
        })
    );

    // Token refill multiplies in u128 before dividing and only then saturates.
    let refill = timer::token_bucket_step(
        0,
        10_000_000_000_000_000_000,
        2,
        u64::MAX,
        20_000_000_000_000_000,
    );
    assert!(refill.allowed);
    assert_eq!(refill.next_tokens, 0);
    let refill_sat = timer::token_bucket_step(0, u64::MAX, u64::MAX, u64::MAX, u64::MAX);
    assert!(refill_sat.allowed);
    assert_eq!(refill_sat.next_tokens, 0);

    // Ring cursor wraps without adding one to usize::MAX.
    assert_eq!(ring_dedup::ring_slot_next(usize::MAX, 3), 1);
    assert_eq!(ring_dedup::ring_slot_next(usize::MAX, usize::MAX), 1);

    // Geometry saturates coordinates instead of truncating u32/u64 into i32.
    assert_eq!(
        geometry::clamp_rect_inside(
            geometry::RectI32 {
                x: 1_000_000,
                y: 0,
                w: 10,
                h: 10
            },
            geometry::RectI32 {
                x: 0,
                y: 0,
                w: u32::MAX,
                h: u32::MAX
            }
        ),
        geometry::RectI32 {
            x: 1_000_000,
            y: 0,
            w: 10,
            h: 10
        }
    );
    assert_eq!(
        geometry::norm_to_rect_px(
            10_000,
            10_000,
            geometry::RectI32 {
                x: -10,
                y: -10,
                w: u32::MAX,
                h: u32::MAX
            }
        ),
        (i32::MAX, i32::MAX)
    );
    let cell = geometry::grid_pack_cells(5, 3, u32::MAX, u32::MAX, 0, 0);
    assert_eq!(
        (cell.col, cell.row, cell.rect.x, cell.rect.y),
        (2, 1, i32::MAX, i32::MAX)
    );

    // URL host rejects invalid bare/bracketed ports instead of returning a partial host.
    assert_eq!(
        parse_gate::extract_url_host("http://example.com:abc/path"),
        None
    );
    assert_eq!(
        parse_gate::extract_url_host("http://example.com:0/path"),
        None
    );
    assert_eq!(
        parse_gate::extract_url_host("http://example.com:70000/path"),
        None
    );
    assert_eq!(parse_gate::extract_url_host("example.com:"), None);
    assert_eq!(parse_gate::extract_url_host("http://[::1]:70000/"), None);
    assert_eq!(
        parse_gate::extract_url_host("http://[::1]:65535/"),
        Some("::1".into())
    );

    // Pixel-only budget must not clamp to 1 when max_dimension == 0.
    assert_eq!(budget::fit_pixel_budget(100, 50, 1_250, 0), (50, 25));
    assert_eq!(budget::fit_pixel_budget(100, 50, 500, 20), (20, 10));

    // heartbeat_timeout_gate clamps max_misses == 0 to 1 so healthy heartbeats never time out.
    assert_eq!(
        timer::heartbeat_timeout_gate(1_000, 900, 500, 0, 0),
        (false, 0)
    );
    assert_eq!(
        timer::heartbeat_timeout_gate(2_000, 900, 500, 0, 0),
        (true, 1)
    );
}

#[test]
fn operator_second_pass_boundary_regressions_are_strict_and_budget_safe() {
    // The 1px floor must never let output pixels exceed max_pixels.
    assert_eq!(budget::fit_pixel_budget(1, 4, 1, 0), (1, 1));
    assert_eq!(budget::fit_pixel_budget(1, 100, 10, 0), (1, 10));
    assert_eq!(budget::fit_pixel_budget(100, 1, 10, 0), (10, 1));
    assert_eq!(budget::fit_pixel_budget(1, 5, 2, 0), (1, 2));
    assert_eq!(budget::fit_pixel_budget(100, 50, 500, 20), (20, 10));

    // Image extension normalization strips exactly one leading dot.
    assert_eq!(parse_gate::image_mime_for_ext(".PNG"), Some("image/png"));
    assert_eq!(parse_gate::image_mime_for_ext(" jpg "), Some("image/jpeg"));
    assert_eq!(parse_gate::image_mime_for_ext("..png"), None);
    assert_eq!(parse_gate::image_mime_for_ext("...jpg"), None);

    // Decimal parser rejects signs and only accepts ASCII digits after trim.
    assert_eq!(
        parse_gate::parse_bounded_u64("+42", 0, 100),
        Err("PARSE_INT_INVALID")
    );
    assert_eq!(parse_gate::parse_bounded_u64("0042", 0, 100), Ok(42));

    // SemVer suffix markers must be non-empty and build must not contain a second '+'.
    assert_eq!(
        parse_gate::parse_semver_core("1.2.3+"),
        Err("PARSE_SEMVER_INVALID")
    );
    assert_eq!(
        parse_gate::parse_semver_core("1.2.3-"),
        Err("PARSE_SEMVER_INVALID")
    );
    assert_eq!(
        parse_gate::parse_semver_core("1.2.3+a+b"),
        Err("PARSE_SEMVER_INVALID")
    );
    assert_eq!(
        parse_gate::parse_semver_core("v1.2.3-rc1+build.9"),
        Ok((1, 2, 3))
    );

    // URL host extraction rejects residual brackets instead of returning a malformed host.
    assert_eq!(parse_gate::extract_url_host("http://foo[bar]/"), None);
    assert_eq!(parse_gate::extract_url_host("http://[[::1]"), None);
    assert_eq!(
        parse_gate::extract_url_host("http://[::1]:8080/"),
        Some("::1".into())
    );
}

#[test]
fn operator_third_pass_overflow_and_tie_break_regressions() {
    // Quota addition overflow must fail closed instead of saturating into an allowed value.
    let quota = timer::fixed_window_quota_step(10, 0, 1_000, u64::MAX - 5, u64::MAX, 10);
    assert!(!quota.allowed);
    assert_eq!(quota.next_count, u64::MAX - 5);
    assert_eq!(quota.remaining, 5);

    // Top-K numeric ties treat -0.0 and 0.0 as equal and prefer the smaller index.
    let scores = [-0.0, 0.0, -1.0];
    assert_eq!(fold::topk_indices_by(&scores, 2, |x| *x), vec![0, 1]);

    // Pixel budget compares exact u64 pixel counts even beyond f64 integer precision.
    let side = u32::MAX;
    let pixels = u64::from(side) * u64::from(side);
    let (w, h) = budget::fit_pixel_budget(side, side, pixels - 1, 0);
    assert!(u64::from(w) * u64::from(h) <= pixels - 1);
    assert_eq!(budget::fit_pixel_budget(side, side, 1, 0), (1, 1));

    // ema_u64 saturates its u128 numerator without overflowing before the final clamp.
    assert_eq!(arith::ema_u64(Some(u64::MAX), 100, u64::MAX, 1), u64::MAX);

    // split_host_port rejects nested or malformed brackets.
    assert_eq!(parse_gate::split_host_port("[[::1]]"), None);
    assert_eq!(
        parse_gate::split_host_port("[::1]:443"),
        Some(("[::1]", Some(443)))
    );
}

#[test]
fn operator_fourth_pass_circuit_and_url_scheme_boundaries() {
    // Malformed Open state without opened_at_ms must fail closed instead of directly allowing.
    let cfg = timer::CircuitBreakerConfig {
        failure_threshold: 1,
        success_threshold: 1,
        open_timeout_ms: 100,
    };
    let malformed_open = timer::CircuitBreakerState {
        phase: timer::CircuitState::Open,
        failure_streak: 1,
        success_streak: 0,
        opened_at_ms: None,
    };
    let out = timer::circuit_breaker_step(
        malformed_open,
        cfg,
        timer::CircuitBreakerEvent::Tick,
        1_000_000,
    );
    assert!(!out.allowed);
    assert_eq!(out.state.phase, timer::CircuitState::Open);

    // URL host extraction only recognizes a valid leading scheme; query URLs stay in the authority.
    assert_eq!(
        parse_gate::extract_url_host("example.com/redirect?next=http://evil.example/"),
        Some("example.com".into())
    );
    assert_eq!(
        parse_gate::extract_url_host("user@example.com?next=://x"),
        Some("example.com".into())
    );
    assert_eq!(parse_gate::extract_url_host("://example.com"), None);
    assert_eq!(
        parse_gate::extract_url_host("HTTPS://Example.COM:443/path"),
        Some("example.com".into())
    );
}

#[test]
fn parse_gate_render_template_single_pass_boundaries() {
    assert_eq!(
        parse_gate::render_template(
            "hello {name}: {body}",
            &[("name", "world"), ("body", "{name} literal")]
        ),
        Ok("hello world: {name} literal".to_string())
    );
    assert_eq!(
        parse_gate::render_template("literal {unknown} and {open", &[("name", "x")]),
        Ok("literal {unknown} and {open".to_string())
    );
    assert_eq!(
        parse_gate::render_template("{a} {a}", &[("a", "1")]),
        Ok("1 1".to_string())
    );
    assert_eq!(
        parse_gate::render_template("{a}", &[("a", "1"), ("a", "2")]),
        Err("PARSE_TEMPLATE_DUPLICATE_KEY")
    );
}

#[test]
fn operator_fifth_pass_range_containment_and_semver_leading_zeroes() {
    // Chunks crossing the expected start boundary must not count as exact coverage.
    assert_eq!(
        range::assemble_contiguous(&[range::RangeU32::new(0, 5)], range::RangeU32::new(2, 5)),
        Err("RANGE_GAP")
    );
    assert_eq!(
        range::assemble_contiguous(
            &[
                range::RangeU32::new(0, 3),
                range::RangeU32::new(2, 4),
                range::RangeU32::new(4, 5)
            ],
            range::RangeU32::new(2, 5)
        ),
        Ok(range::RangeU32::new(2, 5))
    );

    // Strict SemVer core rejects leading zeroes in numeric components.
    assert_eq!(
        parse_gate::parse_semver_core("01.2.3"),
        Err("PARSE_SEMVER_INVALID")
    );
    assert_eq!(
        parse_gate::parse_semver_core("1.02.3"),
        Err("PARSE_SEMVER_INVALID")
    );
    assert_eq!(
        parse_gate::parse_semver_core("1.2.03"),
        Err("PARSE_SEMVER_INVALID")
    );
    assert_eq!(parse_gate::parse_semver_core("0.0.0"), Ok((0, 0, 0)));
}

#[test]
fn lut_fail_closed_key_queries_and_upgraded_table_engine_queries() {
    use pipeline_runtime::lut;

    let pairs = [("openai", "openai_chat"), ("responses", "responses")];
    assert_eq!(lut::contains_key(&pairs, &"openai"), Ok(true));
    assert_eq!(lut::contains_key(&pairs, &"missing"), Ok(false));
    assert_eq!(
        lut::lookup_value(&pairs, &"openai"),
        Ok(Some("openai_chat"))
    );
    assert_eq!(lut::lookup_value(&pairs, &"missing"), Ok(None));
    assert_eq!(lut::lookup_key(&pairs, &"openai_chat"), Ok(Some(&"openai")));
    assert_eq!(lut::lookup_key(&pairs, &"unknown"), Ok(None));

    let dup_keys = [("openai", "a"), ("openai", "b")];
    assert_eq!(
        lut::contains_key(&dup_keys, &"openai"),
        Err("TABLE_RULE_AMBIGUOUS")
    );
    assert_eq!(
        lut::lookup_value(&dup_keys, &"openai"),
        Err("TABLE_RULE_AMBIGUOUS")
    );

    let dup_targets = [("a", "same"), ("b", "same")];
    assert_eq!(
        lut::lookup_key(&dup_targets, &"same"),
        Err("TABLE_RULE_AMBIGUOUS")
    );

    let flags = [("on", true), ("off", false)];
    assert_eq!(lut::enabled_key(&flags, &"on"), Ok(true));
    assert_eq!(lut::enabled_key(&flags, &"off"), Ok(false));
    assert_eq!(lut::enabled_key(&flags, &"missing"), Ok(false));

    let conflicting_flags = [("x", true), ("x", false)];
    assert_eq!(
        lut::enabled_key(&conflicting_flags, &"x"),
        Err("TABLE_RULE_AMBIGUOUS")
    );

    // Smoke test upgraded appsdk-table-engine rev c1a255e95 query helpers.
    assert!(table_engine::contains_key(&flags, "on"));
    assert!(table_engine::contains_key_opt(&flags, Some("off")));
    assert!(!table_engine::contains_key_opt(&flags, None));
    assert!(table_engine::enabled_key(&flags, "on"));
    assert!(!table_engine::enabled_key(&flags, "off"));
    assert_eq!(
        table_engine::lookup_value(&pairs, "openai"),
        Some("openai_chat")
    );
    assert_eq!(
        table_engine::lookup_value_or(&pairs, "missing", "fallback"),
        "fallback"
    );
    assert_eq!(
        table_engine::lookup_key(&pairs, "openai_chat"),
        Some("openai")
    );
}
