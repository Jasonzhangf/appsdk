use super::*;
use crate::scope::RouteScope;
use crate::server::binding_slot;

impl State {
    pub(crate) fn project_patrol_rearm_event(
        &self,
        before: &State,
        route: &RouteScope,
        now: i64,
    ) -> Option<Event> {
        let state = self;
        let grant = crate::server::current_master_grant(state, Some(route))?;
        let master = grant.agent_id.as_str();
        if state
            .global
            .lookup_binding_for(route, &grant.binding_id)?
            .agent_id
            != grant.agent_id
        {
            return None;
        }
        let subscription =
            crate::server::exact_project_patrol(&state.notification_subscriptions, master, now)?;
        if subscription.status != "cancelled"
            || subscription.expires_ms <= now
            || subscription.fired_count >= subscription.repeat_count
        {
            return None;
        }
        let project = route.project_scope_id.as_str();
        let before_ready: std::collections::HashSet<_> =
            crate::server::project_task_ids(before, project)
                .into_iter()
                .filter(|id| before.task_actionable_for(&before.tasks[id], None))
                .collect();
        if !crate::server::project_task_ids(state, project)
            .iter()
            .any(|id| {
                !before_ready.contains(id) && state.task_actionable_for(&state.tasks[id], None)
            })
        {
            return None;
        }
        let transport = crate::server::selected_transport_for_worker(state.workers.get(master)?)?;
        let target = crate::server::notification_target(&transport)?;
        let mut subscription = subscription.clone();
        subscription.method = transport.kind.as_str().to_owned();
        subscription.target = target.into_owned();
        subscription.status = "armed".into();
        subscription.status_reason = None;
        subscription.updated_ms = now;
        Some(Event::NotificationSubscribed { subscription })
    }
}

pub(crate) fn board_patrol_owned_unclosed_task_ids(
    state: &State,
    worker_id: &str,
    owner_key: &str,
) -> Vec<String> {
    let mut task_ids: Vec<String> = state
        .tasks
        .values()
        .filter(|task| {
            crate::board_patrol_policy::is_unclosed_board_status(&task.status)
                && state.task_owner_matches(task, worker_id, owner_key, false)
        })
        .map(|task| task.id.clone())
        .collect();
    task_ids.sort();
    task_ids
}

/// Resolve the stable owner only when this worker is the current carrier.
///
/// Only the current map carrier may patrol work held by this name.
pub(crate) fn board_patrol_current_owner_key(
    state: &State,
    control: &binding_slot::BindingControlSet,
    route: Option<&RouteScope>,
    worker_id: &str,
) -> Result<Option<String>, String> {
    let Some(worker) = state.workers.get(worker_id) else {
        return Ok(None);
    };
    let Some(route) = route else {
        return Ok(None);
    };
    let Some(slot) =
        control.current_for_worker(&route.project_scope_id, &route.app_scope_id, worker_id)?
    else {
        return Ok(None);
    };
    let current = slot.active_binding().unwrap();
    let matches = worker
        .transport
        .as_ref()
        .and_then(|transport| transport.session_id.as_deref())
        .is_none_or(|session| {
            current
                .binding
                .session_id
                .as_ref()
                .is_some_and(|current| current.as_str() == session)
        });
    Ok(matches.then(|| slot.identity_key.name.clone()))
}

/// Canonical unclosed, uncancelled task set for the current carrier.
///
/// `None` means the worker is no longer the current stable-name carrier, so it
/// has no canonical patrol ownership at all.
pub(crate) fn board_patrol_eligible_task_ids(
    state: &State,
    control: &binding_slot::BindingControlSet,
    route: Option<&RouteScope>,
    worker_id: &str,
) -> Result<Option<Vec<String>>, String> {
    let Some(owner_key) = board_patrol_current_owner_key(state, control, route, worker_id)? else {
        return Ok(None);
    };
    let mut owned: Vec<_> = state
        .tasks
        .values()
        .filter(|task| state.task_actionable_for(task, Some((worker_id, &owner_key))))
        .map(|task| task.id.clone())
        .collect();
    owned.sort();
    Ok(Some(crate::board_patrol_policy::eligible_patrol_task_ids(
        &owned,
        &owner_key,
        &state.cancelled_board_patrol_tasks,
    )))
}

/// Project and peer patrol share the same typed next-action projection. None
/// asks whether any local actor (including an unassigned slot) has ready work.
/// Status/prose alone never establishes an external dependency.
impl State {
    fn task_owner_matches(
        &self,
        task: &TaskRec,
        worker_id: &str,
        owner_key: &str,
        name_owner_fallback: bool,
    ) -> bool {
        if task.status == "pending" {
            return task.owner == worker_id || task.owner == owner_key;
        }
        self.task_assignments.get(&task.id).map_or_else(
            || task.owner == worker_id || (name_owner_fallback && task.owner == owner_key),
            |assignment| assignment.name == owner_key,
        )
    }

    pub(crate) fn task_actionable_for(&self, task: &TaskRec, actor: Option<(&str, &str)>) -> bool {
        use crate::server::ticket_state::{TicketPhaseKind, TicketPhaseStatus};
        let state = self;
        let matches = |id: &str| actor.is_none_or(|(worker, name)| id == worker || id == name);
        let owner = |task: &TaskRec| match actor {
            Some((worker, name)) => state.task_owner_matches(task, worker, name, true),
            None => true,
        };
        let cleanup = task.has_owned_resources()
            && !state
                .cleanup_receipts
                .get(&task.id)
                .is_some_and(|receipt| receipt.verification == CleanupVerification::Verified);
        if task_status_is_terminal(&task.status) {
            return cleanup && owner(task);
        }
        if task.status == "blocked"
            && state
                .task_block_requests
                .get(&task.id)
                .is_some_and(|request| request.state == TaskBlockRequestState::Approved)
        {
            return false;
        }
        if let Some(wait) = task.wait.as_ref().filter(|wait| {
            !wait.responsible_actor.is_empty()
                && !wait.waiting_for.is_empty()
                && !wait.resume_on.is_empty()
        }) {
            // A real holder can release its resource. An external signal with
            // no local holder leaves the waiter quiet until the typed release.
            return state.tasks.get(&wait.waiting_for).is_some_and(|holder| {
                (task_resource_active(&holder.status)
                    || (holder.has_owned_resources()
                        && !state
                            .cleanup_receipts
                            .get(&holder.id)
                            .is_some_and(|receipt| {
                                receipt.verification == CleanupVerification::Verified
                            })))
                    && (if let Some(binding) = state.worktree_bindings.values().find(|binding| {
                        binding.task_id == holder.id
                            && task.worktree_path.as_deref() == Some(binding.worktree_root.as_str())
                    }) {
                        matches(&binding.owner_agent_id)
                    } else {
                        owner(holder)
                    })
            });
        }
        if let Some(merge) = state.pending_merges.get(&task.id) {
            return matches(&merge.owner);
        }
        let latest: Vec<_> = state
            .ticket_phases
            .iter()
            .filter(|phase| {
                phase.task_id == task.id
                    && !state.ticket_phases.iter().any(|other| {
                        other.task_id == task.id
                            && other.phase == phase.phase
                            && other.batch > phase.batch
                    })
            })
            .collect();
        let live: Vec<_> = latest
            .iter()
            .copied()
            .filter(|phase| {
                !matches!(
                    phase.status,
                    TicketPhaseStatus::Completed | TicketPhaseStatus::Revoked
                )
            })
            .collect();
        if task.status == "pending"
            && actor.is_some()
            && !live.is_empty()
            && live
                .iter()
                .all(|phase| phase.phase == TicketPhaseKind::Execute)
        {
            // A pending Execute phase names a candidate slot; only the Board
            // owner can act on it before the work is claimed. Dependencies
            // still gate that ownership.
            let execute_ready = live.iter().any(|phase| {
                phase.depends_on.iter().all(|dependency| {
                    state.tasks.get(dependency).is_some_and(|task| {
                        matches!(
                            task.status.as_str(),
                            "delivered" | "accepted" | "merged" | "closed"
                        )
                    }) || state.ticket_phases.iter().any(|candidate| {
                        candidate.task_id == *dependency
                            && candidate.phase == TicketPhaseKind::Execute
                            && candidate.status == TicketPhaseStatus::Completed
                            && !state.ticket_phases.iter().any(|newer| {
                                newer.task_id == *dependency
                                    && newer.phase == candidate.phase
                                    && newer.batch > candidate.batch
                            })
                    })
                }) && latest.iter().all(|prior| {
                    prior.phase >= phase.phase || prior.status == TicketPhaseStatus::Completed
                })
            });
            return execute_ready && owner(task);
        }
        if !live.is_empty() {
            return live.into_iter().any(|phase| {
                let ready = phase.depends_on.iter().all(|dependency| {
                    state.tasks.get(dependency).is_some_and(|task| {
                        matches!(
                            task.status.as_str(),
                            "delivered" | "accepted" | "merged" | "closed"
                        )
                    }) || state.ticket_phases.iter().any(|candidate| {
                        candidate.task_id == *dependency
                            && candidate.phase == TicketPhaseKind::Execute
                            && candidate.status == TicketPhaseStatus::Completed
                            && !state.ticket_phases.iter().any(|newer| {
                                newer.task_id == *dependency
                                    && newer.phase == candidate.phase
                                    && newer.batch > candidate.batch
                            })
                    })
                }) && latest.iter().all(|prior| {
                    prior.phase >= phase.phase || prior.status == TicketPhaseStatus::Completed
                });
                ready && phase.slot_name.as_deref().map_or(actor.is_none(), matches)
            });
        }
        if task.status == "delivered" {
            if let Some(reviewer) = state
                .task_lifecycle
                .get(&task.id)
                .and_then(|record| record.required_reviewer_name.as_deref())
            {
                return matches(reviewer);
            }
        }
        // The current owner records review evidence when there is no typed
        // reviewer assignment, and owns integration and cleanup by default.
        owner(task)
    }
}

