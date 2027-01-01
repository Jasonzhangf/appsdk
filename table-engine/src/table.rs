/// Looks up a single rule without depending on row order. Ambiguous
/// declarations are rejected before a behavior operator can run.
pub fn find_rule<Row>(
    rows: &[Row],
    mut matches: impl FnMut(&Row) -> bool,
) -> Result<Option<&Row>, &'static str> {
    let mut matching = rows.iter().filter(|row| matches(row));
    let rule = matching.next();
    if matching.next().is_some() {
        return Err("TABLE_RULE_AMBIGUOUS");
    }
    Ok(rule)
}

/// Resolve identity before checking effect or evidence. Denials never hide conflicts.
pub fn authorize<'a, Row>(
    rows: &'a [Row],
    matches: impl Fn(&Row) -> bool,
    allow: impl Fn(&Row) -> bool,
    denied: &'static str,
    guard: impl Fn(&Row) -> Result<(), &'static str>,
) -> Result<&'a Row, &'static str> {
    let row = find_rule(rows, matches)?
        .filter(|r| allow(r))
        .ok_or(denied)?;
    guard(row)?;
    Ok(row)
}

#[derive(Clone, Copy)]
pub struct TransitionRule<State, Operation, Facts> {
    pub from: State,
    pub op: Operation,
    pub to: State,
    pub guard: fn(&Facts) -> Result<(), &'static str>,
}

pub fn transition<State: Copy + Eq, Operation: Eq, Facts>(
    rows: &[TransitionRule<State, Operation, Facts>],
    state: State,
    operation: Operation,
    facts: &Facts,
) -> Result<Option<State>, &'static str> {
    let rule = find_rule(rows, |row| row.from == state && row.op == operation)?;
    rule.map(|row| {
        (row.guard)(facts)?;
        Ok(row.to)
    })
    .transpose()
}

use std::ops::ControlFlow;

pub type Step<Context, State, Output> =
    fn(&Context, State) -> Result<ControlFlow<Output, State>, String>;

/// Executes the declared steps in order. A terminal result ends the path,
/// while a step failure drops the current state and any resources it owns.
pub fn execute<Context, State, Output>(
    steps: &[Step<Context, State, Output>],
    context: &Context,
    mut state: State,
) -> Result<Output, String> {
    for step in steps {
        state = match step(context, state)? {
            ControlFlow::Continue(state) => state,
            ControlFlow::Break(output) => return Ok(output),
        };
    }
    Err("TABLE_NO_TERMINAL_RESULT".into())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_requires_a_unique_edge_and_a_passing_guard() {
        fn check_version(current: &u64) -> Result<(), &'static str> {
            if *current == 2 {
                Ok(())
            } else {
                Err("stale revision")
            }
        }
        let row = TransitionRule {
            from: "open",
            op: "close",
            to: "closed",
            guard: check_version,
        };
        assert_eq!(transition(&[row], "open", "close", &2), Ok(Some("closed")));
        assert_eq!(
            transition(&[row], "open", "close", &1),
            Err("stale revision")
        );
        assert_eq!(transition(&[row], "closed", "close", &2), Ok(None));
        assert_eq!(
            transition(&[row, row], "open", "close", &2),
            Err("TABLE_RULE_AMBIGUOUS")
        );
    }
}
