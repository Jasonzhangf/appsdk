use super::{layout, CompileError, CompiledChain, Layout};
use std::sync::{Arc, OnceLock};
use table_engine::Step;

/// Native, move-only ports. A failed step returns before the next input is produced.
pub type TypedChip<C, I, O> = fn(&C, I) -> Result<O, String>;

/// External contract of a compiled circuit. Its internal wire types stay private.
pub trait CompositeChip<C, I, O> {
    fn run(&self, context: &C, input: I) -> Result<O, String>;
    fn inspect(&self) -> super::Inspection;
}

struct Circuit<C, I, S, O, const N: usize> {
    chain: StaticChain<C, S, O, N>,
    start: fn(I) -> S,
}

/// Expansion target for the host compiler.
pub const fn typed_circuit<C, I, S, O, const N: usize>(
    chain: StaticChain<C, S, O, N>,
    start: fn(I) -> S,
) -> impl CompositeChip<C, I, O> {
    Circuit { chain, start }
}
impl<C, I, S, O, const N: usize> CompositeChip<C, I, O> for Circuit<C, I, S, O, N> {
    fn run(&self, context: &C, input: I) -> Result<O, String> {
        self.chain.run(context, (self.start)(input))
    }
    fn inspect(&self) -> super::Inspection {
        self.chain.inspect()
    }
}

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

/// A host-ordered linear circuit. Const construction checks adjacency so a
/// caller cannot pass disconnected steps even without the host compiler.
pub struct StaticChain<C, S, O, const N: usize> {
    id: &'static str,
    ports: [(&'static str, &'static str, &'static str, Effect); N],
    steps: [Step<C, S, O>; N],
}
impl<C, S, O, const N: usize> StaticChain<C, S, O, N> {
    pub const fn bind_chips(
        id: &'static str,
        input: &'static str,
        output: &'static str,
        chips: [Chip<'static, C, S, O>; N],
    ) -> Self {
        const fn same(a: &str, b: &str) -> bool {
            if a.len() != b.len() {
                return false;
            }
            let mut i = 0;
            while i < a.len() {
                if a.as_bytes()[i] != b.as_bytes()[i] {
                    return false;
                }
                i += 1;
            }
            true
        }
        assert!(N > 0 && !id.is_empty() && !input.is_empty());
        let mut ports = [("", "", "", Effect::Pure); N];
        let mut steps = [chips[0].step; N];
        let mut next = input;
        let mut i = 0;
        while i < N {
            let c = &chips[i];
            assert!(
                same(next, c.input)
                    && !c.name.is_empty()
                    && !c.output.is_empty()
                    && !same(input, c.output)
            );
            let mut j = 0;
            while j < i {
                assert!(!same(c.name, chips[j].name) && !same(c.output, chips[j].output));
                j += 1;
            }
            ports[i] = (c.name, c.input, c.output, c.effect);
            steps[i] = c.step;
            next = c.output;
            i += 1;
        }
        assert!(same(next, output));
        Self { id, ports, steps }
    }
    pub fn run(&self, context: &C, input: S) -> Result<O, String> {
        let steps = &self.steps;
        table_engine::execute(steps, context, input)
    }
    pub fn inspect(&self) -> super::Inspection {
        let rows = self.ports.map(|(n, i, o, _)| (n, i, o));
        super::Inspection {
            graph: super::chain_graph(self.id, rows[0].1, rows[N - 1].2, &rows),
            execution: self
                .ports
                .iter()
                .map(|&(chip, _, _, effect)| super::ExecutionStep {
                    chip: chip.into(),
                    effect: Some(effect),
                })
                .collect(),
        }
    }
}