#[cfg(test)]
#[test]
fn timer_state_resource_wait_follows_current_holder() {
    let mut state = State::default();
    let holder: TaskRec = serde_json::from_value(serde_json::json!({
        "id":"resource", "owner":"new-carrier", "created_by":"old-carrier",
        "status":"working", "feature_id":"shared", "created_ms":1, "updated_ms":2
    }))
    .unwrap();
    let waiter: TaskRec = serde_json::from_value(serde_json::json!({
        "id":"waiter", "owner":"waiter", "created_by":"waiter",
        "status":"waiting", "feature_id":"shared", "created_ms":1, "updated_ms":2,
        "wait":{"waiter":"waiter","waiting_for":"resource","responsible_actor":"old-carrier",
                "reason":"resource_conflict","deadline_ms":100,"resume_on":["resource_released"],
                "escalation":"master"}
    }))
    .unwrap();
    state.tasks.insert(holder.id.clone(), holder);
    state.task_assignments.insert(
        "resource".into(),
        crate::server::name_state::TaskAssignment {
            task_id: "resource".into(),
            name: "Bob".into(),
            session_id: "new-session".into(),
            assignment_revision: 2,
            updated_ms: 2,
            reflow: None,
        },
    );
    assert!(state.task_actionable_for(&waiter, Some(("new-carrier", "Bob"))));
    assert!(!state.task_actionable_for(&waiter, Some(("old-carrier", "Carol"))));
    assert!(!state.task_actionable_for(&waiter, Some(("waiter", "Alice"))));
    assert!(state.task_actionable_for(&waiter, None));
}

impl State {
    /// Clear a persisted goal-due wake that no longer has an armed goal
    /// deadline owned by the master. Old daemons could snapshot `goal_due`
    /// after the one-shot wake was already consumed; replay restores that
    /// stale flag unless it is reconciled against live subscriptions.
    pub(crate) fn reconcile_stale_master_goal_due(&mut self, now: i64) -> bool {
        if !self.master_wake.goal_due {
            return false;
        }
        let has_armed_master_goal_deadline =
            self.notification_subscriptions
                .values()
                .any(|subscription| {
                    is_goal_deadline(subscription)
                        && subscription.status == "armed"
                        && subscription.expires_ms > now
                        && subscription_affects_master_wake(self, subscription)
                });
        if has_armed_master_goal_deadline {
            return false;
        }
        crate::server::notification_state::clear_master_goal_due(&mut self.master_wake);
        true
    }

    /// Keep the typed CAS projection on the current owner's revision.
    pub(crate) fn sync_global_version(&mut self) {
        self.global.set_counters(self.sequence, self.revision);
    }

