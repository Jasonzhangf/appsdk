pub(crate) fn load_host_route_records(path: &Path) -> Result<Vec<HostRouteRecord>, String> {
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("HOST_ROUTE_READ_FAILED: {error}")),
    };
    let records: Vec<HostRouteRecord> = serde_json::from_str(&content)
        .map_err(|error| format!("HOST_ROUTE_DECODE_FAILED: {error}"))?;
    let mut seen_keys = std::collections::BTreeMap::<RouteKey, usize>::new();
    let mut seen_storage_roots = std::collections::BTreeMap::<String, (RouteKey, usize)>::new();
    for (index, record) in records.iter().enumerate() {
        let key = (record.app_scope_id.clone(), record.project_scope.clone());
        if let Some(previous_line) = seen_keys.insert(key.clone(), index + 1) {
            return Err(format!(
                "HOST_ROUTE_INVALID: duplicate route key ({}, {}) at rows {} and {}",
                key.0,
                key.1,
                previous_line,
                index + 1
            ));
        }
        if let Some((previous_key, previous_line)) =
            seen_storage_roots.insert(record.storage_root.clone(), (key.clone(), index + 1))
        {
            return Err(format!(
                "HOST_ROUTE_INVALID: duplicate runtime storage root {} for routes ({}, {}) and ({}, {}) at rows {} and {}",
                record.storage_root,
                previous_key.0,
                previous_key.1,
                key.0,
                key.1,
                previous_line,
                index + 1
            ));
        }
    }
    Ok(records)
}

pub(crate) fn validate_host_route_record(
    record: &HostRouteRecord,
    host_paths: &HostPaths,
) -> Result<(RouteKey, PathBuf, PathBuf), String> {
    let app_scope = AppServerId::new(record.app_scope_id.clone())
        .map_err(|error| format!("HOST_ROUTE_REPLAY_FAILED: app scope: {error}"))?;
    let project_scope = ProjectScopeId::new(record.project_scope.clone())
        .map_err(|error| format!("HOST_ROUTE_REPLAY_FAILED: project scope: {error}"))?;
    let root = std::fs::canonicalize(&record.canonical_root).map_err(|error| {
        format!(
            "HOST_ROUTE_REPLAY_FAILED: canonical root {}: {error}",
            record.canonical_root
        )
    })?;
    let expected_root = std::fs::canonicalize(project_scope.as_str()).map_err(|error| {
        format!(
            "HOST_ROUTE_REPLAY_FAILED: canonical project scope {}: {error}",
            project_scope.as_str()
        )
    })?;
    if root != expected_root {
        return Err(
            "HOST_ROUTE_REPLAY_FAILED: route project scope does not match canonical root".into(),
        );
    }
    let storage_root = PathBuf::from(&record.storage_root);
    let storage_root = validate_runtime_storage_root(
        &root,
        &storage_root,
        host_paths.state_root(),
        "HOST_ROUTE_REPLAY_FAILED",
    )?;
    let central = host_paths.app_storage_root(project_scope.as_str(), app_scope.as_str());
    let central = storage_owner_path(&central)
        .map_err(|error| format!("HOST_ROUTE_REPLAY_FAILED: central storage owner: {error}"))?;
    if storage_root == central {
        return Ok((
            (
                app_scope.as_str().to_owned(),
                project_scope.as_str().to_owned(),
            ),
            root,
            storage_root,
        ));
    }
    let legacy_first = storage_root == root;
    let legacy_secondary = storage_root
        == storage_owner_path(&app_scope_storage_path(&root, app_scope.as_str()))
            .map_err(|error| format!("HOST_ROUTE_REPLAY_FAILED: legacy app storage: {error}"))?;
    if !legacy_first && !legacy_secondary {
        return Err(format!(
            "HOST_ROUTE_REPLAY_FAILED: runtime storage root {} is outside both central project storage {} and legacy project storage",
            storage_root.display(),
            central.display()
        ));
    }
    Ok((
        (
            app_scope.as_str().to_owned(),
            project_scope.as_str().to_owned(),
        ),
        root,
        storage_root,
    ))
}

fn route_record_is_replayable(record: &HostRouteRecord) -> Result<bool, String> {
    match std::fs::canonicalize(&record.canonical_root) {
        Ok(root) => Ok(root.join(".agent-collab").is_dir()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!(
            "HOST_ROUTE_REPLAY_FAILED: canonical root {}: {error}",
            record.canonical_root
        )),
    }
}

pub(crate) fn purge_expired_storage(server: &Server, now: i64) -> usize {
    if server.state.lock().unwrap().admission_frozen() {
        return 0;
    }
    let cutoff = server.config.retention.cutoff_ms(now);
    let mut st = server.state.lock().unwrap();
    let expired: Vec<String> = st
        .msgs
        .values()
        .filter(|message| message.created_ms <= cutoff && message.state == "read")
        .map(|message| message.id.clone())
        .collect();
    if expired.is_empty() {
        return 0;
    }
    let mut candidate = st.clone();
    for id in &expired {
        candidate.expire_federated_message(id, now);
    }
    if let Err(error) = candidate.advance_version() {
        server.report_state_error(&notification_contract::MutationError::InvalidState(error));
        return 0;
    }
    match server.publish_current_state(&mut st, candidate) {
        Ok(_) => expired.len(),
        Err(error) => {
            server.report_state_error(&error);
            0
        }
    }
}

pub fn gen_msg_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("m{}-{}", now_ms(), n)
}

fn worktree_binding_for_task(server: &Server, task: &TaskRec) -> Option<WorktreeBinding> {
    let worktree_root = task.worktree_path.as_ref()?.clone();
    let owning_project_scope = server.root.to_str()?.to_owned();
    Some(WorktreeBinding {
        worktree_root,
        owning_project_scope,
        task_id: task.id.clone(),
        owner_agent_id: task.owner.clone(),
        binding_id: format!("binding-task-{}", task.id),
        base_commit: task.base_commit.clone().unwrap_or_default(),
        isolation_mode: Some(task.isolation_mode_value()),
    })
}

/// Normalize every whitespace-delimited token in a handoff body to its
/// leading path substring.  Relative (`playground/...`, `./...`, `../...`),
/// absolute, markdown link (`[x](/abs/...)`), and parenthesized forms all
/// reduce to the same candidate here; tokens with no path separator are prose
/// and are skipped.
fn handoff_referenced_paths(body: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for token in body.split_whitespace() {
        let token = token.trim_matches(|c: char| {
            matches!(
                c,
                '`' | '"' | '\'' | '(' | ')' | '[' | ']' | ',' | ';' | ':'
            )
        });
        // A markdown link carries its path after `](`; the label itself is
        // prose, so only the target is inspected.
        let token = match token.find("](") {
            Some(index) => &token[index + 2..],
            None => token,
        };
        // Keep relative references intact, including spellings that do not
        // start with `playground/`.  Resolving them against the project root
        // is what binds them to project-owned worktree identity; collapsing
        // them to their first separator would silently relocate `./x` to `/x`.
        let candidate = if token.starts_with("./") || token.starts_with("../") {
            token
        } else if token.to_ascii_lowercase().starts_with("playground/") {
            token
        } else {
            let Some(start) = token.find('/') else {
                continue;
            };
            &token[start..]
        };
        let candidate = candidate.trim_end_matches(|c: char| {
            matches!(
                c,
                '.' | ',' | ';' | ':' | ')' | ']' | '}' | '\'' | '"' | '`'
            )
        });
        if candidate.len() <= 1 {
            continue;
        }
        if !paths.iter().any(|existing| existing == candidate) {
            paths.push(candidate.to_owned());
        }
    }
    paths
}

/// Resolve a handoff reference to a project worktree, if it is one.  Ownership
/// is bound to project identity only: the reference must live under this
/// project's playground or match a registered task worktree exactly.  A path
/// leaf is never evidence of ownership, so an unrelated absolute path or a
/// prose URL that merely ends in a worktree-like segment is not our business
/// and never fails a send.
fn handoff_worktree_reference(server: &Server, state: &State, candidate: &str) -> Option<PathBuf> {
    let playground = server.root.join("playground");
    let raw = Path::new(candidate);
    let absolute = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        server.root.join(raw)
    };
    let normalized = normalize_path_lexically(&absolute);
    let playground_normalized = normalize_path_lexically(&playground);
    if normalized.starts_with(&playground_normalized) {
        return Some(normalized);
    }
    for task in state.tasks.values() {
        let Some(registered) = task.worktree_path.as_deref() else {
            continue;
        };
        if is_layerfs_workspace(registered) {
            continue;
        }
        // A registered worktree path is project-scoped, so a relative spelling
        // resolves against the owning project root before equality is tested.
        let registered = Path::new(registered);
        let registered = if registered.is_absolute() {
            registered.to_path_buf()
        } else {
            server.root.join(registered)
        };
        let registered = normalize_path_lexically(&registered);
        if normalized == registered {
            return Some(normalized);
        }
    }
    None
}

/// Resolve a path with `.`/`..` collapsed so containment checks do not
/// depend on the path already existing.
fn normalize_path_lexically(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn handoff_unresolved_recipient(to: &str) -> (String, serde_json::Value) {
    (
        format!("HANDOFF_TARGET_UNRESOLVED: recipient {to} not registered"),
        json!({
            "error_code": "HANDOFF_TARGET_UNRESOLVED",
            "unresolved": {"kind": "recipient", "value": to},
            "recipient": to,
            "reason": "recipient_not_registered",
            "recorded": false,
        }),
    )
}

/// Validate a handoff path reference before any durable record is written.
/// Every worktree this send actually references must still exist; otherwise
/// the caller gets a typed error naming the unresolved target instead of
/// being told the handoff was recorded.
fn resolve_handoff_target(
    server: &Server,
    state: &State,
    to: &str,
    body: &str,
) -> Result<(), (String, serde_json::Value)> {
    for candidate in handoff_referenced_paths(body) {
        let Some(path) = handoff_worktree_reference(server, state, &candidate) else {
            continue;
        };
        if !path.exists() {
            return Err((
                format!(
                    "HANDOFF_TARGET_UNRESOLVED: worktree {} does not exist",
                    path.display()
                ),
                json!({
                    "error_code": "HANDOFF_TARGET_UNRESOLVED",
                    "unresolved": {"kind": "worktree", "value": path.display().to_string()},
                    "recipient": to,
                    "reason": "worktree_path_missing",
                    "recorded": false,
                }),
            ));
        }
    }
    Ok(())
}

fn iso(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|d| d.to_rfc3339())
        .unwrap_or_default()
}

fn retarget_owned_notification_events(
    state: &State,
    worker_id: &str,
    transport: &SelectedTransport,
    now: i64,
) -> Vec<Event> {
    let Some(target) = notification_target(transport).map(|target| target.into_owned()) else {
        return Vec::new();
    };
    let default_id = default_direct_message_id(worker_id);
    state
        .notification_subscriptions
        .values()
        .filter(|subscription| {
            let recoverable = subscription.worker_id == worker_id
                && subscription.id != default_id
                && subscription.expires_ms > now
                && matches!(subscription.status.as_str(), "armed" | "transport-lost")
                && (subscription.status == "transport-lost"
                    || subscription.method != transport.kind.as_str()
                    || subscription.target != target);
            let cancelled_project_patrol = subscription.worker_id == worker_id
                && subscription.id != default_id
                && crate::server::is_exact_project_patrol(subscription)
                && subscription.status == "cancelled"
                && (subscription.method != transport.kind.as_str()
                    || subscription.target != target);
            recoverable || cancelled_project_patrol
        })
        .map(|subscription| {
            let mut subscription = subscription.clone();
            subscription.method = transport.kind.as_str().to_owned();
            subscription.target = target.clone();
            if subscription.status != "cancelled" {
                subscription.status = "armed".into();
                subscription.status_reason = None;
            }
            subscription.updated_ms = now;
            Event::NotificationSubscribed { subscription }
        })
        .collect()
}

