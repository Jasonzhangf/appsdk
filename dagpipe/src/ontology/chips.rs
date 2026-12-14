use super::{bind_chain, CompileError, CompiledChain};
use table_engine::Step;

/// Declared effect for inspection. Native functions own the actual I/O.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Effect {
    Pure,
    Read,
    Write,
    External,
}

/// A fixed function consumes S and either forwards S, finishes with O, or
/// returns a String error. The port names describe the wiring, not the order.
pub struct Chip<'a, C, S, O> {
    name: &'a str,
    input: &'a str,
    output: &'a str,
    effect: Effect,
    step: Step<C, S, O>,
}

impl<'a, C, S, O> Chip<'a, C, S, O> {
    pub const fn new(
        name: &'a str,
        input: &'a str,
        output: &'a str,
        effect: Effect,
        step: Step<C, S, O>,
    ) -> Self {
        Self {
            name,
            input,
            output,
            effect,
            step,
        }
    }
}

pub fn bind_chips<C, S, O, const N: usize>(
    id: &str,
    input: &str,
    output: &str,
    chips: [Chip<'_, C, S, O>; N],
) -> Result<CompiledChain<C, S, O, N>, CompileError> {
    let rows = chips
        .each_ref()
        .map(|c| (c.name, c.input, c.output, c.step));
    let mut chain = bind_chain(id, input, output, rows)?;
    chain.effects = chips
        .into_iter()
        .map(|c| (c.name.into(), c.effect))
        .collect();
    Ok(chain)
}

/// Fixed, typed gates. Use Rust's short-circuit &&, || and ! for boolean
/// composition. Only the selected function consumes the input.
pub mod gate {
    pub fn require(enabled: bool, error: &'static str) -> Result<(), &'static str> {
        enabled.then_some(()).ok_or(error)
    }

    pub fn select<I, O>(enabled: bool, input: I, yes: fn(I) -> O, no: fn(I) -> O) -> O {
        (if enabled { yes } else { no })(input)
    }

    pub fn compose<I, M, O, E>(
        first: fn(I) -> Result<M, E>,
        second: fn(M) -> Result<O, E>,
    ) -> impl Fn(I) -> Result<O, E> {
        move |input| first(input).and_then(second)
    }
}