    pub(crate) fn advance_version(&mut self) -> Result<(), String> {
        let sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| "sequence counter overflow".to_string())?;
        let revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| "revision counter overflow".to_string())?;
        self.sequence = sequence;
        self.revision = revision;
        self.sync_global_version();
        Ok(())
    }

    fn consume_notification(&mut self, subscription_id: &str, consumed_ms: Option<i64>) {
        let clears_master_goal_due = self
            .notification_subscriptions
            .get(subscription_id)
            .is_some_and(|subscription| {
                subscription.status != "cancelled"
                    && is_goal_deadline(subscription)
                    && subscription_affects_master_wake(self, subscription)
            });
        let Some(subscription) = self.notification_subscriptions.get_mut(subscription_id) else {
            return;
        };
        if subscription.status == "cancelled" {
            return;
        }
        subscription.fired_count = subscription.fired_count.saturating_add(1);
        if is_goal_deadline(subscription) {
            if !subscription.periodic_declared {
                subscription.status = "consumed".into();
                subscription.status_reason = Some("goal-deadline-one-shot-delivered".into());
                if let Some(consumed_ms) = consumed_ms {
                    subscription.updated_ms = consumed_ms;
                }
                if clears_master_goal_due {
                    crate::server::notification_state::clear_master_goal_due(&mut self.master_wake);
                }
                return;
            }
            // Explicit periodic goal deadline: reuse the finite interval
            // progression so a new occurrence is armed only while the repeat
            // or TTL budget remains. Once the budget is exhausted the generic
            // branch below marks it consumed.
            if periodic_goal_is_expired(subscription, consumed_ms) {
                subscription.status = "expired".into();
                if let Some(consumed_ms) = consumed_ms {
                    subscription.updated_ms = consumed_ms;
                }
                if clears_master_goal_due {
                    crate::server::notification_state::clear_master_goal_due(&mut self.master_wake);
                }
                return;
            }
            let interval = subscription.interval_ms;
            if subscription.fired_count >= subscription.repeat_count {
                subscription.status = "consumed".into();
                subscription.status_reason = Some("goal-deadline-periodic-delivered".into());
                if let Some(consumed_ms) = consumed_ms {
                    subscription.updated_ms = consumed_ms;
                }
                if clears_master_goal_due {
                    crate::server::notification_state::clear_master_goal_due(&mut self.master_wake);
                }
                return;
            }
            let Some(interval) = interval else {
                subscription.status = "consumed".into();
                subscription.status_reason = Some("goal-deadline-periodic-invalid".into());
                if let Some(consumed_ms) = consumed_ms {
                    subscription.updated_ms = consumed_ms;
                }
                if clears_master_goal_due {
                    crate::server::notification_state::clear_master_goal_due(&mut self.master_wake);
                }
                return;
            };
            let nominal_next_trigger = subscription
                .trigger_ms
                .map(|trigger| trigger.saturating_add(interval))
                .unwrap_or_else(|| {
                    subscription
                        .created_ms
                        .saturating_add(interval.saturating_mul(subscription.fired_count as i64))
                });
            subscription.trigger_ms = Some(
                consumed_ms
                    .filter(|time| *time >= nominal_next_trigger)
                    .map_or(nominal_next_trigger, |time| time.saturating_add(interval)),
            );
            subscription.status = "armed".into();
            subscription.status_reason = None;
            if let Some(consumed_ms) = consumed_ms {
                subscription.updated_ms = consumed_ms;
            }
            return;
        }
        let total = if subscription.interval_ms.is_some() {
            subscription.repeat_count
        } else {
            subscription.trigger_times_ms.len().max(1) as u32
        };
        if subscription.fired_count >= total {
            subscription.status = "consumed".into();
        } else if let Some(interval) = subscription.interval_ms {
            let next_trigger = consumed_ms
                .filter(|_| subscription.event == "master-idle")
                .map(|consumed| consumed.saturating_add(interval))
                .or_else(|| {
                    subscription
                        .trigger_ms
                        .map(|trigger| trigger.saturating_add(interval))
                })
                .unwrap_or_else(|| {
                    subscription.created_ms.saturating_add(
                        interval.saturating_mul(subscription.fired_count.saturating_add(1) as i64),
                    )
                });
            subscription.trigger_ms = Some(next_trigger);
            subscription.status = "armed".into();
        } else {
            subscription.status = "armed".into();
        }
        if let Some(consumed_ms) = consumed_ms {
            subscription.updated_ms = consumed_ms;
        }
    }

    #[cfg(test)]
    pub fn apply(&mut self, ev: &Event) {
        self.apply_checked(ev).expect("valid test mutation");
    }

    pub fn apply_checked(&mut self, ev: &Event) -> Result<(), String> {
        match ev {
            Event::MailboxNameAddressed {
                message_id,
                address,
            } => {
                self.mailbox_name_addresses
                    .insert(message_id.clone(), address.clone());
            }
            Event::MailboxReassigned { handoff } => {
                // Older snapshots retain handoffs even after the name is released.
                self.retain_name_occupancy_revision(
                    &handoff.project_scope,
                    &handoff.name,
                    handoff.occupancy_revision,
                );
                self.apply_mailbox_handoff(handoff);
            }
            Event::ProjectResetStarted {
                project_scope,
                clear_local,
                worker_ids,
            } => {
                crate::server::project_reset::clear_project(
                    self,
                    project_scope,
                    *clear_local,
                    worker_ids,
                );
                self.pending_project_resets
                    .insert(project_scope.clone(), *clear_local);
            }
            Event::ProjectResetCompleted { project_scope } => {
                self.pending_project_resets.remove(project_scope);
            }
            Event::MasterWakeSignal { signal, at_ms } => {
                crate::server::notification_state::accumulate_master_wake(
                    &mut self.master_wake,
                    signal,
                    *at_ms,
                );
            }
            Event::KeepaliveUpdated { worker_id, record } => {
                self.keepalives.insert(worker_id.clone(), record.clone());
            }
            Event::MasterWakeUpdated { accumulator } => {
                self.master_wake = accumulator.clone();
            }
            Event::SubagentUpdated { subagent } => {
                for task in self
                    .tasks
                    .values()
                    .filter(|task| task.created_by == subagent.peer)
                {
                    if let Some(details) = self.board_details.get_mut(&task.id) {
                        details.public_visibility = false;
                    }
                }
                self.subagents.insert(subagent.id.clone(), subagent.clone());
            }
            Event::SubagentSnapshotCaptured {
                subagent_id,
                thread_id,
                captured_ms,
            } => {
                self.subagent_snapshots.insert(
                    subagent_id.clone(),
                    SubagentSnapshotReceipt {
                        subagent_id: subagent_id.clone(),
                        thread_id: thread_id.clone(),
                        captured_ms: *captured_ms,
                    },
                );
            }
            Event::WorkerSnapshotCaptured {
                worker_id,
                thread_id,
                captured_ms,
            } => {
                self.worker_snapshots.insert(
                    worker_id.clone(),
                    WorkerSnapshotReceipt {
                        worker_id: worker_id.clone(),
                        thread_id: thread_id.clone(),
                        captured_ms: *captured_ms,
                    },
                );
            }
            Event::Registered { worker } => {
                self.worker_closures.remove(&worker.id);
                self.worker_snapshots.remove(&worker.id);
                self.workers.insert(worker.id.clone(), worker.clone());
            }
            Event::ConversationDefaultSet { default } => {
                self.conversation_defaults
                    .insert(default.key(), default.clone());
            }
            Event::ChannelEnvelopeRecorded {
                message_id,
                idempotency_key,
                envelope,
            } => {
                // Duplicate platform events are idempotent: the first durable
                // message wins and no second envelope is written.
                if self.platform_event_index.contains_key(idempotency_key) {
                    return Ok(());
                }
                self.platform_event_index.insert(
                    idempotency_key.clone(),
                    crate::server::channel_envelope::PlatformEventTarget::LocalMessage(
                        message_id.clone(),
                    ),
                );
                self.channel_envelopes
                    .insert(message_id.clone(), envelope.clone());
            }
            Event::FederatedChannelInboundRecorded {
                origin,
                inbound_id,
                idempotency_key,
                envelope,
            } => {
                let target = crate::server::channel_envelope::PlatformEventTarget::FederatedOrigin(
                    origin.clone(),
                );
                if let Some(existing) = self.platform_event_index.get(idempotency_key) {
                    if existing != &target {
                        return Err("CHANNEL_EVENT_CONFLICT: platform event already has another destination".into());
                    }
                    return Ok(());
                }
                self.platform_event_index
                    .insert(idempotency_key.clone(), target);
                self.channel_envelopes
                    .insert(inbound_id.clone(), envelope.clone());
            }
            Event::ChannelReplyRouteBound { message_id, route } => {
                self.channel_reply_routes
                    .insert(message_id.clone(), route.clone());
            }
            Event::ChannelDeliveryResultRecorded { result } => {
                self.channel_delivery_results
                    .insert(result.message_id.clone(), result.clone());
            }
            Event::ChannelInboundMergeWindowUpdated {
                conversation_key,
                window,
            } => {
                self.channel_inbound_merge_windows
                    .insert(conversation_key.clone(), window.clone());
            }
            Event::ChannelInboundMessageMerged {
                message_id,
                appended_body,
                platform_event_key,
            } => {
                if let Some(msg) = self.msgs.get_mut(message_id) {
                    if !msg.body.is_empty() && !appended_body.is_empty() {
                        msg.body.push('\n');
                    }
                    msg.body.push_str(appended_body);
                }
                self.platform_event_index.insert(
                    platform_event_key.clone(),
                    crate::server::channel_envelope::PlatformEventTarget::LocalMessage(
                        message_id.clone(),
                    ),
                );
            }
            Event::LegacyWorkerRemoved { worker_id } => {
                self.workers.remove(worker_id);
                self.goal_idle_wake.remove(worker_id);
            }
            Event::WorkerClosed {
                worker_id,
                closed_by,
                reason,
                snapshot_captured_ms,
                at_ms,
            } => {
                self.worker_closures.insert(
                    worker_id.clone(),
                    WorkerCloseReceipt {
                        worker_id: worker_id.clone(),
                        closed_by: closed_by.clone(),
                        reason: reason.clone(),
                        snapshot_captured_ms: *snapshot_captured_ms,
                        at_ms: *at_ms,
                    },
                );
                self.workers.remove(worker_id);
                self.keepalives.remove(worker_id);
            }
            Event::ResponsibilityFenceSet { fence } => {
                // `closing` is the only phase B23-F writes. `partial` and
                // `unknown` are accepted so a later lifecycle owner can record
                // an unresolved close phase that must stay fenced across
                // replay; none of them release the fence.
                if !fence.is_active() {
                    return Err(format!(
                        "responsibility fence {} has invalid initial state {}",
                        fence.operation_id, fence.state
                    ));
                }
                if fence.worker_id.trim().is_empty()
                    || fence.project_scope.trim().is_empty()
                    || fence.app_scope.trim().is_empty()
                    || fence.binding_id.trim().is_empty()
                {
                    return Err(format!(
                        "responsibility fence {} has incomplete exact target identity",
                        fence.operation_id
                    ));
                }
                self.responsibility_fences
                    .insert(fence.operation_id.clone(), fence.clone());
            }
            Event::PeerLifecycleOperationRecorded { operation } => {
                if operation.operation_id.trim().is_empty()
                    || operation.actor_id.trim().is_empty()
                    || operation.project_scope.as_str().trim().is_empty()
                    || operation.app_scope_id.as_str().trim().is_empty()
                    || operation.target.as_ref().is_some_and(|target| {
                        target.worker_id.trim().is_empty()
                            || target.binding_id.as_str().trim().is_empty()
                            || target.project_scope != operation.project_scope
                            || target.app_scope_id != operation.app_scope_id
                    })
                    || (operation.action != PeerLifecycleAction::Create
                        && operation.target.is_none())
                {
                    return Err(format!(
                        "peer lifecycle operation {} has incomplete exact target identity",
                        operation.operation_id
                    ));
                }
                if let Some(existing) = self.peer_lifecycle_operations.get(&operation.operation_id)
                {
                    if existing.action != operation.action
                        || existing.actor_id != operation.actor_id
                        || existing.project_scope != operation.project_scope
                        || existing.app_scope_id != operation.app_scope_id
                        || (existing.target.is_some() && existing.target != operation.target)
                        || (existing.target.is_none()
                            && operation.target.is_some()
                            && operation.action != PeerLifecycleAction::Create)
                        || existing.intent_digest != operation.intent_digest
                        || existing.query_capability_hash != operation.query_capability_hash
                        || existing.created_ms != operation.created_ms
                    {
                        return Err(format!(
                            "peer lifecycle operation {} changed immutable intent",
                            operation.operation_id
                        ));
                    }
                    if existing.responsibility_snapshot.is_some()
                        && operation.responsibility_snapshot.is_none()
                    {
                        return Err(format!(
                            "peer lifecycle operation {} dropped its responsibility snapshot",
                            operation.operation_id
                        ));
                    }
                }
                if operation.action == PeerLifecycleAction::Create {
                    let Some(create) = operation.create.as_ref() else {
                        return Err("Create requires a frozen intent receipt".into());
                    };
                    crate::identity::validate_id_for_protocol(&create.peer_id)
                        .map_err(|error| error.to_string())?;
                    if create.cwd.is_empty()
                        || operation.target.as_ref().is_some_and(|target| {
                            target.worker_id != create.peer_id
                                || target.transport.thread_id != create.thread_id
                        })
                        || (operation.phase == crate::proto::PeerLifecyclePhase::Complete
                            && (operation.target.is_none()
                                || create.thread_id.is_none()
                                || create.readiness.state
                                    != crate::proto::PeerLifecycleStage::Verified))
                    {
                        return Err("Create has inconsistent exact receipt".into());
                    }
                    if let Some(existing) =
                        self.peer_lifecycle_operations.get(&operation.operation_id)
                    {
                        let old = existing.create.as_ref().ok_or("Create lost its intent")?;
                        if old.peer_id != create.peer_id
                            || old.cwd != create.cwd
                            || old.model != create.model
                            || (old.thread_id.is_some() && old.thread_id != create.thread_id)
                            || (existing.phase != crate::proto::PeerLifecyclePhase::IntentPersisted
                                && matches!(
                                    operation.phase,
                                    crate::proto::PeerLifecyclePhase::IntentPersisted
                                        | crate::proto::PeerLifecyclePhase::HostDispatchClaimed
                                )
                                && existing.phase != operation.phase)
                        {
                            return Err(
                                "Create changed frozen intent or consumed dispatch claim".into()
                            );
                        }
                    } else if self.peer_lifecycle_operations.values().any(|other| {
                        other.action == PeerLifecycleAction::Create
                            && other.project_scope == operation.project_scope
                            && other.app_scope_id == operation.app_scope_id
                            && other
                                .create
                                .as_ref()
                                .is_some_and(|receipt| receipt.peer_id == create.peer_id)
                            && other.phase != crate::proto::PeerLifecyclePhase::Complete
                            && other.phase != crate::proto::PeerLifecyclePhase::Refused
                    }) {
                        return Err("Create peer id is reserved by an unresolved operation".into());
                    }
                } else if operation.create.is_some() {
                    return Err("non-Create operation contains Create receipt".into());
                }
                if operation.action == PeerLifecycleAction::Close {
                    if let Some(fence) = crate::server::state::close_fence_for_operation(&operation)
                    {
                        self.responsibility_fences
                            .insert(fence.operation_id.clone(), fence);
                    } else {
                        self.responsibility_fences.remove(&operation.operation_id);
                    }
                }
                self.peer_lifecycle_operations
                    .insert(operation.operation_id.clone(), operation.clone());
            }
            Event::LegacyMasterTransferred { .. } => {}
            Event::Sent { msg } => {
                self.msgs.insert(msg.id.clone(), msg.clone());
            }
            Event::FederationOutboundPrepared { record } => {
                self.federation
                    .record_outbound(record.clone())
                    .map_err(|error| error.to_string())?;
            }
            Event::FederationOutboundResulted { record } => {
                self.federation
                    .update_outbound(record.clone())
                    .map_err(|error| error.to_string())?;
            }
            Event::FederationAccepted { message_id, meta } => {
                self.federation
                    .accept(message_id, meta.clone())
                    .map_err(|error| error.to_string())?;
            }
            Event::FederationExpired {
                message_id,
                expired_ms,
            } => {
                self.federation.expire(message_id, *expired_ms);
            }
            Event::TargetSessionBound {
                message_id,
                target_session,
            } => {
                self.target_sessions
                    .insert(message_id.clone(), target_session.clone());
            }
            Event::DeliveryMode {
                msg_id,
                mode,
                source_thread_id,
            } => {
                self.delivery_modes.insert(msg_id.clone(), mode.clone());
                if let Some(source_thread_id) = source_thread_id {
                    self.delivery_source_threads
                        .insert(msg_id.clone(), source_thread_id.clone());
                }
            }
            Event::WakeAttempted {
                ids,
                attempted_ms,
                retry,
            } => {
                for id in ids {
                    if let Some(message) = self.msgs.get_mut(id) {
                        message.wake_attempt_count = message.wake_attempt_count.saturating_add(1);
                        message.last_wake_attempt_ms = *attempted_ms;
                        message.retry_attempted |= *retry;
                        self.notification_delivery_failures.remove(id);
                    }
                }
            }
            Event::NotificationDeliverySelected {
                message_id,
                selected_binding,
            } => match selected_binding {
                Some(binding) => {
                    self.notification_delivery_bindings
                        .insert(message_id.clone(), binding.clone());
                }
                None => {
                    self.notification_delivery_bindings.remove(message_id);
                }
            },
            Event::NotificationDeliveryFailed {
                message_id,
                operation,
                error,
                failed_ms,
                retryable,
                resume_on_reconnect,
            } => {
                let failed_master_wake = self.msgs.get(message_id).is_some_and(|message| {
                    message.from == "collab-server"
                        && crate::server::notification_state::is_master_wake_notice(
                            &message.mtype,
                            message.subject.as_deref(),
                        )
                        && self
                            .wake_bindings
                            .get(message_id)
                            .and_then(|subscription_id| {
                                self.notification_subscriptions.get(subscription_id)
                            })
                            .is_some_and(|subscription| {
                                subscription_affects_master_wake(self, subscription)
                            })
                });
                if failed_master_wake {
                    crate::server::notification_state::mark_master_wake_delivery_failed(
                        &mut self.master_wake,
                    );
                }
                self.notification_delivery_failures.insert(
                    message_id.clone(),
                    NotificationDeliveryFailure {
                        message_id: message_id.clone(),
                        operation: operation.clone(),
                        error: error.clone(),
                        failed_ms: *failed_ms,
                        retryable: *retryable,
                        resume_on_reconnect: *resume_on_reconnect,
                    },
                );
            }
            Event::NotificationDeliveryAccepted {
                message_id,
                accepted_ms,
                evidence,
            } => {
                self.notification_delivery_accepted
                    .insert(message_id.clone(), *accepted_ms);
                if let Some(evidence) = evidence {
                    self.notification_delivery_evidence
                        .insert(message_id.clone(), evidence.clone());
                }
                let accepted_goal_deadline_revision =
                    self.msgs.get(message_id).is_some_and(|message| {
                        message.from == "collab-server"
                            && self
                                .wake_bindings
                                .get(message_id)
                                .and_then(|subscription_id| {
                                    self.notification_subscriptions.get(subscription_id)
                                })
                                .is_some_and(|subscription| {
                                    is_goal_deadline(subscription)
                                        && subscription_affects_master_wake(self, subscription)
                                        && message.to == subscription.worker_id
                                        && self.master_wake.active_goal_revision.is_some_and(
                                            |revision| {
                                                subscription_goal_deadline_revision(subscription)
                                                    == Some(revision)
                                            },
                                        )
                                })
                    });
                if accepted_goal_deadline_revision {
                    crate::server::notification_state::clear_delivered_master_goal_due(
                        &mut self.master_wake,
                    );
                }
                if let Some(message) = self.msgs.get(message_id) {
                    if message.from != "collab-server"
                        && message.mtype != "batch-receipt"
                        && self.workers.contains_key(&message.from)
                    {
                        self.pending_batch_receipts
                            .entry(message.from.clone())
                            .or_default()
                            .push(crate::server::mailbox::BatchReceiptEntry {
                                message_id: message.id.clone(),
                                recipient: message.to.clone(),
                                status: "delivered".into(),
                                observed_ms: *accepted_ms,
                            });
                    }
                }
            }
            Event::BatchReceiptsFlushed { sender, message_ids } => {
                if let Some(entries) = self.pending_batch_receipts.get_mut(sender) {
                    entries.retain(|entry| !message_ids.contains(&entry.message_id));
                    if entries.is_empty() {
                        self.pending_batch_receipts.remove(sender);
                    }
                }
            }
            Event::NotificationSubscribed { subscription } => {
                self.notification_subscriptions
                    .insert(subscription.id.clone(), subscription.clone());
            }
            Event::NotificationStatus {
                subscription_id,
                status,
                updated_ms,
            } => {
                if let Some(subscription) = self.notification_subscriptions.get_mut(subscription_id)
                {
                    subscription.status = status.clone();
                    subscription.status_reason = None;
                    subscription.updated_ms = *updated_ms;
                }
            }
            Event::NotificationRebound {
                subscription_id,
                target,
                updated_ms,
            } => {
                if let Some(subscription) = self.notification_subscriptions.get_mut(subscription_id)
                {
                    subscription.target = target.clone();
                    subscription.patrol_idle_since_ms = None;
                    subscription.patrol_last_push_ms = 0;
                    subscription.updated_ms = *updated_ms;
                }
            }
            Event::NotificationSuppressed {
                subscription_id,
                status,
                reason,
                updated_ms,
            } => {
                if let Some(subscription) = self.notification_subscriptions.get_mut(subscription_id)
                {
                    subscription.status = status.clone();
                    subscription.status_reason = Some(reason.clone());
                    subscription.updated_ms = *updated_ms;
                }
            }
            Event::NotificationSkipped {
                subscription_id,
                reason,
                due_ms,
                skipped_ms,
            } => {
                let affects_master_wake = self
                    .notification_subscriptions
                    .get(subscription_id)
                    .is_some_and(|subscription| {
                        subscription_affects_master_wake(self, subscription)
                    });
                let Some(subscription) = self.notification_subscriptions.get_mut(subscription_id)
                else {
                    return Ok(());
                };
                if affects_master_wake {
                    crate::server::notification_state::mark_master_wake_skipped_busy(
                        &mut self.master_wake,
                    );
                }
                if is_goal_deadline(subscription) {
                    if affects_master_wake {
                        let revision = u64::try_from(*due_ms).unwrap_or(0);
                        crate::server::notification_state::accumulate_master_wake(
                            &mut self.master_wake,
                            &MasterWakeSignal::GoalDue { revision },
                            *skipped_ms,
                        );
                        crate::server::notification_state::mark_master_wake_skipped_busy(
                            &mut self.master_wake,
                        );
                    }
                    subscription.status_reason = Some(reason.clone());
                    subscription.updated_ms = *skipped_ms;
                    return Ok(());
                }
                subscription.fired_count = subscription.fired_count.saturating_add(1);
                subscription.status_reason = Some(reason.clone());
                subscription.updated_ms = *skipped_ms;
                let total = if subscription.interval_ms.is_some() {
                    subscription.repeat_count
                } else {
                    subscription.trigger_times_ms.len().max(1) as u32
                };
                if subscription.fired_count >= total {
                    subscription.status = "consumed".into();
                } else if let Some(interval) = subscription.interval_ms {
                    subscription.trigger_ms = Some(
                        subscription
                            .trigger_ms
                            .map(|trigger| trigger.saturating_add(interval))
                            .unwrap_or_else(|| {
                                subscription
                                    .created_ms
                                    .saturating_add(interval.saturating_mul(
                                        subscription.fired_count.saturating_add(1) as i64,
                                    ))
                            }),
                    );
                    subscription.status = "armed".into();
                } else {
                    subscription.status = "armed".into();
                }
            }
            Event::NotificationConsumed {
                subscription_id,
                message_id: _,
                consumed_ms,
            } => {
                self.consume_notification(subscription_id, Some(*consumed_ms));
            }
            Event::NotificationOccurrenceIssued {
                message_id,
                subscription_id,
                trigger_ms,
                idle_triggered,
            } => {
                self.notification_occurrences.insert(
                    message_id.clone(),
                    NotificationOccurrence {
                        subscription_id: subscription_id.clone(),
                        trigger_ms: *trigger_ms,
                        idle_triggered: *idle_triggered,
                        consumed_ms: None,
                    },
                );
            }
            Event::GoalIdleWakeUpdated { worker_id, value } => {
                self.goal_idle_wake.insert(worker_id.clone(), value.clone());
            }
            Event::WakeBound {
                message_id,
                subscription_id,
            } => {
                self.wake_bindings
                    .insert(message_id.clone(), subscription_id.clone());
            }
            Event::Delivered { ids } => {
                for id in ids {
                    if let Some(m) = self.msgs.get_mut(id) {
                        if m.state == "pending" {
                            m.state = "delivered".into();
                        }
                    }
                }
                if ids.iter().any(|id| {
                    self.wake_bindings.get(id).is_some_and(|subscription_id| {
                        self.notification_subscriptions
                            .get(subscription_id)
                            .is_some_and(|subscription| {
                                self.msgs.get(id).is_some_and(|message| {
                                    message.from == "collab-server"
                                        && message.to == subscription.worker_id
                                        && has_current_master_grant(self, &subscription.worker_id)
                                })
                            })
                    })
                }) {
                    crate::server::notification_state::mark_master_wake_delivered(
                        &mut self.master_wake,
                    );
                }
            }
            Event::Acked { ids, consumed_ms } => {
                for id in ids {
                    let message_created_ms = self.msgs.get(id).map(|message| message.created_ms);
                    let message_was_unread = self
                        .msgs
                        .get(id)
                        .is_some_and(|message| message.state != "read");
                    if let Some(m) = self.msgs.get_mut(id) {
                        m.state = "read".into();
                        if message_was_unread
                            && m.from != "collab-server"
                            && m.mtype != "batch-receipt"
                            && self.workers.contains_key(&m.from)
                        {
                            self.pending_batch_receipts
                                .entry(m.from.clone())
                                .or_default()
                                .push(crate::server::mailbox::BatchReceiptEntry {
                                    message_id: m.id.clone(),
                                    recipient: m.to.clone(),
                                    status: "read".into(),
                                    observed_ms: consumed_ms.unwrap_or_else(now_ms),
                                });
                        }
                    }
                    'subscription: {
                        let Some(subscription_id) = self.notification_occurrences.get(id)
                            .map(|occurrence| &occurrence.subscription_id)
                            .or_else(|| self.wake_bindings.get(id))
                            .cloned()
                        else {
                            break 'subscription;
                        };
                        let Some(subscription) =
                            self.notification_subscriptions.get(&subscription_id)
                        else {
                            break 'subscription;
                        };
                        let consumes_on_read = subscription.event != "direct-message"
                            || subscription.trigger_ms.is_some()
                            || !subscription.trigger_times_ms.is_empty()
                            || subscription.interval_ms.is_some();
                        if !consumes_on_read {
                            break 'subscription;
                        }
                        if let Some(consumed) = consume_marked_periodic_goal(
                            subscription,
                            self.notification_occurrences.get(id),
                            message_created_ms,
                            message_was_unread,
                            *consumed_ms,
                        ) {
                            if matches!(consumed.status, SubscriptionConsumptionStatus::Unchanged) {
                                break 'subscription;
                            }
                            let read_time = subscription_read_time(
                                subscription,
                                self.msgs.get(id),
                                *consumed_ms,
                            );
                            self.consume_notification(&subscription_id, read_time);
                            if let Some(occurrence) = self.notification_occurrences.get_mut(id) {
                                occurrence.consumed_ms = *consumed_ms;
                            }
                            break 'subscription;
                        }
                        let fired_count = subscription.fired_count;
                        let read_count = self
                            .wake_bindings
                            .iter()
                            .filter(|(_, bound)| *bound == &subscription_id)
                            .filter(|(message_id, _)| {
                                self.msgs
                                    .get(*message_id)
                                    .is_some_and(|message| message.state == "read")
                            })
                            .count() as u32;
                        // recv records Delivered + Acked without a separate
                        // NotificationConsumed event. Compare durable read
                        // occurrences with the cursor so timer delivery, which
                        // already records NotificationConsumed, remains idempotent.
                        if read_count > fired_count {
                            let read_time = subscription_read_time(
                                subscription,
                                self.msgs.get(id),
                                *consumed_ms,
                            );
                            self.consume_notification(&subscription_id, read_time);
                        }
                    }
                    // recv is the mailbox's only read projection. The read row
                    // stays invisible to inbox and msg until the periodic
                    // retention owner removes it.
                }
            }
            Event::Superseded { ids } => {
                for id in ids {
                    if let Some(m) = self.msgs.get_mut(id) {
                        m.state = "superseded".into();
                        if let Some(occurrence) = self.notification_occurrences.get(id) {
                            if let Some(gate) = self.goal_idle_wake.get_mut(&m.to) {
                                gate.issued.remove(&occurrence.subscription_id);
                            }
                        }
                    }
                }
            }
            Event::LegacyNudged { msg_id } => {
                if let Some(m) = self.msgs.get_mut(msg_id) {
                    m.wake_attempt_count = m.wake_attempt_count.saturating_add(1);
                    m.last_wake_attempt_ms = 0;
                }
            }
            Event::BoardDetailsChanged { task_id, details } => {
                self.board_details.insert(task_id.clone(), details.clone());
            }
            Event::BoardPatrolCancelled { record } => {
                self.cancelled_board_patrol_tasks
                    .insert(record.task_id.clone(), record.clone());
            }
            Event::BoardPatrolRearmed { task_id, owner_key } => {
                if self
                    .cancelled_board_patrol_tasks
                    .get(task_id)
                    .is_some_and(|record| record.owner_key == *owner_key)
                {
                    self.cancelled_board_patrol_tasks.remove(task_id);
                }
            }
            Event::BoardPatrolCancellationCleared { task_id } => {
                self.cancelled_board_patrol_tasks.remove(task_id);
            }
            Event::BoardPatrolGateUpdated { worker_id, gate } => {
                self.board_patrol_gates
                    .insert(worker_id.clone(), gate.clone());
            }
            Event::BoardPatrolNoticeBound { message_id } => {
                self.board_patrol_notice_ids.insert(message_id.clone());
            }
            Event::TaskCreated { task } | Event::TaskUpdated { task } => {
                let cancellation_owner = self
                    .cancelled_board_patrol_tasks
                    .get(&task.id)
                    .map(|record| record.owner_key.clone());
                if task_status_is_terminal(&task.status) {
                    self.cancelled_board_patrol_tasks.remove(&task.id);
                } else if let Some(record_owner) = cancellation_owner {
                    let current_owner = self
                        .task_assignments
                        .get(&task.id)
                        .map(|assignment| assignment.name.clone())
                        .unwrap_or_else(|| task.owner.clone());
                    if record_owner != current_owner {
                        self.cancelled_board_patrol_tasks.remove(&task.id);
                    }
                }
                let known_public = self.workers.contains_key(&task.owner)
                    && !self
                        .subagents
                        .values()
                        .any(|child| child.peer == task.owner);
                match self.board_details.get_mut(&task.id) {
                    Some(details) => details.revision += 1,
                    None => {
                        self.board_details.insert(
                            task.id.clone(),
                            crate::board::BoardTaskDetails::legacy(&task.id, known_public),
                        );
                    }
                }
                self.tasks.insert(task.id.clone(), task.clone());
            }
            Event::NameResolutionCommitted {
                project_scope,
                occupancy,
                assignments,
            } => {
                self.apply_name_resolution(project_scope, occupancy, assignments)?;
            }
            Event::NameOccupancyRevisionRetained {
                project_scope,
                name,
                revision,
            } => {
                self.retain_name_occupancy_revision(project_scope, name, *revision);
            }
            Event::NameReassignmentScheduled {
                project_scope,
                name,
                schedule,
            } => {
                self.name_reassignments
                    .entry(project_scope.clone())
                    .or_default()
                    .insert(name.clone(), schedule.clone());
            }
            Event::NameReassignmentCleared {
                project_scope,
                name,
            } => {
                if let Some(names) = self.name_reassignments.get_mut(project_scope) {
                    names.remove(name);
                    if names.is_empty() {
                        self.name_reassignments.remove(project_scope);
                    }
                }
            }
            Event::TaskAssignmentUpdated { assignment } => {
                self.apply_task_assignment(assignment)?;
                if self
                    .cancelled_board_patrol_tasks
                    .get(&assignment.task_id)
                    .is_some_and(|record| record.owner_key != assignment.name)
                {
                    self.cancelled_board_patrol_tasks
                        .remove(&assignment.task_id);
                }
            }
            Event::NameWorkRolesUpdated {
                project_scope,
                record,
            } => {
                self.name_work_roles
                    .entry(project_scope.clone())
                    .or_default()
                    .insert(record.name.clone(), record.clone());
            }
            Event::WorkflowTemplateUpdated {
                project_scope,
                target,
                entry,
            } => {
                if let Some(entry) = entry {
                    self.workflow_templates
                        .entry(project_scope.clone())
                        .or_default()
                        .insert(target.clone(), entry.clone());
                } else {
                    let empty = match self.workflow_templates.get_mut(project_scope) {
                        Some(targets) => {
                            targets.remove(target);
                            targets.is_empty()
                        }
                        None => false,
                    };
                    if empty {
                        self.workflow_templates.remove(project_scope);
                    }
                }
            }
            Event::ProjectWorkPolicyUpdated { work_kind, policy } => {
                self.project_work_policy
                    .insert(work_kind.clone(), policy.clone());
            }
            Event::AgentPresenceObserved { presence } => {
                self.apply_agent_presence(presence)?;
            }
            Event::AgentActivityObserved { activity } => {
                self.apply_agent_activity(activity)?;
            }
            Event::RexExecutionObserved { worker_id, record } => {
                let matches = self
                    .workers
                    .get(worker_id)
                    .and_then(|worker| worker.transport.as_ref())
                    .is_some_and(|transport| {
                        transport.rex_endpoint.as_ref() == Some(&record.endpoint)
                            && transport.session_id.as_deref()
                                == Some(record.agent_session_id.as_str())
                    });
                if !matches || record.owner.pid == 0 || record.owner.name.trim().is_empty() {
                    return Err("REX_EXECUTION_TARGET_MISMATCH".into());
                }
                self.rex_executions
                    .insert(worker_id.clone(), record.clone());
            }
            Event::TmuxExecutionObserved { worker_id, record } => {
                if !record.matches_state(self, worker_id) {
                    return Err("TMUX_EXECUTION_TARGET_MISMATCH".into());
                }
                self.tmux_executions
                    .insert(worker_id.clone(), record.clone());
            }
            Event::SchedulerAdmission { admission } => {
                self.scheduler_admissions
                    .insert(admission.request_id.clone(), admission.clone());
            }
            Event::SchedulerAdmissionStatus {
                request_id,
                status,
                error,
                updated_ms,
            } => {
                if let Some(admission) = self.scheduler_admissions.get_mut(request_id) {
                    admission.status = status.clone();
                    admission.error = error.clone();
                    admission.updated_ms = *updated_ms;
                }
            }
            Event::TaskLifecycleUpdated { task_id, record } => {
                if let Some(details) = self.board_details.get_mut(task_id) {
                    details.revision += 1;
                }
                self.task_lifecycle.insert(task_id.clone(), record.clone());
            }
            Event::TaskBlockRequestUpdated { request } => {
                self.task_block_requests
                    .insert(request.task_id.clone(), request.clone());
            }
            Event::MergeRequested { request } => {
                self.pending_merges
                    .insert(request.task_id.clone(), request.clone());
            }
            Event::MergeResolved { task_id, .. } => {
                self.pending_merges.remove(task_id);
            }
            Event::CleanupVerified { receipt } => {
                if let Some(details) = self.board_details.get_mut(&receipt.task_id) {
                    details.revision += 1;
                }
                self.cleanup_receipts
                    .insert(receipt.task_id.clone(), receipt.clone());
            }
            Event::CeoGrantSet { grant } => {
                self.ceo_grant = grant.clone();
                // A grant belongs to one CEO identity. Clear only the notice
                // scheduling gate so a reservation made for the previous CEO
                // cannot be reused, while recorded progress, prepared batches
                // and actual-report history remain canonical.
                self.ceo_report_state.notice_gate = Default::default();
            }
            Event::CeoBootstrapSet { record } => {
                self.ceo_bootstraps
                    .insert(record.operation_id.clone(), record.clone());
            }
            Event::CeoProgressRecorded {
                project,
                content,
                urgent,
            } => {
                self.ceo_report_state
                    .record_progress(project.clone(), content.clone(), *urgent);
            }
            Event::CeoReportBatchPrepared {
                batch_id,
                coverage,
                urgent,
            } => {
                self.ceo_report_state
                    .prepare_batch(batch_id.clone(), coverage.clone(), *urgent)
                    .map_err(|error| error.to_string())?;
            }
            Event::CeoReportBatchAcknowledged {
                batch_id,
                reported_ms,
            } => {
                self.ceo_report_state
                    .acknowledge_batch(batch_id, *reported_ms)
                    .map_err(|error| error.to_string())?;
            }
            Event::CeoReportNoticeGateUpdated { gate } => {
                self.ceo_report_state.notice_gate = gate.clone();
            }
            Event::CeoReportStateRestored { report_state } => {
                self.ceo_report_state = report_state.clone();
            }
            Event::MasterAssigned {
                worker_id,
                assigned_by,
                approval,
                assigned_ms,
            } => {
                self.master_worker_id = Some(worker_id.clone());
                self.master_assigned_by = Some(assigned_by.clone());
                self.master_approval = approval.clone();
                self.master_assigned_ms = Some(*assigned_ms);
            }
            Event::WorktreeBound { binding } => {
                self.worktree_bindings
                    .insert(binding.binding_id.clone(), binding.clone());
            }
            Event::TicketPhaseRecorded { phase } => {
                // (task_id, phase, batch) is the unique key; overwrite in place
                // so re-recording one batch never duplicates a queue item.
                if let Some(existing) = self.ticket_phases.iter_mut().find(|existing| {
                    existing.task_id == phase.task_id
                        && existing.phase == phase.phase
                        && existing.batch == phase.batch
                }) {
                    *existing = phase.clone();
                } else {
                    self.ticket_phases.push(phase.clone());
                }
            }
            Event::TicketRotationUpdated { group, slot } => {
                self.ticket_rotation.insert(group.clone(), slot.clone());
            }
            Event::GlobalProjectRegistered { registration } => {
                self.apply_global_event(&GlobalEvent::ProjectRegistered {
                    registration: registration.clone(),
                })?;
            }
            Event::GlobalRuntimeBound { binding } => {
                self.apply_global_event(&GlobalEvent::RuntimeBound {
                    binding: binding.clone(),
                })?;
            }
            Event::GlobalRuntimeExecutionReleased { binding } => {
                let mut next = self.global.clone();
                next.release_runtime_execution(binding)
                    .map_err(|error| format!("global reducer rejected event: {error}"))?;
                next.set_counters(self.sequence, self.revision);
                self.global = next;
            }
            Event::GlobalMasterGranted { grant } => {
                self.apply_global_event(&GlobalEvent::MasterGranted {
                    grant: grant.clone(),
                })?;
            }
            Event::GlobalBootstrapPolicySet { policy } => {
                let project = self
                    .global
                    .projects
                    .entry(policy.project_scope.as_str().to_owned())
                    .or_insert(
                        crate::server::global_state::ProjectState::new(
                            policy.project_scope.clone(),
                        )
                        .map_err(|error| error.to_string())?,
                    );
                project
                    .bootstrap_policies
                    .insert(policy.app_scope_id.as_str().to_owned(), policy.clone());
            }
            Event::GlobalMasterRevoked {
                project_scope,
                binding_id,
            } => {
                let revoked_agent = self
                    .global
                    .lookup_project(project_scope)
                    .and_then(|project| project.runtime_bindings.get(binding_id.as_str()))
                    .map(|binding| binding.agent_id.as_str().to_owned());
                if revoked_agent.as_deref() == self.master_worker_id.as_deref() {
                    self.master_worker_id = None;
                    self.master_assigned_by = None;
                    self.master_approval = None;
                    self.master_assigned_ms = None;
                }
                self.apply_global_event(&GlobalEvent::MasterRevoked {
                    project_scope: project_scope.clone(),
                    binding_id: binding_id.clone(),
                })?;
            }
            Event::GlobalRuntimeBindingRollback {
                failed,
                previous,
                previous_grant,
                previous_worker,
                previous_subscriptions,
            } => {
                let worker_id = failed.agent_id.as_str().to_owned();
                let mut next = self.global.clone();
                next.rollback_runtime_binding(
                    failed.clone(),
                    previous.clone(),
                    previous_grant.clone(),
                )
                .map_err(|error| format!("global reducer rejected event: {error}"))?;
                let failed_is_local_route = failed
                    .session_id
                    .as_ref()
                    .zip(failed.native_thread_id.as_ref())
                    .is_some_and(|(session, thread)| {
                        next.lookup_current_thread_route(session, thread) == Some(failed)
                    });
                if failed_is_local_route {
                    next.retire_current_thread_route(failed.clone())
                        .map_err(|error| {
                            format!("global reducer rejected route rollback: {error}")
                        })?;
                    if let Some(previous) = previous.as_ref() {
                        next.set_current_thread_route(previous.clone())
                            .map_err(|error| {
                                format!("global reducer rejected route restoration: {error}")
                            })?;
                    }
                }
                next.set_counters(self.sequence, self.revision);
                self.global = next;
                if let Some(previous_worker) = previous_worker {
                    self.workers
                        .insert(worker_id.clone(), previous_worker.clone());
                } else {
                    self.workers.remove(&worker_id);
                }
                self.notification_subscriptions
                    .retain(|_, subscription| subscription.worker_id != worker_id);
                for subscription in previous_subscriptions {
                    self.notification_subscriptions
                        .insert(subscription.id.clone(), subscription.clone());
                }
            }
            Event::GlobalCurrentThreadRouteSet { binding } => {
                let mut next = self.global.clone();
                if binding.session_id.is_none() && binding.tmux_endpoint.is_none() {
                    // A thread-only address has no complete session binding.
                    // Keep it in the communication index; identity lookup
                    // still requires an active current map row.
                    next.set_legacy_thread_route(binding.clone())
                        .map_err(|error| {
                            format!("global reducer rejected legacy thread route: {error}")
                        })?;
                } else {
                    next.set_current_thread_route(binding.clone())
                        .map_err(|error| format!("global reducer rejected event: {error}"))?;
                }
                next.set_counters(self.sequence, self.revision);
                self.global = next;
            }
            Event::GlobalCurrentThreadRouteRetired { binding } => {
                let mut next = self.global.clone();
                next.retire_current_thread_route(binding.clone())
                    .map_err(|error| format!("global reducer rejected event: {error}"))?;
                next.set_counters(self.sequence, self.revision);
                self.global = next;
            }
            Event::GlobalCurrentThreadRouteTombstoneSet { tombstone } => {
                let mut next = self.global.clone();
                next.record_current_thread_route_tombstone(tombstone.clone())
                    .map_err(|error| format!("global reducer rejected event: {error}"))?;
                next.set_counters(self.sequence, self.revision);
                self.global = next;
            }
            Event::GlobalRuntimeBindingLedgerClassified { .. }
            | Event::GlobalLedgerScanReceiptRecorded { .. } => {}
        }
        Ok(())
    }

    pub fn apply_global_event(&mut self, event: &GlobalEvent) -> Result<(), String> {
        // GlobalEvent::apply already mutates through the atomic clone-then-commit
        // primitive. A second whole-state clone adds no independent guarantee.
        let sequence = self.sequence;
        let revision = self.revision;
        event
            .clone()
            .apply(&mut self.global)
            .map_err(|error| format!("global reducer rejected event: {error}"))?;
        self.global.set_counters(sequence, revision);
        Ok(())
    }

    pub fn drop_message(&mut self, id: &str) {
        self.msgs.remove(id);
        self.board_patrol_notice_ids.remove(id);
        self.mailbox_name_addresses.remove(id);
        self.mailbox_handoff_wakes.remove(id);
        self.notification_delivery_failures.remove(id);
        self.notification_delivery_accepted.remove(id);
        self.notification_delivery_evidence.remove(id);
        self.notification_delivery_bindings.remove(id);
        self.target_sessions.remove(id);
        self.delivery_modes.remove(id);
        self.delivery_source_threads.remove(id);
        self.wake_bindings.remove(id);
        self.notification_occurrences.remove(id);
        self.channel_envelopes.remove(id);
        self.platform_event_index
            .retain(|_, target| target.local_message_id() != Some(id));
        self.channel_reply_routes.remove(id);
        self.channel_delivery_results.remove(id);
    }

    /// Single retention owner for a mailbox message that may carry federation
    /// metadata. It installs the origin tombstone before dropping the body so a
    /// late retry reports `Expired` instead of `NotSeen`.
    pub fn expire_federated_message(&mut self, id: &str, expired_ms: i64) {
        self.federation.expire(id, expired_ms);
        self.drop_message(id);
    }

    /// Persisted work specialities for one stable name. Session carriers and
    /// transport bindings are deliberately not consulted.
    pub fn name_work_roles(&self, project_scope: &str, name: &str) -> Vec<String> {
        self.name_work_roles
            .get(project_scope)
            .and_then(|names| names.get(name))
            .map(|record| record.work_roles.clone())
            .unwrap_or_default()
    }

    /// Materialize the effective policy for a task that is being published or
    /// explicitly re-applied. Later changes to broader defaults must not mutate
    /// this resolved contract.
    pub fn materialize_work_policy(
        &self,
        work_kind: Option<&str>,
        explicit: &crate::board::WorkPolicy,
    ) -> crate::board::WorkPolicy {
        let mut effective = work_kind
            .and_then(|kind| self.project_work_policy.get(kind))
            .cloned()
            .unwrap_or_default();
        crate::server::overlay_work_policy(&mut effective, explicit);
        effective.work_kind = effective.work_kind.or_else(|| work_kind.map(str::to_owned));
        effective.reviewer_name = None;
        effective
    }

    /// Task contract has already been materialized; read it without resolving
    /// broader defaults again.
    pub fn effective_work_policy(&self, task_id: &str) -> crate::board::WorkPolicy {
        let mut policy = self
            .board_details
            .get(task_id)
            .map(|details| details.work_policy.clone())
            .unwrap_or_default();
        policy.reviewer_name = None;
        policy
    }

    /// One completion projection shared by read-only views and lifecycle write
    /// gates. Legacy tasks with no review-subject revision keep the previous
    /// evidence-based acceptance behavior.
    pub fn delivery_completion_projection(&self, task_id: &str) -> (bool, Vec<String>) {
        let Some(task) = self.tasks.get(task_id) else {
            return (false, vec!["task".into()]);
        };
        let mut missing = Vec::new();
        let Some(lifecycle) = self.task_lifecycle.get(task_id) else {
            return (false, vec!["review".into()]);
        };
        if !crate::server::work_review_valid(self, task_id) {
            missing.push("review".into());
        }
        if lifecycle.delivered_ms.is_none() || lifecycle.delivery_evidence.is_none() {
            missing.push("delivery".into());
        }
        if lifecycle.delivery_kind == TaskDeliveryKind::Code
            && lifecycle.integration_commit.is_none()
        {
            missing.push("integration".into());
        }
        let cleanup_ok = !task.has_owned_resources()
            || self
                .cleanup_receipts
                .get(task_id)
                .is_some_and(|receipt| receipt.verification == CleanupVerification::Verified);
        if !cleanup_ok {
            missing.push("cleanup".into());
        }
        if task.status != "closed" {
            missing.push("close".into());
        }
        if self
            .cleanup_receipts
            .get(task_id)
            .is_some_and(|receipt| receipt.manual_reason.is_some())
        {
            missing.push("manual_termination".into());
        }
        (missing.is_empty(), missing)
    }

    pub fn admission_frozen(&self) -> bool {
        self.pending_project_resets
            .values()
            .any(|clear_local| *clear_local)
    }

    /// Unread (not yet acked) inbox of a worker, oldest first.
    pub fn inbox_of(&self, worker_id: &str) -> Vec<&Message> {
        let current_session = self
            .workers
            .get(worker_id)
            .and_then(|w| w.transport.as_ref())
            .and_then(|t| t.session_id.as_deref());
        let mut v: Vec<&Message> = self
            .msgs
            .values()
            .filter(|m| {
                self.message_receivable_by(worker_id, m)
                    && m.state != "read"
                    && m.state != "superseded"
                    && self.scheduler_message_deliverable(&m.id)
                    && crate::server::timers::queued_task_occurrence_actionable(self, m)
                    && self
                        .target_sessions
                        .get(&m.id)
                        .map(|required| current_session == Some(required.as_str()))
                        .unwrap_or(true)
            })
            .collect();
        v.sort_by_key(|m| m.created_ms);
        v
    }

    pub fn scheduler_message_deliverable(&self, message_id: &str) -> bool {
        !self
            .scheduler_admissions
            .values()
            .any(|admission| admission.message_id == message_id && admission.status == "failed")
    }

    /// One live request per direction during the cooldown window.
    pub fn recent_live_request(
        &self,
        from: &str,
        to: &str,
        now_ms: i64,
    ) -> Option<(&String, &Message)> {
        self.msgs.iter().find(|(_, m)| {
            m.from == from
                && m.to == to
                && m.mtype == "request"
                && m.state != "read"
                && now_ms - m.created_ms < REQUEST_COOLDOWN_MS
        })
    }

    pub fn matching_subscription(
        &self,
        worker_id: &str,
        event: &str,
        subject: Option<&str>,
        now: i64,
    ) -> Option<&NotificationSubscription> {
        self.notification_subscriptions
            .values()
            .filter(|subscription| subscription.matches(worker_id, event, subject, now))
            .min_by_key(|subscription| (subscription.created_ms, subscription.id.as_str()))
    }
}

