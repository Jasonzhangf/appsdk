// @chip:circuit-pure
//! Sealed linear state containers, validated domain identifiers, and linear
//! capability tokens for table-driven L0 circuits.

use std::marker::PhantomData;

use super::operators::{cmp, flag_lut, fsm, logic, mux, parse_gate};

/// Static metadata binding a state enum to its canonical initial state.
pub trait ObjectStateSpec: Copy + PartialEq + Eq + 'static {
    const INITIAL: Self;
}

/// Linear, opaque state container for one managed domain object.
/// Intentionally omits `Clone`, `Copy`, `Deserialize`, and `Default` so callers
/// can only advance state through table-driven FSM reductions.
#[derive(Debug)]
pub struct SealedState<S: ObjectStateSpec> {
    state: S,
}

impl<S: ObjectStateSpec> SealedState<S> {
    #[inline(always)]
    pub const fn init() -> Self {
        Self { state: S::INITIAL }
    }

    #[inline(always)]
    pub fn state(&self) -> S {
        self.state
    }

    #[inline(always)]
    pub fn advance<E: Copy + PartialEq, A: Copy>(
        self,
        rows: &[fsm::TransitionRow<S, E, A>],
        event: E,
    ) -> Result<(Self, A), &'static str> {
        fsm::transition_reduce(rows, self.state, event)
            .map(|out| (Self { state: out.to }, out.action))
    }
}

/// Cold policy supplying a static FSM transition table for one managed object.
pub trait FsmTransitionPolicy<S: ObjectStateSpec, E: Copy + PartialEq + 'static, A: Copy + 'static>
{
    fn transitions(&self) -> &'static [fsm::TransitionRow<S, E, A>];
}

/// Advance one [`SealedState`] through a cold policy's static `TransitionRow` slice.
#[inline(always)]
pub fn sealed_fsm_transition<C, S, E, A>(
    cold: &C,
    state: SealedState<S>,
    event: E,
) -> Result<(SealedState<S>, A), String>
where
    C: FsmTransitionPolicy<S, E, A>,
    S: ObjectStateSpec,
    E: Copy + PartialEq + 'static,
    A: Copy + 'static,
{
    state
        .advance(cold.transitions(), event)
        .map_err(str::to_owned)
}

/// Cold policy supplying a static boolean PLA truth table.
pub trait FlagPlaPolicy<const N: usize> {
    type Decision: Copy + 'static;

    fn pla_rows(&self) -> &'static [flag_lut::FlagRow<Self::Decision, N>];
}

/// Evaluate a fixed-width boolean fact vector against a cold policy's `FlagRow` table.
#[inline(always)]
pub fn decide_flag_pla<C, P, const N: usize>(
    cold: &C,
    input: flag_lut::Tagged<[bool; N], P>,
) -> Result<flag_lut::Tagged<C::Decision, P>, String>
where
    C: FlagPlaPolicy<N>,
{
    let policy = flag_lut::FlagRowPolicy {
        rules: cold.pla_rows(),
    };
    flag_lut::decide_flag_row(&policy, input)
}

const FORBIDDEN_ID_TOKENS: &[&str] = &["..", "/", "\\", "\0"];

fn validate_identifier(raw: &str, err: &'static str) -> Result<String, &'static str> {
    let invalid = logic::or4(
        raw.is_empty(),
        raw.contains(char::is_whitespace),
        parse_gate::contains_any(raw, FORBIDDEN_ID_TOKENS),
        cmp::eq(raw, "."),
    );
    mux::require(logic::not(invalid), err)?;
    Ok(raw.to_owned())
}

/// Tag specifying the error code for a validated [`SealedId`].
pub trait IdTag {
    const ERR_CODE: &'static str;
}

/// Generic validated identifier (private fields, intentionally no `Deserialize` or `Default`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SealedId<Tag> {
    inner: String,
    _tag: PhantomData<Tag>,
}

impl<Tag: IdTag> SealedId<Tag> {
    pub fn parse(raw: &str) -> Result<Self, &'static str> {
        validate_identifier(raw, Tag::ERR_CODE).map(|inner| Self {
            inner,
            _tag: PhantomData,
        })
    }

    #[inline(always)]
    pub fn as_str(&self) -> &str {
        &self.inner
    }
}

/// Linear capability token authorizing exactly one tagged action.
/// Intentionally omits `Clone`, `Copy`, `Deserialize`, and `Default`.
#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub struct CapabilityToken<Tag, Payload> {
    payload: Payload,
    _tag: PhantomData<Tag>,
}

impl<Tag, Payload> CapabilityToken<Tag, Payload> {
    #[inline(always)]
    pub fn mint_when(
        allowed: bool,
        payload: Payload,
        err: &'static str,
    ) -> Result<Self, &'static str> {
        mux::require(allowed, err).map(|()| Self {
            payload,
            _tag: PhantomData,
        })
    }

    #[inline(always)]
    pub fn payload(&self) -> &Payload {
        &self.payload
    }

    #[inline(always)]
    pub fn consume(self) -> Payload {
        self.payload
    }
}
