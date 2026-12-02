use super::dispatch::*;
use crate::identity::{AppServerId, CommandId, Identity, OperationId, RuntimeIdentity};
use crate::proto::{IdentityFacts, ProjectContext, Req, TransportKind};
use crate::scope::Scope;
use crate::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(crate) fn cli_project_context(root: &std::path::Path) -> anyhow::Result<ProjectContext> {
    ProjectContext::for_registered_root_with_app(
        root,
        AppServerId::new(identity::CLI_APP_SERVER_ID)?,
    )
}

pub(crate) struct ContextBootstrap {
    pub(crate) scope: Scope,
    pub(crate) project_root_resolution: &'static str,
    pub(crate) baseline_created: bool,
    pub(crate) daemon_started: bool,
}

pub(crate) fn resolve_context_root(
    host_paths: &scope::HostPaths,
    cwd: &Path,
) -> anyhow::Result<(Scope, &'static str)> {
    resolve_context_root_with(host_paths, cwd, false)
}

/// Registration bootstrap may create the first baseline in any explicit
/// workspace. Query, register-reply, worker self-close, project reset, and any
/// other registered-only caller use `resolve_context_root` and stay fail-closed
/// without a local baseline or a canonical route.
pub(crate) fn resolve_bootstrap_root(
    host_paths: &scope::HostPaths,
    cwd: &Path,
) -> anyhow::Result<(Scope, &'static str)> {
    resolve_context_root_with(host_paths, cwd, true)
}

fn resolve_context_root_with(
    host_paths: &scope::HostPaths,
    cwd: &Path,
    allow_first_registration: bool,
) -> anyhow::Result<(Scope, &'static str)> {
    let canonical_cwd = std::fs::canonicalize(cwd)?;
    // The project marker `.agent-collab` wins for plain directories, nested
    // directories, and task worktrees. A symlinked marker binds a task
    // directory to its project. Git is only a first-registration boundary
    // below and must not create baselines inside Git subdirectories.
    if let Some(root) = scope::project_root_for_cwd(&canonical_cwd) {
        let resolution = if root == canonical_cwd {
            "cwd"
        } else {
            "project-marker"
        };
        return Ok((Scope { root }, resolution));
    }
    if let Ok(route) = scope::canonical_route_for_cwd(host_paths, cwd) {
        return Ok((Scope { root: route.root }, "canonical-route"));
    }
    // A Git checkout root is identified by a valid `.git` marker, never by
    // forking git. First registration inside a Git checkout but below its root
    // would create a second baseline nested in the same repository, so it must
    // fail closed. A query or other registered-only caller still falls through
    // to the fail-closed checks below when no baseline or route exists.
    if allow_first_registration {
        if let Some(git_root) = scope::git_checkout_root_for_cwd(&canonical_cwd) {
            if git_root != canonical_cwd {
                anyhow::bail!(
                    "COLLAB_CONTEXT_UNRESOLVED: refusing to create a Collab baseline in Git subdirectory {}; run `collab context` from the Git checkout root {}",
                    canonical_cwd.display(),
                    git_root.display()
                );
            }
        }
    }
    // A cwd inside an existing project (an ancestor carries `.agent-collab`)
    // binds to that project through its route; without a route it must fail
    // closed instead of creating a second baseline nested in the same project.
    if canonical_cwd
        .ancestors()
        .skip(1)
        .any(|ancestor| ancestor.join(".agent-collab").is_dir())
    {
        anyhow::bail!(
            "COLLAB_CONTEXT_UNRESOLVED: {} is inside an existing Collab project; run `collab context` from that project root or its registered route",
            canonical_cwd.display()
        );
    }
    if !allow_first_registration {
        anyhow::bail!(
            "COLLAB_CONTEXT_UNRESOLVED: no registered Collab route and no local .agent-collab baseline for {}; run `collab context` without --query to register this workspace",
            canonical_cwd.display()
        );
    }
    // With no marker or registered route, the explicit cwd is the project root.
    Ok((
        Scope {
            root: canonical_cwd,
        },
        "cwd",
    ))
}

pub(crate) fn context_bootstrap(
    host_paths: &scope::HostPaths,
    cwd: &Path,
) -> anyhow::Result<ContextBootstrap> {
    let (scope, project_root_resolution) = resolve_bootstrap_root(host_paths, cwd)?;
    // Observe the user-managed daemon before any baseline, identity, route, or
    // state write. Ordinary context never launches or restarts it.
    client::require_server(&scope.sock_path())?;
    let baseline_created = if scope.root.join(".agent-collab").is_dir() {
        false
    } else {
        scope::init_collab_baseline(&scope.root)?;
        true
    };
    Ok(ContextBootstrap {
        scope,
        project_root_resolution,
        baseline_created,
        daemon_started: false,
    })
}

/// Environment keys that describe the agent's own Collab/Codex runtime. The
/// daemon cannot see the caller's environment, so this projection is built
/// client-side and replaces the manual `env | rg` probe with one snapshot
/// field.
const CONTEXT_ENV_KEYS: &[&str] = &["HOME", "USER", "LOGNAME", "CARGO_HOME"];
const CONTEXT_ENV_PREFIXES: &[&str] = &["COLLAB_", "APPSDK_", "CODEX_", "DSH_"];

