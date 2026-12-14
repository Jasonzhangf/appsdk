use super::{layout, CompileError, CompiledChain, Layout};
use std::sync::{Arc, OnceLock};
use table_engine::Step;

/// Declared effect for inspection. Native functions own the actual I/O.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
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
    let layout = Arc::new(compile(id, input, output, &chips)?);
    Ok(CompiledChain {
        steps: layout.order.map(|i| chips[i].step),
        layout,
    })
}

fn compile<C, S, O, const N: usize>(
    id: &str,
    input: &str,
    output: &str,
    chips: &[Chip<'_, C, S, O>; N],
) -> Result<Layout<N>, CompileError> {
    let mut plan = layout(
        id,
        input,
        output,
        chips.each_ref().map(|c| (c.name, c.input, c.output)),
    )?;
    plan.effects = chips.iter().map(|c| (c.name.into(), c.effect)).collect();
    Ok(plan)
}

/// One slot per fixed wiring declaration. Only topology is shared. Typed
/// functions are supplied by the caller so request borrows never escape.
#[derive(Default)]
pub struct FixedChips<const N: usize>(OnceLock<Result<Arc<Layout<N>>, CompileError>>);
impl<const N: usize> FixedChips<N> {
    pub const fn new() -> Self {
        Self(OnceLock::new())
    }
    pub fn bind_chips<C, S, O>(
        &self,
        id: &str,
        input: &str,
        output: &str,
        chips: [Chip<'_, C, S, O>; N],
    ) -> Result<CompiledChain<C, S, O, N>, CompileError> {
        let layout = self
            .0
            .get_or_init(|| compile(id, input, output, &chips).map(Arc::new))
            .clone()?;
        let graph = &layout.graph;
        if graph.id != id
            || graph.inputs[0].id != input
            || graph.outputs[0] != output
            || graph.nodes.iter().zip(&chips).any(|(n, c)| {
                n.id != c.name
                    || n.inputs[0] != c.input
                    || n.output.id != c.output
                    || layout.effects.get(c.name) != Some(&c.effect)
            })
        {
            return Err(CompileError::new("FIXED_CHIP_LAYOUT_MISMATCH".into()));
        }
        Ok(CompiledChain {
            steps: layout.order.map(|i| chips[i].step),
            layout,
        })
    }
}

/// Fixed, typed gates. Use Rust's short-circuit &&, || and ! for boolean
/// composition. Only the selected function consumes the input.
pub mod gate {
    pub fn require(enabled: bool, error: &'static str) -> Result<(), &'static str> {
        enabled.then_some(()).ok_or(error)
    }

    pub fn select<I, O>(
        enabled: bool,
        input: I,
        yes: impl FnOnce(I) -> O,
        no: impl FnOnce(I) -> O,
    ) -> O {
        if enabled {
            yes(input)
        } else {
            no(input)
        }
    }

    pub fn compose<I, M, O, E>(
        first: impl Fn(I) -> Result<M, E>,
        second: impl Fn(M) -> Result<O, E>,
    ) -> impl Fn(I) -> Result<O, E> {
        move |input| first(input).and_then(&second)
    }
}