fn master_wake_snapshot_required(
    accumulator: &crate::server::notification_state::MasterWakeAccumulator,
) -> bool {
    accumulator.generation > 0
        || (!accumulator.delivery_state.is_empty() && accumulator.delivery_state != "clean")
        || accumulator.wake_hold.is_some()
}

#[cfg(test)]
mod board_patrol_state_tests {
    use super::*;

    fn cancel_record(
        task_id: &str,
        owner_key: &str,
    ) -> crate::board_patrol_policy::TaskPatrolCancelRecord {
        crate::board_patrol_policy::TaskPatrolCancelRecord {
            task_id: task_id.into(),
            owner_key: owner_key.into(),
            reason: Some("operator pause".into()),
            resume_condition: Some("operator resume".into()),
            cancelled_ms: 42,
        }
    }

    fn gate(owner_key: &str) -> crate::board_patrol_policy::PeerBoardPatrolGate {
        crate::board_patrol_policy::PeerBoardPatrolGate {
            owner_key: owner_key.into(),
            last_wake_ms: 100,
            last_realtime_idle_since_ms: 90,
            last_wake_tasks: vec!["task-a".into()],
            next_due_ms: 900_100,
            idle_episode_start_ms: None,
            last_poll_idle: false,
        }
    }

    fn unrelated_task() -> TaskRec {
        TaskRec {
            id: "task-unrelated".into(),
            owner: "owner-b".into(),
            created_by: "master".into(),
            feature_id: None,
            worktree_path: None,
            branch: None,
            base_commit: None,
            priority: "p2".into(),
            status: "working".into(),
            next_step: None,
            wait: None,
            isolation_mode: None,
            created_ms: 1,
            updated_ms: 1,
        }
    }