fn default_direct_message_events(
    state: &State,
    worker_id: &str,
    transport: &SelectedTransport,
    now: i64,
) -> Vec<Event> {
    let mut events = Vec::new();
    let default_id = default_direct_message_id(worker_id);
    let mut pending_direct_message_ids = std::collections::BTreeSet::new();
    // The default lease is daemon-owned. Historical cancellation is repaired
    // from the current registered transport; only finite schedule occurrences
    // carry agent-controlled termination.
    for message in state.msgs.values() {
        if message.to != worker_id || message.mtype != "notify" || message.state != "pending" {
            continue;
        }
        if message.wake_attempt_count > 0
            || message.retry_attempted
            || state
                .notification_delivery_accepted
                .contains_key(&message.id)
            || state
                .notification_delivery_failures
                .contains_key(&message.id)
        {
            continue;
        }
        match state.wake_bindings.get(&message.id) {
            None => {
                pending_direct_message_ids.insert(message.id.clone());
            }
            Some(binding_id) => {
                let binding = state.notification_subscriptions.get(binding_id);
                match binding {
                    Some(binding)
                        if binding.worker_id == worker_id
                            && binding.event == "direct-message"
                            && binding.status == "armed"
                            && binding.expires_ms > now
                            && binding.id == default_id => {}
                    Some(binding)
                        if binding.worker_id == worker_id
                            && binding.event == "direct-message"
                            && binding.status == "armed"
                            && binding.expires_ms > now =>
                    {
                        pending_direct_message_ids.insert(message.id.clone());
                    }
                    Some(binding) => {
                        // A message bound to a finite schedule keeps its
                        // scheduler ownership. `mtype == "notify"` alone does
                        // not make it ordinary payload, and the subject is
                        // user-controlled public text rather than a termination
                        // marker.
                        if binding.event != "direct-message" {
                            continue;
                        }
                        pending_direct_message_ids.insert(message.id.clone());
                    }
                    None => {
                        pending_direct_message_ids.insert(message.id.clone());
                    }
                }
            }
        }
    }
    let refresh_after_ms = DEFAULT_DIRECT_MESSAGE_TTL_SECONDS as i64 * 1000 / 2;
    let mut current_is_fresh = false;
    let mut current_is_armed = false;
    let mut refresh_due = false;
    for subscription in state.notification_subscriptions.values().filter(|sub| {
        sub.worker_id == worker_id && sub.event == "direct-message" && sub.status == "armed"
    }) {
        if subscription.id == default_id {
            current_is_armed = true;
            if subscription_matches_transport(subscription, transport) {
                current_is_fresh = true;
                refresh_due = subscription.expires_ms - now < refresh_after_ms;
            }
            continue;
        }
        events.push(Event::NotificationStatus {
            subscription_id: subscription.id.clone(),
            status: "rebound".into(),
            updated_ms: now,
        });
        for (message_id, bound_subscription) in &state.wake_bindings {
            if bound_subscription == &subscription.id
                && state
                    .msgs
                    .get(message_id)
                    .is_some_and(|message| message.state == "pending")
            {
                pending_direct_message_ids.insert(message_id.clone());
            }
        }
    }
    if current_is_fresh {
        if refresh_due {
            let Some(thread_id) = notification_target(transport) else {
                return events;
            };
            events.push(Event::NotificationSubscribed {
                subscription: NotificationSubscription {
                    id: default_id.clone(),
                    worker_id: worker_id.into(),
                    event: "direct-message".into(),
                    subject: None,
                    target: thread_id.into_owned(),
                    method: transport.kind.as_str().into(),
                    trigger_ms: None,
                    trigger_times_ms: Vec::new(),
                    interval_ms: None,
                    repeat_count: 1,
                    fired_count: 0,
                    expires_ms: now
                        .saturating_add(DEFAULT_DIRECT_MESSAGE_TTL_SECONDS as i64 * 1000),
                    status: "armed".into(),
                    created_ms: now,
                    updated_ms: now,
                    status_reason: None,
                    patrol_idle_since_ms: None,
                    patrol_last_push_ms: 0,
                    periodic_declared: false,
                    goal_content: None,
                },
            });
        }
        for message_id in std::mem::take(&mut pending_direct_message_ids).into_iter() {
            events.push(Event::WakeBound {
                message_id,
                subscription_id: default_id.clone(),
            });
        }
        return events;
    }
    // The default lease is system-owned and must follow the registered
    // transport. Commit the current subscription before replacing a
    // retired target so upgrades cannot leave the peer permanently unwoken.
    if current_is_armed {
        let Some(thread_id) = notification_target(transport) else {
            return events;
        };
        events.push(Event::NotificationStatus {
            subscription_id: default_id.clone(),
            status: "transport-lost".into(),
            updated_ms: now,
        });
        events.push(Event::NotificationSubscribed {
            subscription: NotificationSubscription {
                id: default_id.clone(),
                worker_id: worker_id.into(),
                event: "direct-message".into(),
                subject: None,
                target: thread_id.into_owned(),
                method: transport.kind.as_str().into(),
                trigger_ms: None,
                trigger_times_ms: Vec::new(),
                interval_ms: None,
                repeat_count: 1,
                fired_count: 0,
                expires_ms: now.saturating_add(DEFAULT_DIRECT_MESSAGE_TTL_SECONDS as i64 * 1000),
                status: "armed".into(),
                created_ms: now,
                updated_ms: now,
                status_reason: None,
                patrol_idle_since_ms: None,
                patrol_last_push_ms: 0,
                periodic_declared: false,
                goal_content: None,
            },
        });
        for message_id in std::mem::take(&mut pending_direct_message_ids).into_iter() {
            events.push(Event::WakeBound {
                message_id,
                subscription_id: default_id.clone(),
            });
        }
        return events;
    }
    let Some(thread_id) = notification_target(transport) else {
        return events;
    };
    events.push(Event::NotificationSubscribed {
        subscription: NotificationSubscription {
            id: default_id.clone(),
            worker_id: worker_id.into(),
            event: "direct-message".into(),
            subject: None,
            target: thread_id.into_owned(),
            method: transport.kind.as_str().into(),
            trigger_ms: None,
            trigger_times_ms: Vec::new(),
            interval_ms: None,
            repeat_count: 1,
            fired_count: 0,
            expires_ms: now.saturating_add(DEFAULT_DIRECT_MESSAGE_TTL_SECONDS as i64 * 1000),
            status: "armed".into(),
            created_ms: now,
            updated_ms: now,
            status_reason: None,
            patrol_idle_since_ms: None,
            patrol_last_push_ms: 0,
            periodic_declared: false,
            goal_content: None,
        },
    });
    for message_id in std::mem::take(&mut pending_direct_message_ids).into_iter() {
        events.push(Event::WakeBound {
            message_id,
            subscription_id: default_id.clone(),
        });
    }
    events
}

fn registered_peer_default_events(state: &State, now: i64) -> Vec<Event> {
    let mut workers = state.workers.values().collect::<Vec<_>>();
    workers.sort_by_key(|worker| worker.id.as_str());
    workers
        .into_iter()
        .filter_map(|worker| {
            selected_transport_for_worker(worker).map(|transport| (worker.id.as_str(), transport))
        })
        .flat_map(|(worker_id, transport)| {
            default_direct_message_events(state, worker_id, &transport, now)
        })
        .collect()
}

fn restore_registered_peer_default_leases(server: &Server) {
    restore_registered_peer_default_leases_at(server, now_ms());
}

fn restore_registered_peer_default_leases_at(server: &Server, now: i64) {
    let events = {
        let state = server.state.lock().unwrap();
        registered_peer_default_events(&state, now)
    };
    if !events.is_empty() {
        server.commit(&events);
    }
}

pub(crate) fn selected_transport_for_worker(worker: &WorkerRec) -> Option<SelectedTransport> {
    worker.transport.clone()
}

pub(crate) fn notification_target(
    transport: &SelectedTransport,
) -> Option<std::borrow::Cow<'_, str>> {
    match transport.kind {
        TransportKind::Tmux => transport
            .thread_id
            .as_deref()
            .or_else(|| {
                transport
                    .tmux_endpoint
                    .as_ref()
                    .map(|endpoint| endpoint.pane_id.as_str())
            })
            .map(std::borrow::Cow::Borrowed),
        // Rex is addressed by its full service-scoped terminal target. The
        // compact JSON array keeps the server and session/block boundary
        // visible in the subscription target instead of borrowing thread_id.
        TransportKind::Rex => transport.rex_endpoint.as_ref().map(|endpoint| {
            std::borrow::Cow::Owned(
                serde_json::json!([
                    endpoint.server.as_str(),
                    endpoint.session_id.as_str(),
                    endpoint.block_id.as_str(),
                ])
                .to_string(),
            )
        }),
        _ => transport
            .thread_id
            .as_deref()
            .map(std::borrow::Cow::Borrowed),
    }
}

// Preserve the existing status fields even when the registered owner
// currently has no delivery address.
fn notification_route_projection(worker: &WorkerRec) -> (String, String) {
    selected_transport_for_worker(worker)
        .and_then(|transport| {
            Some((
                transport.kind.as_str().to_owned(),
                notification_target(&transport)?.into_owned(),
            ))
        })
        .unwrap_or_default()
}

fn subscription_matches_transport(
    subscription: &NotificationSubscription,
    transport: &SelectedTransport,
) -> bool {
    subscription.method == transport.kind.as_str()
        && notification_target(transport)
            .is_some_and(|target| subscription.target == target.as_ref())
}

fn subscription_can_use_current_transport(
    subscription: &NotificationSubscription,
    transport: &SelectedTransport,
) -> bool {
    // Only the daemon-managed direct message lease has a transport-specific
    // admission contract. Business subscriptions use the current holder's
    // authorized transport even when their compatibility fields are stale.
    subscription.id != default_direct_message_id(&subscription.worker_id)
        || subscription_matches_transport(subscription, transport)
}

fn attempt_tmux_notification_with_at(
    server: &Server,
    message_id: &str,
    subscription_id: &str,
    recipient: &str,
    transport: &SelectedTransport,
    source_thread_id: Option<&str>,
    delay: i64,
    explicit: bool,
    now: i64,
    explicit_retry: bool,
    deliver: &dyn Fn(
        &SelectedTransport,
        Option<&str>,
        &str,
        &str,
        NotificationDispatchContext,
        &str,
    ) -> Result<serde_json::Value, String>,
) -> NotificationAttempt {
    attempt_tmux_notification_with_retry(
        server,
        message_id,
        subscription_id,
        recipient,
        transport,
        source_thread_id,
        delay,
        explicit,
        now,
        false,
        explicit_retry,
        false,
        deliver,
    )
}

fn notification_transport_method(transport: &SelectedTransport) -> &'static str {
    transport.kind.as_str()
}

/// Uppercase transport tag for wake log lines. Single owner: the wake paths
/// used to inline this mapping twice, which is exactly how a new transport
/// kind ends up labelled wrong in one of them.
fn transport_log_label(transport: &SelectedTransport) -> &'static str {
    match transport.kind {
        TransportKind::DesktopBridge => "DESKTOP_BRIDGE",
        TransportKind::Tmux => "TMUX",
        TransportKind::AppServer => "APPSERVER",
        TransportKind::Dsh => "DSH",
        TransportKind::Rex => "REX",
    }
}

/// An automatic continuation needs a virgin message or proof of non-submission.
fn can_resume_notification(state: &State, message: &Message) -> bool {
    notification_reconnect_pending(state, message)
        || (message.wake_attempt_count == 0
            && message.last_wake_attempt_ms == 0
            && !message.retry_attempted
            && !state
                .notification_delivery_accepted
                .contains_key(&message.id)
            && state
                .notification_delivery_failures
                .get(&message.id)
                .is_none_or(|failure| {
                    failure.operation == "notification.not_attempted" && failure.retryable
                }))
}

