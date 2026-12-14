use super::*;
use table_engine::TransitionRule;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn cancellation_requires_pending_before_end() {
        let mut record = json!({"desired":"subscribed","active":true,"revision":1});
        let before = record.clone();
        assert!(cancel_transition(&mut record, Cancel::End, Some("cancelled")).is_err());
        assert_eq!(record, before);
        cancel_transition(&mut record, Cancel::Begin, None).unwrap();
        assert_eq!(record["desired"], "cancel_pending");
        cancel_transition(&mut record, Cancel::End, Some("expired")).unwrap();
        assert_eq!(record["desired"], "unsubscribed");
        assert_eq!(record["observed"], "expired");
    }
    #[test]
    fn expiry_precedes_exhaustion_and_terminal_is_stable() {
        for (status, expected) in [
            ("waiting-owner", "expired"),
            ("transport-lost", "expired"),
            ("cancelled", "cancelled"),
        ] {
            let mut batch =
                json!({"status":status,"expires_ms":50,"fired_count":2,"repeat_count":2});
            project_batch(&mut batch, 50).unwrap();
            assert_eq!(batch["status"], expected);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Batch {
    Armed,
    Interrupted,
    Exhausted,
    Retired,
    Unknown,
}
use Batch::*;
const BATCHES: &[(&str, Batch)] = &[
    ("armed", Armed),
    ("transport-lost", Interrupted),
    ("waiting-owner", Interrupted),
    ("consumed", Exhausted),
    ("expired", Exhausted),
    ("cancelled", Retired),
    ("suppressed", Retired),
];
pub(super) fn batch(status: &str) -> Batch {
    table_engine::find_rule(BATCHES, |r| r.0 == status)
        .unwrap_or_else(|e| fail(e))
        .map_or(Unknown, |r| r.1)
}
pub(super) fn goal_subscription_is_terminal(status: &str) -> bool {
    matches!(batch(status), Exhausted | Retired)
}
impl Batch {
    pub(super) fn current(self) -> bool {
        matches!(self, Armed | Interrupted)
    }
    pub(super) fn project(self, record: &mut Value, status: &str) {
        record["remote_state"] = status.into();
        record["observed"] = status.into();
        record["active"] = (self == Armed).into();
        record["collab_subscribed"] = (self == Armed).into();
    }
}

// @table:transitions object=GoalBatch module=goal initial=current terminal=expired,consumed
const DEADLINES: &[TransitionRule<&str, (bool, bool), ()>] = &[
    TransitionRule {
        from: "current",
        op: (true, true),
        to: "expired",
        guard: |_| Ok(()),
    },
    TransitionRule {
        from: "current",
        op: (true, false),
        to: "expired",
        guard: |_| Ok(()),
    },
    TransitionRule {
        from: "current",
        op: (false, true),
        to: "consumed",
        guard: |_| Ok(()),
    },
    TransitionRule {
        from: "current",
        op: (false, false),
        to: "current",
        guard: |_| Ok(()),
    },
];
pub(super) fn project_batch(subscription: &mut Value, now: i64) -> Result<bool, String> {
    if !batch(subscription["status"].as_str().unwrap_or("")).current() {
        return Ok(false);
    }
    let expired = subscription["expires_ms"]
        .as_i64()
        .is_some_and(|expiry| expiry <= now);
    let exhausted = subscription["fired_count"]
        .as_u64()
        .zip(subscription["repeat_count"].as_u64())
        .is_some_and(|(fired, repeat)| fired >= repeat);
    let next = chip()?
        .deadlines
        .transition("current", (expired, exhausted), &())?;
    if next == "current" {
        return Ok(true);
    }
    subscription["status"] = next.into();
    Ok(false)
}

#[derive(Clone, Copy, PartialEq, Eq, Ord, PartialOrd)]
pub(super) enum Cancel {
    Begin,
    Failed,
    End,
    WriteFailed,
}
use Cancel::*;
struct CancelRule {
    op: Cancel,
    from: &'static [&'static str],
    desired: &'static str,
    observed: Option<&'static str>,
    remote: Option<&'static str>,
}
const CANCELLATIONS: &[CancelRule] = &[
    CancelRule {
        op: Begin,
        from: &[
            "subscribed",
            "unsubscribed",
            "unretained",
            "recovery_required",
            "cancel_pending",
        ],
        desired: "cancel_pending",
        observed: Some("pending"),
        remote: None,
    },
    CancelRule {
        op: Failed,
        from: &[
            "subscribed",
            "unsubscribed",
            "unretained",
            "recovery_required",
            "cancel_pending",
        ],
        desired: "cancel_pending",
        observed: Some("unknown"),
        remote: Some("unknown"),
    },
    CancelRule {
        op: End,
        from: &["cancel_pending"],
        desired: "unsubscribed",
        observed: None,
        remote: None,
    },
    CancelRule {
        op: WriteFailed,
        from: &["unsubscribed"],
        desired: "cancel_pending",
        observed: Some("unknown"),
        remote: None,
    },
];
pub(super) fn cancel_transition(
    record: &mut Value,
    op: Cancel,
    receipt: Option<&str>,
) -> Result<(), String> {
    let from = record["desired"]
        .as_str()
        .ok_or("GOAL_CANCEL_STATE_MISSING")?;
    let rule = chip()?
        .cancel
        .resolve(&(op, from))
        .map_err(|_| "GOAL_CANCEL_TRANSITION_MISSING")?;
    let observed = rule
        .observed
        .or(receipt)
        .ok_or("GOAL_CANCEL_RECEIPT_MISSING")?;
    record["desired"] = rule.desired.into();
    record["observed"] = observed.into();
    if let Some(remote) = rule.remote.or(receipt) {
        record["remote_state"] = remote.into();
    }
    record["active"] = false.into();
    record["revision"] = (record["revision"].as_u64().unwrap_or(0) + 1).into();
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Ord, PartialOrd)]
pub(super) enum Subscribe {
    Start,
    ArmedReceipt,
    FailedReceipt,
    Recover,
}
use Subscribe::*;
struct SubscriptionRule {
    op: Subscribe,
    desired: &'static str,
    observed: &'static str,
    remote: &'static str,
}
const SUBSCRIPTIONS: &[SubscriptionRule] = &[
    SubscriptionRule {
        op: Start,
        desired: "subscribed",
        observed: "pending",
        remote: "pending",
    },
    SubscriptionRule {
        op: ArmedReceipt,
        desired: "subscribed",
        observed: "subscribed",
        remote: "armed",
    },
    SubscriptionRule {
        op: FailedReceipt,
        desired: "subscribed",
        observed: "unknown",
        remote: "unknown",
    },
    SubscriptionRule {
        op: Recover,
        desired: "recovery_required",
        observed: "unknown",
        remote: "unknown",
    },
];
use pipeline_runtime::ontology::{Actions, Transitions};
struct GoalChip {
    project: pipeline_runtime::ontology::BoundRelation<'static>,
    deadlines: Transitions<'static, &'static str, (bool, bool), ()>,
    cancel: Actions<(Cancel, &'static str), &'static CancelRule>,
    subscribe: Actions<Subscribe, &'static SubscriptionRule>,
}
fn chip() -> Result<&'static GoalChip, &'static str> {
    static CHIP: std::sync::OnceLock<Result<GoalChip, &'static str>> = std::sync::OnceLock::new();
    CHIP.get_or_init(|| {
        let model = crate::config::ontology::model()?;
        let edge = model.relation("Project", "tracks", "Goal")?;
        let project = edge.bind("forward")?;
        let name = edge.to.object;
        let cancel = CANCELLATIONS
            .iter()
            .flat_map(|row| row.from.iter().map(move |state| ((row.op, *state), row)))
            .collect::<Vec<_>>();
        let subscribe = SUBSCRIPTIONS
            .iter()
            .map(|row| (row.op, row))
            .collect::<Vec<_>>();
        Ok(GoalChip {
            project,
            deadlines: model.transitions(name, DEADLINES)?,
            cancel: model.actions(name, &cancel)?,
            subscribe: model.actions(name, &subscribe)?,
        })
    })
    .as_ref()
    .map_err(|e| *e)
}
pub(super) fn bind() -> Result<(), &'static str> {
    chip().map(|_| ())
}
pub(super) fn project_edge(
) -> Result<pipeline_runtime::ontology::BoundRelation<'static>, &'static str> {
    Ok(chip()?.project)
}
pub(super) fn subscription_transition(record: &mut Value, op: Subscribe) {
    let row = chip()
        .and_then(|c| c.subscribe.resolve(&op))
        .unwrap_or_else(|e| fail(e));
    record["desired"] = row.desired.into();
    record["observed"] = row.observed.into();
    record["remote_state"] = row.remote.into();
    record["active"] = (batch(row.remote) == Armed).into();
    if op != Recover {
        record["collab_subscribed"] = record["active"].clone();
    }
}
