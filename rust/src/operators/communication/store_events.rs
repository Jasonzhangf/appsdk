use super::helpers::*;
use super::validation::*;
use super::*;
use pipeline_runtime::ontology::{Chip, CompositeChip, Effect, StaticChain};

type DispatchHandler = fn(&mut CommunicationStore, &Value) -> CommResult<Value>;

#[derive(Clone, Copy)]
struct OperationRule {
    wire: &'static str,
    canonical: &'static str,
    handler: DispatchHandler,
}

// The wire names and aliases are one table.  The DAG below only receives the
// selected fixed function; it never reimplements alias matching or chooses a
// handler outside this table.
// @table:protocols id=communication.operations direction=route object=CommunicationOperation module=communication
const OPERATION_RULES: &[OperationRule] = &[
    OperationRule {
        wire: "capabilities",
        canonical: "capabilities",
        handler: dispatch_capabilities,
    },
    OperationRule {
        wire: "status",
        canonical: "status",
        handler: dispatch_status,
    },
    OperationRule {
        wire: "register_runtime",
        canonical: "register_runtime",
        handler: dispatch_register_runtime,
    },
    OperationRule {
        wire: "register-runtime",
        canonical: "register_runtime",
        handler: dispatch_register_runtime,
    },
    OperationRule {
        wire: "register_adapter",
        canonical: "register_adapter",
        handler: dispatch_register_adapter,
    },
    OperationRule {
        wire: "register-adapter",
        canonical: "register_adapter",
        handler: dispatch_register_adapter,
    },
    OperationRule {
        wire: "register_scope",
        canonical: "register_scope",
        handler: dispatch_register_scope,
    },
    OperationRule {
        wire: "register-scope",
        canonical: "register_scope",
        handler: dispatch_register_scope,
    },
    OperationRule {
        wire: "register_agent",
        canonical: "register_agent",
        handler: dispatch_register_agent,
    },
    OperationRule {
        wire: "register-agent",
        canonical: "register_agent",
        handler: dispatch_register_agent,
    },
    OperationRule {
        wire: "refresh_agent",
        canonical: "refresh_agent",
        handler: dispatch_refresh_agent,
    },
    OperationRule {
        wire: "refresh-agent",
        canonical: "refresh_agent",
        handler: dispatch_refresh_agent,
    },
    OperationRule {
        wire: "rebind_agent",
        canonical: "rebind_agent",
        handler: dispatch_rebind_agent,
    },
    OperationRule {
        wire: "rebind-agent",
        canonical: "rebind_agent",
        handler: dispatch_rebind_agent,
    },
    OperationRule {
        wire: "send",
        canonical: "send",
        handler: dispatch_send,
    },
    OperationRule {
        wire: "record_delivery",
        canonical: "record_delivery",
        handler: dispatch_record_delivery,
    },
    OperationRule {
        wire: "record-delivery",
        canonical: "record_delivery",
        handler: dispatch_record_delivery,
    },
    OperationRule {
        wire: "set_agent_state",
        canonical: "set_agent_state",
        handler: dispatch_set_agent_state,
    },
    OperationRule {
        wire: "set-agent-state",
        canonical: "set_agent_state",
        handler: dispatch_set_agent_state,
    },
    OperationRule {
        wire: "tick",
        canonical: "tick",
        handler: dispatch_tick,
    },
    OperationRule {
        wire: "accumulate_wake",
        canonical: "accumulate_wake",
        handler: dispatch_accumulate_wake,
    },
    OperationRule {
        wire: "accumulate-wake",
        canonical: "accumulate_wake",
        handler: dispatch_accumulate_wake,
    },
    OperationRule {
        wire: "record_wake",
        canonical: "accumulate_wake",
        handler: dispatch_accumulate_wake,
    },
    OperationRule {
        wire: "record-wake",
        canonical: "accumulate_wake",
        handler: dispatch_accumulate_wake,
    },
    OperationRule {
        wire: "master_wake_decide",
        canonical: "master_wake_decide",
        handler: dispatch_master_wake_decide,
    },
    OperationRule {
        wire: "master-wake-decide",
        canonical: "master_wake_decide",
        handler: dispatch_master_wake_decide,
    },
    OperationRule {
        wire: "flush_notifications",
        canonical: "flush_notifications",
        handler: dispatch_flush_notifications,
    },
    OperationRule {
        wire: "flush-notifications",
        canonical: "flush_notifications",
        handler: dispatch_flush_notifications,
    },
    OperationRule {
        wire: "report_bug",
        canonical: "report_bug",
        handler: dispatch_report_bug,
    },
    OperationRule {
        wire: "report-bug",
        canonical: "report_bug",
        handler: dispatch_report_bug,
    },
    OperationRule {
        wire: "update_bug",
        canonical: "update_bug",
        handler: dispatch_update_bug,
    },
    OperationRule {
        wire: "update-bug",
        canonical: "update_bug",
        handler: dispatch_update_bug,
    },
    OperationRule {
        wire: "create_loop",
        canonical: "create_loop",
        handler: dispatch_create_loop,
    },
    OperationRule {
        wire: "create-loop",
        canonical: "create_loop",
        handler: dispatch_create_loop,
    },
    OperationRule {
        wire: "advance_loop",
        canonical: "advance_loop",
        handler: dispatch_advance_loop,
    },
    OperationRule {
        wire: "advance-loop",
        canonical: "advance_loop",
        handler: dispatch_advance_loop,
    },
    OperationRule {
        wire: "record_error",
        canonical: "record_error",
        handler: dispatch_record_error,
    },
    OperationRule {
        wire: "record-error",
        canonical: "record_error",
        handler: dispatch_record_error,
    },
];