/// Reconnect retries require proof from the most recent attempt.
fn notification_reconnect_pending(state: &State, message: &crate::server::state::Message) -> bool {
    message.state == "pending"
        && !state
            .notification_delivery_accepted
            .contains_key(&message.id)
        && state
            .notification_delivery_failures
            .get(&message.id)
            .is_some_and(|failure| {
                failure.retryable
                    && failure.failed_ms == message.last_wake_attempt_ms
                    && failure.resume_on_reconnect.unwrap_or_else(|| {
                        crate::client::adapters::AdapterError::notification_waits_for_reconnect(
                            &failure.error,
                        )
                    })
            })
}

fn notification_method_for_worker(state: &State, worker_id: &str) -> &'static str {
    state
        .workers
        .get(worker_id)
        .and_then(selected_transport_for_worker)
        .map(|transport| notification_transport_method(&transport))
        .unwrap_or("tmux")
}

fn invitation_matches_selected_binding(
    invitation: &crate::board::BoardInvitation,
    selected: Option<&notification_contract::SelectedDeliveryBinding>,
) -> bool {
    selected.is_some_and(|selected| {
        selected.binding.binding_id.as_str() == invitation.binding_id
            && (!invitation.one_shot
                || selected.binding_generation == invitation.binding_generation)
    })
}

fn stale_one_shot_invitation(
    state: &State,
    message: &crate::server::state::Message,
    selected: Option<&notification_contract::SelectedDeliveryBinding>,
) -> bool {
    board_invitation_for_message(state, message).is_some_and(|invitation| {
        invitation.one_shot
            && (invitation.peer_id != message.to
                || !invitation_matches_selected_binding(invitation, selected))
    })
}

fn select_current_rex_delivery_binding(
    control: &binding_slot::BindingControlSet,
    route: Option<&RouteScope>,
    recipient: &str,
    proposed: &SelectedTransport,
) -> Result<notification_contract::SelectedDeliveryBinding, String> {
    let Some(route) = route else {
        return Err("REX_CURRENT_BINDING_MISSING: recipient route is unavailable".into());
    };
    let slot = control
        .current_for_worker(&route.project_scope_id, &route.app_scope_id, recipient)?
        .ok_or_else(|| {
            format!("REX_CURRENT_BINDING_MISSING: {recipient} has no current Rex binding")
        })?;
    let selected = notification_contract::SelectedDeliveryBinding::from_slot(slot)
        .ok_or_else(|| format!("REX_CURRENT_BINDING_MISSING: {recipient} has no active binding"))?;
    let endpoint = selected
        .transport
        .rex_endpoint
        .as_ref()
        .filter(|endpoint| {
            !endpoint.server.trim().is_empty()
                && !endpoint.session_id.trim().is_empty()
                && !endpoint.block_id.trim().is_empty()
        })
        .ok_or_else(|| {
            format!("REX_CURRENT_BINDING_CHANGED: {recipient} has an incomplete Rex endpoint")
        })?;
    if selected.transport.kind != TransportKind::Rex
        || selected.binding.agent_id.as_str() != recipient
        || selected.binding.project_scope != route.project_scope_id
        || selected.binding.app_scope_id != route.app_scope_id
        || selected.transport != *proposed
    {
        return Err(format!(
            "REX_CURRENT_BINDING_CHANGED: cached transport for {recipient} is not its exact current binding"
        ));
    }
    let mut owners = control.active_values().filter(|value| {
        value.transport.as_ref().is_some_and(|transport| {
            transport.kind == TransportKind::Rex
                && transport.rex_endpoint.as_ref().is_some_and(|candidate| {
                    candidate.server == endpoint.server && candidate.block_id == endpoint.block_id
                })
        })
    });
    let unique_owner = owners.next().is_some_and(|owner| {
        owner.binding.agent_id.as_str() == recipient
            && owner.binding == selected.binding
            && owner.transport.as_ref() == Some(&selected.transport)
    });
    if !unique_owner || owners.next().is_some() {
        return Err(format!(
            "REX_BLOCK_OWNER_AMBIGUOUS: {} on {} has multiple current identities",
            endpoint.block_id, endpoint.server
        ));
    }
    Ok(selected)
}

const RECIPIENT_NOT_ONLINE: &str =
    "RECIPIENT_NOT_ONLINE: durable message remains queued; offline agents receive no terminal input";

fn recipient_online_for_delivery(server: &Server, recipient: &str) -> bool {
    let worker = server.state.lock().unwrap().workers.get(recipient).cloned();
    let Some(worker) = worker else {
        return false;
    };
    if let Some(endpoint) = selected_transport_for_worker(&worker)
        .filter(|transport| transport.kind == TransportKind::Tmux)
        .and_then(|transport| transport.tmux_endpoint)
    {
        use crate::client::adapters::tmux::{agent_is_online, iterm2_panes_for_endpoint};
        return agent_is_online(&endpoint)
            && iterm2_panes_for_endpoint(&endpoint).is_ok_and(|panes| !panes.is_empty());
    }
    transport_agent_view(server, &worker).0 == IdentityPresence::Present
}

