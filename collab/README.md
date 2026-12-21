# collab

> [!IMPORTANT] FROZEN
> `collab/` is frozen as a read-only historical archive. It is no longer built,
> tested in CI, packaged, released, or installed as part of AppSDK.

This directory is the canonical Collab source and build owner inside the
AppSDK repository. Collab is compiled as the separate `collab` and
`collab-mcp` binaries, but it is not maintained or released from a separate
repository. Review, merge, push, install, and daemon restart all use the
containing AppSDK `main`.

Coordination for independent coding agents. One Rust daemon maintains current
identity in `~/.collab/identity-map.json` and current mailbox, Board and resource
state in each owned `state.json`. Identity recovery reads only the identity map.
The daemon selects the registered transport for Codex/AGY TUI, Codex Desktop or
DSH. Each subscribed wake is a bounded preview; the durable mailbox remains
authoritative for payload and real consumption.

## Global CEO coordination

One explicitly authorized CEO can coordinate the registered projects through
their current masters. `collab ceo status` reads the global grant without
registration. From a registered workspace, `ceo promote --approval ...` grants
this separate global role; it does not grant project master authority.
`ceo send`, `ceo append-task`, `ceo progress`, and the master's `ceo reply` reuse
the project board, durable mailbox and daemon-owned reply obligations.

Reuse an existing CEO workspace explicitly; the unconfigured default is
`~/.collab/workspace`. No workspace is migrated implicitly. A project with no
master requires a separate user-approved `ceo bootstrap-master` operation on
an existing tmux endpoint. A launch receipt is not readiness: the real Codex
session must register, obtain its approved master role and complete its own
`ceo bootstrap-ready` handshake from the launched pane. See the
[design and command examples](docs/design/ceo-coordination.md). The same Collab
Skill contains CEO and project coordination instructions. Source availability,
Skill installation and activation in a running global daemon are separate.

## Binding and restart recovery

The daemon restores committed bindings and receive loops at startup and on its
existing maintenance cadence. Agents do not run recovery commands after a
Collab or gateway restart. A gateway connection UUID can change while the DSH
session remains the same. Collab resolves that exact session in its project,
updates the existing binding generation, and enrolls the original identity on
the new connection. Names, peer/master authority, tasks and mailbox ownership
remain with the original worker. Old generations cannot replace newer routes.

For explicit operator recovery in the current DSH session, use
`collab context --recover-communication`. No runtime UUID or token argument is
required. This restores the binding and receive loop without asking the agent
to answer a message challenge. `worker close --self` is retirement and must not
be used as a rebind command.

A Collab restart does not require restarting the gateway, Desktop bridge, DSH,
Desktop or tmux. Their existing connections reconnect or synchronize. A bridge
process restart reuses only its private, same-host enrollment after the current
native host verifies it; a rejected capability does not become a new identity.
See [the lifecycle flow and restart table](../docs/design/collab-binding-lifecycle.md).

## tmux socket configuration

Collab observes tmux panes only through host-owned socket endpoints. The
daemon state root also accepts a `tmux-endpoints.json` capability file. For a
host-wide setting, list the sockets in `~/.appsdk/config.toml`:

```toml
[tmux]
endpoints = ["/Users/me/.tmux/run/tmux-501/default"]
```

List both old and new sockets during a migration. Collab matches the caller's
live pane ancestry, so a pane selects its own server without a caller-supplied
socket path. Collab never reads the socket from the `TMUX` environment value.

## Antigravity (AGY TUI) host integration

When Collab executes under Antigravity (`ANTIGRAVITY_CONVERSATION_ID`), it identifies
the genuine host as AGY, uses the real Antigravity conversation ID as its agent session,
and shields foreign inherited Codex environment variables (`CODEX_SESSION_ID`,
`CODEX_THREAD_ID`, native desktop endpoints, and namespaces). A nested Codex process
running under AGY preserves its innermost Codex identity and fails closed on cross-project
collisions.

