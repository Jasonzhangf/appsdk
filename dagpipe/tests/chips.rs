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