    fn unrelated_message() -> Message {
        Message {
            id: "message-unrelated".into(),
            from: "owner-a".into(),
            to: "owner-b".into(),
            mtype: "request".into(),
            subject: None,
            body: "keep me".into(),
            in_reply_to: None,
            created_ms: 1,
            state: "pending".into(),
            wake_attempt_count: 0,
            last_wake_attempt_ms: 0,
            retry_attempted: false,
        }
    }

    fn current_state_round_trip(state: &State) -> State {
        serde_json::from_slice(&serde_json::to_vec(state).unwrap()).unwrap()
    }

    #[test]
    fn cancellation_and_gate_survive_snapshot_serde_replay_preserving_unrelated_state() {
        let mut state = State::default();
        state.apply(&Event::TaskCreated {
            task: unrelated_task(),
        });
        state.apply(&Event::Sent {
            msg: unrelated_message(),
        });
        state.apply(&Event::BoardPatrolCancelled {
            record: cancel_record("task-a", "owner-a"),
        });
        state.apply(&Event::BoardPatrolGateUpdated {
            worker_id: "worker-a".into(),
            gate: gate("owner-a"),
        });

        let replayed = current_state_round_trip(&state);

        assert_eq!(
            replayed.cancelled_board_patrol_tasks.get("task-a"),
            state.cancelled_board_patrol_tasks.get("task-a")
        );
        assert_eq!(
            replayed.board_patrol_gates.get("worker-a"),
            state.board_patrol_gates.get("worker-a")
        );
        assert_eq!(replayed.tasks["task-unrelated"].id, "task-unrelated");
        assert_eq!(replayed.msgs["message-unrelated"].body, "keep me");
    }

