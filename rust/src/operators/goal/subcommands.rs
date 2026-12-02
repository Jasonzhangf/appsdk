use super::*;

pub(super) fn goal_apply<I: Iterator<Item = String>>(root: &Path, mut args: I) {
            let mut input_path: Option<String> = None;
            let mut format_json = false;
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--input" => {
                        input_path = Some(
                            args.next()
                                .unwrap_or_else(|| fail("GOAL_APPLY_INPUT_MISSING")),
                        );
                    }
                    "--json" => format_json = true,
                    other => fail(format!("UNKNOWN_GOAL_APPLY_OPTION:{other}")),
                }
            }
            let input_path = input_path.unwrap_or_else(|| {
                fail("USAGE: appsdk goal apply [project] --input <request.json> [--json]")
            });
            registry::project_goal_apply(root, &input_path, format_json);
}

pub(super) fn goal_subscribe<I: Iterator<Item = String>>(root: &Path, mut args: I) {
            let mut goal_file: Option<String> = None;
            let mut interval_str = "10m".to_string();
            let mut repeat_count: u32 = 100;
            let mut ttl_seconds: u64 = 604800;
            let mut format_json = false;

            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "-g" | "--goal" => {
                        goal_file = Some(args.next().unwrap_or_else(|| fail("MISSING_GOAL_ARG")));
                    }
                    "-i" | "--interval" | "--every" | "--period" => {
                        interval_str = args.next().unwrap_or_else(|| fail("MISSING_INTERVAL_ARG"));
                    }
                    "-r" | "--repeat" | "--repeat-count" => {
                        let r = args.next().unwrap_or_else(|| fail("MISSING_REPEAT_ARG"));
                        repeat_count = r.parse::<u32>().unwrap_or_else(|error| {
                            fail(format!(
                                "GOAL_REPEAT_COUNT_INVALID: '{}' is not an integer: {}",
                                r, error
                            ))
                        });
                    }
                    "--ttl" | "--ttl-seconds" => {
                        let t = args.next().unwrap_or_else(|| fail("MISSING_TTL_ARG"));
                        ttl_seconds = t.parse::<u64>().unwrap_or_else(|error| {
                            fail(format!(
                                "GOAL_TTL_INVALID: '{}' is not an unsigned integer: {}",
                                t, error
                            ))
                        });
                    }
                    "--json" => format_json = true,
                    _ => fail(format!("UNKNOWN_GOAL_SUBSCRIBE_OPTION:{}", arg)),
                }
            }

            let raw_goal = goal_file.unwrap_or_else(|| {
                fail("USAGE: appsdk goal subscribe --goal <path.md> [--interval <duration>] [--repeat <1..100>] [--ttl <seconds>]")
            });
            if !(1..=100).contains(&repeat_count) {
                fail("GOAL_REPEAT_COUNT_INVALID: --repeat must be from 1 through 100");
            }
            if ttl_seconds == 0 {
                fail("GOAL_TTL_INVALID: '0' must be greater than zero");
            }
            if !raw_goal.to_lowercase().ends_with(".md") {
                fail(format!(
                    "GOAL_PATH_MUST_BE_MD_FILE: '{}' is not a markdown file (.md)",
                    raw_goal
                ));
            }

            let goal_path = if Path::new(&raw_goal).is_absolute() {
                PathBuf::from(&raw_goal)
            } else {
                root.join(&raw_goal)
            };

            if !goal_path.exists() || !goal_path.is_file() {
                fail(format!(
                    "GOAL_FILE_NOT_FOUND: '{}' does not exist or is not a file",
                    goal_path.display()
                ));
            }

            let every_ms = parse_duration_to_ms(&interval_str).unwrap_or_else(|e| fail(e));
            // A goal deadline is armed with an absolute at-ms that Collab
            // validates after the subscribe request has queued behind the
            // daemon's batch budget. An interval shorter than that budget can
            // already be past by then, so reject it here, before the goal
            // record is mutated, instead of arming a subscription that Collab
            // will refuse and leaving subscription_id stranded at null.
            if every_ms < GOAL_MIN_INTERVAL_MS {
                fail(format!(
                    "GOAL_INTERVAL_TOO_SHORT:{}: a goal deadline trigger is validated after the subscribe request can queue for up to {} seconds, so the interval must be at least {} seconds; rerun with --interval {}m",
                    interval_str,
                    GOAL_MIN_INTERVAL_MS / 1000,
                    GOAL_MIN_INTERVAL_MS / 1000,
                    GOAL_MIN_INTERVAL_MS / 60_000
                ));
            }
            let period_interval_ms = every_ms.min(i64::MAX as u64) as i64;
            let scope = match resolve_goal_scope(root) {
                Ok(scope) => scope,
                Err(error) => goal_fail(format_json, &error, None),
            };
            let goal_prompt = generate_long_horizon_goal_prompt(
                &goal_path,
                &interval_str,
                scope.role,
                scope.effective_peer_charter.as_deref(),
            );
            let canonical_goal_path = goal_path
                .canonicalize()
                .unwrap_or_else(|_| goal_path.clone());
            let goal_revision = fs::read(&goal_path)
                .map(|content| sha256(&String::from_utf8_lossy(&content)))
                .unwrap_or_else(|error| {
                    goal_fail(
                        format_json,
                        &format!("GOAL_FILE_READ_FAILED:{}", error),
                        None,
                    )
                });

            let owner = scope.owner.clone();
            let _goal_lock = match GoalLock::acquire(&scope) {
                Ok(lock) => lock,
                Err(error) => goal_fail(format_json, &error, None),
            };
            let relative_goal_path = canonical_goal_path
                .strip_prefix(&scope.invocation_root)
                .ok();
            let records = goal_records_read(&scope)
                .unwrap_or_else(|error| goal_fail(format_json, &error, None));
            let mut matching = records.iter().filter(|record| {
                record["goal_path"]
                    .as_str()
                    .is_some_and(|path| Path::new(path) == canonical_goal_path)
                    || relative_goal_path.is_some_and(|path| {
                        record["goal_relative_path"]
                            .as_str()
                            .is_some_and(|retained| Path::new(retained) == path)
                    })
            });
            let matched = matching.next();
            if matching.next().is_some() {
                drop(_goal_lock);
                goal_fail(
                    format_json,
                    "GOAL_RECORD_SELECTOR_REQUIRED: more than one retained goal uses this document",
                    None,
                );
            }
            let goal_id = matched
                .and_then(|record| record["goal_id"].as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| sha256(&canonical_goal_path.to_string_lossy()));
            let existing = match goal_record_read_selected(&scope, &goal_id) {
                Ok(existing) => existing,
                Err(error) => {
                    drop(_goal_lock);
                    goal_fail(format_json, &error, None)
                }
            };
            let goal_subject = format!("goal:{}", goal_id);
            let mut terminal_previous = None;
            let mut due_deadline_rearm = None;
            if let Some(existing) = existing.as_ref() {
                if existing["desired"].as_str() == Some("cancel_pending") {
                    if let Some(retained_id) = goal_record_subscription_id(existing) {
                        match goal_subscription_status(root, &scope, existing, &retained_id) {
                            Ok((remote_status, remote_record)) => {
                                if goal_subscription_is_terminal(&remote_status) {
                                    terminal_previous = Some((remote_status, remote_record));
                                } else {
                                    let matched_subject =
                                        remote_record["subject"].as_str().unwrap_or("unknown");
                                    let error = format!(
                                        "GOAL_CANCEL_PENDING_RECONCILIATION_REQUIRED: subscription {} remains {} under subject {}; rerun goal cancel before subscribing",
                                        retained_id, remote_status, matched_subject
                                    );
                                    drop(_goal_lock);
                                    goal_fail(format_json, &error, Some(existing));
                                }
                            }
                            Err(error)
                                if !error.starts_with("GOAL_STATUS_SUBSCRIPTION_NOT_FOUND:") =>
                            {
                                let error =
                                    format!("GOAL_CANCEL_PENDING_RECONCILIATION_FAILED:{}", error);
                                drop(_goal_lock);
                                goal_fail(format_json, &error, Some(existing));
                            }
                            Err(_) => {}
                        }
                    }
                    match goal_subscription_by_subject_candidates(
                        root,
                        &scope,
                        Some(existing),
                        &goal_subject,
                    ) {
                        Ok(Some((subscription_id, _, _, matched_subject))) => {
                            let error = format!(
                                "GOAL_CANCEL_PENDING_RECONCILIATION_REQUIRED: armed subscription {} remains under subject {}; rerun goal cancel before subscribing",
                                subscription_id, matched_subject
                            );
                            drop(_goal_lock);
                            goal_fail(format_json, &error, Some(existing));
                        }
                        Ok(None) => {}
                        Err(error) => {
                            let error =
                                format!("GOAL_CANCEL_PENDING_RECONCILIATION_FAILED:{}", error);
                            drop(_goal_lock);
                            goal_fail(format_json, &error, Some(existing));
                        }
                    }
                }
                if matches!(
                    existing["desired"].as_str(),
                    Some("subscribed" | "recovery_required")
                ) {
                    let recovering = existing["desired"].as_str() == Some("recovery_required");
                    let retained = goal_record_subscription_id(existing).map(|id| {
                        let status = goal_subscription_status(root, &scope, existing, &id);
                        (id, status)
                    });
                    let candidate = match retained {
                        Some((_id, Ok((remote_status, remote_record))))
                            if goal_subscription_is_terminal(&remote_status) =>
                        {
                            terminal_previous = Some((remote_status, remote_record));
                            goal_subscription_by_subject_candidates(
                                root,
                                &scope,
                                Some(existing),
                                &goal_subject,
                            )
                        }
                        Some((id, Ok((remote_status, remote_record)))) => {
                            let matched_subject = remote_record["subject"]
                                .as_str()
                                .filter(|subject| !subject.trim().is_empty())
                                .unwrap_or(&goal_subject)
                                .to_owned();
                            match goal_subscription_by_subject_candidates(
                                root,
                                &scope,
                                Some(existing),
                                &goal_subject,
                            ) {
                                Ok(Some(current)) => Ok(Some(current)),
                                Ok(None) => {
                                    Ok(Some((id, remote_status, remote_record, matched_subject)))
                                }
                                Err(error) => Err(error),
                            }
                        }
                        Some((_, Err(error)))
                            if !error.starts_with("GOAL_STATUS_SUBSCRIPTION_NOT_FOUND:") =>
                        {
                            Err(error)
                        }
                        _ => goal_subscription_by_subject_candidates(
                            root,
                            &scope,
                            Some(existing),
                            &goal_subject,
                        ),
                    };
                    match candidate {
                        Ok(Some((
                            subscription_id,
                            remote_status,
                            remote_record,
                            matched_subject,
                        ))) => {
                            if existing["goal_id"].as_str() != Some(goal_id.as_str()) {
                                drop(_goal_lock);
                                goal_fail(
                                    format_json,
                                    "GOAL_ALREADY_SUBSCRIBED: cancel the existing goal before subscribing another",
                                    Some(existing),
                                );
                            }
                            if remote_record["periodic_declared"].as_bool() != Some(true)
                                && goal_deadline_trigger_is_due(&remote_record, goal_now_ms())
                            {
                                // Replace the due legacy one-shot and retire
                                // its old batch in one daemon operation.
                                due_deadline_rearm = Some(matched_subject);
                            } else {
                                let mut response = existing.clone();
                                let remote_armed = remote_status == "armed";
                                let retained_subject =
                                    existing["subject"].as_str().map(str::to_owned);
                                response["subscription_id"] = Value::String(subscription_id);
                                project_goal_schedule(&mut response, &remote_record);
                                response["collab_subscription"] = remote_record;
                                response["remote_state"] = Value::String(remote_status.clone());
                                response["desired"] = Value::String(
                                    if remote_armed {
                                        "subscribed"
                                    } else {
                                        "recovery_required"
                                    }
                                    .into(),
                                );
                                response["observed"] = Value::String(if remote_armed {
                                    "subscribed".into()
                                } else {
                                    remote_status
                                });
                                response["active"] = Value::Bool(remote_armed);
                                response["collab_subscribed"] = Value::Bool(remote_armed);
                                response["error"] = Value::Null;
                                response["idempotent"] = Value::Bool(true);
                                response["goal_prompt"] = Value::String(goal_prompt);
                                if recovering {
                                    response["recovered_at"] =
                                        Value::String(chrono::Utc::now().to_rfc3339());
                                }
                                if retained_subject.as_deref() != Some(matched_subject.as_str()) {
                                    response["subject_migration"] = serde_json::json!({
                                        "from": retained_subject,
                                        "to": matched_subject,
                                        "status": "canonical_subject_migrated",
                                        "migrated_at": chrono::Utc::now().to_rfc3339()
                                    });
                                    response["subject"] = Value::String(matched_subject);
                                }
                                let patrol = goal_ensure_project_patrol(root, &scope);
                                goal_record_apply_patrol(&mut response, &patrol);
                                if recovering
                                    || response["subscription_id"] != existing["subscription_id"]
                                    || response["subject"] != existing["subject"]
                                    || response["patrol_subscription_id"]
                                        != existing["patrol_subscription_id"]
                                {
                                    response["revision"] = Value::Number(
                                        (existing["revision"].as_u64().unwrap_or(0) + 1).into(),
                                    );
                                    if let Err(error) = goal_record_write(&scope, &response) {
                                        drop(_goal_lock);
                                        goal_fail(format_json, &error, Some(&response));
                                    }
                                }
                                if format_json {
                                    println!(
                                        "{}",
                                        serde_json::to_string_pretty(&response).unwrap()
                                    );
                                } else {
                                    println!("Long-horizon goal already registered:");
                                    println!("- Goal file: {}", canonical_goal_path.display());
                                    println!("- Existing Collab subscription retained");
                                    goal_print_patrol_status(&response);
                                }
                                return;
                            }
                        }
                        Ok(None) if recovering || terminal_previous.is_some() => {}
                        Ok(None) => {
                            let retained = goal_record_subscription_id(existing).map(|id| {
                                goal_subscription_status(root, &scope, existing, &id)
                                    .map(|(status, remote_record)| (status, remote_record))
                            });
                            match retained {
                                Some(Ok((remote_status, remote_record)))
                                    if existing["goal_id"].as_str() == Some(goal_id.as_str())
                                        && goal_subscription_is_terminal(&remote_status) =>
                                {
                                    terminal_previous = Some((remote_status, remote_record));
                                }
                                _ => {
                                    let mut recovery = existing.clone();
                                    goal_mark_recovery_required(
                                        &mut recovery,
                                        "GOAL_EXISTING_SUBSCRIPTION_NOT_RECONCILED: no armed deadline subscription matches the retained or canonical subject".into(),
                                    );
                                    if let Err(error) = goal_record_write(&scope, &recovery) {
                                        drop(_goal_lock);
                                        goal_fail(format_json, &error, Some(&recovery));
                                    }
                                    drop(_goal_lock);
                                    goal_fail(
                                        format_json,
                                        recovery["error"].as_str().unwrap(),
                                        Some(&recovery),
                                    );
                                }
                            }
                        }
                        Err(error) => {
                            let mut recovery = existing.clone();
                            goal_mark_recovery_required(&mut recovery, error.clone());
                            if let Err(write_error) = goal_record_write(&scope, &recovery) {
                                drop(_goal_lock);
                                goal_fail(format_json, &write_error, Some(&recovery));
                            }
                            drop(_goal_lock);
                            goal_fail(format_json, &error, Some(&recovery));
                        }
                    }
                }
            }

            let mut trigger_ms = goal_now_ms().saturating_add(every_ms.min(i64::MAX as u64) as i64);
            let periodic = due_deadline_rearm.is_none();
            let recovery = if periodic {
                "The daemon repeats this goal for the declared interval and count or until TTL expiry. Cancel the goal to stop it early."
            } else {
                "The daemon schedules one deadline. Cancel the goal to stop it early."
            };
            let mut record = serde_json::json!({
                "schema_version": 1,
                "goal_id": goal_id,
                "goal_revision": goal_revision,
                "revision": 1,
                "desired": "subscribed",
                "observed": "pending",
                "goal_path": canonical_goal_path.to_string_lossy(),
                "interval": interval_str,
                "every_ms": every_ms,
                "trigger_ms": trigger_ms,
                "repeat_count": if periodic { repeat_count } else { 1 },
                "requested_repeat_count": if periodic { repeat_count } else { 1 },
                "schedule": if periodic { "periodic" } else { "one-shot" },
                "local_schedule": if periodic { "daemon-periodic" } else { "daemon-one-shot" },
                "periodic_declared": periodic,
                "rearm_interval_ms": every_ms,
                "ttl_seconds": ttl_seconds,
                "owner": owner,
                "subject": due_deadline_rearm.as_deref().unwrap_or(&goal_subject),
                "collab_subscribed": false,
                "collab_subscription": Value::Null,
                "subscription_id": Value::Null,
                "remote_state": "pending",
                "error": Value::Null,
                "registered_at": chrono::Utc::now().to_rfc3339(),
                "active": false,
                "recovery": recovery,
            });
            if let Some(previous) = existing.as_ref().filter(|previous| {
                previous["desired"].as_str() == Some("recovery_required")
                    || previous["desired"].as_str() == Some("cancel_pending")
                    || terminal_previous.is_some()
            }) {
                let mut previous = previous.clone();
                if let Some((remote_status, remote_record)) = terminal_previous {
                    previous["remote_state"] = Value::String(remote_status.clone());
                    previous["observed"] = Value::String(remote_status);
                    previous["active"] = Value::Bool(false);
                    previous["collab_subscribed"] = Value::Bool(false);
                    previous["collab_subscription"] = remote_record;
                }
                if let Some(previous_object) = previous.as_object_mut() {
                    previous_object.remove("recovery_history");
                }
                record["recovery_history"] = serde_json::json!([{
                    "previous_record": previous,
                    "recovered_at": chrono::Utc::now().to_rfc3339()
                }]);
            }
            if let Err(error) = goal_record_write(&scope, &record) {
                record["error"] = Value::String(error.clone());
                drop(_goal_lock);
                goal_fail(format_json, &error, Some(&record));
            }
            // Recompute the absolute trigger at the last possible moment before
            // the subscribe call. The interval floor keeps Collab's validation
            // inside the future for a slow subscribe path; this keeps the
            // actual at-ms from carrying the record-write delay as well.
            trigger_ms = goal_now_ms().saturating_add(every_ms.min(i64::MAX as u64) as i64);
            record["trigger_ms"] = Value::Number(trigger_ms.into());
            let remote_goal_id = due_deadline_rearm
                .as_deref()
                .and_then(|subject| subject.strip_prefix("goal:"))
                .unwrap_or(&goal_id);
            let collab_sub = goal_reconcile_active(
                root,
                remote_goal_id,
                &owner,
                trigger_ms,
                ttl_seconds,
                periodic.then_some(period_interval_ms),
                periodic.then_some(repeat_count),
                &goal_prompt,
                !periodic,
            );

            let (collab_subscribed, sub_details, subscription_id, sub_error) = match collab_sub {
                Ok((response, id)) => {
                    let subscription = response.get("subscription").unwrap_or(&response);
                    if let Err(error) = goal_check_subscription_owner(&scope, subscription) {
                        goal_mark_recovery_required(&mut record, error.clone());
                        if let Err(write_error) = goal_record_write(&scope, &record) {
                            goal_fail(format_json, &write_error, Some(&record));
                        }
                        goal_fail(format_json, &error, Some(&record));
                    }
                    (true, Some(response), Some(id), None)
                }
                Err(error) => (
                    false,
                    None,
                    None,
                    Some(
                        if matches!(
                            error.as_str(),
                            "GOAL_COLLAB_COMMAND_TIMEOUT" | "GOAL_COLLAB_OUTPUT_DRAIN_TIMEOUT"
                        ) {
                            error
                        } else {
                            format!("GOAL_RECONCILE_ACTIVE_FAILED:{}", error)
                        },
                    ),
                ),
            };

            if let Some(subscription) = sub_details
                .as_ref()
                .and_then(|response| response.get("subscription"))
            {
                project_goal_schedule(&mut record, subscription);
                if subscription["subject"] == goal_subject {
                    record["subject"] = subscription["subject"].clone();
                }
            }
            record["goal_relative_path"] = serde_json::json!(relative_goal_path);
            record["collab_subscribed"] = Value::Bool(collab_subscribed);
            record["collab_subscription"] = sub_details.unwrap_or(Value::Null);
            record["subscription_id"] = subscription_id.map(Value::String).unwrap_or(Value::Null);
            record["remote_state"] = Value::String(if collab_subscribed {
                "armed".into()
            } else {
                "unknown".into()
            });
            record["observed"] = Value::String(if collab_subscribed {
                "subscribed".into()
            } else {
                "unknown".into()
            });
            record["active"] = Value::Bool(collab_subscribed);
            record["error"] = sub_error.map(Value::String).unwrap_or(Value::Null);
            let subscription_not_armed_error = record["error"].as_str().and_then(|error| {
                error
                    .starts_with("GOAL_ONE_SHOT_SUBSCRIPTION_NOT_ARMED:")
                    .then_some(error.to_string())
            });
            if !collab_subscribed {
                if let Some(error) = subscription_not_armed_error {
                    goal_mark_recovery_required(&mut record, error);
                } else if let Some(error) = record["error"]
                    .as_str()
                    .filter(|_| record["subscription_id"].as_str().is_none())
                    .filter(|error| goal_subscribe_failure_allows_no_subscription_recovery(error))
                    .map(str::to_owned)
                {
                    goal_mark_recovery_required(&mut record, error);
                }
            }
            record["revision"] = Value::Number(2.into());
            if collab_subscribed {
                let patrol = goal_ensure_project_patrol(root, &scope);
                goal_record_apply_patrol(&mut record, &patrol);
            }
            if let Err(error) = goal_record_write(&scope, &record) {
                record["local_persistence_error"] = Value::String(error.clone());
                let error = if collab_subscribed {
                    record["recovery"] = Value::String(
                        "Restore local storage and run appsdk goal status to reconcile the retained subscription.".into(),
                    );
                    format!("GOAL_SUBSCRIBE_REMOTE_APPLIED_LOCAL_PERSISTENCE_FAILED:{error}")
                } else {
                    error
                };
                record["error"] = Value::String(error.clone());
                drop(_goal_lock);
                goal_fail(format_json, &error, Some(&record));
            }

            if !collab_subscribed {
                let error = record["error"].as_str().unwrap_or("GOAL_SUBSCRIBE_UNKNOWN");
                drop(_goal_lock);
                goal_fail(format_json, error, Some(&record));
            } else if format_json {
                let mut resp = record.clone();
                resp["goal_prompt"] = Value::String(goal_prompt);
                println!("{}", serde_json::to_string_pretty(&resp).unwrap());
            } else {
                println!("Long-horizon goal successfully registered:");
                println!("- Goal file: {}", goal_path.display());
                if periodic {
                    println!("- Periodic deadline: first trigger after {}, recurring every {}, up to {} deliveries; TTL {} seconds", interval_str, interval_str, repeat_count, ttl_seconds);
                    println!("- Collab notification status: periodic subscription armed; each occurrence is consumed independently");
                } else {
                    println!("- Collab notification status: one-shot deadline armed");
                }
                goal_print_patrol_status(&record);
                println!("\n{}", goal_prompt);
            }
}

