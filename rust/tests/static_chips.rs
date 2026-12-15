//! Public consumer. Source order is deliberately opposite to data flow.
use appsdk_chip_compiler::compile_chips;
use pipeline_runtime::ontology::{Chip, Effect, StaticChain};
use std::ops::ControlFlow::{Break, Continue};

#[compile_chips]
fn circuit<'a>() -> StaticChain<(), &'a str, usize, 2> {
    StaticChain::bind_chips(
        "measure",
        "text",
        "count",
        [
            Chip::new("length", "trimmed", "count", Effect::Pure, |_, s: &str| {
                Ok(Break(s.len()))
            }),
            Chip::new("trim", "text", "trimmed", Effect::Pure, |_, s| {
                if s.is_empty() {
                    return Err("empty".into());
                }
                Ok(Continue(s.trim()))
            }),
        ],
    )
}

#[test]
fn static_binding_preserves_borrows_order_and_early_errors() {
    let text = String::from("  abc ");
    let chain = circuit();
    assert_eq!(chain.run(&(), &text), Ok(3));
    assert_eq!(chain.run(&(), ""), Err("empty".into()));
    let view = chain.inspect();
    assert_eq!(view.execution[0].chip, "trim");
    assert_eq!(view.execution[1].chip, "length");
    assert_eq!(
        pipeline_runtime::graph_topology(&view.graph).unwrap().order,
        ["trim", "length"]
    );
}

use pipeline_runtime::ontology::CompositeChip;

fn trim(_: &(), input: String) -> Result<String, String> {
    if input.is_empty() {
        return Err("empty".into());
    }
    Ok(input.trim().to_owned())
}
fn length(_: &(), input: String) -> Result<usize, String> {
    assert!(!input.is_empty());
    Ok(input.len())
}

#[compile_chips(typed)]
fn measure() -> impl CompositeChip<(), String, usize> {
    StaticChain::bind_chips(
        "measure",
        "raw",
        "size",
        [
            Chip::new("length", "clean", "size", Effect::Pure, length),
            Chip::new("trim", "raw", "clean", Effect::Pure, trim),
        ],
    )
}

#[compile_chips(typed)]
fn message() -> impl CompositeChip<(), String, String> {
    StaticChain::bind_chips(
        "message",
        "raw",
        "result",
        [
            Chip::new("measure", "raw", "size", Effect::Pure, |ctx, s| {
                measure().run(ctx, s)
            }),
            Chip::new(
                "render",
                "size",
                "formatted",
                Effect::Pure,
                |_, n: usize| Ok(n.to_string()),
            ),
            Chip::new(
                "label",
                "formatted",
                "result",
                Effect::Pure,
                |_, s: String| Ok(format!("len={s}")),
            ),
        ],
    )
}

#[test]
fn opaque_composites_reuse_typed_ports_and_stop_on_error() {
    let plan = message();
    assert_eq!(plan.run(&(), " abc ".into()), Ok("len=3".into()));
    assert_eq!(plan.run(&(), String::new()), Err("empty".into()));
    assert_eq!(plan.inspect().execution.len(), 3);
    assert_eq!(measure().inspect().execution[0].chip, "trim");
}

#[test]
fn user_step_names_do_not_collide_with_generated_arguments() {
    fn input(_: &(), n: u8) -> Result<u8, String> {
        Ok(n)
    }
    #[compile_chips(typed)]
    fn single() -> impl CompositeChip<(), u8, u8> {
        StaticChain::bind_chips(
            "single",
            "n",
            "result",
            [Chip::new("input", "n", "result", Effect::Pure, input)],
        )
    }
    assert_eq!(single().run(&(), 7), Ok(7));
}