#[allow(dead_code)]
struct CommPermissionRule {
    actor: &'static str,
    channel: &'static str,
    target: &'static str,
    effect: &'static str,
}

// @table:permissions module=communication
#[allow(dead_code)]
const COMM_PERMISSIONS: &[CommPermissionRule] = &[
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "capabilities",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "status",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "register_runtime",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "register-runtime",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "register_adapter",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "register-adapter",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "register_scope",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "register-scope",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "register_agent",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "register-agent",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "refresh_agent",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "refresh-agent",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "rebind_agent",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "rebind-agent",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "send",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "record_delivery",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "record-delivery",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "set_agent_state",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "set-agent-state",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "tick",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "accumulate_wake",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "accumulate-wake",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "record_wake",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "record-wake",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "master_wake_decide",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "master-wake-decide",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "flush_notifications",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "flush-notifications",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "report_bug",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "report-bug",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "update_bug",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "update-bug",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "create_loop",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "create-loop",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "advance_loop",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "advance-loop",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "record_error",
        effect: "allow",
    },
    CommPermissionRule {
        actor: "agent",
        channel: "ipc",
        target: "record-error",
        effect: "allow",
    },
];

struct DispatchInput<'a> {
    store: &'a mut CommunicationStore,
    request: &'a Value,
}
type Selected<'a> = CommResult<(&'static OperationRule, DispatchInput<'a>)>;

type Operations = pipeline_runtime::ontology::Actions<&'static str, &'static OperationRule>;
fn actions() -> Result<&'static Operations, &'static str> {
    static ACTIONS: std::sync::OnceLock<Result<Operations, &'static str>> =
        std::sync::OnceLock::new();
    ACTIONS
        .get_or_init(|| {
            let rows = OPERATION_RULES
                .iter()
                .map(|row| (row.wire, row))
                .collect::<Vec<_>>();
            crate::config::ontology::model()?.actions("Communication", &rows)
        })
        .as_ref()
        .map_err(|e| *e)
}
fn load_operation<'a>(ops: &Operations, input: DispatchInput<'a>) -> Result<Selected<'a>, String> {
    Ok(match input.request.get("op").and_then(Value::as_str) {
        None => Err(CommError::new(
            "operation_missing",
            "request op is required",
        )),
        Some(op) => match ops.get(op) {
            Some(rule) => Ok((rule, input)),
            None => Err(CommError::new(
                "unknown_operation",
                format!("unknown communication operation: {op}"),
            )),
        },
    })
}

fn execute_operation(_: &Operations, selected: Selected<'_>) -> Result<CommResult<Value>, String> {
    Ok(selected.and_then(|(rule, input)| (rule.handler)(input.store, input.request)))
}

pub(crate) fn graph() -> pipeline_runtime::ontology::Inspection {
    actions().unwrap_or_else(|e| crate::skeleton::fail(e));
    pipeline().inspect()
}
pub(crate) fn operations() -> Vec<Value> {
    OPERATION_RULES
        .iter()
        .map(|r| serde_json::json!({"wire":r.wire,"command":r.canonical}))
        .collect()
}
#[appsdk_chip_compiler::compile_chips(typed)]
fn pipeline<'a>() -> impl CompositeChip<Operations, DispatchInput<'a>, CommResult<Value>> {
    StaticChain::bind_chips(
        "communication.dispatch",
        "input",
        "result",
        [
            Chip::new(
                "load_operation",
                "input",
                "operation",
                Effect::Pure,
                load_operation,
            ),
            Chip::new(
                "execute_operation",
                "operation",
                "result",
                Effect::External,
                execute_operation,
            ),
        ],
    )
}
fn dispatch_pipeline(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    let ops = actions().map_err(|reason| CommError::new("operation_table_invalid", reason))?;
    pipeline()
        .run(ops, DispatchInput { store, request })
        .map_err(|error| CommError::new("communication_pipeline_failed", error))?
}