/// Name fragments that mark a credential. `collab context` is the one place the
/// caller's environment enters a Collab response, and `CODEX_API_KEY`-shaped
/// variables are real, so a name-selected key is still dropped when it looks
/// like a credential instead of being copied into every snapshot.
const CONTEXT_ENV_SECRET_MARKERS: &[&str] = &["TOKEN", "KEY", "SECRET", "PASSWORD", "CREDENTIAL"];

fn context_env_key_is_secret(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    CONTEXT_ENV_SECRET_MARKERS
        .iter()
        .any(|marker| upper.contains(marker))
}

pub(crate) fn context_env_view() -> serde_json::Value {
    let mut selected = std::collections::BTreeMap::new();
    // `std::env::vars()` panics when any key or value is not valid Unicode, and
    // this projection runs on every `collab context` response, including the
    // identity terminal. A non-Unicode entry is skipped instead of aborting the
    // single bootstrap entry.
    for (key, value) in std::env::vars_os() {
        let (Some(key), Some(value)) = (key.to_str(), value.to_str()) else {
            continue;
        };
        let named = CONTEXT_ENV_KEYS.contains(&key)
            || CONTEXT_ENV_PREFIXES
                .iter()
                .any(|prefix| key.starts_with(prefix));
        if named && !context_env_key_is_secret(key) {
            selected.insert(key.to_owned(), value.to_owned());
        }
    }
    serde_json::to_value(selected).unwrap_or(serde_json::Value::Null)
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct IdentitySupplement {
    #[serde(default)]
    dsh: Option<proto::DshCandidate>,
    #[serde(default)]
    desktop_bridge: Option<proto::AppServerCandidate>,
    #[serde(default)]
    rex: Option<proto::RexCandidate>,
    #[serde(default, deserialize_with = "provided_string")]
    session_id: Option<String>,
    #[serde(default, deserialize_with = "provided_string")]
    thread_id: Option<String>,
    #[serde(default, deserialize_with = "provided_string")]
    endpoint: Option<String>,
    #[serde(default, deserialize_with = "provided_string")]
    namespace: Option<String>,
    #[serde(default, deserialize_with = "provided_string")]
    profile: Option<String>,
}

impl IdentitySupplement {
    fn has_explicit_transport(&self) -> bool {
        self.rex.is_some()
            || self.dsh.is_some()
            || self.desktop_bridge.is_some()
            || self.endpoint.is_some()
            || self.namespace.is_some()
    }
}

fn provided_string<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    <String as serde::Deserialize>::deserialize(deserializer).map(Some)
}

fn validate_supplement_string(field: &str, value: &str) -> anyhow::Result<()> {
    if value.trim().is_empty() {
        anyhow::bail!("IDENTITY_FACT_INVALID: {field} must not be empty");
    }
    if value.chars().any(char::is_control) {
        anyhow::bail!("IDENTITY_FACT_INVALID: {field} must not contain control characters");
    }
    Ok(())
}

fn parse_identity_supplement(raw: &str) -> anyhow::Result<IdentitySupplement> {
    let supplement: IdentitySupplement = serde_json::from_str(raw).map_err(|error| {
        anyhow::anyhow!("IDENTITY_FACT_INVALID: invalid --provide JSON: {error}")
    })?;
    for (field, value) in [
        ("session_id", supplement.session_id.as_deref()),
        ("thread_id", supplement.thread_id.as_deref()),
        ("endpoint", supplement.endpoint.as_deref()),
        ("namespace", supplement.namespace.as_deref()),
        ("profile", supplement.profile.as_deref()),
    ] {
        if let Some(value) = value {
            validate_supplement_string(field, value)?;
        }
    }
    if !supplement.has_explicit_transport()
        && supplement.session_id.is_none()
        && supplement.thread_id.is_none()
        && supplement.profile.is_none()
    {
        anyhow::bail!("IDENTITY_FACT_INVALID: --provide must contain at least one identity fact");
    }
    Ok(supplement)
}

fn merge_supplied_fact(
    field: &str,
    observed: &mut Option<String>,
    supplied: Option<String>,
) -> anyhow::Result<()> {
    let Some(supplied) = supplied else {
        return Ok(());
    };
    if observed.as_deref().is_some_and(|value| value != supplied) {
        anyhow::bail!(
            "IDENTITY_FACT_CONFLICT: supplied {field} conflicts with the automatically observed value"
        );
    }
    *observed = Some(supplied);
    Ok(())
}

pub(crate) fn collect_identity_facts(provide: Option<&str>) -> anyhow::Result<IdentityFacts> {
    collect_identity_facts_with_transport_intent(provide).map(|(facts, _)| facts)
}