    #[test]
    fn rearm_removes_only_matching_owner() {
        let mut state = State::default();
        state.apply(&Event::BoardPatrolCancelled {
            record: cancel_record("task-a", "owner-a"),
        });

        state.apply(&Event::BoardPatrolRearmed {
            task_id: "task-a".into(),
            owner_key: "owner-b".into(),
        });
        assert!(state.cancelled_board_patrol_tasks.contains_key("task-a"));

        state.apply(&Event::BoardPatrolRearmed {
            task_id: "task-a".into(),
            owner_key: "owner-a".into(),
        });
        assert!(!state.cancelled_board_patrol_tasks.contains_key("task-a"));
    }

    #[test]
    fn explicit_clear_persists_absence_after_replay() {
        let mut state = State::default();
        state.apply(&Event::BoardPatrolCancelled {
            record: cancel_record("task-a", "owner-a"),
        });
        state.apply(&Event::BoardPatrolCancellationCleared {
            task_id: "task-a".into(),
        });

        let replayed = current_state_round_trip(&state);
        assert!(replayed.cancelled_board_patrol_tasks.is_empty());
    }
}

#[cfg(test)]
mod ceo_report_state_wiring_tests {
    use super::*;
    use crate::ceo_report_state::{CeoNoticeGate, CeoProgressContent};
    use std::collections::BTreeMap;