## Model

- Every registered identity is an equal peer. Declared `master`/`worker` roles
  are removed. Work specialties such as `designer` and `reviewer` are separate
  stable-name facts; they do not grant authority.
- Registration returns the `role_brief` effective at that registration.
  `collab context`, `collab who`, and worker status project the current role
  brief from server role truth; promotion and delegation return the new brief.
  The brief defines role, authority, derivation, blocked boundary, completion
  action, and next action without a second prompt contract.
- Registered masters and peers publish pending work on the board. A peer may
  publish and claim its own work, and the master may invite a suitable peer.
  Legacy managed-subagent records preserve historical facts only; they grant
  no new production execution authority.
- Each peer owns its task lifecycle after acceptance: latest-main sync, private
  worktree, implementation, tests, exact commit, candidate verification, short
  integration lease, main merge/verification/push, and cleanup.
- Peers communicate through an explicit `sendmessage` with a required short
  subject and durable body. Use
  it for resource occupancy/release or a direct peer notice; it never creates
  an inferred task, progress, ACK, or continuation loop.
- Unregistered scripts can query the communication directory via `collab directory`
  and send anonymous notifications using `collab sendmessage --unknown-sender --to <peer> [--target-session <session>]`.
  The daemon enforces fixed target-session constraints both at binding and delivery.
- Registration creates one seven-day reusable `direct-message` lease for the
  peer; each message still has its own bounded attempt lifetime.
  Explicit subscriptions remain available for exact resources, deadlines, and
  async results. No registration, absent, or unknown means no App Server
  input.
- `/goal` delegation and interactive task recognition are deferred.

Scoped capabilities replace roles: task owner for one task, resource holder
for one resource, integration lease for one main merge, and daemon operator for
one maintenance action.

## Work specialties and assignment

Register multiple work specialties with `collab context --work-roles designer,reviewer`.
Omitting the option preserves them; an empty value clears them. The current
master can apply a user's assignment to another name with
`collab context --for-name Alice --work-roles designer`.

`collab context` returns one effective role body in `role_brief`; workflow
template cards carry only source and version metadata, and `operations` /
`next_actions` carry current commands and the current task or recovery actions.
Use that effective role and the current task facts to confirm scope and role
requirements before dispatch, persist the agreed assignment, and check current
roles and task constraints on each request. Explicit user decisions are reused.
Role changes apply to later selection; they do not rewrite existing task
assignments or reviews.

Jenny saves category defaults through `collab board policy --scope project
--work-kind frontend --executor Alice`. Publish a task with
`--work-kind frontend`. For a long-horizon task, declare its content and cadence
with `--long-horizon-content` and `--long-horizon-every-ms`, then use
`collab board dispatch <id> --expected-revision <n>`. For one-shot assignment,
use `collab board invite <id> --to <peer> --expected-revision <n> --one-shot`.
The recipient accepts the invitation before taking ownership.
Use `--prefer-role designer` for a preference that permits a documented fallback;
an explicit executor stays pinned when unavailable.

Each board task is independent. Explicit task fields override project defaults.
The owner obtains an independent Codex review for the delivery and records
its evidence on that task. Read-only work closes after acceptance and cleanup.
Code work also records main integration. Historical author and reviewer fields
remain available for reading previous deliveries.

See [the three operation DAGs and verification boundaries](docs/design/work-roles-and-assignment.md).

## Board work and queued tasks

```sh
collab board show
collab board publish <id> --title <title> --description <scope> \
  --delivery-condition <result> --test-condition <check>
collab board claim <id> --expected-revision <observed-revision>
collab board update <id> --expected-revision <observed-revision> \
  --status blocked --next "<cause; release condition; next action>"
```