fn collect_identity_facts_with_transport_intent(
    provide: Option<&str>,
) -> anyhow::Result<(IdentityFacts, bool)> {
    let supplied = provide.map(parse_identity_supplement).transpose()?;
    let supplied_explicit_transport = supplied
        .as_ref()
        .is_some_and(IdentitySupplement::has_explicit_transport);
    let mut facts = crate::client::adapters::codex_app_server::identity_facts_from_env()
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    if let Some(candidate) = supplied.as_ref().and_then(|report| report.rex.as_ref()) {
        if supplied.as_ref().is_some_and(|report| {
            report.dsh.is_some()
                || report.desktop_bridge.is_some()
                || report.thread_id.is_some()
                || report.endpoint.is_some()
                || report.namespace.is_some()
        }) {
            anyhow::bail!(
                "IDENTITY_FACT_INVALID: Rex candidate cannot be mixed with DSH, Desktop or AppServer facts"
            );
        }
        for (field, value) in [
            ("server", candidate.server.as_str()),
            ("session_id", candidate.session_id.as_str()),
            ("block_id", candidate.block_id.as_str()),
            ("cwd", candidate.cwd.as_str()),
        ] {
            validate_supplement_string(&format!("rex.{field}"), value)?;
        }
        merge_supplied_fact(
            "session_id",
            &mut facts.session_id,
            supplied
                .as_ref()
                .and_then(|report| report.session_id.clone()),
        )?;
        merge_supplied_fact(
            "profile",
            &mut facts.profile,
            supplied.as_ref().and_then(|report| report.profile.clone()),
        )?;
        facts.thread_id = None;
        facts.endpoint = None;
        facts.namespace = None;
        facts.desktop_bridge = None;
        facts.dsh = None;
        facts.dsh_session_id = None;
        facts.rex = Some(candidate.clone());
        return Ok((facts, supplied_explicit_transport));
    }
    let dsh_owns = facts.dsh_session_id.is_some()
        || supplied.as_ref().is_some_and(|report| report.dsh.is_some());
    if !dsh_owns && crate::client::adapters::rex::env_block_hint() {
        if supplied.as_ref().is_some_and(|report| {
            report.dsh.is_some()
                || report.desktop_bridge.is_some()
                || report.thread_id.is_some()
                || report.endpoint.is_some()
                || report.namespace.is_some()
        }) {
            anyhow::bail!(
                "IDENTITY_FACT_INVALID: Rex candidate cannot be mixed with DSH, Desktop or AppServer facts"
            );
        }
        // REX_SESSION/REX_BLOCK (or rex whoami completion when hinted) own this
        // invocation's placement. Inherited thread/Desktop/AppServer fields must
        // not become a competing transport.
        if let Some(candidate) = crate::client::adapters::rex::candidate_from_env_or_whoami()
            .map_err(|error| anyhow::anyhow!(error.to_string()))?
        {
            facts.rex = Some(candidate);
            facts.thread_id = None;
            facts.endpoint = None;
            facts.namespace = None;
            facts.desktop_bridge = None;
        }
    }
    if dsh_owns {
        // DSH owns this invocation. Native variables may describe its launcher.
        facts.session_id = None;
        facts.thread_id = None;
        facts.endpoint = None;
        facts.namespace = None;
        facts.desktop_bridge = None;
        facts.rex = None;
    }
    let Some(supplied) = supplied else {
        return Ok((facts, supplied_explicit_transport));
    };
    merge_supplied_fact("profile", &mut facts.profile, supplied.profile.clone())?;
    if let Some(candidate) = supplied.dsh {
        if supplied.desktop_bridge.is_some()
            || supplied.session_id.is_some()
            || supplied.thread_id.is_some()
            || supplied.endpoint.is_some()
            || supplied.namespace.is_some()
        {
            anyhow::bail!(
                "IDENTITY_FACT_INVALID: DSH report cannot be mixed with Desktop or AppServer facts"
            );
        }
        merge_supplied_fact(
            "dsh_session_id",
            &mut facts.dsh_session_id,
            Some(candidate.session_id.clone()),
        )?;
        facts.dsh = Some(candidate);
        return Ok((facts, supplied_explicit_transport));
    }
    if facts.dsh_session_id.is_some() {
        if supplied.desktop_bridge.is_some()
            || supplied.session_id.is_some()
            || supplied.thread_id.is_some()
            || supplied.endpoint.is_some()
            || supplied.namespace.is_some()
        {
            anyhow::bail!(
                "IDENTITY_FACT_CONFLICT: a DSH caller must report DSH facts, not its launcher's native facts"
            );
        }
        return Ok((facts, supplied_explicit_transport));
    }
    if supplied.desktop_bridge.is_some() {
        facts.session_id = supplied.session_id;
        facts.thread_id = supplied.thread_id;
        facts.endpoint = None;
        facts.namespace = None;
        facts.desktop_bridge = supplied.desktop_bridge;
        return Ok((facts, supplied_explicit_transport));
    }
    merge_supplied_fact("session_id", &mut facts.session_id, supplied.session_id)?;
    merge_supplied_fact("thread_id", &mut facts.thread_id, supplied.thread_id)?;
    merge_supplied_fact("endpoint", &mut facts.endpoint, supplied.endpoint)?;
    merge_supplied_fact("namespace", &mut facts.namespace, supplied.namespace)?;
    Ok((facts, supplied_explicit_transport))
}