pub(super) fn goal_list<I: Iterator<Item = String>>(root: &Path, mut args: I) {
            let mut format_json = false;
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--json" => format_json = true,
                    other => fail(format!("UNKNOWN_GOAL_LIST_OPTION:{}", other)),
                }
            }
            let scope = match resolve_goal_read_scope(root) {
                Ok(scope) => scope,
                Err(error) => goal_fail(format_json, &error, None),
            };
            let retained = match goal_records_read(&scope) {
                Ok(records) => records,
                Err(error) => goal_fail(format_json, &error, None),
            };
            let subscriptions = goal_notify_subscriptions(root);
            let mut goals = Vec::new();
            let mut retained_ids = std::collections::BTreeSet::new();
            for record in retained {
                if let Some(goal_id) = record["goal_id"].as_str() {
                    retained_ids.insert(goal_id.to_owned());
                }
                if let Some(subject_id) = record["subject"]
                    .as_str()
                    .and_then(|subject| subject.strip_prefix("goal:"))
                {
                    retained_ids.insert(subject_id.to_owned());
                }
                let (projection, observation_error) =
                    goal_record_observation(&scope, &record, &subscriptions);
                goals.push(serde_json::json!({
                    "goal_id": projection["goal_id"],
                    "goal_path": projection["goal_path"],
                    "owner": projection["owner"],
                    "record_source": projection["record_source"],
                    "desired": projection["desired"],
                    "observed": projection["observed"],
                    "active": projection["active"],
                    "subscription_id": goal_record_subscription_id(&projection),
                    "observation_error": observation_error,
                    "record": projection,
                }));
            }
            let (remote_only, remote_error) = match subscriptions.as_ref() {
                Ok(snapshot) => {
                    let mut remote_only = Vec::new();
                    let mut seen = retained_ids;
                    for subscription in snapshot {
                        if subscription["event"].as_str() != Some("deadline") {
                            continue;
                        }
                        let Some(subject) = subscription["subject"].as_str() else {
                            continue;
                        };
                        let Some(goal_id) = subject.strip_prefix("goal:") else {
                            continue;
                        };
                        if goal_check_subscription_owner(&scope, subscription).is_err()
                            || !seen.insert(goal_id.to_owned())
                        {
                            continue;
                        }
                        let selected = match goal_schedule_from_snapshot(
                            &scope, snapshot, None, subject,
                        ) {
                            Ok(Some(selected)) => selected,
                            Ok(None) => continue,
                            Err(error) => {
                                remote_only.push(serde_json::json!({
                                    "goal_id": goal_id, "owner": scope.owner, "record_source": "remote-only",
                                    "desired": "unretained", "observed": "unknown", "active": false,
                                    "observation_error": error, "record": Value::Null,
                                }));
                                continue;
                            }
                        };
                        remote_only.push(serde_json::json!({
                            "goal_id": goal_id,
                            "owner": scope.owner,
                            "record_source": "remote-only",
                            "desired": "unretained",
                            "observed": selected["status"],
                            "active": selected["status"] == "armed",
                            "subscription_id": selected["id"],
                            "record": Value::Null,
                            "subscription": selected,
                        }));
                    }
                    (remote_only, None)
                }
                Err(error) => (Vec::new(), Some(error)),
            };
            goals.extend(remote_only);
            if format_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "count": goals.len(),
                        "goals": goals,
                        "remote_error": remote_error,
                    }))
                    .unwrap()
                );
            } else if goals.is_empty() {
                println!("No retained goals.");
            } else {
                for goal in goals {
                    println!(
                        "{} | {} | {} | {}",
                        goal["goal_id"].as_str().unwrap_or("unknown"),
                        goal["record_source"].as_str().unwrap_or("unknown"),
                        goal["observed"].as_str().unwrap_or("unknown"),
                        goal["goal_path"].as_str().unwrap_or("")
                    );
                }
            }
}