fn dispatch_capabilities(_: &mut CommunicationStore, _: &Value) -> CommResult<Value> {
    Ok(capabilities())
}

fn dispatch_status(store: &mut CommunicationStore, _: &Value) -> CommResult<Value> {
    Ok(store.status())
}

fn dispatch_register_runtime(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    store.register_runtime(decode(
        request.get("runtime").unwrap_or(request),
        "runtime",
    )?)
}

fn dispatch_register_adapter(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    store.register_adapter(decode(
        request.get("adapter").unwrap_or(request),
        "adapter",
    )?)
}

fn dispatch_register_scope(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    store.register_scope(decode(request.get("scope").unwrap_or(request), "scope")?)
}

fn dispatch_register_agent(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    store.register_agent(decode(request.get("agent").unwrap_or(request), "agent")?)
}

fn dispatch_refresh_agent(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    let address: Address = decode(request.get("address").unwrap_or(&Value::Null), "address")?;
    store.refresh_agent(address, request.get("at").and_then(Value::as_str))
}

fn dispatch_rebind_agent(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    store.rebind_agent(decode(request.get("rebind").unwrap_or(request), "rebind")?)
}

fn dispatch_send(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    store.send(decode(
        request.get("message").unwrap_or(request),
        "message",
    )?)
}

fn dispatch_record_delivery(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    store.record_delivery(decode(
        request.get("delivery").unwrap_or(request),
        "delivery",
    )?)
}

fn dispatch_set_agent_state(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    let address: Address = decode(request.get("address").unwrap_or(&Value::Null), "address")?;
    let state = request
        .get("state")
        .and_then(Value::as_str)
        .ok_or_else(|| CommError::new("state_missing", "state is required"))?;
    store.set_agent_state(address, state, request.get("at").and_then(Value::as_str))
}

fn dispatch_tick(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    store.tick(request.get("now").and_then(Value::as_str))
}

fn dispatch_accumulate_wake(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    let master: Address = decode(
        request
            .get("master")
            .or_else(|| request.get("address"))
            .unwrap_or(&Value::Null),
        "master",
    )?;
    let signal: MasterWakeSignalRequest =
        decode(request.get("signal").unwrap_or(request), "signal")?;
    store.record_master_wake(master, signal)
}

fn dispatch_master_wake_decide(
    store: &mut CommunicationStore,
    request: &Value,
) -> CommResult<Value> {
    let master: Address = decode(
        request
            .get("master")
            .or_else(|| request.get("address"))
            .unwrap_or(&Value::Null),
        "master",
    )?;
    let generation = request
        .get("generation")
        .and_then(Value::as_u64)
        .ok_or_else(|| {
            CommError::new("master_wake_generation_required", "generation is required")
        })?;
    let action = request
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| CommError::new("master_wake_action_required", "action is required"))?;
    store.decide_master_wake(
        master,
        generation,
        action,
        request.get("at").and_then(Value::as_str),
    )
}

fn dispatch_flush_notifications(
    store: &mut CommunicationStore,
    request: &Value,
) -> CommResult<Value> {
    store.flush_notifications(request.get("now").and_then(Value::as_str))
}

fn dispatch_report_bug(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    store.report_bug(decode(request.get("bug").unwrap_or(request), "bug")?)
}

fn dispatch_update_bug(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    let bug_id = request
        .get("bugId")
        .or_else(|| request.get("bug_id"))
        .and_then(Value::as_str)
        .ok_or_else(|| CommError::new("bug_id_missing", "bugId is required"))?;
    let status = request
        .get("status")
        .and_then(Value::as_str)
        .ok_or_else(|| CommError::new("bug_status_missing", "status is required"))?;
    let actor: Address = decode(request.get("actor").unwrap_or(&Value::Null), "actor")?;
    store.update_bug(bug_id, status, actor, request.get("evidence").cloned())
}

fn dispatch_create_loop(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    store.create_loop(decode(request.get("loop").unwrap_or(request), "loop")?)
}