pub(crate) fn identity_context_response(
    scope: &Scope,
    facts: IdentityFacts,
) -> anyhow::Result<(Value, Option<Identity>)> {
    let response: Value = client::call_with_context(
        &scope.sock_path(),
        &Req::IdentityContext {
            facts,
            identity_context: None,
        },
        Some(cli_project_context(&scope.root)?),
    )?;
    let snapshot = response
        .get("snapshot")
        .cloned()
        .filter(Value::is_object)
        .ok_or_else(|| anyhow::anyhow!("IDENTITY_CONTEXT_INVALID: response is missing snapshot"))?;
    let receipt = response
        .get("identity_receipt")
        .filter(|value| !value.is_null())
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|error| {
            anyhow::anyhow!("IDENTITY_CONTEXT_INVALID: invalid identity receipt: {error}")
        })?;
    Ok((snapshot, receipt))
}

pub(crate) fn identity_context_required(snapshot: &Value) -> anyhow::Error {
    let mut response = proto::Resp::err("IDENTITY_INFORMATION_REQUIRED: provide this invocation's current runtime facts through collab context --provide");
    response.data = snapshot.clone();
    anyhow::Error::new(client::ServerResponseError { response })
}

fn parse_approval_json(flag: &str, raw: &str) -> anyhow::Result<Value> {
    let approval: Value = serde_json::from_str(raw).map_err(|error| {
        anyhow::anyhow!("IDENTITY_APPROVAL_METADATA_INVALID: invalid {flag} JSON: {error}")
    })?;
    if !approval.is_object() {
        anyhow::bail!("IDENTITY_APPROVAL_METADATA_INVALID: {flag} must be a JSON object");
    }
    Ok(approval)
}