#[cfg(test)]
thread_local! {
    static NOTIFICATION_CONTROL_LOADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn reset_notification_control_loads() {
    NOTIFICATION_CONTROL_LOADS.with(|count| count.set(0));
}

#[cfg(test)]
fn notification_control_loads() -> usize {
    NOTIFICATION_CONTROL_LOADS.with(std::cell::Cell::get)
}

/// Acquire `register_gate` non-blockingly after a brief bounded retry so
/// short background timer/stewardship locks do not cause spurious `Deferred`
/// receipts while genuine publication holds still fail fast.
fn try_lock_register_gate(
    gate: &std::sync::Mutex<()>,
) -> std::sync::TryLockResult<std::sync::MutexGuard<'_, ()>> {
    for attempt in 0..10 {
        match gate.try_lock() {
            Err(std::sync::TryLockError::WouldBlock) if attempt < 9 => {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            result => return result,
        }
    }
    unreachable!()
}

fn attempt_tmux_notification_with_retry(
    server: &Server,
    message_id: &str,
    subscription_id: &str,
    recipient: &str,
    transport: &SelectedTransport,
    source_thread_id: Option<&str>,
    delay: i64,
    explicit: bool,
    now: i64,
    scheduler_retry: bool,
    retry: bool,
    board_invitation_only: bool,
    deliver: &dyn Fn(
        &SelectedTransport,
        Option<&str>,
        &str,
        &str,
        NotificationDispatchContext,
        &str,
    ) -> Result<serde_json::Value, String>,
) -> NotificationAttempt {
    fn load_control(server: &Server) -> Result<binding_slot::BindingControlSet, String> {
        #[cfg(test)]
        NOTIFICATION_CONTROL_LOADS.with(|count| count.set(count.get() + 1));
        binding_store::BindingControlStore::new(server.host_paths.state_root()).load()
    }

    let rex = transport.kind == TransportKind::Rex;
    // The Rex sink checks the exact current foreground after binding selection.
    // Its observed liveness can change independently of the daemon monitor.
    if !rex && !recipient_online_for_delivery(server, recipient) {
        return NotificationAttempt::NotAttempted(RECIPIENT_NOT_ONLINE.into());
    }
    let hold_registration = matches!(transport.kind, TransportKind::Rex | TransportKind::Tmux);
    // Transient background ticks (e.g. timers / stewardship) briefly hold
    // `register_gate` during local control loads; retry briefly before treating
    // publication as busy so synchronous sends do not spuriously defer.
    let mut register_guard = match try_lock_register_gate(&server.register_gate) {
        Ok(guard) => Some(guard),
        Err(std::sync::TryLockError::WouldBlock) => {
            return NotificationAttempt::Deferred;
        }
        Err(std::sync::TryLockError::Poisoned(error)) => {
            return NotificationAttempt::Rejected(format!(
                "BINDING_PUBLICATION_FAILED: registration gate poisoned: {error}"
            ));
        }
    };
    let mut state = server.state.lock().unwrap();
    let Some(seed_id) = state.msgs.get(message_id).map(|message| message.id.clone()) else {
        return NotificationAttempt::NotAttempted("durable message not found".into());
    };
    let seed = &state.msgs[message_id];
    let board_invitation = if board_invitation_only {
        let invitation = current_board_invitation_for_message(&state, seed).filter(|_| {
            seed.state == "pending"
                && state.wake_bindings.get(message_id).map(String::as_str) == Some(subscription_id)
                && can_resume_notification(&state, seed)
        });
        let Some(invitation) = invitation else {
            return NotificationAttempt::NotAttempted(
                "board invitation no longer qualifies for automatic delivery".into(),
            );
        };
        Some(invitation)
    } else {
        None
    };
    let allow_retry = notification_reconnect_pending(&state, seed)
        || (scheduler_retry && explicit_retry_refusal(&state, message_id).is_none());
    if state
        .workers
        .get(recipient)
        .and_then(selected_transport_for_worker)
        .as_ref()
        != Some(transport)
    {
        return NotificationAttempt::Deferred;
    }
    if !state.scheduler_message_deliverable(message_id) {
        return NotificationAttempt::NotAttempted("scheduler admission is not deliverable".into());
    }
    let mut cached_control: Option<binding_slot::BindingControlSet> = None;
    let mut cached_route: Option<Option<RouteScope>> = None;
    let has_patrol_notice = state.board_patrol_notice_ids.iter().any(|id| {
        state
            .msgs
            .get(id)
            .is_some_and(|message| message.to == recipient)
    });
    let patrol_current = if has_patrol_notice {
        let control = match cached_control.as_ref() {
            Some(control) => control,
            None => match load_control(server) {
                Ok(control) => cached_control.insert(control),
                Err(error) => return NotificationAttempt::NotAttempted(error),
            },
        };
        let route = match cached_route.as_ref() {
            Some(route) => route.as_ref(),
            None => match server_route_scope(server, &state) {
                Ok(route) => cached_route.insert(route).as_ref(),
                Err(error) => return NotificationAttempt::NotAttempted(error.into()),
            },
        };
        match state::board_patrol_eligible_task_ids(&state, control, route, recipient) {
            Ok(tasks) => tasks.is_some_and(|tasks| !tasks.is_empty()),
            Err(error) => return NotificationAttempt::NotAttempted(error),
        }
    } else {
        true
    };
    if state.board_patrol_notice_ids.contains(message_id) && !patrol_current {
        return NotificationAttempt::NotAttempted(
            "board patrol notice no longer has canonical eligible tasks".into(),
        );
    }
    let route_for_policy = match cached_route.as_ref() {
        Some(route) => route.clone(),
        None => match server_route_scope(server, &state) {
            Ok(route) => {
                cached_route = Some(route.clone());
                route
            }
            Err(_) => None,
        },
    };
    let control_for_policy = if let Some(control) = cached_control.as_ref() {
        Some(control)
    } else if route_for_policy.is_some() {
        load_control(server)
            .ok()
            .map(|control| &*cached_control.insert(control))
    } else {
        None
    };
    let recipient_protected = worker_is_periodic_protected(
        server,
        &state,
        control_for_policy,
        route_for_policy.as_ref(),
        recipient,
    );
    let seed_scheduled = state
        .notification_subscriptions
        .get(subscription_id)
        .is_some_and(|sub| is_scheduled_patrol_or_deadline(&state, seed, sub));
    if recipient_protected
        && !seed_scheduled
        && !state.handoff_wake_pending(seed)
        && !matches!(
            state.delivery_modes.get(&seed_id).map(String::as_str),
            Some(
                "explicit-notification"
                    | mailbox::REGISTRATION_NOTIFICATION_MODE
                    | "immediate"
                    | DAEMON_LIVE_CLOSURE_MODE
                    | RESTART_REPLAY_PENDING_MODE
            )
        )
    {
        return NotificationAttempt::Deferred;
    }
    if recipient_protected
        && seed_scheduled
        && !matches!(
            transport.kind,
            TransportKind::AppServer | TransportKind::Dsh
        )
    {
        let idle = state
            .workers
            .get(recipient)
            .and_then(|worker| worker_agent_facts(server, &state, worker).1)
            .is_some_and(|fact| fact.activity == name_state::AgentActivity::Idle);
        if !idle {
            return NotificationAttempt::Deferred;
        }
    }
    let typed_wake_authority = {
        let has_typed_wake = state.msgs.values().any(|message| {
            message.to == recipient
                && state.wake_bindings.contains_key(&message.id)
                && state.mailbox_name_addresses.contains_key(&message.id)
        });
        if !has_typed_wake {
            None
        } else {
            let route = match cached_route.as_ref() {
                Some(Some(route)) => route.clone(),
                Some(None) => return NotificationAttempt::Rejected(
                    "CURRENT_MAP_ROUTE_UNAVAILABLE: typed wake requires a registered project route"
                        .into(),
                ),
                None => match server_route_scope(server, &state) {
                    Ok(Some(route)) => {
                        cached_route = Some(Some(route.clone()));
                        route
                    }
                    Ok(None) => {
                        return NotificationAttempt::Rejected(
                            "CURRENT_MAP_ROUTE_UNAVAILABLE: typed wake requires a registered project route"
                                .into(),
                        );
                    }
                    Err(error) => return NotificationAttempt::Rejected(error.into()),
                },
            };
            let control = match cached_control.take() {
                Some(control) => control,
                None => match load_control(server) {
                    Ok(control) => control,
                    Err(error) => return NotificationAttempt::Rejected(error),
                },
            };
            let Some(project) = state.global.lookup_project_for_route(&route) else {
                return NotificationAttempt::Rejected(
                    "CURRENT_MAP_BINDING_UNAVAILABLE: typed wake route has no project registration"
                        .into(),
                );
            };
            let mut bindings = project.runtime_bindings.values().filter(|binding| {
                binding.project_scope == route.project_scope_id
                    && binding.app_scope_id == route.app_scope_id
                    && binding.agent_id.as_str() == recipient
            });
            let Some(binding) = bindings.next().cloned() else {
                return NotificationAttempt::Rejected(
                    "CURRENT_MAP_BINDING_UNAVAILABLE: typed wake recipient has no current runtime binding"
                        .into(),
                );
            };
            if bindings.next().is_some() {
                return NotificationAttempt::Rejected(
                    "CURRENT_MAP_BINDING_AMBIGUOUS: typed wake recipient has multiple runtime bindings"
                        .into(),
                );
            }
            Some((route, control, binding))
        }
    };
    let typed_wake_allowed = match typed_wake_authority.as_ref() {
        Some((route, control, binding)) => {
            let mut allowed = std::collections::HashSet::new();
            for message in state.msgs.values() {
                if !state.mailbox_name_addresses.contains_key(&message.id) {
                    continue;
                }
                match name_mailbox::current_name_allows_message(
                    &state, control, route, recipient, binding, message,
                ) {
                    Ok(true) => {
                        allowed.insert(message.id.clone());
                    }
                    Ok(false) => {}
                    Err(error) => return NotificationAttempt::Rejected(error),
                }
            }
            Some(allowed)
        }
        None => None,
    };
    let unacked_notifications = state
        .msgs
        .values()
        .filter(|message| {
            state.message_receivable_by(recipient, message)
                && message.state == "delivered"
                && !state.handoff_wake_pending(message)
        })
        .count();
    // Native hosts accept input while their agent is busy. Consumption of an
    // earlier message must not hold a new message outside that input boundary.
    if !matches!(
        transport.kind,
        TransportKind::Dsh | TransportKind::DesktopBridge
    ) && unacked_notifications >= server.config.notifications.max_unacked as usize
    {
        return NotificationAttempt::NotAttempted(
            "recipient has too many unacked notifications".into(),
        );
    }
    let Some(subscription) = state.notification_subscriptions.get(subscription_id) else {
        return NotificationAttempt::NotAttempted("notification subscription not found".into());
    };
    if subscription.worker_id != recipient
        || !subscription_can_use_current_transport(subscription, transport)
    {
        return NotificationAttempt::NotAttempted(
            format!(
                "subscription does not match the selected {method} transport",
                method = notification_transport_method(transport)
            )
            .into(),
        );
    }
    if transport.kind == TransportKind::Dsh
        && state.msgs.get(message_id).is_some_and(|message| {
            state.message_receivable_by(recipient, message) && message.state == "read"
        })
    {
        return NotificationAttempt::Consumed;
    }
    let (selected_binding, rex_expected_agent_kind) = if transport.kind == TransportKind::Rex {
        let route = if let Some((route, _, _)) = typed_wake_authority.as_ref() {
            Some(route.clone())
        } else if let Some(route) = cached_route.as_ref() {
            route.clone()
        } else {
            match server_route_scope(server, &state) {
                Ok(route) => route,
                Err(error) => return NotificationAttempt::NotAttempted(error.into()),
            }
        };
        let control_ref = if let Some((_, control, _)) = typed_wake_authority.as_ref() {
            control
        } else if let Some(control) = cached_control.as_ref() {
            control
        } else {
            match load_control(server) {
                Ok(control) => cached_control.insert(control),
                Err(error) => return NotificationAttempt::NotAttempted(error),
            }
        };
        let expected_kind = route
            .as_ref()
            .and_then(|route| {
                control_ref
                    .current_for_worker(&route.project_scope_id, &route.app_scope_id, recipient)
                    .ok()
                    .flatten()
            })
            .and_then(|slot| slot.active_binding())
            .and_then(|value| value.host.agent_kind.as_deref())
            .and_then(crate::host_runtime::AgentKind::from_str);
        match select_current_rex_delivery_binding(control_ref, route.as_ref(), recipient, transport) {
            Ok(binding) => (Some(binding), expected_kind),
            Err(error) => return NotificationAttempt::NotAttempted(error),
        }
    } else {
        let selected = (|| -> Result<_, NotificationAttempt> {
            let route = if let Some((route, _, _)) = typed_wake_authority.as_ref() {
                Some(route.clone())
            } else if let Some(route) = cached_route.as_ref() {
                route.clone()
            } else {
                server_route_scope(server, &state)
                    .map_err(|error| NotificationAttempt::Rejected(error.into()))?
            };
            let Some(route) = route else {
                return Ok(None);
            };
            let control = if let Some((_, control, _)) = typed_wake_authority.as_ref() {
                control.clone()
            } else if let Some(control) = cached_control.as_ref() {
                control.clone()
            } else {
                load_control(server).map_err(NotificationAttempt::Rejected)?
            };
            let slot = control
                .current_for_worker(&route.project_scope_id, &route.app_scope_id, recipient)
                .map_err(NotificationAttempt::Rejected)?;
            match slot.and_then(|slot| slot.active_binding()).map(|current| current.transport.as_ref()) {
                Some(None) => return Err(NotificationAttempt::NotAttempted(
                    "IDENTITY_TRANSPORT_MISSING: current identity has no delivery transport".into(),
                )),
                Some(Some(current)) if current != transport => return Err(NotificationAttempt::NotAttempted(
                    "IDENTITY_TRANSPORT_CHANGED: current identity no longer owns the selected delivery transport".into(),
                )),
                _ => {}
            }
            Ok(slot.and_then(notification_contract::SelectedDeliveryBinding::from_slot))
        })();
        match selected {
            Ok(binding) => (binding, None),
            Err(attempt) => return attempt,
        }
    };
    // The board-only timer path still requires its original periodic binding.
    // A stable-name handoff enters the generic path with the current holder.
    if stale_one_shot_invitation(&state, seed, selected_binding.as_ref())
        || board_invitation.is_some_and(|invitation| {
            !invitation.one_shot
                && !invitation_matches_selected_binding(invitation, selected_binding.as_ref())
        })
    {
        return NotificationAttempt::NotAttempted(
            "board invitation no longer targets the current binding".into(),
        );
    }
    let delivery_mode = state
        .delivery_modes
        .get(&seed_id)
        .cloned()
        .unwrap_or_else(|| "immediate".into());
    let seed_effective_mode = effective_batch_sink_mode(&delivery_mode);
    let effective_delay = if recipient_protected && seed_scheduled {
        0
    } else {
        delay
    };
    let mut batch = state
        .msgs
        .values()
        .filter_map(|message| {
            if board_invitation.is_some() && message.id != seed_id {
                return None;
            }
            if board_invitation.is_none()
                && !recipient_protected
                && current_board_invitation_for_message(&state, message)
                    .is_some_and(|invitation| invitation.one_shot)
                && message.id != seed_id
            {
                return None;
            }
            if stale_one_shot_invitation(&state, message, selected_binding.as_ref()) {
                return None;
            }
            let binding = state.wake_bindings.get(&message.id)?;
            let sub = state.notification_subscriptions.get(binding)?;
            let map_allows = match state.mailbox_name_addresses.get(&message.id) {
                Some(_) => typed_wake_allowed
                    .as_ref()
                    .is_some_and(|allowed| allowed.contains(&message.id)),
                None => true,
            };
            let candidate_mode = state
                .delivery_modes
                .get(&message.id)
                .map(String::as_str)
                .unwrap_or("immediate");
            let candidate_effective_mode = effective_batch_sink_mode(candidate_mode);
            let mode_and_delay_match = if recipient_protected && seed_scheduled {
                // Due periodic wake folds compatible pending mailbox events for
                // the same protected recipient into one non-steering batch.
                message.created_ms <= now
                    && !state.notification_delivery_accepted.contains_key(&message.id)
                    && !state.notification_delivery_failures.contains_key(&message.id)
            } else {
                candidate_effective_mode == seed_effective_mode
                    && notification_delivery_delay_ms(
                        &state,
                        &message.id,
                        &sub.event,
                        &server.config.notifications,
                    ) == effective_delay
            };
            (state.message_receivable_by(recipient, message)
                && map_allows
                && timers::goal_status_notice_current(server, &state, message)
                && timers::goal_wake_delivery_allowed(server, &state, message, sub, transport, now)
                && state.scheduler_message_deliverable(&message.id)
                && (!state.board_patrol_notice_ids.contains(&message.id) || patrol_current)
                && mode_and_delay_match
                && (message.state == "pending" || state.handoff_wake_pending(message))
                && (if retry {
                    message.id == seed_id
                } else {
                    (allow_retry && message.id == seed_id)
                        || (notification_reconnect_pending(&state, seed)
                            && notification_reconnect_pending(&state, message))
                        || state.handoff_wake_pending(message)
                        || message.wake_attempt_count < MAX_WAKE_ATTEMPTS
                })
                && sub.worker_id == recipient
                && subscription_can_use_current_transport(sub, transport)
                && sub.status == "armed"
                && sub.expires_ms > now)
                .then(|| {
                    notification_text(message).map(|text| {
                        (
                            message.created_ms,
                            message.id.clone(),
                            binding.clone(),
                            sub.event.clone(),
                            text,
                        )
                    })
                })
                .flatten()
        })
        .collect::<Vec<_>>();
    batch.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    let Some(first_created_ms) = batch.first().map(|candidate| candidate.0) else {
        return NotificationAttempt::NotAttempted("no notification batch is ready".into());
    };
    // Zero-delay notifications have no coalescing window; cutting at
    // `first_created_ms` would drop a newer `seed_id` behind an older
    // unattempted notice, while cutting at `seed.created_ms` includes `seed_id`
    // without pulling in later zero-delay messages.
    let window_start_ms = if recipient_protected && seed_scheduled {
        now
    } else if effective_delay == 0 {
        state.msgs[&seed_id].created_ms
    } else {
        first_created_ms
    };
    let (batch, remaining) = mailbox::select_batch(batch, effective_delay, window_start_ms);
    let Some(first) = batch.first() else {
        return NotificationAttempt::NotAttempted("notification batch is empty".into());
    };
    let explicit = explicit
        || batch
            .iter()
            .any(|entry| is_explicit_notification(&state, &state.msgs[&entry.1]));
    let batch_has_one_shot_invitation = batch.iter().any(|(_, message_id, ..)| {
        board_invitation_for_message(&state, &state.msgs[message_id])
            .is_some_and(|invitation| invitation.one_shot)
    });
    let queued_terminal = matches!(transport.kind, TransportKind::Tmux | TransportKind::Rex)
        && seed_effective_mode == "queued";
    let last_attempt = state
        .msgs
        .values()
        .filter_map(|message| {
            let binding = state.wake_bindings.get(&message.id)?;
            let sub = state.notification_subscriptions.get(binding)?;
            let candidate_mode = state
                .delivery_modes
                .get(&message.id)
                .map(String::as_str)
                .unwrap_or("immediate");
            (state.message_receivable_by(recipient, message)
                && effective_batch_sink_mode(candidate_mode) == seed_effective_mode
                && notification_delivery_delay_ms(
                    &state,
                    &message.id,
                    &sub.event,
                    &server.config.notifications,
                ) == effective_delay
                && sub.worker_id == recipient
                && subscription_can_use_current_transport(sub, transport))
            .then_some(message.last_wake_attempt_ms)
        })
        .max()
        .unwrap_or(0);
    if !(recipient_protected && seed_scheduled)
        && (now.saturating_sub(window_start_ms) < effective_delay
            || now.saturating_sub(last_attempt) < effective_delay)
    {
        return NotificationAttempt::Deferred;
    }
    if retry {
        if let Some(reason) = explicit_retry_refusal(&state, message_id) {
            return NotificationAttempt::NotAttempted(reason.into());
        }
    }
    let task_wake_ids: Vec<_> = batch
        .iter()
        .filter_map(|entry| {
            timers::task_wake_goal(&state, &state.msgs[&entry.1]).map(|_| &entry.1)
        })
        .collect();
    #[cfg(feature = "lifecycle-test-hooks")]
    if transport.kind == TransportKind::AppServer && !task_wake_ids.is_empty() {
        // Let the isolated fixture commit a public wait after batch selection.
        // The fixture removes the socket before releasing this single dispatch.
        let hook = server.host_paths.state_root().join("task-wake-test.sock");
        if hook.exists() {
            use std::io::{Read, Write};
            drop(state);
            drop(register_guard.take());
            let pause = || -> std::io::Result<()> {
                let mut stream = std::os::unix::net::UnixStream::connect(hook)?;
                let timeout = Some(std::time::Duration::from_secs(15));
                stream.set_read_timeout(timeout)?;
                stream.set_write_timeout(timeout)?;
                stream.write_all(first.1.as_bytes())?;
                stream.shutdown(std::net::Shutdown::Write)?;
                stream.read_exact(&mut [0])
            };
            if let Err(error) = pause() {
                return NotificationAttempt::Rejected(format!("task wake test hook: {error}"));
            }
            register_guard = Some(server.register_gate.lock().unwrap());
            state = server.state.lock().unwrap();
        }
    }
    // Order task transitions against the final reservation and host input.
    // A wait that already committed leaves this occurrence pending and does
    // not record an attempt. Keep the existing delivery lock for submission.
    let submission_ms = now_ms();
    if task_wake_ids.iter().any(|id| {
        state.msgs.get(*id).is_none_or(|message| {
            timers::task_wake_goal(&state, message).is_none_or(|goal| {
                !timers::task_goal_wake_allowed(&state, message, goal, submission_ms)
            })
        })
    }) {
        return NotificationAttempt::Deferred;
    }
    let mut attempt_events = vec![Event::WakeAttempted {
        ids: batch.iter().map(|message| message.1.clone()).collect(),
        attempted_ms: now,
        retry,
    }];
    attempt_events.extend(
        batch
            .iter()
            .map(|message| Event::NotificationDeliverySelected {
                message_id: message.1.clone(),
                selected_binding: selected_binding.clone(),
            }),
    );
    if let Err(error) = server.commit_locked_checked(&mut state, &attempt_events) {
        return NotificationAttempt::Rejected(error.to_string());
    }
    let reservations = batch
        .iter()
        .map(|entry| (entry, state.msgs[&entry.1].wake_attempt_count))
        .collect::<Vec<_>>();
    // For native goal wakes, the final eligibility check, durable reservation
    // and submission share the state lock with goal edits and status writes.
    // The native sinks do not access project state. Other mail keeps the
    // existing unlocked submission path.
    let goal_submission_guard = if batch.iter().any(|entry| {
        timers::requires_goal_idle(
            &state,
            &state.msgs[&entry.1],
            &state.notification_subscriptions[&entry.2],
            transport,
        )
    }) {
        Some(state)
    } else {
        drop(state);
        None
    };
    // These adapters submit to the terminal directly. Keep the current
    // publication stable until the input result is committed. In tmux, even
    // finishing the same holder's physical rename can advance its slot.
    if !hold_registration && !batch_has_one_shot_invitation {
        drop(register_guard.take());
    }

    let current_attempt_members = |state: &State| {
        let still_selected = state
            .workers
            .get(recipient)
            .and_then(selected_transport_for_worker)
            .as_ref()
            == Some(transport);
        reservations
            .iter()
            .filter_map(|(entry, attempt_count)| {
                (still_selected
                    && state.wake_bindings.get(&entry.1) == Some(&entry.2)
                    && state.notification_delivery_bindings.get(&entry.1)
                        == selected_binding.as_ref()
                    && state.msgs.get(&entry.1).is_some_and(|message| {
                        message.to == recipient
                            && message.last_wake_attempt_ms == now
                            && message.wake_attempt_count == *attempt_count
                            && !state.handoff_wake_pending(message)
                    }))
                .then_some(*entry)
            })
            .collect::<Vec<_>>()
    };

    let text = truncate_notification(compose_notification(
        &first.1,
        "notification-batch",
        &batch_notification_text(&batch, remaining),
    ));
    // The delivery contract carries the real mailbox id. Each transport derives
    // its own presentation from it: the App Server namespaces its client id,
    // while dsh submits this id to the gateway, which strips only
    // `collab:<digest>:` and then looks the remainder up in the mailbox. A
    // decorated id reached the gateway as `collab:<digest>:collab-notification-…`,
    // so the peer's ack named a message the mailbox did not have and the
    // receipt was reported `not_found` while the send still looked successful.
    let delivery_result = deliver(
        transport,
        source_thread_id,
        &text,
        &first.1,
        NotificationDispatchContext {
            explicit,
            guarded_one_shot: batch_has_one_shot_invitation,
            guarded_goal: goal_submission_guard.is_some(),
            expected_agent_kind: rex_expected_agent_kind,
        },
        if queued_terminal {
            DAEMON_LIVE_CLOSURE_MODE
        } else if recipient_protected
            && matches!(transport.kind, TransportKind::AppServer | TransportKind::Dsh)
        {
            "queued"
        } else if delivery_mode == mailbox::REGISTRATION_NOTIFICATION_MODE {
            "explicit-notification"
        } else {
            &delivery_mode
        },
    );
    drop(goal_submission_guard);
    if register_guard.is_none() {
        register_guard = match server.register_gate.lock() {
            Ok(guard) => Some(guard),
            Err(error) => {
                return NotificationAttempt::ReceiptUnconfirmed(format!(
                    "BINDING_PUBLICATION_FAILED: registration gate poisoned: {error}"
                ))
            }
        };
    }
    let _result_guard = register_guard;
    let seed_was_submitted = batch.iter().any(|member| member.1 == seed_id);
    let binding_is_current = if let Some(selected) = selected_binding.as_ref() {
        let control =
            match binding_store::BindingControlStore::new(server.host_paths.state_root()).load() {
                Ok(control) => control,
                Err(error) => return NotificationAttempt::ReceiptUnconfirmed(error),
            };
        control
            .slot(&selected.identity_key)
            .and_then(notification_contract::SelectedDeliveryBinding::from_slot)
            .as_ref()
            == Some(selected)
    } else {
        true
    };
    match delivery_result {
        Ok(receipt) => {
            append_log(
                &server.log_path(),
                &format!(
                    "{method_label}_WAKE_SUBMITTED recipient={recipient} message={seed_id} explicit={explicit} receipt={receipt}",
                    method_label = transport_log_label(transport)
                ),
            );
            let accepted_ms = now_ms();
            let mut state = server.state.lock().unwrap();
            // The native call ran outside the state lock. Attribute its receipt
            // only to messages whose current wake is still this delivery's;
            // a late acceptance must never overwrite the current holder's
            // evidence or failure.
            let owned = if binding_is_current {
                current_attempt_members(&state)
            } else {
                Vec::new()
            };
            let seed_is_current = owned.iter().any(|member| member.1 == seed_id);
            if let Err(error) = server.commit_locked_checked(
                &mut state,
                &owned
                    .iter()
                    .map(|message| Event::NotificationDeliveryAccepted {
                        message_id: message.1.clone(),
                        accepted_ms,
                        evidence: Some(receipt.clone()),
                    })
                    .collect::<Vec<_>>(),
            ) {
                server.report_state_error(&error);
                return NotificationAttempt::ReceiptUnconfirmed(error.to_string());
            }
            if owned.len() < batch.len() {
                append_log(
                    &server.log_path(),
                    &format!("WAKE_ATTRIBUTION_DROPPED recipient={recipient} message={seed_id} dropped={}", batch.len() - owned.len()),
                );
            }
            if !seed_was_submitted {
                NotificationAttempt::Deferred
            } else if seed_is_current {
                NotificationAttempt::Accepted
            } else {
                NotificationAttempt::StaleAccepted
            }
        }
        Err(error) => {
            append_log(
                &server.log_path(),
                &format!(
                    "{method_label}_WAKE_FAILED recipient={recipient} message={seed_id} error={error}",
                    method_label = transport_log_label(transport)
                ),
            );
            let mut state = server.state.lock().unwrap();
            // One delivery call carried every member of this batch. Record
            // this attempt's outcome for all of them so no submitted member is
            // left "attempted without outcome". Retryability still follows the
            // single real classification: only a known-undelivered error can
            // resume automatically.
            // Same attribution gate as the accepted path: a failure observed
            // after the message moved to another holder belongs to this
            // superseded delivery, not to the current holder's wake.
            let failed = if binding_is_current {
                current_attempt_members(&state)
            } else {
                Vec::new()
            };
            server.commit_locked_reporting(
                &mut state,
                &failed
                    .into_iter()
                    .map(|message| Event::NotificationDeliveryFailed {
                        message_id: message.1.clone(),
                        operation: if explicit {
                            "notification.emitted".into()
                        } else {
                            "notification.batch_emitted".into()
                        },
                        error: error.clone(),
                        failed_ms: now,
                        resume_on_reconnect: Some(
                            crate::client::adapters::AdapterError::notification_waits_for_reconnect(
                                &error,
                            ),
                        ),
                        retryable: matches!(
                            crate::client::adapters::AdapterError::notification_class_from_display(
                                &error
                            ),
                            crate::client::adapters::NotificationDeliveryClass::KnownNotDelivered
                        ),
                    })
                    .collect::<Vec<_>>(),
            );
            if seed_was_submitted
                && (error.starts_with("RECIPIENT_NOT_ONLINE:")
                    || error.starts_with("ADAPTER_ROUTE_UNAVAILABLE: RECIPIENT_NOT_ONLINE:")
                    || error.starts_with(crate::client::adapters::tmux::DELIVERY_NOT_ATTACHED)
                    || (error.starts_with(crate::client::adapters::rex::NOT_DELIVERED_PREFIX)
                        && error.contains("RECIPIENT_NOT_ONLINE:")))
            {
                NotificationAttempt::NotAttempted(RECIPIENT_NOT_ONLINE.into())
            } else if seed_was_submitted {
                NotificationAttempt::Rejected(error)
            } else {
                NotificationAttempt::Deferred
            }
        }
    }
}

fn attempt_notification_with(
    server: &Server,
    message_id: &str,
    subscription_id: &str,
    _can_receive: &dyn Fn(&str) -> bool,
    _deliver: &dyn Fn(&str, &str) -> bool,
    _owns_transport: &dyn Fn(&str, &str) -> Result<bool, ()>,
) -> bool {
    attempt_notification_with_at(server, message_id, subscription_id, now_ms())
}

fn attempt_notification_with_at(
    server: &Server,
    message_id: &str,
    subscription_id: &str,
    now: i64,
) -> bool {
    attempt_notification_detailed_with_at(server, message_id, subscription_id, now).accepted()
}

fn attempt_notification_detailed_with_at(
    server: &Server,
    message_id: &str,
    subscription_id: &str,
    now: i64,
) -> NotificationAttempt {
    attempt_notification_detailed_with_mode_at(server, message_id, subscription_id, now, false)
}

fn attempt_notification_detailed_with_mode_at(
    server: &Server,
    message_id: &str,
    subscription_id: &str,
    now: i64,
    explicit_retry: bool,
) -> NotificationAttempt {
    attempt_notification_detailed_with_mode_at_inner(
        server,
        message_id,
        subscription_id,
        now,
        explicit_retry,
        false,
    )
}

fn attempt_notification_detailed_with_mode_at_inner(
    server: &Server,
    message_id: &str,
    subscription_id: &str,
    now: i64,
    explicit_retry: bool,
    board_invitation_only: bool,
) -> NotificationAttempt {
    if !server.config.notifications.enabled {
        return NotificationAttempt::NotAttempted("notifications are disabled".into());
    }
    let (recipient, transport, source_thread_id, delay, explicit, binding_subscription_id) = {
        let mut state = server.state.lock().unwrap();
        let Some(seed) = state.msgs.get(message_id) else {
            return NotificationAttempt::NotAttempted("durable message not found".into());
        };
        if !state.scheduler_message_deliverable(message_id) {
            return NotificationAttempt::NotAttempted(
                "scheduler admission is not deliverable".into(),
            );
        }
        let recipient = seed.to.clone();
        let Some(subscription) = state.notification_subscriptions.get(subscription_id) else {
            return NotificationAttempt::NotAttempted("notification subscription not found".into());
        };
        if subscription.worker_id != recipient {
            return NotificationAttempt::NotAttempted(
                "subscription does not belong to the recipient".into(),
            );
        }
        let delay = notification_delivery_delay_ms(
            &state,
            message_id,
            &subscription.event,
            &server.config.notifications,
        );
        let worker_transport = state
            .workers
            .get(&recipient)
            .and_then(selected_transport_for_worker);
        let Some(transport) = worker_transport else {
            let reason = (|| -> Result<&'static str, String> {
                if let Some(route) = server_route_scope(server, &state)? {
                    let control =
                        binding_store::BindingControlStore::new(server.host_paths.state_root())
                            .load()?;
                    let current = control
                        .current_for_worker(
                            &route.project_scope_id,
                            &route.app_scope_id,
                            &recipient,
                        )?
                        .and_then(|slot| slot.active_binding());
                    if current.is_some_and(|current| current.transport.is_none()) {
                        return Ok("IDENTITY_TRANSPORT_MISSING: current identity has no delivery transport");
                    }
                }
                Ok("registered worker has no server-selected transport")
            })();
            return NotificationAttempt::NotAttempted(
                reason.map(str::to_owned).unwrap_or_else(|error| error),
            );
        };
        if let Some(required_session) = state.target_sessions.get(message_id) {
            if transport.session_id.as_deref() != Some(required_session.as_str()) {
                let error = format!(
                    "TARGET_SESSION_MISMATCH: target session changed from {required_session}"
                );
                server.commit_locked_reporting(
                    &mut state,
                    &[Event::NotificationDeliveryFailed {
                        message_id: message_id.to_string(),
                        operation: "notification.target_session_mismatch".into(),
                        error: error.clone(),
                        failed_ms: now,
                        retryable: false,
                        resume_on_reconnect: Some(false),
                    }],
                );
                return NotificationAttempt::NotAttempted(error);
            }
        }
        let source_thread_id = state
            .delivery_source_threads
            .get(message_id)
            .cloned()
            .or_else(|| {
                state
                    .workers
                    .get(&seed.from)
                    .and_then(selected_transport_for_worker)
                    .and_then(|transport| transport.thread_id)
            });
        let explicit = is_explicit_notification(&state, seed);
        let default_id = default_direct_message_id(&recipient);
        let mut binding_subscription_id = subscription.id.clone();
        let is_default_direct_message =
            binding_subscription_id == default_id && subscription.event == "direct-message";
        let should_repair_default =
            is_default_direct_message && !subscription_matches_transport(subscription, &transport);
        if should_repair_default {
            let repair_events = default_direct_message_events(&state, &recipient, &transport, now);
            if repair_events.is_empty() {
                let error = format!(
                    "subscription does not match the selected {method} transport",
                    method = notification_transport_method(&transport)
                );
                server.commit_locked_reporting(
                    &mut state,
                    &[
                        Event::NotificationStatus {
                            subscription_id: subscription_id.to_string(),
                            status: "transport-lost".into(),
                            updated_ms: now,
                        },
                        Event::NotificationDeliveryFailed {
                            message_id: message_id.to_string(),
                            operation: "notification.not_attempted".into(),
                            error: error.clone().into(),
                            failed_ms: now,
                            retryable: true,
                            resume_on_reconnect: Some(false),
                        },
                    ],
                );
                return NotificationAttempt::NotAttempted(error);
            }
            server.commit_locked_reporting(&mut state, &repair_events);
            binding_subscription_id.clone_from(&default_id);
        }
        (
            recipient,
            transport,
            source_thread_id,
            delay,
            explicit,
            binding_subscription_id,
        )
    };
    let attempt = attempt_tmux_notification_with_retry(
        server,
        message_id,
        &binding_subscription_id,
        &recipient,
        &transport,
        source_thread_id.as_deref(),
        delay,
        explicit,
        now,
        false,
        explicit_retry,
        board_invitation_only,
        &|transport, source_thread_id, text, message_id, context, mode| {
            (notification_sink(server))(
                transport,
                source_thread_id,
                text,
                message_id,
                context,
                mode,
            )
        },
    );
    if let NotificationAttempt::NotAttempted(error) = &attempt {
        let mut state = server.state.lock().unwrap();
        // Never let a later pre-delivery skip overwrite the class of an
        // earlier native attempt. Accepted attempts leave no failure record
        // at all; unknown and decode failures keep their non-retryable class.
        let current_wake_accepted = state
            .notification_delivery_accepted
            .contains_key(message_id)
            && state
                .msgs
                .get(message_id)
                .is_some_and(|message| !state.handoff_wake_pending(message));
        let unreserved = state.msgs.get(message_id).is_some_and(|message| {
            message.wake_attempt_count == 0 || state.handoff_wake_pending(message)
        });
        if unreserved
            && !current_wake_accepted
            && !error.starts_with("RECIPIENT_NOT_ONLINE:")
            && !state
                .notification_delivery_failures
                .contains_key(message_id)
        {
            server.commit_locked_reporting(
                &mut state,
                &[Event::NotificationDeliveryFailed {
                    message_id: message_id.to_string(),
                    operation: "notification.not_attempted".into(),
                    error: error.clone(),
                    failed_ms: now,
                    retryable: true,
                    resume_on_reconnect: Some(false),
                }],
            );
        }
    }
    attempt
}

