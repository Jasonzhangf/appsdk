use appsdk_table_engine::{
    decide_one as decide, matching, ordered, select, select_id, DecisionError, TableFsmOpRule,
    TableFsmSpec,
};

#[test]
fn unique_priority_and_multiple_rows_have_distinct_contracts() {
    let rows = [(1, "first"), (2, "second"), (1, "third")];
    assert_eq!(select(&rows, |r| r.0 == 2), Some(&rows[1]));
    assert_eq!(select(&rows, |r| r.0 == 3), None);
    assert_eq!(select(&rows, |r| r.0 == 1), None);
    assert_eq!(ordered(&rows, |r| r.0 == 1), Some(&rows[0]));
    assert_eq!(matching(&rows, |r| r.0 == 1).count(), 2);
    for (key, error) in [(1, DecisionError::Ambiguous), (3, DecisionError::NoMatch)] {
        assert_eq!(
            decide(&rows, |r| r.0 == key, |_| panic!("rejected plan ran")),
            Err::<(), _>(error)
        );
        assert_eq!(select_id(&rows, key), None);
    }
    assert_eq!(decide(&rows, |r| r.0 == 2, |r| r.1), Ok("second"));
}

#[test]
fn explicit_and_priority_fsm_selection_respect_terminal_and_guard() {
    let spec = TableFsmSpec {
        is_terminal: |done| done,
        terminal_reason: "done",
        rules: &[
            TableFsmOpRule {
                op: 1,
                guard: |_, _| Err("blocked".into()),
                plan: |_, _| 10,
            },
            TableFsmOpRule {
                op: 2,
                guard: |_, _| Ok(()),
                plan: |_, _| 20,
            },
        ],
        apply: |_, _| true,
    };
    assert_eq!(spec.evaluate(false, 1, &()), Err("blocked".into()));
    assert_eq!(spec.first_enabled_plan(false, &()), Some(20));
    assert_eq!(spec.first_enabled_plan(true, &()), None);
}
