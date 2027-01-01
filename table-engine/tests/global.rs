use appsdk_table_engine::*;

#[test]
fn ambiguous_operation_never_runs_a_guard_or_plan() {
    const RULE: TableFsmOpRule<(), u8, (), ()> = TableFsmOpRule {
        op: 1,
        guard: |_, _| panic!("guard ran"),
        plan: |_, _| panic!("plan ran"),
    };
    let spec = TableFsmSpec {
        is_terminal: |_| false,
        terminal_reason: "done",
        rules: &[RULE, RULE],
        apply: |_, _| (),
    };
    assert_eq!(
        spec.evaluate((), 1, &()),
        Err("TABLE_RULE_AMBIGUOUS".into())
    );
    assert!(spec.enabled_operations((), &()).iter().all(|r| !r.enabled));
}

#[test]
fn explicit_cardinality_and_guards() {
    let query = |mode: &str| {
        format!(
            r#"{{"mode":"{mode}","facts":{{"role":"user","approved":false}},"rules":[{{"when":{{"role":"user"}},"require":{{"approved":true}},"plan":"write"}},{{"when":{{}},"plan":"read"}}]}}"#
        )
    };
    assert_eq!(
        decide_json(&query("unique")).unwrap_err(),
        "TABLE_RULE_AMBIGUOUS"
    );
    assert_eq!(
        decide_json(&query("ordered")).unwrap_err(),
        "TABLE_GUARD_DENIED"
    );
    assert_eq!(
        decide_json(&query("all")).unwrap_err(),
        "TABLE_GUARD_DENIED"
    );
    assert_eq!(
        decide_json(&query("all").replace("false", "true")).unwrap(),
        r#"["write","read"]"#
    );
}

#[test]
fn operation_cycles_across_calls_and_finite_execution() {
    let rules = [
        TransitionRule {
            from: false,
            op: (),
            to: true,
            guard: |_: &()| Ok(()),
        },
        TransitionRule {
            from: true,
            op: (),
            to: false,
            guard: |_| Ok(()),
        },
    ];
    let next = transition(&rules, false, (), &()).unwrap().unwrap();
    assert_eq!(transition(&rules, next, (), &()), Ok(Some(false)));
    use std::ops::ControlFlow::*;
    let steps: &[Step<(), u8, u8>] = &[
        |_, s| Ok(Continue(s + 1)),
        |_, s| Ok(Break(s)),
        |_, _| panic!(),
    ];
    assert_eq!(execute(steps, &(), 0), Ok(1));
    assert_eq!(
        execute(&steps[..1], &(), 0).unwrap_err(),
        "TABLE_NO_TERMINAL_RESULT"
    );
}

#[test]
fn malformed_facts_and_absence_cannot_authorize() {
    assert_eq!(
        decide_json(r#"{"facts":{"a":1,"a":2},"rules":[]}"#),
        Err("TABLE_INVALID_REQUEST")
    );
    assert_eq!(
        decide_json(r#"{"facts":{},"rules":[{"when":{"a":null},"plan":"write"}]}"#),
        Err("TABLE_NO_MATCH")
    );
    assert_eq!(
        authorize(&[false, true], |_| true, |r| *r, "deny", |_| panic!()),
        Err("TABLE_RULE_AMBIGUOUS")
    );
    assert_eq!(
        authorize(&[false], |_| true, |r| *r, "deny", |_| panic!()),
        Err("deny")
    );
}