fn is_scheduled_patrol_or_deadline(
    state: &State,
    message: &Message,
    subscription: &NotificationSubscription,
) -> bool {
    timers::is_standing_project_patrol(subscription)
        || subscription.event == "deadline"
        || subscription.event == "master-idle"
        || state.board_patrol_notice_ids.contains(&message.id)
}

fn effective_batch_sink_mode(raw_mode: &str) -> &'static str {
    match raw_mode {
        "explicit-notification" => "explicit-notification",
        mailbox::REGISTRATION_NOTIFICATION_MODE => mailbox::REGISTRATION_NOTIFICATION_MODE,
        "queued" => "queued",
        DAEMON_LIVE_CLOSURE_MODE => DAEMON_LIVE_CLOSURE_MODE,
        RESTART_REPLAY_PENDING_MODE => RESTART_REPLAY_PENDING_MODE,
        _ => "immediate",
    }
}

fn notification_delivery_delay_ms(
    state: &State,
    message_id: &str,
    event: &str,
    config: &crate::config::Notifications,
) -> i64 {
    if state.msgs.get(message_id).is_some_and(|message| {
        state
            .wake_bindings
            .get(message_id)
            .and_then(|sub_id| state.notification_subscriptions.get(sub_id))
            .is_some_and(|sub| is_scheduled_patrol_or_deadline(state, message, sub))
    }) {
        return 0;
    }
    if message_id.starts_with("ticket-claim-") {
        return 0;
    }
    match state.delivery_modes.get(message_id).map(String::as_str) {
        Some(
            "explicit-notification"
            | mailbox::REGISTRATION_NOTIFICATION_MODE
            | "immediate"
            | DAEMON_LIVE_CLOSURE_MODE
            | RESTART_REPLAY_PENDING_MODE,
        ) => 0,
        _ => config.delay_ms(event),
    }
}

