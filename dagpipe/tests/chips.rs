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
}