    fn current_state_round_trip(state: &State) -> State {
        serde_json::from_slice(&serde_json::to_vec(state).unwrap()).unwrap()
    }

    fn content(subject: &str, body: &str) -> CeoProgressContent {
        CeoProgressContent::new(subject, body)
    }

    fn coverage(project: &str, revision: u64) -> BTreeMap<String, u64> {
        BTreeMap::from([(project.to_owned(), revision)])
    }

    fn progress(project: &str, body: &str) -> Event {
        Event::CeoProgressRecorded {
            project: project.into(),
            content: content("progress", body),
            urgent: false,
        }
    }

    fn prepared(batch_id: &str, project: &str, revision: u64) -> Event {
        Event::CeoReportBatchPrepared {
            batch_id: batch_id.into(),
            coverage: coverage(project, revision),
            urgent: false,
        }
    }

    fn acknowledged(batch_id: &str, reported_ms: u64) -> Event {
        Event::CeoReportBatchAcknowledged {
            batch_id: batch_id.into(),
            reported_ms,
        }
    }

    fn ceo_grant(workspace: &str) -> crate::ceo::CeoGrant {
        crate::ceo::CeoGrant {
            workspace: workspace.into(),
            app_scope_id: "app".into(),
            name: "CEO".into(),
            granted_by: "user".into(),
            approval: "approved".into(),
            granted_ms: 1,
        }
    }