fn dispatch_advance_loop(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    let loop_id = request
        .get("loopId")
        .or_else(|| request.get("loop_id"))
        .and_then(Value::as_str)
        .ok_or_else(|| CommError::new("loop_id_missing", "loopId is required"))?;
    store.advance_loop(
        loop_id,
        request
            .get("complete")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        request
            .get("blocked")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        request
            .get("actor")
            .map(|value| decode(value, "actor"))
            .transpose()?,
        request.get("evidence").cloned(),
        request.get("now").and_then(Value::as_str),
    )
}

fn dispatch_record_error(store: &mut CommunicationStore, request: &Value) -> CommResult<Value> {
    store.record_error(
        request
            .get("code")
            .and_then(Value::as_str)
            .ok_or_else(|| CommError::new("error_code_missing", "code is required"))?,
        request
            .get("message")
            .and_then(Value::as_str)
            .ok_or_else(|| CommError::new("error_message_missing", "message is required"))?,
        request.get("context").cloned().unwrap_or(Value::Null),
        request
            .get("loopId")
            .or_else(|| request.get("loop_id"))
            .and_then(Value::as_str),
    )
}

impl CommunicationStore {
    pub(super) fn apply_event(&mut self, event: &EventRecord) -> CommResult<()> {
        self.projection.event_ordinal =
            self.projection
                .event_ordinal
                .checked_add(1)
                .ok_or_else(|| {
                    CommError::new("journal_corrupt", "communication event ordinal exhausted")
                })?;
        let event_ordinal = self.projection.event_ordinal;
        match event.kind.as_str() {
            "scope.registered" => {
                let record: ScopeRecord = decode(&event.data, "scope")?;
                self.validate_project_root(&record.project_root)?;
                self.projection
                    .scopes
                    .insert(record.scope_id.clone(), record);
            }
            "scope.unregistered" => {
                let scope_id = event
                    .data
                    .get("scopeId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| CommError::new("event_data_invalid", "scopeId missing"))?;
                self.projection.scopes.remove(scope_id);
            }
            "adapter.registered" => {
                let record: AdapterRecord = decode(&event.data, "adapter")?;
                self.projection
                    .adapters
                    .insert(record.adapter_id.clone(), record);
            }
            "agent.registered" => {
                let record: AgentRecord = decode(&event.data, "agent")?;
                let key = record.address().key();
                if self.projection.agent_tombstones.contains_key(&key) {
                    return Err(CommError::new(
                        "event_data_invalid",
                        "agent registration attempts to reuse a rebound address",
                    ));
                }
                if record.role == "master" {
                    if let Some(scope) = self.projection.scopes.get_mut(&record.scope_id) {
                        scope.master_session_id = Some(record.session_id.clone());
                    }
                }
                self.projection.agents.insert(key, record);
            }
            "agent.state" => {
                let address: Address =
                    decode(event.data.get("address").unwrap_or(&Value::Null), "address")?;
                let state: AgentState =
                    decode(event.data.get("state").unwrap_or(&Value::Null), "state")?;
                let at = event
                    .data
                    .get("at")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        CommError::new("event_data_invalid", "agent state at missing")
                    })?;
                let agent = self
                    .projection
                    .agents
                    .get_mut(&address.key())
                    .ok_or_else(|| CommError::new("event_data_invalid", "agent not found"))?;
                agent.state = state;
                agent.last_state_at = at.into();
            }
            "agent.refreshed" => {
                let record: AgentRecord = decode(&event.data, "agent")?;
                if self
                    .projection
                    .agent_tombstones
                    .contains_key(&record.address().key())
                {
                    return Err(CommError::new(
                        "event_data_invalid",
                        "agent refresh attempts to update a rebound address",
                    ));
                }
                self.projection
                    .agents
                    .insert(record.address().key(), record);
            }
            "agent.rebound" => self.apply_agent_rebound_event(&event.data)?,
            "discovery.pending" => {
                let pending: DiscoveryPendingRecord = decode(&event.data, "discovery pending")?;
                if self
                    .projection
                    .discovery_pending
                    .insert(pending.pending_id.clone(), pending)
                    .is_some()
                {
                    return Err(CommError::new(
                        "event_data_invalid",
                        "discovery pending operation is duplicated",
                    ));
                }
            }
            "discovery.reconciled" => {
                let pending_id = event
                    .data
                    .get("pendingId")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .ok_or_else(|| {
                        CommError::new(
                            "event_data_invalid",
                            "discovery reconciled pendingId missing",
                        )
                    })?;
                if self
                    .projection
                    .discovery_pending
                    .remove(pending_id)
                    .is_none()
                {
                    return Err(CommError::new(
                        "event_data_invalid",
                        format!("discovery pending operation is missing: {pending_id}"),
                    ));
                }
            }
            "message.created" => {
                let record: MessageRecord = decode(&event.data, "message")?;
                self.projection
                    .message_ordinals
                    .entry(record.message_id.clone())
                    .or_insert(event_ordinal);
                self.projection
                    .messages
                    .insert(record.message_id.clone(), record);
            }
            "message.delivery_attempt" => {
                let message_id = event
                    .data
                    .get("messageId")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .ok_or_else(|| {
                        CommError::new(
                            "event_data_invalid",
                            "message delivery attempt messageId missing",
                        )
                    })?;
                let attempt: MessageDeliveryAttempt = decode(
                    event.data.get("attempt").unwrap_or(&Value::Null),
                    "message delivery attempt",
                )?;
                if attempt.message_id != message_id {
                    return Err(CommError::new(
                        "event_data_invalid",
                        "message delivery attempt messageId does not match attempt record",
                    ));
                }
                let message = self
                    .projection
                    .messages
                    .get(message_id)
                    .cloned()
                    .ok_or_else(|| {
                        CommError::new(
                            "event_data_invalid",
                            format!("message delivery attempt message not found: {message_id}"),
                        )
                    })?;
                let target = self.resolve_agent(&message.to).map_err(|error| {
                    CommError::new(
                        "event_data_invalid",
                        format!(
                            "message delivery attempt target agent is missing: {}",
                            error.message
                        ),
                    )
                })?;
                let runtime_id = target.runtime_id.as_deref().ok_or_else(|| {
                    CommError::new(
                        "event_data_invalid",
                        "message delivery attempt target has no runtime identity",
                    )
                })?;
                let runtime =
                    global_registry::runtime_for_replay(runtime_id, &attempt.runtime_fingerprint)
                        .map_err(|error| CommError::new("event_data_invalid", error))?;
                let adapter = self.require_adapter(&message.adapter_id)?;
                validate_message_delivery_attempt(
                    &attempt, &message, &target, &runtime, adapter, false,
                )?;
                if let Some(existing) = self.projection.message_delivery_attempts.get(message_id) {
                    if existing != &attempt {
                        return Err(CommError::new(
                            "event_data_invalid",
                            format!("message delivery attempt already differs: {message_id}"),
                        ));
                    }
                    return Ok(());
                }
                self.projection
                    .message_delivery_attempts
                    .insert(message_id.into(), attempt);
            }
            "message.state" => {
                let message_id = event
                    .data
                    .get("messageId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| CommError::new("event_data_invalid", "messageId missing"))?;
                let state = event
                    .data
                    .get("state")
                    .and_then(Value::as_str)
                    .ok_or_else(|| CommError::new("event_data_invalid", "message state missing"))?;
                let evidence: DeliveryEvidence = decode(
                    event.data.get("evidence").unwrap_or(&Value::Null),
                    "evidence",
                )?;
                if evidence.state != state {
                    return Err(CommError::new(
                        "event_data_invalid",
                        "message state evidence does not match message state",
                    ));
                }
                let message_record = self
                    .projection
                    .messages
                    .get(message_id)
                    .cloned()
                    .ok_or_else(|| CommError::new("event_data_invalid", "message not found"))?;
                let target = self.resolve_agent(&message_record.to).map_err(|error| {
                    CommError::new(
                        "event_data_invalid",
                        format!("message target agent is missing: {}", error.message),
                    )
                })?;
                let adapter = self.require_adapter(&message_record.adapter_id)?.clone();
                let attempt_id_value = event.data.get("attemptId");
                let nonce_value = event.data.get("nonce");
                if attempt_id_value.is_some_and(|value| !value.is_string()) {
                    return Err(CommError::new(
                        "event_data_invalid",
                        "message state attemptId must be a string",
                    ));
                }
                if nonce_value.is_some_and(|value| !value.is_string()) {
                    return Err(CommError::new(
                        "event_data_invalid",
                        "message state nonce must be a string",
                    ));
                }
                let attempt_id = attempt_id_value.and_then(Value::as_str);
                let nonce = nonce_value.and_then(Value::as_str);
                validate_replayed_delivery_evidence(
                    state,
                    &evidence,
                    &target,
                    message_id,
                    &message_record,
                    self.projection.message_delivery_attempts.get(message_id),
                    attempt_id,
                    nonce,
                    &adapter,
                )?;
                let message = self
                    .projection
                    .messages
                    .get_mut(message_id)
                    .ok_or_else(|| CommError::new("event_data_invalid", "message not found"))?;
                validate_delivery_state_transition(&message.state, state)?;
                message.state = state.into();
                message.evidence.push(evidence);
            }
            "notification.queued" => {
                let key = event
                    .data
                    .get("key")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        CommError::new("event_data_invalid", "notification key missing")
                    })?;
                let notification: NotificationRecord = decode(
                    event.data.get("notification").unwrap_or(&Value::Null),
                    "notification",
                )?;
                self.projection
                    .notifications
                    .insert(key.into(), notification);
            }
            "notification.superseded" => {
                let keys = event
                    .data
                    .get("keys")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        CommError::new("event_data_invalid", "notification superseded keys missing")
                    })?;
                for value in keys {
                    let key = value.as_str().ok_or_else(|| {
                        CommError::new(
                            "event_data_invalid",
                            "notification superseded key is not a string",
                        )
                    })?;
                    let notification =
                        self.projection.notifications.get_mut(key).ok_or_else(|| {
                            CommError::new(
                                "event_data_invalid",
                                format!("notification key not found: {key}"),
                            )
                        })?;
                    if notification.status == "pending" {
                        notification.status = "superseded".into();
                        notification.delivery_attempt = None;
                    }
                }
            }
            "notification.delivery_attempt" => {
                let keys = event
                    .data
                    .get("keys")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        CommError::new("event_data_invalid", "delivery attempt keys missing")
                    })?;
                if keys.is_empty() {
                    return Err(CommError::new(
                        "event_data_invalid",
                        "delivery attempt keys must not be empty",
                    ));
                }
                let attempt_id = event
                    .data
                    .get("attemptId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        CommError::new("event_data_invalid", "delivery attempt id missing")
                    })?;
                let attempt: DeliveryAttempt = decode(
                    event.data.get("attempt").unwrap_or(&Value::Null),
                    "delivery attempt",
                )?;
                if attempt_id != attempt.attempt_id {
                    return Err(CommError::new(
                        "event_data_invalid",
                        "delivery attempt id does not match attempt record",
                    ));
                }
                if !matches!(
                    attempt.operation.as_str(),
                    "notification.emitted" | "notification.batch_emitted"
                ) {
                    return Err(CommError::new(
                        "event_data_invalid",
                        "delivery attempt operation is unsupported",
                    ));
                }
                if (attempt.operation == "notification.batch_emitted") != attempt.batch_id.is_some()
                {
                    return Err(CommError::new(
                        "event_data_invalid",
                        "delivery attempt batch id does not match operation",
                    ));
                }
                for value in keys {
                    let key = value.as_str().ok_or_else(|| {
                        CommError::new(
                            "event_data_invalid",
                            "delivery attempt notification key is not a string",
                        )
                    })?;
                    let notification =
                        self.projection.notifications.get_mut(key).ok_or_else(|| {
                            CommError::new(
                                "event_data_invalid",
                                format!("notification key not found: {key}"),
                            )
                        })?;
                    if notification.adapter_id != attempt.adapter_id {
                        return Err(CommError::new(
                            "event_data_invalid",
                            format!(
                                "delivery attempt adapter mismatch for notification key: {key}"
                            ),
                        ));
                    }
                    notification.delivery_attempt = Some(attempt.clone());
                    notification.status = "pending".into();
                }
            }
            "notification.emitted" => {
                let keys = event
                    .data
                    .get("keys")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        CommError::new("event_data_invalid", "notification keys missing")
                    })?;
                let at = event
                    .data
                    .get("at")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        CommError::new("event_data_invalid", "notification emitted at missing")
                    })?;
                let receipt = event
                    .data
                    .get("receipt")
                    .map(|value| decode::<TransportReceipt>(value, "receipt"))
                    .transpose()?;
                let attempt_id = event
                    .data
                    .get("attemptId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        CommError::new(
                            "event_data_invalid",
                            "notification emitted attempt id missing or is not a string",
                        )
                    })?;
                let completed_attempt_id = attempt_id.to_owned();
                for value in keys {
                    let key = value.as_str().ok_or_else(|| {
                        CommError::new("event_data_invalid", "notification key is not a string")
                    })?;
                    {
                        let notification =
                            self.projection.notifications.get_mut(key).ok_or_else(|| {
                                CommError::new(
                                    "event_data_invalid",
                                    format!("notification key not found: {key}"),
                                )
                            })?;
                        validate_terminal_attempt(
                            notification,
                            Some(attempt_id),
                            "notification.emitted",
                        )?;
                        notification.status = "emitted".into();
                        notification.emitted_at = Some(at.into());
                        notification.delivery_attempt = None;
                        if let Some(receipt) = receipt.clone() {
                            notification.transport_receipt = Some(receipt);
                        }
                    }
                    self.projection
                        .completed_attempts
                        .insert(key.into(), completed_attempt_id.clone());
                }
            }
            "notification.batch_emitted" => {
                let batch: NotificationBatch =
                    decode(event.data.get("batch").unwrap_or(&Value::Null), "batch")?;
                let keys = event
                    .data
                    .get("notificationKeys")
                    .or_else(|| event.data.get("notificationIds"))
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        CommError::new("event_data_invalid", "notification keys missing")
                    })?;
                let at = event
                    .data
                    .get("at")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        CommError::new("event_data_invalid", "notification batch at missing")
                    })?;
                let receipt = event
                    .data
                    .get("receipt")
                    .map(|value| decode::<TransportReceipt>(value, "receipt"))
                    .transpose()?;
                let attempt_id = event
                    .data
                    .get("attemptId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        CommError::new(
                            "event_data_invalid",
                            "notification batch attempt id missing or is not a string",
                        )
                    })?;
                let completed_attempt_id = attempt_id.to_owned();
                for value in keys {
                    let key = value.as_str().ok_or_else(|| {
                        CommError::new("event_data_invalid", "notification key is not a string")
                    })?;
                    {
                        let notification = if let Some(notification) =
                            self.projection.notifications.get_mut(key)
                        {
                            notification
                        } else {
                            self.projection
                                .notifications
                                .values_mut()
                                .find(|notification| notification.notification_id == key)
                                .ok_or_else(|| {
                                    CommError::new(
                                        "event_data_invalid",
                                        format!("notification key not found: {key}"),
                                    )
                                })?
                        };
                        validate_terminal_attempt(
                            notification,
                            Some(attempt_id),
                            "notification.batch_emitted",
                        )?;
                        notification.status = "emitted".into();
                        notification.emitted_at = Some(at.into());
                        notification.delivery_attempt = None;
                        if let Some(receipt) = receipt.clone() {
                            notification.transport_receipt = Some(receipt);
                        }
                    }
                    self.projection
                        .completed_attempts
                        .insert(key.into(), completed_attempt_id.clone());
                }
                self.projection.batches.push(batch);
            }
            "wakeup.updated" => {
                let wakeup: WakeupRecord = decode(&event.data, "wakeup")?;
                self.projection.wakeup.insert(wakeup.address.key(), wakeup);
            }
            "master_wake.updated" => {
                let accumulator = decode_master_wake_accumulator_event(&event.data)?;
                self.projection
                    .master_wake
                    .insert(accumulator.address.key(), accumulator);
            }
            "master_wake.decided" => {
                self.apply_master_wake_decided_event(&event.data)?;
            }
            "master_wake.briefing" => {
                self.apply_master_wake_briefing_event(&event.data)?;
            }
            "wakeup.reminder" => {
                let wakeup: WakeupRecord =
                    decode(event.data.get("wakeup").unwrap_or(&Value::Null), "wakeup")?;
                let message: MessageRecord =
                    decode(event.data.get("message").unwrap_or(&Value::Null), "message")?;
                let notification: NotificationRecord = decode(
                    event.data.get("notification").unwrap_or(&Value::Null),
                    "notification",
                )?;
                if let Some(receipt) = event.data.get("receipt").filter(|value| !value.is_null()) {
                    let _: TransportReceipt = decode(receipt, "receipt")?;
                }
                let key = event
                    .data
                    .get("notificationKey")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        format!(
                            "{}",
                            structured_key(&[
                                "appsdk/daemon",
                                &notification.recipient.key(),
                                notification
                                    .coalesce_key
                                    .as_deref()
                                    .unwrap_or("master-idle"),
                            ])
                        )
                    });
                let attempt_id = event
                    .data
                    .get("attemptId")
                    .filter(|value| !value.is_null())
                    .map(|value| {
                        value.as_str().ok_or_else(|| {
                            CommError::new(
                                "event_data_invalid",
                                "wakeup reminder attempt id is not a string",
                            )
                        })
                    })
                    .transpose()?;
                if let Some(attempt_id) = attempt_id {
                    match self.projection.completed_attempts.get(&key) {
                        Some(completed_attempt_id) if completed_attempt_id == attempt_id => {}
                        Some(completed_attempt_id) => {
                            return Err(CommError::new(
                                "delivery_attempt_mismatch",
                                format!(
                                    "wakeup reminder attempt {attempt_id} does not match completed attempt {completed_attempt_id}"
                                ),
                            ));
                        }
                        None => {
                            return Err(CommError::new(
                                "delivery_attempt_mismatch",
                                format!(
                                    "wakeup reminder attempt {attempt_id} has no completed terminal event"
                                ),
                            ));
                        }
                    }
                }
                self.projection.wakeup.insert(wakeup.address.key(), wakeup);
                self.projection
                    .message_ordinals
                    .entry(message.message_id.clone())
                    .or_insert(event_ordinal);
                self.projection
                    .messages
                    .insert(message.message_id.clone(), message);
                self.projection.notifications.insert(key, notification);
            }
            "notification.delivery_failed" => {
                let keys = event
                    .data
                    .get("keys")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        CommError::new("event_data_invalid", "notification failure keys missing")
                    })?;
                let attempt_id = event
                    .data
                    .get("attemptId")
                    .filter(|value| !value.is_null())
                    .map(|value| {
                        value.as_str().ok_or_else(|| {
                            CommError::new(
                                "event_data_invalid",
                                "notification failure attempt id is not a string",
                            )
                        })
                    })
                    .transpose()?;
                let operation = event
                    .data
                    .get("operation")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        CommError::new(
                            "event_data_invalid",
                            "notification failure operation missing or is not a string",
                        )
                    })?;
                if !matches!(
                    operation,
                    "notification.emitted" | "notification.batch_emitted"
                ) {
                    return Err(CommError::new(
                        "event_data_invalid",
                        "notification failure operation is unsupported",
                    ));
                }
                let error: ErrorRecord = decode(
                    event.data.get("error").unwrap_or(&Value::Null),
                    "notification failure error",
                )?;
                let completed_attempt_id = attempt_id.map(str::to_owned);
                for value in keys {
                    let key = value.as_str().ok_or_else(|| {
                        CommError::new("event_data_invalid", "notification key is not a string")
                    })?;
                    {
                        let notification = if let Some(notification) =
                            self.projection.notifications.get_mut(key)
                        {
                            notification
                        } else {
                            self.projection
                                .notifications
                                .values_mut()
                                .find(|notification| notification.notification_id == key)
                                .ok_or_else(|| {
                                    CommError::new(
                                        "event_data_invalid",
                                        format!("notification key not found: {key}"),
                                    )
                                })?
                        };
                        validate_terminal_attempt(notification, attempt_id, operation)?;
                        notification.last_error = Some(error.clone());
                        notification.status = "pending".into();
                        notification.delivery_attempt = None;
                    }
                    if let Some(attempt_id) = completed_attempt_id.as_ref() {
                        self.projection
                            .completed_attempts
                            .insert(key.into(), attempt_id.clone());
                    }
                }
            }
            "bug.reported" => {
                let bug: BugRecord = decode(&event.data, "bug")?;
                self.projection.bugs.insert(bug.bug_id.clone(), bug);
            }
            "bug.updated" => {
                let bug: BugRecord = decode(event.data.get("bug").unwrap_or(&event.data), "bug")?;
                self.projection.bugs.insert(bug.bug_id.clone(), bug);
                if let Some(loop_value) = event.data.get("loop").filter(|value| !value.is_null()) {
                    let loop_record: LoopRecord = decode(loop_value, "loop")?;
                    self.projection
                        .loops
                        .insert(loop_record.loop_id.clone(), loop_record);
                }
            }
            "loop.created" | "loop.updated" => {
                let loop_record: LoopRecord = decode(&event.data, "loop")?;
                self.projection
                    .loops
                    .insert(loop_record.loop_id.clone(), loop_record);
            }
            "error.recorded" => {
                let _: ErrorRecord =
                    decode(event.data.get("error").unwrap_or(&event.data), "error")?;
                if let Some(loop_value) = event.data.get("loop").filter(|value| !value.is_null()) {
                    let loop_record: LoopRecord = decode(loop_value, "loop")?;
                    self.projection
                        .loops
                        .insert(loop_record.loop_id.clone(), loop_record);
                }
            }
            other => {
                return Err(CommError::new(
                    "journal_unknown_event",
                    format!("unknown communication event: {other}"),
                ))
            }
        }
        Ok(())
    }

    pub(super) fn dispatch(&mut self, request: &Value) -> CommResult<Value> {
        dispatch_pipeline(self, request)
    }
}