pub(super) fn goal_status<I: Iterator<Item = String>>(root: &Path, mut args: I) {
            let mut format_json = false;
            let mut goal_id = None;
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--json" => format_json = true,
                    "--goal-id" => {
                        goal_id = Some(args.next().unwrap_or_else(|| fail("MISSING_GOAL_ID_ARG")))
                    }
                    other => fail(format!("UNKNOWN_GOAL_STATUS_OPTION:{}", other)),
                }
            }
            let scope = match resolve_goal_read_scope(root) {
                Ok(scope) => scope,
                Err(error) => goal_fail(format_json, &error, None),
            };
            let subscriptions = goal_notify_subscriptions(root);
            let existing = match goal_select_record_with_snapshot(
                &scope,
                goal_id.as_deref(),
                &subscriptions,
            ) {
                Ok(existing) => existing,
                Err(error) => goal_fail(format_json, &error, None),
            };
            let Some(record) = existing else {
                if format_json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "active": false, "desired": "unknown", "observed": "unknown",
                            "error": "GOAL_RECORD_NOT_FOUND",
                            "recovery": "use appsdk goal list to find the exact goal ID",
                        })
                    );
                } else {
                    println!(
                        "Goal status unknown: use appsdk goal list to find the exact goal ID."
                    );
                }
                return;
            };
            let (mut record, reconcile_error) =
                goal_record_observation(&scope, &record, &subscriptions);
            if record["observed"] == "armed" && reconcile_error.is_none() {
                record["observed"] = Value::String("subscribed".into());
            }
            if format_json {
                let payload = serde_json::json!({
                    "active": record["active"].as_bool().unwrap_or(false),
                    "desired": record["desired"].as_str().unwrap_or("unknown"),
                    "observed": record["observed"].as_str().unwrap_or("unknown"),
                    "goal_id": record["goal_id"].as_str(),
                    "goal_path": record["goal_path"].as_str(),
                    "interval": record["interval"].as_str(),
                    "subscription_id": goal_record_subscription_id(&record),
                    "collab_subscribed": record["collab_subscribed"].as_bool(),
                    "error": record["error"],
                    "reconciliation_error": reconcile_error,
                    "record": record,
                });
                println!("{}", serde_json::to_string_pretty(&payload).unwrap());
            } else {
                println!("Active Long-Horizon Goal:");
                println!(
                    "- Goal: {}",
                    record["goal_path"].as_str().unwrap_or("unknown")
                );
                println!(
                    "- Interval: {}",
                    record["interval"].as_str().unwrap_or("unknown")
                );
                println!(
                    "- Registered at: {}",
                    record["registered_at"].as_str().unwrap_or("unknown")
                );
                println!("- Active: {}", record["active"].as_bool().unwrap_or(false));
                println!(
                    "- Desired: {} | Observed: {}",
                    record["desired"].as_str().unwrap_or("unknown"),
                    record["observed"].as_str().unwrap_or("unknown")
                );
                if let Some(error) = record["error"].as_str() {
                    println!("- Error: {}", error);
                }
            }
}