    fn expected_notice_gate(next_due_ms: u64, urgent_generation_seen: u64) -> CeoNoticeGate {
        CeoNoticeGate {
            next_due_ms,
            urgent_generation_seen,
            pending_message_id: Some("notice-reserved".into()),
            pending_worker_id: Some("ceo-worker".into()),
        }
    }

    fn notice_gate(next_due_ms: u64, urgent_generation_seen: u64) -> Event {
        Event::CeoReportNoticeGateUpdated {
            gate: expected_notice_gate(next_due_ms, urgent_generation_seen),
        }
    }

    fn assert_report_history_preserved(state: &State) {
        assert_eq!(
            state
                .ceo_report_state
                .pending_revision("proj-a")
                .expect("progress survives grant change")
                .revision,
            3
        );
        assert_eq!(state.ceo_report_state.batch_count(), 1);
        assert_eq!(
            state.ceo_report_state.batches["batch-2"].coverage,
            coverage("proj-a", 3)
        );
        assert_eq!(
            state.ceo_report_state.last_actual_report_ms(),
            Some(1_000),
            "grant change must keep actual-report history"
        );
    }

    #[test]
    fn progress_and_prepare_survive_snapshot_serde_replay_without_ack() {
        let mut state = State::default();
        state.apply(&progress("proj-a", "first"));
        state.apply(&prepared("batch-1", "proj-a", 1));

        let replayed = current_state_round_trip(&state);

        let pending = replayed
            .ceo_report_state
            .pending_revision("proj-a")
            .expect("pending revision survives replay");
        assert_eq!(pending.revision, 1);
        assert_eq!(pending.content, content("progress", "first"));
        assert_eq!(replayed.ceo_report_state.batch_count(), 1);
        assert_eq!(
            replayed.ceo_report_state.batches["batch-1"].coverage,
            coverage("proj-a", 1)
        );
        assert_eq!(replayed.ceo_report_state.last_actual_report_ms(), None);
        assert_eq!(
            replayed.ceo_report_state.projects["proj-a"].reported_revision,
            0
        );
    }

    #[test]
    fn ack_of_superseded_revision_keeps_later_pending_and_replay_time_then_rejects_ack() {
        let mut state = State::default();
        state.apply(&progress("proj-a", "revision one"));
        state.apply(&prepared("batch-1", "proj-a", 1));
        // A newer same-project revision exists before the acknowledgement.
        state.apply(&progress("proj-a", "revision two"));
        state.apply(&acknowledged("batch-1", 1_000));

        assert_eq!(state.ceo_report_state.last_actual_report_ms(), Some(1_000));
        assert_eq!(
            state
                .ceo_report_state
                .pending_revision("proj-a")
                .expect("revision two stays pending live")
                .revision,
            2
        );

        let mut replayed = current_state_round_trip(&state);
        assert_eq!(
            replayed
                .ceo_report_state
                .pending_revision("proj-a")
                .expect("revision two stays pending after replay")
                .revision,
            2
        );
        assert_eq!(
            replayed.ceo_report_state.last_actual_report_ms(),
            Some(1_000)
        );

        // Unknown and repeated acknowledgements are explicit errors and do not
        // advance the declared report time or change pending progress.
        assert!(replayed
            .apply_checked(&acknowledged("missing-batch", 9_000))
            .is_err());
        assert_eq!(
            replayed.ceo_report_state.last_actual_report_ms(),
            Some(1_000)
        );
        assert!(replayed
            .apply_checked(&acknowledged("batch-1", 9_000))
            .is_err());
        assert_eq!(
            replayed.ceo_report_state.last_actual_report_ms(),
            Some(1_000)
        );
        assert_eq!(
            replayed
                .ceo_report_state
                .pending_revision("proj-a")
                .expect("revision two still pending")
                .revision,
            2
        );
    }

    #[test]
    fn current_report_state_survives_without_a_ceo_grant() {
        let mut cleared_grant = State::default();
        cleared_grant.apply(&Event::CeoGrantSet {
            grant: Some(crate::ceo::CeoGrant {
                workspace: "/workspace".into(),
                app_scope_id: "app".into(),
                name: "CEO".into(),
                granted_by: "user".into(),
                approval: "approved".into(),
                granted_ms: 1,
            }),
        });
        cleared_grant.apply(&Event::CeoGrantSet { grant: None });
        assert!(cleared_grant.ceo_grant.is_none());

        cleared_grant.apply(&progress("project-after-revoke", "retained"));
        let current = current_state_round_trip(&cleared_grant);
        assert!(current.ceo_grant.is_none());
        assert!(current
            .ceo_report_state
            .pending_revision("project-after-revoke")
            .is_some());
    }

    #[test]
    fn notice_gate_reservation_and_urgent_generation_survive_snapshot_replay() {
        let mut state = State::default();
        state.apply(&Event::CeoGrantSet {
            grant: Some(ceo_grant("/workspace-a")),
        });
        state.apply(&Event::CeoProgressRecorded {
            project: "proj-a".into(),
            content: content("progress", "urgent"),
            urgent: true,
        });
        state.apply(&notice_gate(900_000, 1));

        let replayed = current_state_round_trip(&state);

        assert_eq!(
            replayed.ceo_report_state.notice_gate,
            expected_notice_gate(900_000, 1)
        );
        assert_eq!(replayed.ceo_report_state.urgent_generation, 1);
        assert!(replayed
            .ceo_report_state
            .pending_revision("proj-a")
            .is_some());
    }

    #[test]
    fn nondefault_notice_gate_replays_without_grant_or_pending_progress() {
        let mut state = State::default();
        state.apply(&notice_gate(450_000, 7));

        assert!(state.ceo_grant.is_none());
        assert!(state.ceo_report_state.pending_revisions().is_empty());
        assert_eq!(state.ceo_report_state.batch_count(), 0);
        assert_eq!(state.ceo_report_state.last_actual_report_ms(), None);
        let replayed = current_state_round_trip(&state);
        assert_eq!(
            replayed.ceo_report_state.notice_gate,
            expected_notice_gate(450_000, 7)
        );
    }

    #[test]
    fn grant_replace_and_clear_reset_only_notice_gate() {
        let mut state = State::default();
        state.apply(&Event::CeoGrantSet {
            grant: Some(ceo_grant("/workspace-a")),
        });
        state.apply(&progress("proj-a", "one"));
        state.apply(&progress("proj-a", "two"));
        state.apply(&prepared("batch-1", "proj-a", 2));
        state.apply(&acknowledged("batch-1", 1_000));
        state.apply(&progress("proj-a", "three"));
        state.apply(&prepared("batch-2", "proj-a", 3));
        state.apply(&notice_gate(900_000, 0));

        state.apply(&Event::CeoGrantSet {
            grant: Some(ceo_grant("/workspace-b")),
        });
        assert_eq!(state.ceo_report_state.notice_gate, CeoNoticeGate::default());
        assert_report_history_preserved(&state);

        state.apply(&notice_gate(1_800_000, 0));
        state.apply(&Event::CeoGrantSet { grant: None });
        assert_eq!(state.ceo_report_state.notice_gate, CeoNoticeGate::default());
        assert_report_history_preserved(&state);

        let replayed = current_state_round_trip(&state);
        assert_eq!(
            replayed.ceo_report_state.notice_gate,
            CeoNoticeGate::default()
        );
        assert_report_history_preserved(&replayed);
    }
}