/// Why one explicit recovery attempt may or may not be issued for a durable
/// message. A refusal is kept as a precise machine-readable reason so a caller
/// never has to guess that an accepted or unknown native attempt was skipped.
fn explicit_retry_refusal(state: &State, message_id: &str) -> Option<&'static str> {
    let message = state.msgs.get(message_id)?;
    if message.state != "pending" {
        return Some("original message is no longer pending");
    }
    if message.retry_attempted {
        return Some("original message was already explicitly retried");
    }
    if state
        .notification_delivery_accepted
        .contains_key(message_id)
    {
        return Some("original native attempt was accepted");
    }
    match state.notification_delivery_failures.get(message_id) {
        Some(failure)
            if failure.retryable
                && (message.wake_attempt_count == 0
                    || failure.failed_ms == message.last_wake_attempt_ms) =>
        {
            None
        }
        Some(_) => Some("original attempt is not known to be undelivered"),
        None => Some("original attempt has no durable delivery failure"),
    }
}

fn attempt_notification(server: &Server, message_id: &str, subscription_id: &str) -> bool {
    attempt_notification_with_at(server, message_id, subscription_id, now_ms())
}

/// Background notification owners use this entry so a proven-before-write Rex
/// service generation change reaches the same one-time same-block recovery as
/// synchronous Send.
pub(crate) fn attempt_notification_detailed_with_rex_recovery(
    server: &Arc<Server>,
    message_id: &str,
    subscription_id: &str,
    now: i64,
) -> NotificationAttempt {
    attempt_background_notification(server, message_id, subscription_id, now, false)
}