Publish additional IDs to queue subsequent work. Pending entries do not start
execution or occupy its slot. On completion or a blocker, inspect remaining
work and continue an authorized, nonconflicting task. Blocked and waiting work
keeps its owner and resources. Resuming it rechecks execution capacity.
Before idle and on the next activation, recheck blockers and unfinished duties.
These are agent actions. Daemon-driven reminders follow the
[board-idle patrol contract](skills/collab/references/board-idle-patrol.md);
a wake does not prove execution. The [Collab operations](skills/collab/operations.md#continue-the-queue-and-recheck-blockers)
defines each role's steps. Managed private queues are visible only to the child
and its parent; the public board shows parent responsibility for public work.

Jenny assigns independent tasks. Each task owner uses Codex orchestration to
plan, execute, obtain independent review, integrate, and clean up their own
task. Jenny checks eligible capacity before using an independent GCM worker
when no suitable authorized peer can take the work. `collab subagent dispatch`,
`collab subagent send`, and managed-subagent records are legacy compatibility
for diagnosis or migration, not a production assignment path.

## Stable names and session handoff

Names own project work; the reported agent sessionID is the current execution
carrier. A project-scoped name has at most one current anchor. Session changes
update only unclosed assignments when the current project/session/host fact is
unique; ambiguous or missing facts return an explicit error and do not move
another name's work. Task IDs, status, evidence and resources are preserved.
Closed history stays unchanged. tmux session, pane and socket are transport
placement only. A Rex block is the current Rex transport placement; it is not a
tmux position-1 gate. Rex project sessions use the project cwd's final directory
name, and peers do not rename them for identity, role, or task changes.

The source name's unfinished work does not follow the session when a source
carrier is authorized to take another name. The target name's work continues;
the source name retains its own task. A replaced holder does not receive a
companion name immediately; it registers an available name only on a later
ordinary context.

Automatic loss and explicit retirement are separate:

1. A daemon-confirmed identity loss preserves the name and recovery path and
   starts a 15-minute return window.
2. A valid same-name return or authorized same-name replacement ends the wait.
3. At expiry, unresolved work is eligible for reassignment, but ownership moves
   only after the new owner accepts and the daemon commits.
4. A manager may invite a legitimate idle target before the daemon deadline.
   The invitation does not transfer ownership.
5. Human retirement releases an ordinary name immediately and starts reassignment
   without waiting the 15-minute return window.
6. Jenny is a master-only name. An explicit human Jenny retirement releases its
   current binding and revokes that holder's exact master grant. Work, messages,
   resources and the recovery entry remain.
7. If no legitimate idle peer exists, work stays assigned until valid capacity is
   available. Error, ask, unknown, busy, and static silence are not idle.

T2-M and E3 are approved. T2-M limits only the daemon automatic wait.
E3 implementation acceptance remains pending.

The full source contract is
[Collab identity lifecycle consistency](../docs/design/collab-identity-lifecycle-consistency.md).

The old pane-default display-label model is retired. Read the current
[name and work ownership contract](../docs/design/collab-stable-name-work-ownership-20261020.md)
and the [Skill upgrade handoff](skills/collab/SKILL.md) before recovery or
migration. Those documents distinguish target design, source verification and
loaded runtime evidence; updating a Skill does not activate a daemon version.

Desktop agents use Collab CLI for registration and messaging; MCP tool calls
are optional. The identity anchor remains the agent sessionID. Desktop bridge
uses a separate normally managed transport. Its caller
context comes from executor metadata, and its recipient comes from the current
registered route. The daemon connects the bridge's local socket rather than
the Desktop tools pipe or an unrelated managed AppServer. See the
[Desktop bridge design and acceptance boundary](../docs/design/collab-desktop-bridge.md).
Source, installed MCP/daemon loading, native acceptance, actual wake, consumption
and reply evidence are reported separately.

## Install

Build once from the reviewed current source, install those exact binaries, then
refresh the embedded Skill:

```sh
scripts/install-global-collab.sh
```

The Cargo package baseline is `0.2.0`. Every official release compile uses
`scripts/build-collab.sh`, which increments the host-global
`~/.collab/build-version` counter under one lock before building. Release
builds therefore report `0.2.0001`, `0.2.0002`, and so on across worktrees.
Direct release builds fail with an instruction to use the official entry.
The installer performs one such build and installs those exact bytes; it does
not rebuild with a second version.

The canonical pair is `$CARGO_HOME/bin/collab` and
`$CARGO_HOME/bin/collab-mcp` (default `$HOME/.cargo/bin`). The sequence invokes
the exact newly installed binary to refresh the globally discovered Skill, so
an older PATH entry cannot write its embedded Skill. It does not remove legacy
copies, restart the global daemon, or touch `~/.collab/`, project-local
`.agent-collab/`, AppSDK state, business source, or evidence. An existing
daemon may keep running the old binary until an explicitly authorized
maintenance window.

For a new machine, read
[Install onboarding](docs/install-onboarding.md). It records the minimum
permission profile, the Git and tmux cases, QQBot first bind, and the checks
for login autostart.

## Start and identity

```sh
cd <project-main-tree>
collab context
```

The CLI observes available runtime facts. The daemon establishes or recovers
identity, verifies the native endpoint or tmux pane, persists the binding, and
restores the default notification lease. It returns the complete state snapshot.
If facts are missing, `requires_identity_update.required_fields` names them.
Supply only those real values once with `collab context --provide '<JSON>'`.
AppServer supplement keys are `session_id`, `thread_id`, `endpoint`, and
`namespace`; Desktop uses the separate `desktop_bridge` capability. See
[Desktop CLI registration](skills/collab/references/migration-daemon.md#desktop-cli-registration-and-messaging)
for the command shape, automatic discovery and first-enrollment limit. No worker
selector or separate migration command is needed.

The context bootstrap also merges the shared `collab-mcp` server into project
`.mcp.json` and writes the project CLI permissions Codex and Claude Code need
so `collab` can reach the App Server socket without a sandbox prompt. The
`collab` CLI is the ordinary agent action entry, whether MCP tools are listed
or not. Desktop still needs a live bridge for daemon-to-chat delivery.

For an ordinary long-horizon assignment, publish the task with delivery and
test conditions, then claim it or invite a suitable peer and respond with the
observed board revision. Collab master is not Codex root. Protocol:
`collab master status`, user-authorized `collab master promote --approval`, and
`collab master delegate <peer> --approval "<user text>"` by the current master grant holder.
Each new master grant requires explicit human authorization. Existing legitimate roles
recover with their current name. Init and register
never create a master. Independent peers may decline a master collaboration
invite. A legacy managed-subagent record does not turn its holder into an
active production worker; master-only rules still require an explicitly
authorized master grant.

## Independent task lifecycle

```text
read latest main
→ declare private worktree/branch
→ register own task
→ sync latest main into own branch
→ implement/test
→ commit exact change set
→ sync latest main again
→ verify candidate against latest main
→ acquire short integration lease
→ merge exact commit to main
→ verify/push main
→ mark merged
→ close performs mandatory cleanup and persists a cleanup receipt
```

The ordinary peer assignment path uses the public board:

```text
collab board publish <id> --title <topic> <conditions>
→ collab board claim <id> --expected-revision <revision>
  or collab board invite <id> --to <peer> --expected-revision <revision>
→ the invited peer responds with the observed revision
→ task update/deliver/review/integrated/close
```

```sh
collab task register <id> \
  --feature <feature-id> \
  --worktree ./playground/<short-slug> \
  --branch codex/<branch> \
  --base-commit <sha> \
  --priority p2 \
  --next "implement and verify"

collab task update <id> --status verifying --next "run gates"
collab task update <id> --status reviewed --next "record delivery"
collab task deliver <id> --evidence "commit=<sha>; gates=pass" \
  --worktree ./playground/<short-slug>
collab task review <id> --accept --expected-subject-revision <reviewed-revision> \
  --evidence "<independent Codex review receipt>"
collab task integrated <id> --commit <main-sha> --evidence "main gates=pass"
collab task close <id>
```

`--worktree` keeps its Git-worktree meaning for existing projects. A project
whose task workflow uses LayerFS passes the stable task-branch reference
`--worktree layerfs:<project>/<branch>` instead. Collab resolves the LayerFS
project through the current generic `layerfs --project <project>` entry, never
creates or removes a Git worktree for that task, and records the LayerFS task
branch head as the code candidate. Branch publish, Git commit capture and
remote delivery remain the LayerFS workflow's responsibility.

Normal states are `working`, `blocked`, `waiting`, `verifying`, `reviewed`,
`delivered`, `accepted`, `rework`, `merged`, `closed`, and `cancelled`.
`waiting` must be entered through `collab task wait`; `delivered` through
`task deliver`; `accepted` through `task review --accept`; `merged` through
`task integrated`; and `closed` through `task close`. Review and integration
require the task owner or live master, and both persist their evidence. Direct
status mutation cannot bypass these gates for current lifecycle records. For
compatibility, an owner may move a persisted pre-review `accepted` task with
no lifecycle evidence directly to `merged`; this path records task state only
and cannot manufacture review or integration evidence.

Delivery is a local durable milestone. It sends no peer message. Every task
with a declared worktree carries a cleanup obligation. Close fails before
mutation unless the task is merged, its declared worktree is clean and inside
`./playground/`, and its branch is merged into current main. Close removes the
exact worktree/branch, verifies absence, persists a durable cleanup receipt,
and only then marks the task closed. A terminal task with a missing receipt or
an existing declared worktree fails audit; cancellation cannot bypass cleanup.

## Resource conflicts and waits

When a registration conflicts on `feature_id` or `worktree_path`, the Server:

1. persists the requested task as `blocked`;
2. returns structured `TASK_RESOURCE_CONFLICT` data, including the holder; and
3. leaves any peer notification to an explicit `sendmessage` operation.

The blocked owner may record a bounded wait:

```sh
collab task wait <task-id> --for <blocking-task-id>
```

Every wait stores waiter, blocking task, blocking owner as responsible actor,
reason, deadline, resume events, and `resource_owner_and_waiter_recheck`
escalation. Direct, two-peer, and transitive cycles fail closed. Missing owner,
missing deadline, unrelated resource, and delivered/terminal waits fail
closed. Timeout changes the waiter to explicit `blocked` and never releases a
claim. Holder close moves each waiter from `waiting` to `blocked` and clears
the obsolete wait edge. Notification occurs only for an exact active
resource-release/deadline subscription.

Manual peer messages use `sendmessage` and require a short subject plus a
non-empty durable body:

```sh
collab sendmessage --to <peer> --subject resource-busy "RESOURCE_OCCUPIED ..."
```

Use the actual result or release event to resume. Do not send a second message
merely to tell the recipient to query content it already received.

Never type peer messages into a terminal. Without the recipient's active
`direct-message` subscription, the message remains mailbox-only. Registration
normally creates this subscription automatically; App Server receives the
short message id, abbreviated subject, safe one-line original body preview,
and submit as one queued operation. A working agent receives the due batch; it
does not wait for an idle transition. Absent and unknown produce no App Server
input. When the App Server thread is dead, unowned, or its registered identity
has changed, the subscription enters its explicit unavailable state. If
unacknowledged delivered notifications reach the limit (default 3,
configurable 1..=5), push knocks pause for backpressure. Non-DSH consumption
uses one `collab recv`; explicit `collab ack` remains a legacy recovery entry
for already-delivered content and never discards unread content. When delivery
occurs with a larger backlog, batches are capped at 3 with inbox reminders.
Worker status, identity validity, and notification pressure can be inspected
via `collab worker status [id]` and `collab who`.

## Explicit notifications

```sh
collab notify methods
collab notify subscribe --event direct-message --ttl-seconds 600
collab notify subscribe --event resource-released --subject <task-id> --ttl-seconds 3600
collab notify subscribe --event deadline --subject <timer-id> --at-ms <epoch-ms> --ttl-seconds 3600
collab notify subscribe --event deadline --subject <timer-id> --every-ms 900000 --repeat-count 3 --ttl-seconds 3600
collab notify status
collab context
collab inbox
```

Subscriptions are owner-scoped, exact-event, and bounded by TTL. Each Agent
may hold at most three active subscriptions. A deadline uses either one or
more absolute `--at-ms` values, or a periodic `--every-ms` schedule with a
finite `--repeat-count` from 1 through 100. These modes are mutually exclusive.
The final delivery says it is the last reminder and instructs the Agent to
explicitly subscribe again; no automatic rearm exists. When a consumed
one-shot goal or deadline wake is followed by continued scheduling, the owner
must explicitly re-arm it before the patrol cycle ends. The default
`direct-message` lease accepts later peer messages until expiry; resource and
deadline event matching remains owner-scoped and finite.
App Server receives `COLLAB_NOTIFY <message-id> [<subject>]
<original-body-preview>` through the registered native thread. The Agent first
weighs the id and subject against current work. When it selects the notice, it runs
`collab recv` once, which consumes the current durable batch and prints its full
detail, then executes actionable in-scope work; it must not stop at ACK or waiting.
Use `collab recv --timeout 5` only when an explicit wait is needed; a new message
returns that wait early. The first pending notice opens
a fixed 120-second window. At its end all eligible unsent notices for that peer
are combined into one bounded batch, including notices arriving later
in the window. Working Agents receive the batch without waiting for idle.
Attempts are reserved durably before the App Server queue; failure,
unknown/absent Agent, and
restart never replay an attempted batch. Details remain in the inbox.
Each recipient has at most one batch attempt per 120-second window. The daemon never creates periodic
`CONTINUE_TASK` messages.

## Existing-project migration

An explicitly authorized one-time handoff prepares the new identity map from
verified current bindings and preserves compatible current Board/task data.
The new runtime does not import old identity files or replay historical data.
Normal registration, role changes, session replacement and recovery share the
same map owner. An explicit user authorization can replace the current mapping;
automatic recovery requalifies only the unique current session/block fact and
does not use an old holder record to reclaim a replaced name. Old registrations
and archives cannot veto a valid new authorization. Invalid current files return
their actual read/decode error.

Do not edit live control files, copy tokens, start a second daemon or invent an
owner. Global installation needs approval for that installation. The installer
writes artifacts; the user activates the daemon. After activation, ordinary
`collab context` restores the current mapped identity.

Only explicit `collab context --recover-communication` can request a new
communication loopback. A healthy path needs none; uncertain evidence stays
unknown. A known broken path sends one ordinary self message. Actual native
receive and an authenticated correlated reply establish recovery. Adapter
acceptance alone stays pending. Ordinary Context, queries and restart submit
no loopback; a pending exchange is reused without an implicit retry.

The active lifecycle contract is
[docs/collab-v1-lifecycle.manifest.json](docs/collab-v1-lifecycle.manifest.json),
with source-bound adjacent edges in
[docs/mainline-call-map.json](docs/mainline-call-map.json).

## Daemon maintenance

The global daemon is managed by the user. Agents never start, stop or restart
it. Maintenance commands and credentials are outside agent help, MCP and Skill
surfaces. Ordinary context restoration updates the current identity, endpoint,
route and receive lease together. It never requires a maintenance window.

## Core invariants

- One identity-map writer; current task/message state is saved by its Server
  owner. No journal write, read, replay, compaction or repair path exists.
- The daemon selects the registered adapter; no control truth is inferred
  from terminal text or a gateway connection UUID.
- No fallback, silent strip, automatic ownership, automatic claim release, or
  success projection from failed wake/cleanup/current-state publication.
- No uncommitted product edits in main as an intermediate test step.
- One task owner, one declared worktree, one resource holder and one current
  state writer for each scope.
