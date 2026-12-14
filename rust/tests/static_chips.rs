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