pub(super) fn goal_edit<I: Iterator<Item = String>>(root: &Path, mut args: I) {
            let mut format_json = false;
            let mut goal_id = None;
            let mut goal_file = None;
            let mut interval_str = None;
            let mut repeat_count = None;
            let mut ttl_seconds = None;
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--json" => format_json = true,
                    "--goal-id" => {
                        goal_id = Some(args.next().unwrap_or_else(|| fail("MISSING_GOAL_ID_ARG")));
                    }
                    "-g" | "--goal" => {
                        goal_file = Some(args.next().unwrap_or_else(|| fail("MISSING_GOAL_ARG")));
                    }
                    "-i" | "--interval" | "--every" | "--period" => {
                        interval_str =
                            Some(args.next().unwrap_or_else(|| fail("MISSING_INTERVAL_ARG")));
                    }
                    "-r" | "--repeat" | "--repeat-count" => {
                        let raw = args.next().unwrap_or_else(|| fail("MISSING_REPEAT_ARG"));
                        repeat_count = Some(raw.parse::<u32>().unwrap_or_else(|error| {
                            fail(format!(
                                "GOAL_REPEAT_COUNT_INVALID: '{}' is not an integer: {}",
                                raw, error
                            ))
                        }));
                    }
                    "--ttl" | "--ttl-seconds" => {
                        let raw = args.next().unwrap_or_else(|| fail("MISSING_TTL_ARG"));
                        ttl_seconds = Some(raw.parse::<u64>().unwrap_or_else(|error| {
                            fail(format!(
                                "GOAL_TTL_INVALID: '{}' is not an unsigned integer: {}",
                                raw, error
                            ))
                        }));
                    }
                    other => fail(format!("UNKNOWN_GOAL_EDIT_OPTION:{}", other)),
                }
            }
            let goal_id = goal_id.unwrap_or_else(|| {
                fail("USAGE: appsdk goal edit --goal-id <id> [--goal <path.md>] [--interval <duration>] [--repeat <1..100>] [--ttl <seconds>]")
            });
            if repeat_count.is_some_and(|repeat| !(1..=100).contains(&repeat)) {
                fail("GOAL_REPEAT_COUNT_INVALID: --repeat must be from 1 through 100");
            }
            if ttl_seconds.is_some_and(|ttl| ttl == 0) {
                fail("GOAL_TTL_INVALID: '0' must be greater than zero");
            }
            let interval_ms = match interval_str.as_deref() {
                Some(interval) => {
                    let every_ms =
                        parse_duration_to_ms(interval).unwrap_or_else(|error| fail(error));
                    if every_ms < GOAL_MIN_INTERVAL_MS {
                        fail(format!(
                            "GOAL_INTERVAL_TOO_SHORT:{}: use at least {} seconds",
                            interval,
                            GOAL_MIN_INTERVAL_MS / 1000
                        ));
                    }
                    Some(every_ms.min(i64::MAX as u64) as i64)
                }
                None => None,
            };
            let scope = match resolve_goal_scope(root) {
                Ok(scope) => scope,
                Err(error) => goal_fail(format_json, &error, None),
            };
            let _goal_lock = match GoalLock::acquire(&scope) {
                Ok(lock) => lock,
                Err(error) => goal_fail(format_json, &error, None),
            };
            let subscriptions = goal_notify_subscriptions(root);
            let Some(record) =
                (match goal_select_record_with_snapshot(&scope, Some(&goal_id), &subscriptions) {
                    Ok(record) => record,
                    Err(error) => {
                        drop(_goal_lock);
                        goal_fail(format_json, &error, None)
                    }
                })
            else {
                drop(_goal_lock);
                goal_fail(
                    format_json,
                    &format!("GOAL_RECORD_NOT_FOUND:{goal_id}"),
                    None,
                );
            };
            let retained = record;
            let (record, observation_error) =
                goal_record_observation(&scope, &retained, &subscriptions);
            if observation_error
                .as_deref()
                .is_some_and(|error| error.starts_with("GOAL_RECONCILE_SUBJECT_AMBIGUOUS"))
            {
                drop(_goal_lock);
                goal_fail(
                    format_json,
                    observation_error.as_deref().unwrap(),
                    Some(&record),
                );
            }
            let remote_goal_id = record["collab_subscription"]["subject"]
                .as_str()
                .and_then(|subject| subject.strip_prefix("goal:"))
                .unwrap_or(&goal_id);
            let Some(expected_subscription_id) = goal_record_subscription_id(&record) else {
                drop(_goal_lock);
                goal_fail(
                    format_json,
                    "GOAL_EDIT_SELECTION_UNAVAILABLE: read the exact subscription before editing",
                    Some(&record),
                );
            };
            let owner = scope.owner.clone();
            let path_update = goal_file.map(|raw_goal| {
                if !raw_goal.to_lowercase().ends_with(".md") {
                    fail(format!(
                        "GOAL_PATH_MUST_BE_MD_FILE: '{}' is not a markdown file (.md)",
                        raw_goal
                    ));
                }
                let path = if Path::new(&raw_goal).is_absolute() {
                    PathBuf::from(&raw_goal)
                } else {
                    root.join(&raw_goal)
                };
                if !path.is_file() {
                    fail(format!(
                        "GOAL_FILE_NOT_FOUND: '{}' does not exist or is not a file",
                        path.display()
                    ));
                }
                let revision = fs::read(&path)
                    .map(|content| sha256(&String::from_utf8_lossy(&content)))
                    .unwrap_or_else(|error| fail(format!("GOAL_FILE_READ_FAILED:{}", error)));
                let canonical = path.canonicalize().unwrap_or(path);
                (canonical, revision)
            });
            let effective_interval = interval_str
                .as_deref()
                .or_else(|| record["interval"].as_str())
                .unwrap_or("10m");
            let content = path_update.as_ref().map(|(path, _)| {
                generate_long_horizon_goal_prompt(
                    path,
                    effective_interval,
                    scope.role,
                    scope.effective_peer_charter.as_deref(),
                )
            });
            let edit_result = goal_reconcile_edit(
                root,
                remote_goal_id,
                &owner,
                &expected_subscription_id,
                ttl_seconds,
                interval_ms,
                repeat_count,
                content.as_deref(),
            );
            let receipt = match edit_result {
                Ok(receipt) => receipt,
                Err(error) => {
                    let mut retained = record.clone();
                    if error.starts_with("GOAL_RECONCILE_RESPONSE_")
                        || error.contains("DAEMON_UNKNOWN:")
                        || error.starts_with("GOAL_RECONCILE_EDIT_COLLAB_FAILED:exit=124:")
                        || matches!(
                        error.as_str(),
                        "GOAL_COLLAB_COMMAND_TIMEOUT"
                            | "GOAL_RECONCILE_EDIT_COLLAB_FAILED:GOAL_COLLAB_OUTPUT_DRAIN_TIMEOUT"
                            | "GOAL_RECONCILE_EDIT_COLLAB_FAILED:exit=124"
                    ) {
                        let mut requested = serde_json::json!({});
                        if let Some(interval_ms) = interval_ms {
                            requested["interval_ms"] = Value::Number(interval_ms.into());
                        }
                        if let Some(repeat_count) = repeat_count {
                            requested["repeat_count"] = Value::Number(repeat_count.into());
                        }
                        if let Some(ttl_seconds) = ttl_seconds {
                            requested["ttl_seconds"] = Value::Number(ttl_seconds.into());
                        }
                        if let Some(content) = content {
                            requested["content"] = Value::String(content);
                        }
                        retained["edit_reconciliation"] = serde_json::json!({
                            "status": "pending",
                            "original_error": error,
                            "requested": requested,
                            "document": path_update.as_ref().map(|(path, revision)| serde_json::json!({
                                "goal_path": path,
                                "goal_relative_path": path.strip_prefix(&scope.invocation_root).ok(),
                                "goal_revision": revision,
                            })),
                        });
                        goal_mark_recovery_required(
                            &mut retained,
                            "GOAL_EDIT_RESPONSE_UNKNOWN: remote result was not received; reconcile with goal status before retrying".into(),
                        );
                        if let Err(write_error) = goal_record_write(&scope, &retained) {
                            drop(_goal_lock);
                            goal_fail(format_json, &write_error, Some(&retained));
                        }
                        drop(_goal_lock);
                        goal_fail(
                            format_json,
                            retained["error"].as_str().unwrap(),
                            Some(&retained),
                        );
                    }
                    retained["error"] = Value::String(error.clone());
                    drop(_goal_lock);
                    goal_fail(format_json, &error, Some(&retained));
                }
            };
            let remote_status = receipt["status"].as_str().unwrap_or("unknown").to_owned();
            let mut updated = record.clone();
            if let Some(updated_object) = updated.as_object_mut() {
                updated_object.remove("edit_reconciliation");
            }
            updated["collab_subscription"] = receipt["subscription"].clone();
            project_goal_schedule(&mut updated, &receipt["subscription"]);
            updated["subscription_id"] = receipt["subscription"]["id"].clone();
            updated["subject"] = receipt["subscription"]["subject"].clone();
            updated["remote_state"] = Value::String(remote_status.clone());
            updated["observed"] = Value::String(remote_status.clone());
            updated["active"] = Value::Bool(remote_status == "armed");
            updated["collab_subscribed"] = Value::Bool(remote_status == "armed");
            updated["error"] = Value::Null;
            if let Some((path, revision)) = path_update {
                updated["goal_relative_path"] =
                    serde_json::json!(path.strip_prefix(&scope.invocation_root).ok());
                updated["goal_path"] = Value::String(path.to_string_lossy().into_owned());
                updated["goal_revision"] = Value::String(revision);
            }
            if let Some(interval) = interval_str {
                updated["interval"] = Value::String(interval.clone());
                if let Some(interval_ms) = interval_ms {
                    updated["every_ms"] = Value::Number(interval_ms.into());
                    updated["rearm_interval_ms"] = Value::Number(interval_ms.into());
                }
            }
            if let Some(repeat) = repeat_count {
                updated["repeat_count"] = Value::Number(repeat.into());
                updated["requested_repeat_count"] = Value::Number(repeat.into());
            }
            if let Some(ttl) = ttl_seconds {
                updated["ttl_seconds"] = Value::Number(ttl.into());
            }
            if remote_status == "armed" {
                updated["desired"] = Value::String("subscribed".into());
            }
            if updated != record
                || retained.get("edit_reconciliation").is_some()
                || updated["every_ms"] != retained["every_ms"]
                || updated["repeat_count"] != retained["repeat_count"]
                || updated["ttl_seconds"] != retained["ttl_seconds"]
            {
                updated["edit_receipt"] = receipt.clone();
                updated["revision"] =
                    Value::Number((record["revision"].as_u64().unwrap_or(0) + 1).into());
                if let Err(error) = goal_record_write(&scope, &updated) {
                    updated["active"] = Value::Bool(remote_status == "armed");
                    updated["collab_subscribed"] = Value::Bool(remote_status == "armed");
                    updated["observed"] = Value::String(remote_status.clone());
                    updated["remote_state"] = Value::String(remote_status.clone());
                    updated["local_persistence_error"] = Value::String(error.clone());
                    updated["error"] = Value::String(format!(
                        "GOAL_EDIT_REMOTE_APPLIED_LOCAL_PERSISTENCE_FAILED:{error}; goal_id={goal_id}; remote_status={remote_status}; remote receipt is retained in edit_receipt; the remote edit is applied while the local projection failed; rerun the same edit after restoring local storage"
                    ));
                    drop(_goal_lock);
                    goal_fail(
                        format_json,
                        updated["error"].as_str().unwrap(),
                        Some(&updated),
                    );
                }
            }
            if format_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "ok": true,
                        "status": remote_status,
                        "goal_id": updated["goal_id"],
                        "subscription_id": goal_record_subscription_id(&updated),
                        "receipt": receipt,
                        "record": updated,
                    }))
                    .unwrap()
                );
            } else {
                println!(
                    "Goal {} edited; observed {}.",
                    updated["goal_id"].as_str().unwrap_or("unknown"),
                    remote_status
                );
            }
}