fn attempt_background_notification(
    server: &Arc<Server>,
    message_id: &str,
    subscription_id: &str,
    now: i64,
    board_invitation_only: bool,
) -> NotificationAttempt {
    let attempt = attempt_notification_detailed_with_mode_at_inner(
        server,
        message_id,
        subscription_id,
        now,
        false,
        board_invitation_only,
    );
    let NotificationAttempt::Rejected(error) = &attempt else {
        return attempt;
    };
    if !crate::client::adapters::rex::is_refreshable_service_change(error) {
        return attempt;
    }
    let context = {
        let state = server.state.lock().unwrap();
        server_route_scope(server, &state)
            .ok()
            .flatten()
            .and_then(|route| {
                ProjectContext::for_registered_root_with_app(&server.root, route.app_scope_id).ok()
            })
    };
    let Some(context) = context else {
        return attempt;
    };
    let Ok(manager) = ProjectRuntimeManager::new(server.clone(), &server.host_paths) else {
        return attempt;
    };
    let mut response = Resp::err(error.clone());
    response.data["notification_error"] = json!(error);
    response.data["msg_id"] = json!(message_id);
    manager
        .recover_rex_notification_after_service_change(
            server,
            Some(&context),
            &mut response,
            board_invitation_only,
        )
        .unwrap_or(attempt)
}

impl ProjectRuntimeManager {
    /// Recover one proven-before-write Rex notification after the bound service
    /// generation changed. This refreshes only the same server/session/block
    /// anchor through the existing binding-control owner, then retries the
    /// original durable message once. Unknown post-write outcomes never enter
    /// this path.
    pub(crate) fn recover_rex_notification_after_service_change(
        &self,
        runtime: &Server,
        project_context: Option<&ProjectContext>,
        response: &mut Resp,
        board_invitation_only: bool,
    ) -> Option<NotificationAttempt> {
        if response.ok {
            return None;
        }
        let Some(error) = response
            .data
            .get("notification_error")
            .and_then(serde_json::Value::as_str)
        else {
            return None;
        };
        if !crate::client::adapters::rex::is_refreshable_service_change(error) {
            return None;
        }
        let Some(project_context) = project_context else {
            return None;
        };
        let Some(message_id) = response
            .data
            .get("msg_id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
        else {
            return None;
        };
        let (recipient, subscription_id) = {
            let state = runtime.state.lock().unwrap();
            let Some(message) = state.msgs.get(&message_id) else {
                return None;
            };
            let Some(subscription_id) = state.wake_bindings.get(&message_id).cloned() else {
                return None;
            };
            let failure_is_current = state
                .notification_delivery_failures
                .get(&message_id)
                .is_some_and(|failure| failure.retryable && failure.error == error);
            if !failure_is_current {
                return None;
            }
            (message.to.clone(), subscription_id)
        };

        if let Err(refresh_error) =
            refresh_rex_notification_binding(self, runtime, project_context, &recipient)
        {
            response.data["rex_binding_refresh"] = json!("failed");
            response.data["rex_binding_refresh_error"] = json!(refresh_error);
            return None;
        }

        // Refreshing the binding drops the state lock. Re-read the durable
        // message before retrying so a concurrent Send that already recorded
        // its own accepted or non-retryable outcome is never overwritten by
        // this recovery path.
        {
            let state = runtime.state.lock().unwrap();
            let Some(message) = state.msgs.get(&message_id) else {
                return None;
            };
            let original_failure_is_still_current = state
                .notification_delivery_failures
                .get(&message_id)
                .is_some_and(|failure| failure.retryable && failure.error == error);
            if message.to != recipient
                || message.retry_attempted
                || state
                    .notification_delivery_accepted
                    .contains_key(&message_id)
                || !original_failure_is_still_current
            {
                return None;
            }
        }

        let retry = attempt_notification_detailed_with_mode_at_inner(
            runtime,
            &message_id,
            &subscription_id,
            now_ms(),
            true,
            board_invitation_only,
        );
        let notification_method = {
            let state = runtime.state.lock().unwrap();
            notification_method_for_worker(&state, &recipient)
        };
        let mut retry_data = response.data.clone();
        if let Some(retry_data) = retry_data.as_object_mut() {
            for key in [
                "notification_error",
                "failure",
                "repair_required",
                "escalation",
            ] {
                retry_data.remove(key);
            }
        }
        retry_data["rex_binding_refresh"] = json!("same-server-session-block-service-generation");
        retry_data["rex_binding_retry"] = json!("original-durable-message-once");
        *response = notification_send_response(retry_data, true, notification_method, &retry);
        Some(retry)
    }
}

fn notification_send_response(
    mut data: serde_json::Value,
    subscription_present: bool,
    notification_method: &str,
    notification: &NotificationAttempt,
) -> Resp {
    if !subscription_present
        && !matches!(notification, NotificationAttempt::NotAttempted(error) if error == RECIPIENT_NOT_ONLINE)
    {
        data["durable"] = json!(true);
        data["notification"] = json!("mailbox-only-no-subscription");
        data["notification_error"] = json!(NOTIFICATION_SUBSCRIPTION_MISSING_ERROR);
        data["failure"] = json!("notification_subscription_missing");
        data["repair_required"] = json!(true);
        data["escalation"] = json!(MAILBOX_ONLY_ESCALATION);
        return Resp::data(data);
    }
    match notification {
        NotificationAttempt::Consumed => {
            data["durable"] = json!(true);
            data["notification"] = json!("not-attempted-already-consumed");
            data["consumed"] = json!(true);
            data["repair_required"] = json!(false);
            Resp::data(data)
        }
        NotificationAttempt::Deferred => {
            data["durable"] = json!(true);
            data["notification"] = json!("queued");
            data["consumed"] = json!(false);
            Resp::data(data)
        }
        NotificationAttempt::Accepted => {
            data["durable"] = json!(true);
            data["notification"] = match notification_method {
                "desktop_bridge" => json!("desktop-bridge-input-submitted"),
                "appserver" => json!("appserver-input-submitted"),
                "rex" => json!("rex-input-submitted"),
                // The gateway answered `enqueue` with a durable message id.
                // That is queue admission, not agent execution.
                "dsh" => json!("dsh-wake-enqueued"),
                _ => json!("tmux-input-submitted"),
            };
            data["consumed"] = json!(false);
            Resp::data(data)
        }
        NotificationAttempt::ReceiptUnconfirmed(error) => {
            data["durable"] = json!(true);
            data["notification"] = json!("submitted-receipt-unconfirmed");
            data["notification_error"] = json!(error);
            data["consumed"] = json!(false);
            Resp::data(data)
        }
        NotificationAttempt::StaleAccepted => {
            data["durable"] = json!(true);
            data["notification"] = json!("stale-attempt-accepted");
            data["consumed"] = json!(false);
            Resp::err_data(
                "NOTIFICATION_ATTEMPT_STALE: the former transport accepted the notification",
                data,
            )
        }
        NotificationAttempt::Rejected(error) => {
            data["durable"] = json!(true);
            if error.starts_with(crate::client::adapters::tmux::DELIVERY_NOT_ATTACHED) {
                data["notification"] = json!("queued");
                data["notification_error"] = json!(error);
                data["consumed"] = json!(false);
                return Resp::data(data);
            }
            data["notification"] = json!("subscribed-not-sent");
            data["notification_error"] = json!(error);
            data["failure"] = json!("notification_delivery_failed");
            data["repair_required"] = json!(true);
            data["escalation"] = json!(rejected_wake_escalation(notification_method, error));
            Resp::err_data(
                notification_rejected_label(notification_method, &format!("{error}")),
                data,
            )
        }
        NotificationAttempt::NotAttempted(error) if error.starts_with("RECIPIENT_NOT_ONLINE:") => {
            // The durable send succeeded. The offline recipient owns an
            // unread row and receives input only after a later online probe.
            data["durable"] = json!(true);
            data["notification"] = json!("queued-recipient-offline");
            data["notification_error"] = json!(error);
            data["consumed"] = json!(false);
            data["repair_required"] = json!(false);
            Resp::data(data)
        }
        NotificationAttempt::NotAttempted(error) => {
            data["durable"] = json!(true);
            data["notification"] = json!("subscribed-not-sent");
            data["notification_error"] = json!(error);
            data["failure"] = json!("notification_delivery_failed");
            data["repair_required"] = json!(true);
            data["escalation"] = json!(
                "report the exact notification_error and durable msg_id to the live master; repair or rebind the selected wake transport, then retry explicitly"
            );
            Resp::err_data(
                notification_rejected_label(notification_method, &format!("{error}")),
                data,
            )
        }
    }
}

fn notification_rejected_label(notification_method: &str, error: &str) -> String {
    match notification_method {
        "desktop_bridge" => format!("DESKTOP_BRIDGE_NOTIFICATION_REJECTED: {error}"),
        "appserver" => format!("APPSERVER_NOTIFICATION_REJECTED: {error}"),
        "dsh" => format!("DSH_NOTIFICATION_REJECTED: {error}"),
        "rex" => format!("REX_NOTIFICATION_REJECTED: {error}"),
        _ => format!("TMUX_NOTIFICATION_REJECTED: {error}"),
    }
}

/// Refresh only the service generation of one exact Rex notification binding.
/// The server, session and block anchor must remain unchanged.
fn refresh_rex_notification_binding(
    manager: &ProjectRuntimeManager,
    runtime: &Server,
    context: &ProjectContext,
    recipient: &str,
) -> Result<SelectedTransport, String> {
    let control = manager
        .binding_control_store()
        .load()
        .map_err(|error| error.to_string())?;
    let key = control
        .key_for_worker(&context.project_scope, &context.app_scope_id, recipient)?
        .cloned()
        .ok_or_else(|| {
            format!("REX_CURRENT_BINDING_MISSING: {recipient} has no current binding")
        })?;
    let slot = control
        .slot(&key)
        .ok_or_else(|| "REX_CURRENT_BINDING_MISSING: binding slot disappeared".to_string())?;
    let value = slot
        .active_binding()
        .ok_or_else(|| format!("REX_CURRENT_BINDING_MISSING: {recipient} has no active binding"))?;
    let saved_transport = value.transport.clone().ok_or_else(|| {
        format!("REX_CURRENT_BINDING_CHANGED: {recipient} has no current transport")
    })?;
    let endpoint = saved_transport.rex_endpoint.as_ref().ok_or_else(|| {
        format!("REX_CURRENT_BINDING_CHANGED: {recipient} is not currently bound to Rex")
    })?;
    let agent_session_id = saved_transport
        .session_id
        .as_deref()
        .ok_or_else(|| format!("REX_AGENT_SESSION_MISSING: {recipient} has no agent session"))?;
    let candidate = crate::proto::RexCandidate {
        server: endpoint.server.clone(),
        session_id: endpoint.session_id.clone(),
        block_id: endpoint.block_id.clone(),
        cwd: endpoint.cwd.clone(),
    };
    let refreshed = tokio::runtime::Handle::try_current()
        .map_err(|_| "REX_ENDPOINT_REJECTED: daemon runtime is unavailable".to_string())?
        .block_on(crate::client::adapters::rex::verify_candidate(
            &candidate,
            agent_session_id,
        ))
        .map_err(|error| error.to_string())?;
    let refreshed_endpoint = refreshed.rex_endpoint.as_ref().ok_or_else(|| {
        "REX_CURRENT_BINDING_CHANGED: refreshed binding has no Rex endpoint".to_string()
    })?;
    if refreshed.kind != TransportKind::Rex
        || refreshed_endpoint.server != endpoint.server
        || refreshed_endpoint.session_id != endpoint.session_id
        || refreshed_endpoint.block_id != endpoint.block_id
    {
        return Err(format!(
            "REX_CURRENT_BINDING_CHANGED: refreshed target is not the same server/session/block for {recipient}"
        ));
    }
    let ident = crate::identity::read_persisted(&manager.host.host_paths, recipient)
        .map_err(|error| format!("{error:#}"))?
        .ok_or_else(|| {
            format!("IDENTITY_CREDENTIAL_MISSING: mapped worker {recipient} is not registered")
        })?;
    let mut identity = ident;
    let scope = crate::scope::Scope {
        root: runtime.root.clone(),
    };
    manager
        .refresh_session_transport_for_notification(
            runtime,
            &value.binding,
            refreshed.clone(),
            &mut identity,
            &scope,
        )
        .map_err(|error| format!("{error:#}"))?;
    Ok(refreshed)
}

/// The repair belongs to the selected transport. A rejected dsh wake means the
/// bound gateway's native receive loop is not delivering, so the recipient's
/// CLI reader cannot repair it and a repeated send only reproduces the same
/// failure. Other transports reach the peer through the durable mailbox, where
/// an explicit read is the repair.
fn rejected_wake_escalation(notification_method: &str, error: &str) -> &'static str {
    let known_not_delivered = matches!(
        crate::client::adapters::AdapterError::notification_class_from_display(error),
        crate::client::adapters::NotificationDeliveryClass::KnownNotDelivered
    );
    if notification_method == "rex" && known_not_delivered {
        return "the message is durable and this wake was not submitted; refresh the same Rex server/session/block binding, then retry the original durable message once";
    }
    if notification_method == "dsh" {
        "the message is durable but this wake has an ambiguous submission outcome; do not retry this wake or repeat the send; restore the recipient's bound gateway native receive, then let that loop consume the durable message"
    } else if known_not_delivered {
        "the message is durable and this wake was not submitted; repair the selected transport, then retry the original durable message once"
    } else {
        "the message is durable but this wake has an ambiguous submission outcome; do not retry this wake, have the recipient run collab recv, and send a new message if another wake is needed"
    }
}