fn context_project_context(
    explicit_project_root: Option<&Path>,
    app_scope: Option<&str>,
    scope: &Scope,
) -> anyhow::Result<ProjectContext> {
    let app_scope_id = match app_scope {
        Some(app_scope) => AppServerId::new(app_scope.to_owned())?,
        None => AppServerId::new(identity::CLI_APP_SERVER_ID)?,
    };
    match explicit_project_root {
        Some(root) => crate::context_operation::cli_project_context_for_root(root, &app_scope_id),
        None if app_scope.is_some() => {
            crate::context_operation::cli_project_context_for_root(&scope.root, &app_scope_id)
        }
        None => crate::context_operation::default_project_context(scope),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn context_operation_with_intent(
    operation_id: Option<String>,
    explicit_project_root: Option<&Path>,
    app_scope: Option<&str>,
    approve_identity: Option<&str>,
    approve_grant: Option<&str>,
    provide: Option<&str>,
    query: bool,
    save: bool,
) -> anyhow::Result<Value> {
    let approval = approve_identity
        .map(|raw| parse_approval_json("--approve-identity", raw))
        .transpose()?;
    let grant_approval = approve_grant
        .map(|raw| parse_approval_json("--approve-grant", raw))
        .transpose()?;
    if query && (approval.is_some() || grant_approval.is_some()) {
        anyhow::bail!("IDENTITY_OPERATION_QUERY_SHAPE_INVALID: query cannot carry approvals");
    }
    let host_paths = scope::HostPaths::resolve()?;
    let cwd = scope::process_cwd()?;
    let (scope, bootstrap) = if query {
        let (scope, _project_root_resolution) = resolve_context_root(&host_paths, &cwd)?;
        (scope, None)
    } else {
        let bootstrap = context_bootstrap(&host_paths, &cwd)?;
        (bootstrap.scope.clone(), Some(bootstrap))
    };
    let project_context = context_project_context(explicit_project_root, app_scope, &scope)?;
    let correlation =
        operation_id.unwrap_or_else(|| format!("ctxop-{:032x}", rand::random::<u128>()));
    identity::OperationId::new(correlation.clone())?;
    let mut request = if query {
        crate::proto::IdentityContextRequest {
            operation_id: correlation.clone(),
            invocation: "query".into(),
            action: "context".into(),
            facts: collect_identity_facts(provide)?,
            invocation_cwd: Some(cwd.to_string_lossy().into_owned()),
            approval: None,
            grant_approval: None,
            query: true,
            save: false,
        }
    } else {
        let (mut facts, supplied_explicit_transport) =
            collect_identity_facts_with_transport_intent(provide)?;
        let control = server::binding_store::BindingControlStore::new(host_paths.state_root())
            .load()
            .map_err(anyhow::Error::msg)?;
        let mapped_slot = match control.lookup(
            &project_context.project_scope,
            &project_context.app_scope_id,
            &facts,
            Some(&cwd.to_string_lossy()),
        ) {
            Ok(slot) => slot,
            Err(_error) if approval.is_some() || grant_approval.is_some() => None,
            Err(error) => return Err(anyhow::Error::msg(error)),
        };
        let mapped = mapped_slot.is_some();
        let same_mapped_thread = mapped_slot
            .and_then(|slot| slot.active_binding())
            .is_some_and(|value| {
                value
                    .binding
                    .native_thread_id
                    .as_ref()
                    .map(identity::NativeThreadId::as_str)
                    == facts.thread_id.as_deref()
            });
        if let Some(session) = facts
            .dsh_session_id
            .as_deref()
            .filter(|_| facts.dsh.is_none() && !mapped)
        {
            facts.dsh = crate::client::adapters::dsh::discover_bootstrap_candidate(
                host_paths.state_root(),
                session,
                &scope.root,
            )?;
        }
        let explicit_transport = supplied_explicit_transport
            || facts.rex.is_some()
            || crate::client::adapters::rex::env_block_hint()
            || facts.endpoint.is_some()
            || facts.desktop_bridge.is_some()
            || std::env::var(crate::client::adapters::codex_app_server::APPSERVER_NAMESPACE_ENV)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .is_some();
        let origin = std::env::var("CODEX_INTERNAL_ORIGINATOR_OVERRIDE").unwrap_or_default();
        let desktop = origin == "Codex Desktop"
            || (origin.is_empty() && std::env::var_os("CODEX_APP_TOOLS_PIPE_PATH").is_some());
        // A session already mapped to a saved binding owns its restore. When
        // its old native thread is gone (for example a Desktop-to-Rex move),
        // Desktop discovery must not fabricate a thread requirement; the daemon
        // reconciles the saved binding and any explicit transport facts.
        if desktop
            && !explicit_transport
            && facts.dsh_session_id.is_none()
            && crate::host_runtime::host_runtime_facts()
                .agy_session_id
                .is_none()
            && (facts.thread_id.is_some() || !mapped)
        {
            let candidate = crate::desktop_capability::discover(
                host_paths.state_root(),
                &cwd,
                facts.session_id.as_deref(),
                facts.thread_id.as_deref(),
            );
            facts.endpoint = None;
            facts.namespace = None;
            match candidate {
                Ok(candidate) => facts.desktop_bridge = Some(candidate),
                Err(error) => {
                    // Desktop environment can be inherited by a tmux child.
                    // Only the existing live ancestry observer can establish
                    // that its native facts are not needed. The daemon still
                    // performs its own authoritative admission observation.
                    // A missing/broken tmux observation is placement failure,
                    // not proof that the caller lacks a native Codex session.
                    let current_pane = crate::client::adapters::tmux::observe_caller_at(
                        host_paths.state_root(),
                        std::process::id(),
                        facts.pane_hint.as_deref(),
                    )
                    .unwrap_or_else(|_error| None);
                    if current_pane.is_none()
                        && !(mapped
                            && same_mapped_thread
                            && error.is::<crate::desktop_capability::DeclarationMissing>())
                    {
                        return Err(error);
                    }
                }
            }
        }
        crate::proto::IdentityContextRequest {
            operation_id: correlation.clone(),
            action: "context".into(),
            invocation: if approval.is_some() || grant_approval.is_some() {
                "approved_recovery"
            } else if provide.is_some() {
                "supplement"
            } else {
                "automatic"
            }
            .into(),
            facts,
            invocation_cwd: Some(cwd.to_string_lossy().into_owned()),
            approval: None,
            grant_approval: None,
            query: false,
            save,
        }
    };
    request.approval = approval;
    request.grant_approval = grant_approval;
    if !query {
        let _ = crate::context_operation::prepare_mutating_operation(
            &host_paths,
            &project_context,
            Some(correlation.clone()),
        )?
        .proof;
    }
    let response = client::call_with_context_response(
        &scope.sock_path(),
        &Req::IdentityContext {
            facts: IdentityFacts::default(),
            identity_context: Some(request),
        },
        Some(project_context),
    )?;
    let mut v = public_context_response(response)?;
    if let Some(bootstrap) = bootstrap {
        if let Some(value) = v.as_object_mut() {
            let snapshot = value
                .get("result")
                .and_then(|result| result.get("snapshot"));
            let registered = snapshot
                .and_then(|snapshot| snapshot.get("registered"))
                .filter(|value| Value::is_boolean(value))
                .cloned()
                .unwrap_or(json!(false));
            let identity = if registered == json!(true)
                && snapshot
                    .and_then(|snapshot| snapshot.get("identity"))
                    .is_some_and(Value::is_object)
            {
                "daemon-owned"
            } else {
                "unresolved"
            };
            value.insert("operation_id".to_string(), json!(correlation));
            value.insert(
                "bootstrap".to_string(),
                json!({
                    "project_root_resolution": bootstrap.project_root_resolution,
                    "baseline_created": bootstrap.baseline_created,
                    "daemon_started": bootstrap.daemon_started,
                    "identity": identity,
                    "registered": registered,
                }),
            );
            value.insert("env".to_string(), context_env_view());
        }
    }
    Ok(v)
}

pub(crate) fn public_context_response(response: proto::Resp) -> anyhow::Result<Value> {
    // `Resp.ok` owns transport/operation success on the wire; the typed
    // operation payload is the flattened `result` object. A typed incomplete
    // result arrives as `ok:false` with a `result`; a genuine transport
    // failure arrives without one and is surfaced as a server response error.
    let result = response.data.get("result").cloned();
    if !response.ok {
        let Some(result) = result else {
            return Err(anyhow::Error::new(client::ServerResponseError { response }));
        };
        return Ok(json!({"ok": false, "result": result}));
    }
    let result = result.ok_or_else(|| {
        anyhow::anyhow!("IDENTITY_CONTEXT_INVALID: daemon returned an unrecognized response shape")
    })?;
    Ok(json!({"ok": true, "result": result}))
}

pub(crate) fn lifecycle_identity(scope: &scope::Scope) -> anyhow::Result<Identity> {
    crate::registered_project_identity(scope)
}

fn lifecycle_prep_read(
    scope: &scope::Scope,
    ident: &Identity,
    target_id: &str,
) -> anyhow::Result<proto::Resp> {
    peer_lifecycle_read(scope, ident, Some(target_id.to_owned()))
}

fn lifecycle_context(scope: &scope::Scope, ident: &Identity) -> anyhow::Result<ProjectContext> {
    let runtime = runtime_for_request(ident)?;
    ProjectContext::for_registered_route(&scope.root, runtime)
}

pub(crate) fn peer_lifecycle_read(
    scope: &scope::Scope,
    ident: &Identity,
    target_id: Option<String>,
) -> anyhow::Result<proto::Resp> {
    client::call_with_context_response(
        &scope.sock_path(),
        &proto::Req::PeerLifecycle {
            request: proto::PeerLifecycleRequest::Read {
                worker_id: ident.worker_id.clone(),
                token: ident.token.clone(),
                target_id,
            },
        },
        Some(lifecycle_context(scope, ident)?),
    )
}

pub(crate) fn peer_lifecycle_create(
    scope: &scope::Scope,
    ident: &Identity,
    peer_id: String,
    cwd: String,
    model: Option<String>,
    operation_id: Option<String>,
) -> anyhow::Result<proto::Resp> {
    let cwd = std::fs::canonicalize(&cwd)?.to_string_lossy().into_owned();
    let context = lifecycle_context(scope, ident)?;
    let proof = crate::context_operation::prepare_mutating_operation(
        &scope.host_paths()?,
        &context,
        operation_id,
    )?
    .proof;
    client::call_with_context_response(
        &scope.sock_path(),
        &proto::Req::PeerLifecycle {
            request: proto::PeerLifecycleRequest::Create {
                worker_id: ident.worker_id.clone(),
                token: ident.token.clone(),
                operation_id: proof.operation_id,
                query_capability: proof.query_capability,
                peer_id,
                cwd,
                model,
            },
        },
        Some(context),
    )
}

pub(crate) fn peer_lifecycle_update(
    scope: &scope::Scope,
    ident: &Identity,
    target_id: &str,
    cwd: &str,
    operation_id: Option<String>,
) -> anyhow::Result<proto::Resp> {
    if target_id.trim().is_empty() || cwd.trim().is_empty() {
        anyhow::bail!("PEER_LIFECYCLE_INPUT_INVALID: target_id and cwd must be non-empty");
    }
    let canonical_cwd = std::fs::canonicalize(cwd)
        .map_err(|error| anyhow::anyhow!("PEER_LIFECYCLE_CWD_INVALID: {cwd}: {error}"))?;
    let cwd = canonical_cwd.to_string_lossy().into_owned();
    let (proof, target) = if let Some(operation_id) = operation_id {
        let context = lifecycle_context(scope, ident)?;
        let prepared = crate::context_operation::prepare_query_operation(
            &scope.host_paths()?,
            &context,
            operation_id,
        )?;
        let response = client::call_with_context_response(
            &scope.sock_path(),
            &proto::Req::PeerLifecycle {
                request: proto::PeerLifecycleRequest::Query {
                    operation_id: prepared.proof.operation_id.clone(),
                    query_capability: prepared.proof.query_capability.clone(),
                },
            },
            Some(context),
        )?;
        let result = peer_lifecycle_result(&response)?;
        if result.action != proto::PeerLifecycleAction::Update {
            anyhow::bail!("PEER_LIFECYCLE_ACTION_CONFLICT: retained operation is not an update");
        }
        if let Some(update) = result.update.as_ref() {
            if update.intended_cwd != cwd {
                anyhow::bail!(
                    "PEER_LIFECYCLE_INTENT_CONFLICT: retained update intended {}",
                    update.intended_cwd
                );
            }
        }
        let target = result.target.ok_or_else(|| {
            anyhow::anyhow!("PEER_LIFECYCLE_OPERATION_UNKNOWN: retained update has no target")
        })?;
        if target.worker_id != target_id {
            anyhow::bail!(
                "PEER_LIFECYCLE_INTENT_CONFLICT: retained update target is {}",
                target.worker_id
            );
        }
        (prepared.proof, target)
    } else {
        let prepared = lifecycle_prep_read(scope, ident, target_id)?;
        if !prepared.ok || prepared.data.get("result").is_none() {
            return Ok(prepared);
        }
        let proof = crate::context_operation::prepare_mutating_operation(
            &scope.host_paths()?,
            &lifecycle_context(scope, ident)?,
            None,
        )?;
        let target = peer_lifecycle_result(&prepared)?.target.ok_or_else(|| {
            anyhow::anyhow!("PEER_LIFECYCLE_INVALID: daemon returned no exact target")
        })?;
        (proof.proof, target)
    };
    client::call_with_context_response(
        &scope.sock_path(),
        &proto::Req::PeerLifecycle {
            request: proto::PeerLifecycleRequest::Update {
                worker_id: ident.worker_id.clone(),
                token: ident.token.clone(),
                operation_id: proof.operation_id,
                query_capability: proof.query_capability,
                target,
                cwd,
            },
        },
        Some(lifecycle_context(scope, ident)?),
    )
}

pub(crate) fn peer_lifecycle_close(
    scope: &scope::Scope,
    ident: &Identity,
    target_id: &str,
    reason: &str,
    operation_id: Option<String>,
) -> anyhow::Result<proto::Resp> {
    if target_id.trim().is_empty() || reason.trim().is_empty() {
        anyhow::bail!("PEER_LIFECYCLE_INPUT_INVALID: target_id and reason must be non-empty");
    }
    let (proof, target) = if let Some(operation_id) = operation_id {
        let context = lifecycle_context(scope, ident)?;
        let prepared = crate::context_operation::prepare_query_operation(
            &scope.host_paths()?,
            &context,
            operation_id,
        )?;
        let response = client::call_with_context_response(
            &scope.sock_path(),
            &proto::Req::PeerLifecycle {
                request: proto::PeerLifecycleRequest::Query {
                    operation_id: prepared.proof.operation_id.clone(),
                    query_capability: prepared.proof.query_capability.clone(),
                },
            },
            Some(context),
        )?;
        let result = peer_lifecycle_result(&response)?;
        if result.action != proto::PeerLifecycleAction::Close {
            anyhow::bail!("PEER_LIFECYCLE_ACTION_CONFLICT: retained operation is not a close");
        }
        let target = result.target.ok_or_else(|| {
            anyhow::anyhow!("PEER_LIFECYCLE_OPERATION_UNKNOWN: retained close has no target")
        })?;
        if target.worker_id != target_id {
            anyhow::bail!(
                "PEER_LIFECYCLE_INTENT_CONFLICT: retained close target is {}",
                target.worker_id
            );
        }
        (prepared.proof, target)
    } else {
        let prepared = lifecycle_prep_read(scope, ident, target_id)?;
        if !prepared.ok || prepared.data.get("result").is_none() {
            return Ok(prepared);
        }
        let proof = crate::context_operation::prepare_mutating_operation(
            &scope.host_paths()?,
            &lifecycle_context(scope, ident)?,
            None,
        )?;
        let target = peer_lifecycle_result(&prepared)?.target.ok_or_else(|| {
            anyhow::anyhow!("PEER_LIFECYCLE_INVALID: daemon returned no exact target")
        })?;
        (proof.proof, target)
    };
    client::call_with_context_response(
        &scope.sock_path(),
        &proto::Req::PeerLifecycle {
            request: proto::PeerLifecycleRequest::Close {
                worker_id: ident.worker_id.clone(),
                token: ident.token.clone(),
                operation_id: proof.operation_id,
                query_capability: proof.query_capability,
                target,
                reason: reason.to_owned(),
            },
        },
        Some(lifecycle_context(scope, ident)?),
    )
}

pub(crate) fn peer_lifecycle_query(
    scope: &scope::Scope,
    ident: &Identity,
    operation_id: &str,
) -> anyhow::Result<proto::Resp> {
    let context = lifecycle_context(scope, ident)?;
    let prepared = crate::context_operation::prepare_query_operation(
        &scope.host_paths()?,
        &context,
        operation_id.to_owned(),
    )?;
    client::call_with_context_response(
        &scope.sock_path(),
        &proto::Req::PeerLifecycle {
            request: proto::PeerLifecycleRequest::Query {
                operation_id: prepared.proof.operation_id,
                query_capability: prepared.proof.query_capability,
            },
        },
        Some(context),
    )
}

fn peer_lifecycle_result(response: &proto::Resp) -> anyhow::Result<proto::PeerLifecycleResult> {
    let result = response.data.get("result").ok_or_else(|| {
        anyhow::anyhow!("PEER_LIFECYCLE_INVALID: daemon returned no lifecycle result")
    })?;
    serde_json::from_value(result.clone()).map_err(|error| {
        anyhow::anyhow!(
            "PEER_LIFECYCLE_INVALID: daemon returned an invalid lifecycle result: {error}"
        )
    })
}

pub(crate) fn command_envelope(
    scope: &Scope,
    ident: &Identity,
) -> anyhow::Result<proto::CommandEnvelope> {
    let runtime = runtime_for_request(ident)?;
    let route = scope.route_scope(runtime.appserver_id.clone())?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    Ok(proto::CommandEnvelope::new(
        CommandId::new(format!("command-{}-{nonce}", std::process::id()))?,
        OperationId::new(format!("operation-{}-{nonce}", std::process::id()))?,
        runtime.binding_id.clone(),
        route,
        None,
        None,
        None,
        None,
    ))
}

/// One stable, caller-owned identity per `recv` invocation. It is generated
/// before the request so a lost response can be replayed by the same caller
/// instead of stranding an already committed batch.
pub(crate) fn new_receive_id() -> String {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    new_receive_id_from_nonce(nonce)
}

static RECEIVE_ID_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(crate) fn new_receive_id_from_nonce(nonce: u128) -> String {
    let sequence = RECEIVE_ID_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("receive-{}-{nonce}-{sequence}", std::process::id())
}

/// The exact, copyable recovery instruction the default `recv` publishes
/// before it consumes anything.
pub(crate) fn receive_recovery_banner(receive_id: &str) -> String {
    format!("recv receive_id={receive_id} recovery: collab recv --receive-id {receive_id}")
}

pub(crate) fn recv_request(
    worker_id: String,
    token: String,
    timeout_seconds: u64,
    receive_id: String,
) -> Req {
    Req::Poll {
        worker_id,
        token,
        timeout_ms: timeout_seconds.saturating_mul(1000),
        receive_id: Some(receive_id),
    }
}

/// Publish the caller-owned receive identity and then dispatch the request.
///
/// Claiming `receive_id` only after a successful reply cannot recover a route
/// whose response was lost, so the default CLI must make the replay identity
/// visible before the daemon consumes the batch. A failed publication returns
/// before dispatch: consuming without a recoverable identity would recreate
/// the stranded batch the identity exists to prevent.
pub(crate) fn recv_with_published_identity<D>(
    publish: &mut dyn std::io::Write,
    receive_id: &str,
    dispatch: D,
) -> anyhow::Result<serde_json::Value>
where
    D: FnOnce(&str) -> anyhow::Result<serde_json::Value>,
{
    writeln!(publish, "{}", receive_recovery_banner(receive_id))
        .and_then(|()| publish.flush())
        .map_err(|error| anyhow::anyhow!("RECEIVE_IDENTITY_PUBLISH_FAILED: {error}"))?;
    dispatch(receive_id)
}

pub(crate) fn subagent_observe_query(
    command: &subagent::Action,
) -> Option<(Option<String>, Option<usize>)> {
    match command {
        subagent::Action::List => Some((None, None)),
        subagent::Action::Status { id } => Some((Some(id.clone()), None)),
        _ => None,
    }
}

/// Returns true when the caller's live host anchor facts (thread, Rex block,
/// or tmux pane) have drifted from the stored identity binding.
pub(crate) fn anchor_drifted(ident: &Identity, facts: &IdentityFacts) -> bool {
    if let (Some(live_thread), Some(runtime)) = (facts.thread_id.as_deref(), ident.runtime.as_ref())
    {
        if runtime
            .native_thread_id
            .as_ref()
            .map(identity::NativeThreadId::as_str)
            != Some(live_thread)
        {
            return true;
        }
    }
    if let (Some(rex), Some(transport)) = (facts.rex.as_ref(), ident.transport.as_ref()) {
        if transport.kind == proto::TransportKind::Rex
            && transport.session_id.as_deref() != Some(rex.session_id.as_str())
        {
            return true;
        }
    }
    false
}

/// Silently reconcile an existing bound anchor with the running daemon so
/// normal CLI calls keep the anchor bound without forcing manual `collab context`.
/// Never runs when no daemon socket exists or when no existing binding slot matches.
pub(crate) fn try_auto_reconcile_anchor(scope: &Scope, facts: &IdentityFacts) -> bool {
    if std::env::var_os("COLLAB_DISABLE_AUTO_ANCHOR").is_some() || !scope.sock_path().exists() {
        return false;
    }
    let Ok(host_paths) = scope::HostPaths::resolve() else {
        return false;
    };
    let Ok(project_context) = crate::context_operation::default_project_context(scope) else {
        return false;
    };
    let Ok(control) = server::binding_store::BindingControlStore::new(host_paths.state_root()).load()
    else {
        return false;
    };
    let cwd = scope::process_cwd().ok();
    let cwd_str = cwd.as_ref().map(|p| p.to_string_lossy().into_owned());
    let Ok(Some(_slot)) = control.lookup(
        &project_context.project_scope,
        &project_context.app_scope_id,
        facts,
        cwd_str.as_deref(),
    ) else {
        return false;
    };
    let Ok(value) = context_operation_with_intent(
        None,
        Some(&scope.root),
        None,
        None,
        None,
        None,
        false,
        false,
    ) else {
        return false;
    };
    value.get("ok") == Some(&Value::Bool(true))
        && value
            .get("result")
            .and_then(|r| r.get("snapshot"))
            .and_then(|s| s.get("registered"))
            == Some(&Value::Bool(true))
}