pub(super) fn goal_cancel<I: Iterator<Item = String>>(root: &Path, mut args: I) {
            let mut format_json = false;
            let mut goal_id = None;
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--json" => format_json = true,
                    "--goal-id" => {
                        goal_id = Some(args.next().unwrap_or_else(|| fail("MISSING_GOAL_ID_ARG")))
                    }
                    other => fail(format!("UNKNOWN_GOAL_CANCEL_OPTION:{}", other)),
                }
            }
            let scope = match resolve_goal_scope(root) {
                Ok(scope) => scope,
                Err(error) => goal_fail(format_json, &error, None),
            };
            let owner = scope.owner.clone();
            let _goal_lock = match GoalLock::acquire(&scope) {
                Ok(lock) => lock,
                Err(error) => goal_fail(format_json, &error, None),
            };
            let subscriptions = goal_notify_subscriptions(root);
            let Some(mut record) =
                (match goal_select_record_with_snapshot(&scope, goal_id.as_deref(), &subscriptions)
                {
                    Ok(record) => record,
                    Err(error) => {
                        drop(_goal_lock);
                        goal_fail(format_json, &error, None)
                    }
                })
            else {
                drop(_goal_lock);
                goal_fail(format_json, "GOAL_CANCEL_SUBSCRIPTION_MISSING", None);
            };
            if record["owner"].as_str() != Some(owner.as_str()) {
                drop(_goal_lock);
                goal_fail(
                    format_json,
                    "GOAL_CANCEL_OWNER_MISMATCH: only the recorded goal owner may cancel this subscription",
                    Some(&record),
                );
            }
            let canonical = format!("goal:{}", record["goal_id"].as_str().unwrap_or_default());
            let before_end = subscriptions
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|snapshot| {
                    goal_schedule_from_snapshot(&scope, snapshot, Some(&record), &canonical)
                });
            if let Err(error) = &before_end {
                if error.starts_with("GOAL_RECONCILE_SUBJECT_AMBIGUOUS") {
                    drop(_goal_lock);
                    goal_fail(format_json, error, Some(&record));
                }
            }
            if record["subject"]
                .as_str()
                .is_some_and(|subject| subject != canonical)
                && !matches!(&before_end, Ok(Some(_)))
            {
                let detail = before_end
                    .as_ref()
                    .err()
                    .map_or("no exact deadline in the current snapshot", String::as_str);
                drop(_goal_lock);
                goal_fail(
                    format_json,
                    &format!("GOAL_CANCEL_SELECTION_UNAVAILABLE:{detail}"),
                    Some(&record),
                );
            }
            if record["desired"].as_str() == Some("unsubscribed")
                && record["observed"].as_str() == Some("cancelled")
                && record["cancel_receipt"]["desired"] == "ended"
                && before_end.as_ref().is_ok_and(|schedule| {
                    schedule.as_ref().is_some_and(|subscription| {
                        subscription["status"] == "cancelled"
                            && goal_record_subscription_id(&record)
                                .is_some_and(|id| subscription["id"] == id)
                    })
                })
            {
                if format_json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "ok": true,
                            "status": "cancelled",
                            "idempotent": true,
                            "subscription_id": goal_record_subscription_id(&record),
                            "revision": record["revision"],
                            "cancel_receipt": record["cancel_receipt"],
                            "record": record,
                        }))
                        .unwrap()
                    );
                } else {
                    println!("Goal subscription already cancelled.");
                }
                return;
            }
            let subject = record["subject"]
                .as_str()
                .filter(|value| !value.trim().is_empty())
                .map(str::to_owned);
            let canonical_subject = record["goal_id"]
                .as_str()
                .map(|goal_id| format!("goal:{}", goal_id))
                .unwrap_or_default();
            let Some(cancel_goal_id) = record["goal_id"]
                .as_str()
                .filter(|goal_id| !goal_id.trim().is_empty())
                .map(str::to_owned)
            else {
                drop(_goal_lock);
                goal_fail(
                    format_json,
                    "GOAL_CANCEL_GOAL_ID_MISSING: local goal record has no goal identity",
                    Some(&record),
                );
            };
            let subscription_id = goal_record_subscription_id(&record);
            if subscription_id.is_none() {
                let subject_result = goal_subscription_by_subject_candidates(
                    root,
                    &scope,
                    Some(&record),
                    &canonical_subject,
                );
                match subject_result {
                    Ok(Some((resolved_id, remote_status, remote_record, matched_subject))) => {
                        if subject.as_deref() != Some(matched_subject.as_str()) {
                            record["subject_migration"] = serde_json::json!({
                                "from": subject.clone(),
                                "to": matched_subject,
                                "status": "canonical_subject_migrated",
                                "migrated_at": chrono::Utc::now().to_rfc3339()
                            });
                            record["subject"] = Value::String(matched_subject.clone());
                        }
                        record["subscription_id"] = Value::String(resolved_id.clone());
                        record["collab_subscription"] = remote_record;
                        record["remote_state"] = Value::String(remote_status);
                        record["observed"] = Value::String("subscribed".into());
                        record["active"] = Value::Bool(true);
                        record["revision"] =
                            Value::Number((record["revision"].as_u64().unwrap_or(0) + 1).into());
                        if let Err(write_error) = goal_record_write(&scope, &record) {
                            record["error"] = Value::String(format!(
                                "GOAL_CANCEL_SUBJECT_BIND_RECORD_WRITE_FAILED:{}",
                                write_error
                            ));
                            drop(_goal_lock);
                            goal_fail(
                                format_json,
                                record["error"].as_str().unwrap(),
                                Some(&record),
                            );
                        }
                    }
                    Ok(None) => {
                        // The semantic reconcile can retire a canonical
                        // occurrence even when legacy subject lookup found
                        // none. Keep the record pending until the daemon
                        // returns its receipt.
                        record["remote_state"] = Value::String("no_matching_armed_subject".into());
                    }
                    Err(error) => {
                        record["desired"] = Value::String("cancel_pending".into());
                        record["observed"] = Value::String("unknown".into());
                        record["active"] = Value::Bool(false);
                        record["error"] = Value::String(error.clone());
                        record["remote_state"] = Value::String("unknown".into());
                        record["revision"] =
                            Value::Number((record["revision"].as_u64().unwrap_or(0) + 1).into());
                        if let Err(write_error) = goal_record_write(&scope, &record) {
                            record["error"] = Value::String(format!(
                                "GOAL_CANCEL_PENDING_RECORD_WRITE_FAILED:{}; original={}",
                                write_error, error
                            ));
                            drop(_goal_lock);
                            goal_fail(
                                format_json,
                                record["error"].as_str().unwrap(),
                                Some(&record),
                            );
                        }
                        drop(_goal_lock);
                        goal_fail(format_json, &error, Some(&record));
                    }
                }
            }
            record["desired"] = Value::String("cancel_pending".into());
            record["observed"] = Value::String("pending".into());
            record["active"] = Value::Bool(false);
            record["error"] = Value::Null;
            record["revision"] =
                Value::Number((record["revision"].as_u64().unwrap_or(0) + 1).into());
            if let Err(error) = goal_record_write(&scope, &record) {
                drop(_goal_lock);
                goal_fail(
                    format_json,
                    &format!("GOAL_CANCEL_PENDING_RECORD_WRITE_FAILED:{}", error),
                    Some(&record),
                );
            }
            let remote_goal_id = before_end
                .as_ref()
                .ok()
                .and_then(Option::as_ref)
                .and_then(|selected| selected["subject"].as_str())
                .and_then(|subject| subject.strip_prefix("goal:"))
                .unwrap_or(&cancel_goal_id);
            let cancel_result =
                goal_reconcile_ended(root, remote_goal_id, &owner, Some("appsdk-goal-cancel"));
            let cancel_receipt = match cancel_result {
                Ok(receipt) => receipt,
                Err(error) => {
                    record["desired"] = Value::String("cancel_pending".into());
                    record["observed"] = Value::String("unknown".into());
                    record["active"] = Value::Bool(false);
                    record["error"] = Value::String(error.clone());
                    record["remote_state"] = Value::String("unknown".into());
                    record["revision"] =
                        Value::Number((record["revision"].as_u64().unwrap_or(0) + 1).into());
                    if let Err(write_error) = goal_record_write(&scope, &record) {
                        record["error"] = Value::String(format!(
                            "GOAL_CANCEL_PENDING_RECORD_WRITE_FAILED:{}; original={}",
                            write_error, error
                        ));
                        drop(_goal_lock);
                        goal_fail(
                            format_json,
                            record["error"].as_str().unwrap(),
                            Some(&record),
                        );
                    }
                    drop(_goal_lock);
                    goal_fail(format_json, &error, Some(&record));
                }
            };
            let retired = cancel_receipt["retired_subscription_ids"].as_array();
            let selected = before_end.ok().flatten();
            let terminal = match cancel_receipt.get("ended_subscription") {
                Some(subscription) => (!subscription.is_null()).then_some(subscription),
                None => selected.as_ref().filter(|subscription| {
                    subscription["status"]
                        .as_str()
                        .is_some_and(goal_subscription_is_terminal)
                }),
            };
            let observed = if let Some(subscription) = terminal {
                subscription["status"].as_str().unwrap_or("ended")
            } else if retired.is_some_and(|ids| !ids.is_empty()) {
                "cancelled"
            } else {
                "ended"
            }
            .to_owned();
            if let Some(subscription) = terminal {
                record["subscription_id"] = subscription["id"].clone();
                record["subject"] = subscription["subject"].clone();
                project_goal_schedule(&mut record, subscription);
                record["collab_subscription"] = subscription.clone();
            } else {
                if let Some(id) = retired.and_then(|ids| ids.first()) {
                    record["subscription_id"] = id.clone();
                }
                record["collab_subscription"] = Value::Null;
            }
            record["desired"] = Value::String("unsubscribed".into());
            record["observed"] = Value::String(observed.clone());
            record["active"] = Value::Bool(false);
            record["remote_state"] = Value::String(observed.clone());
            record["error"] = Value::Null;
            record["cancel_receipt"] = cancel_receipt;
            record["cancelled_at"] = Value::String(chrono::Utc::now().to_rfc3339());
            record["revision"] =
                Value::Number((record["revision"].as_u64().unwrap_or(0) + 1).into());
            if let Err(error) = goal_record_write(&scope, &record) {
                record["desired"] = Value::String("cancel_pending".into());
                record["observed"] = Value::String("unknown".into());
                record["active"] = Value::Bool(false);
                record["error"] =
                    Value::String(format!("GOAL_CANCEL_RECORD_WRITE_FAILED:{}", error));
                record["revision"] =
                    Value::Number((record["revision"].as_u64().unwrap_or(0) + 1).into());
                drop(_goal_lock);
                goal_fail(
                    format_json,
                    record["error"].as_str().unwrap(),
                    Some(&record),
                );
            }
            if format_json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": true,
                        "status": observed,
                        "subscription_id": goal_record_subscription_id(&record),
                        "revision": record["revision"],
                        "cancel_receipt": record["cancel_receipt"],
                        "record": record,
                    })
                );
            } else {
                let final_id =
                    goal_record_subscription_id(&record).unwrap_or_else(|| cancel_goal_id.clone());
                println!("Goal schedule ended: {} ({})", final_id, observed);
            }
}