/// `mailbox-only` is never a silent success: it is an explicit repair terminal
/// carrying the same reason and repair fields as `notification_send_response`.
fn apply_mailbox_only_repair_fields(data: &mut serde_json::Value) {
    data["notification_error"] = json!(NOTIFICATION_SUBSCRIPTION_MISSING_ERROR);
    data["failure"] = json!("notification_subscription_missing");
    data["repair_required"] = json!(true);
    data["escalation"] = json!(MAILBOX_ONLY_ESCALATION);
}

fn attempt_scheduler_notification(
    server: &Server,
    request_id: &str,
    message_id: &str,
    subscription_id: &str,
) -> Result<SchedulerNotificationAttempt, Resp> {
    if !server.config.notifications.enabled {
        return Ok(SchedulerNotificationAttempt::Unavailable);
    }
    let claim_ms = {
        let mut state = server.state.lock().unwrap();
        let Some(admission) = state.scheduler_admissions.get(request_id) else {
            return Ok(SchedulerNotificationAttempt::Unavailable);
        };
        if admission.status == "notifying" {
            if now_ms().saturating_sub(admission.updated_ms) < state::REQUEST_COOLDOWN_MS {
                return Ok(SchedulerNotificationAttempt::InFlight);
            }
        } else if admission.status != "pending" {
            return Ok(SchedulerNotificationAttempt::Unavailable);
        }
        let claim_ms = now_ms();
        server
            .commit_locked(
                &mut state,
                &[Event::SchedulerAdmissionStatus {
                    request_id: request_id.into(),
                    status: "notifying".into(),
                    error: None,
                    updated_ms: claim_ms,
                }],
            )
            .map_err(|error| Resp::err(format!("SCHEDULER_DURABILITY_FAILED: {error}")))?;
        claim_ms
    };
    let delivery = {
        let state = server.state.lock().unwrap();
        state.msgs.get(message_id).and_then(|seed| {
            let recipient = seed.to.clone();
            let subscription = state.notification_subscriptions.get(subscription_id)?;
            if subscription.worker_id != recipient {
                return None;
            }
            let delay = notification_delivery_delay_ms(
                &state,
                message_id,
                &subscription.event,
                &server.config.notifications,
            );
            let transport = state
                .workers
                .get(&recipient)
                .and_then(selected_transport_for_worker)?;
            if !subscription_can_use_current_transport(subscription, &transport) {
                return None;
            }
            let source_thread_id = state
                .delivery_source_threads
                .get(message_id)
                .cloned()
                .or_else(|| {
                    state
                        .workers
                        .get(&seed.from)
                        .and_then(selected_transport_for_worker)
                        .and_then(|transport| transport.thread_id)
                });
            Some((
                recipient,
                transport,
                source_thread_id,
                delay,
                is_explicit_notification(&state, seed),
            ))
        })
    };
    let Some((recipient, transport, source_thread_id, delay, explicit)) = delivery else {
        clear_scheduler_notification_claim(server, request_id, claim_ms);
        return Ok(SchedulerNotificationAttempt::Rejected);
    };
    let notified = attempt_tmux_notification_with_retry(
        server,
        message_id,
        subscription_id,
        &recipient,
        &transport,
        source_thread_id.as_deref(),
        delay,
        explicit,
        now_ms(),
        true,
        false,
        false,
        &|transport, source_thread_id, text, message_id, context, mode| {
            (notification_sink(server))(
                transport,
                source_thread_id,
                text,
                message_id,
                context,
                mode,
            )
        },
    );
    if notified.accepted() {
        let mut state = server.state.lock().unwrap();
        if scheduler_notification_claim_is_current(&state, request_id, claim_ms) {
            server
                .commit_locked(
                    &mut state,
                    &[Event::SchedulerAdmissionStatus {
                        request_id: request_id.into(),
                        status: "succeeded".into(),
                        error: None,
                        updated_ms: now_ms(),
                    }],
                )
                .map_err(|error| Resp::err(format!("SCHEDULER_DURABILITY_FAILED: {error}")))?;
        }
        Ok(SchedulerNotificationAttempt::Accepted)
    } else {
        if matches!(
            notified,
            NotificationAttempt::Consumed | NotificationAttempt::NotAttempted(_)
        ) {
            let outcome = finish_scheduler_consumption(server, request_id, message_id, claim_ms)?;
            if outcome != SchedulerNotificationAttempt::Rejected {
                return Ok(outcome);
            }
        }
        clear_scheduler_notification_claim(server, request_id, claim_ms);
        Ok(SchedulerNotificationAttempt::Rejected)
    }
}

fn finish_scheduler_consumption(
    server: &Server,
    request_id: &str,
    message_id: &str,
    claim_ms: i64,
) -> Result<SchedulerNotificationAttempt, Resp> {
    let mut state = server.state.lock().unwrap();
    if !scheduler_notification_claim_is_current(&state, request_id, claim_ms) {
        return Ok(SchedulerNotificationAttempt::InFlight);
    }
    let admission = &state.scheduler_admissions[request_id];
    let consumed = admission.message_id == message_id
        && state.msgs.get(message_id).is_some_and(|message| {
            message.to == admission.worker_id
                && matches!(message.state.as_str(), "read" | "delivered")
        });
    if !consumed {
        return Ok(SchedulerNotificationAttempt::Rejected);
    }
    server
        .commit_locked(
            &mut state,
            &[Event::SchedulerAdmissionStatus {
                request_id: request_id.into(),
                status: "succeeded".into(),
                error: None,
                updated_ms: now_ms(),
            }],
        )
        .map_err(|error| Resp::err(format!("SCHEDULER_DURABILITY_FAILED: {error}")))?;
    Ok(SchedulerNotificationAttempt::Consumed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SchedulerNotificationAttempt {
    Accepted,
    Consumed,
    Rejected,
    InFlight,
    Unavailable,
}

fn scheduler_notification_claim_is_current(state: &State, request_id: &str, claim_ms: i64) -> bool {
    state
        .scheduler_admissions
        .get(request_id)
        .is_some_and(|admission| {
            admission.status == "notifying" && admission.updated_ms == claim_ms
        })
}

fn clear_scheduler_notification_claim(server: &Server, request_id: &str, claim_ms: i64) {
    let mut state = server.state.lock().unwrap();
    if scheduler_notification_claim_is_current(&state, request_id, claim_ms) {
        let error = state
            .scheduler_admissions
            .get(request_id)
            .and_then(|admission| admission.error.clone());
        server.commit_locked_reporting(
            &mut state,
            &[Event::SchedulerAdmissionStatus {
                request_id: request_id.into(),
                status: "pending".into(),
                error,
                updated_ms: now_ms(),
            }],
        );
    }
}

/// Test helper retained for the App Server-only notification call sites.
#[cfg(test)]
pub(crate) fn attempt_notification_with_default(
    server: &Server,
    message_id: &str,
    subscription_id: &str,
    can_receive: &dyn Fn(&str) -> bool,
    deliver: &dyn Fn(&str, &str) -> bool,
) -> bool {
    if !server.config.notifications.enabled {
        return false;
    }
    let (recipient, transport, source_thread_id, delay, explicit) = {
        let mut state = server.state.lock().unwrap();
        let Some(seed) = state.msgs.get(message_id) else {
            return false;
        };
        if !state.scheduler_message_deliverable(message_id) {
            return false;
        }
        let recipient = seed.to.clone();
        let Some(subscription) = state.notification_subscriptions.get(subscription_id) else {
            return false;
        };
        if subscription.worker_id != recipient {
            return false;
        }
        let delay = notification_delivery_delay_ms(
            &state,
            message_id,
            &subscription.event,
            &server.config.notifications,
        );
        let Some(transport) = state
            .workers
            .get(&recipient)
            .and_then(selected_transport_for_worker)
        else {
            return false;
        };
        if !subscription_can_use_current_transport(subscription, &transport) {
            return false;
        }
        let source_thread_id = state
            .delivery_source_threads
            .get(message_id)
            .cloned()
            .or_else(|| {
                state
                    .workers
                    .get(&seed.from)
                    .and_then(selected_transport_for_worker)
                    .and_then(|transport| transport.thread_id)
            });
        let explicit = is_explicit_notification(&state, seed);
        (recipient, transport, source_thread_id, delay, explicit)
    };
    attempt_tmux_notification_with_at(
        server,
        message_id,
        subscription_id,
        &recipient,
        &transport,
        source_thread_id.as_deref(),
        delay,
        explicit,
        now_ms(),
        false,
        &|transport, source_thread_id, text, message_id, context, _mode| {
            let target = transport.thread_id.as_deref().unwrap_or("appserver");
            if !can_receive(target) {
                return Err("test can_receive returned false".into());
            }
            if deliver(target, text) {
                Ok(json!({
                    "accepted": true,
                    "sourceThreadId": source_thread_id,
                    "messageId": message_id,
                    "explicit": context.explicit,
                }))
            } else {
                Err("test deliver returned false".into())
            }
        },
    )
    .accepted()
}

#[cfg(test)]
mod rex_notification_label_tests {
    use super::notification_rejected_label;

    #[test]
    fn rex_rejections_use_rex_label_and_keep_native_error() {
        let label = notification_rejected_label("rex", "REX_UNKNOWN: operation=notify");
        assert_eq!(
            label,
            "REX_NOTIFICATION_REJECTED: REX_UNKNOWN: operation=notify"
        );
        assert!(!label.contains("TMUX_NOTIFICATION_REJECTED"));
        assert!(!label.contains("DESKTOP_BRIDGE_NOTIFICATION_REJECTED"));
    }

    #[test]
    fn existing_transport_labels_are_unchanged() {
        assert!(notification_rejected_label("desktop_bridge", "error")
            .starts_with("DESKTOP_BRIDGE_NOTIFICATION_REJECTED:"));
        assert!(notification_rejected_label("appserver", "error")
            .starts_with("APPSERVER_NOTIFICATION_REJECTED:"));
        assert!(
            notification_rejected_label("dsh", "error").starts_with("DSH_NOTIFICATION_REJECTED:")
        );
        assert!(
            notification_rejected_label("tmux", "error").starts_with("TMUX_NOTIFICATION_REJECTED:")
        );
    }
}
