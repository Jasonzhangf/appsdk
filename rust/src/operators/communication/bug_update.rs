// @chip:circuit-pure
use super::*;
use pipeline_runtime::operators::{cmp, logic, mux};

type EvidenceOperator = fn(Option<&Value>) -> CommResult<Option<Value>>;
type NotificationOperator =
    fn(&mut CommunicationStore, &BugRecord, &Address) -> CommResult<Option<Value>>;
type WakeOperator =
    fn(&mut CommunicationStore, &BugRecord, &Address) -> CommResult<Option<MasterWakeAccumulator>>;

pub(super) struct UpdateRule {
    pub state: &'static str,
    pub fact: &'static str,
    pub op: EvidenceOperator,
    pub loop_status: &'static str,
    pub loop_phase: &'static str,
    pub notification: NotificationOperator,
    pub master_wake: WakeOperator,
}

// Every existing Bug state accepts these target states, as the public API did
// before table migration. Loop binding is checked before evidence validation.
// @table:decisions object=Bug module=communication-bug-update
const UPDATES: &[UpdateRule] = &[
    UpdateRule {
        state: "active",
        fact: "update_bug",
        op: clear_evidence,
        loop_status: "active",
        loop_phase: "discover",
        notification: notify_reactivation,
        master_wake: accumulate_wake,
    },
    UpdateRule {
        state: "resolved",
        fact: "update_bug",
        op: resolution_evidence,
        loop_status: "completed",
        loop_phase: "completed",
        notification: notify_resolution,
        master_wake: clear_wake,
    },
    UpdateRule {
        state: "closed",
        fact: "update_bug",
        op: resolution_evidence,
        loop_status: "completed",
        loop_phase: "completed",
        notification: notify_resolution,
        master_wake: clear_wake,
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Authority {
    LiveScopeAgent,
    ScopeMaster,
}

impl Authority {
    fn allows(self, role: &str, is_scope_master: bool) -> bool {
        logic::or(
            cmp::eq(self, Self::LiveScopeAgent),
            logic::and(cmp::eq(role, "master"), is_scope_master),
        )
    }
}

struct PermissionRule {
    actor: Authority,
    channel: &'static str,
    target: &'static str,
    effect: &'static str,
}

// @table:permissions module=communication-bug-update
const PERMISSIONS: &[PermissionRule] = &[
    PermissionRule {
        actor: Authority::LiveScopeAgent,
        channel: "update_bug",
        target: "active",
        effect: "allow",
    },
    PermissionRule {
        actor: Authority::ScopeMaster,
        channel: "update_bug",
        target: "resolved",
        effect: "allow",
    },
    PermissionRule {
        actor: Authority::ScopeMaster,
        channel: "update_bug",
        target: "closed",
        effect: "allow",
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReactivationNotification {
    Master,
    None,
}

struct ReactivationRule {
    state: &'static str,
    fact: bool,
    op: ReactivationNotification,
}

// @table:decisions object=BugReactivation module=communication-bug-update
const REACTIVATION: &[ReactivationRule] = &[
    ReactivationRule {
        state: "active",
        fact: true,
        op: ReactivationNotification::Master,
    },
    ReactivationRule {
        state: "active",
        fact: false,
        op: ReactivationNotification::None,
    },
];

fn table_error(message: &'static str) -> CommError {
    CommError::new("bug_update_table_invalid", message)
}

pub(super) fn rule(status: &str) -> CommResult<&'static UpdateRule> {
    table_engine::find_rule(UPDATES, |row| {
        row.state == status && row.fact == "update_bug"
    })
    .map_err(table_error)?
    .ok_or_else(|| {
        CommError::new(
            "invalid_bug_status",
            format!("unsupported bug status: {status}"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bug_resolution_requires_both_master_role_and_current_scope_ownership() {
        for status in ["active", "resolved", "closed"] {
            let update = rule(status).unwrap();
            for role in ["master", "peer", "subagent"] {
                for is_scope_master in [false, true] {
                    let result = authorize(update, role, is_scope_master);
                    let allowed = status == "active" || (role == "master" && is_scope_master);
                    assert_eq!(
                        result.is_ok(),
                        allowed,
                        "{status}, {role}, {is_scope_master}"
                    );
                    if let Err(error) = result {
                        assert_eq!(error.code, "bug_resolution_master_required");
                    }
                }
            }
        }
        assert_eq!(rule("unknown").err().unwrap().code, "invalid_bug_status");
    }
}

pub(super) fn authorize(rule: &UpdateRule, role: &str, is_scope_master: bool) -> CommResult<()> {
    const DENIED: &str = "bug_resolution_master_required";
    table_engine::decide(
        PERMISSIONS,
        table_engine::Mode::Unique,
        |row| row.channel == rule.fact && row.target == rule.state,
        |row| {
            (row.effect == "allow" && row.actor.allows(role, is_scope_master))
                .then_some(())
                .ok_or(DENIED)
        },
    )
    .map(|_| ())
    .map_err(|reason| {
        let is_missing = cmp::eq(reason, "TABLE_NO_MATCH");
        let is_denied = cmp::eq(reason, DENIED);
        let code = mux::mux2(
            is_denied,
            "bug_resolution_master_required",
            "bug_update_table_invalid",
        );
        let msg = mux::mux2(
            is_missing,
            "bug update permission is missing",
            mux::mux2(
                is_denied,
                "only the scope master may resolve or close a bug",
                reason,
            ),
        );
        CommError::new(code, msg)
    })
}

fn clear_evidence(_: Option<&Value>) -> CommResult<Option<Value>> {
    Ok(None)
}

fn resolution_evidence(evidence: Option<&Value>) -> CommResult<Option<Value>> {
    validate_resolution_evidence(evidence).map(Some)
}

fn notify_resolution(
    store: &mut CommunicationStore,
    bug: &BugRecord,
    _: &Address,
) -> CommResult<Option<Value>> {
    store
        .system_notification(
            &bug.reporter,
            format!("bug {}: {}", bug.status, bug.title),
            &bug.priority,
            "Bug state changed; inspect the JSONL facts for the merge and verification evidence.",
            Some(&bug.bug_id),
            "bug-resolution",
            &bug.updated_at,
            None,
            "mailbox",
        )
        .map(Some)
}

fn notify_reactivation(
    store: &mut CommunicationStore,
    bug: &BugRecord,
    owner: &Address,
) -> CommResult<Option<Value>> {
    let breakthrough = bug.priority.is_breakthrough();
    let rule = table_engine::find_rule(REACTIVATION, |row| {
        row.state == bug.status && row.fact == breakthrough
    })
    .map_err(table_error)?
    .ok_or_else(|| table_error("bug reactivation notification rule is missing"))?;
    mux::mux2_lazy(
        cmp::eq(rule.op, ReactivationNotification::Master),
        (store, bug, owner),
        |(store, bug, owner)| {
            store
                .system_notification(
                    owner,
                    format!("bug active: {}", bug.title),
                    &bug.priority,
                    &bug.description,
                    Some(&bug.bug_id),
                    "bug",
                    &bug.updated_at,
                    Some(&bug.updated_at),
                    "mailbox",
                )
                .map(Some)
        },
        |_| Ok(None),
    )
}

fn accumulate_wake(
    store: &mut CommunicationStore,
    bug: &BugRecord,
    owner: &Address,
) -> CommResult<Option<MasterWakeAccumulator>> {
    store
        .accumulate_master_wake(owner, bug_wake_signal(bug, bug.priority.is_breakthrough()))
        .map(Some)
}

fn clear_wake(
    store: &mut CommunicationStore,
    bug: &BugRecord,
    owner: &Address,
) -> CommResult<Option<MasterWakeAccumulator>> {
    store.clear_master_wake_signal(owner, &bug_wake_signal_key(&bug.bug_id), &bug.updated_at)?;
    Ok(store.projection.master_wake.get(&owner.key()).cloned())
}