pub(super) fn goal_prompt<I: Iterator<Item = String>>(root: &Path, mut args: I) {
            let mut goal_file: Option<String> = None;
            let mut goal_id = None;
            let mut interval_str = None;
            let mut format_json = false;

            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "-g" | "--goal" => {
                        goal_file = Some(args.next().unwrap_or_else(|| fail("MISSING_GOAL_ARG")));
                    }
                    "--goal-id" => {
                        goal_id = Some(args.next().unwrap_or_else(|| fail("MISSING_GOAL_ID_ARG")));
                    }
                    "-i" | "--interval" | "--every" => {
                        interval_str =
                            Some(args.next().unwrap_or_else(|| fail("MISSING_INTERVAL_ARG")));
                    }
                    "--json" => format_json = true,
                    other => fail(format!("UNKNOWN_GOAL_PROMPT_OPTION:{}", other)),
                }
            }

            let scope = match resolve_goal_scope(root) {
                Ok(scope) => scope,
                Err(error) => goal_fail(format_json, &error, None),
            };
            let selected = goal_id
                .as_deref()
                .map(|goal_id| goal_record_select(&scope, Some(goal_id)))
                .transpose()
                .unwrap_or_else(|error| goal_fail(format_json, &error, None))
                .flatten();
            if goal_file.is_none() {
                goal_file = selected
                    .as_ref()
                    .and_then(|record| record["goal_path"].as_str())
                    .map(str::to_owned);
            }
            if interval_str.is_none() {
                interval_str = selected
                    .as_ref()
                    .and_then(|record| record["interval"].as_str())
                    .map(str::to_owned);
            }
            let raw_goal = goal_file.unwrap_or_else(|| {
                fail("USAGE: appsdk goal prompt --goal <path.md> | --goal-id <id> [--interval <duration>]")
            });
            let interval_str = interval_str.unwrap_or_else(|| "10m".into());
            if !raw_goal.to_lowercase().ends_with(".md") {
                fail(format!(
                    "GOAL_PATH_MUST_BE_MD_FILE: '{}' is not a markdown file (.md)",
                    raw_goal
                ));
            }
            let goal_path = if Path::new(&raw_goal).is_absolute() {
                PathBuf::from(&raw_goal)
            } else {
                root.join(&raw_goal)
            };
            if !goal_path.exists() || !goal_path.is_file() {
                fail(format!(
                    "GOAL_FILE_NOT_FOUND: '{}' does not exist or is not a file",
                    goal_path.display()
                ));
            }

            let prompt = generate_long_horizon_goal_prompt(
                &goal_path,
                &interval_str,
                scope.role,
                scope.effective_peer_charter.as_deref(),
            );
            if format_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "goal_id": selected.as_ref().and_then(|record| record["goal_id"].as_str()),
                        "goal_path": goal_path,
                        "interval": interval_str,
                        "prompt": prompt,
                    }))
                    .unwrap()
                );
            } else {
                println!("{}", prompt);
            }
}
