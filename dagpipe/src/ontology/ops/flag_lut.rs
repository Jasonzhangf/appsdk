// @chip:circuit-pure
//! Fixed-width boolean fact vector PLA lookup backed by `table_engine::find_rule`.

/// A chip value with an opaque pass-through payload, keeping domain payloads out of L0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tagged<V, P> {
    pub value: V,
    pub payload: P,
}

/// One decision row: each fact slot is `Some(expected)` or `None` (wildcard).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlagRow<O, const N: usize> {
    pub when: [Option<bool>; N],
    pub out: O,
}

/// Row-literal shorthands: fact must be true / must be false / any value.
pub const IS: Option<bool> = Some(true);
pub const NOT: Option<bool> = Some(false);
pub const ANY: Option<bool> = None;

/// Cold-slot view consumed by [`decide_flag_row`].
pub trait FlagRowTable<const N: usize> {
    type Out: Copy;
    fn flag_rows(&self) -> &[FlagRow<Self::Out, N>];
}

/// Typed cold policy owning exactly one flag decision table.
#[derive(Debug, Clone, Copy)]
pub struct FlagRowPolicy<'a, O, const N: usize> {
    pub rules: &'a [FlagRow<O, N>],
}

impl<O: Copy, const N: usize> FlagRowTable<N> for FlagRowPolicy<'_, O, N> {
    type Out = O;
    fn flag_rows(&self) -> &[FlagRow<O, N>] {
        self.rules
    }
}

impl<O: Copy, const N: usize> FlagRowPolicy<'_, O, N> {
    /// Single-step evaluation: boolean fact vector -> unique row output.
    #[inline(always)]
    pub fn decide(&self, facts: [bool; N]) -> Result<O, String> {
        decide_flag_row(
            self,
            Tagged {
                value: facts,
                payload: (),
            },
        )
        .map(|t| t.value)
    }
}

/// L0 `decide_flag_row`: boolean facts -> unique matching row output (`table_engine::find_rule`).
#[inline(always)]
pub fn decide_flag_row<C, P, const N: usize>(
    cold: &C,
    facts: Tagged<[bool; N], P>,
) -> Result<Tagged<C::Out, P>, String>
where
    C: FlagRowTable<N>,
{
    let rows = cold.flag_rows();
    let row = table_engine::find_rule(rows, |row| {
        row.when
            .iter()
            .zip(facts.value.iter())
            .all(|(expected, fact)| expected.is_none_or(|v| v == *fact))
    })
    .map_err(str::to_string)?
    .ok_or_else(|| "FLAG_ROW_NO_MATCH".to_string())?;
    Ok(Tagged {
        value: row.out,
        payload: facts.payload,
    })
}
