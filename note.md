# AppSDK work log

## 2026-08-26 Codex bridge feasibility

- External `@minhspark/codex-mcp-bridge` v1.11.1 was cloned into a temporary directory; its own suite passed 138 tests with 1 platform skip.
- A real `codex app-server --listen ws://127.0.0.1:8791` session was exercised through the bridge. The bridge created a thread, sent two sequential turns, preserved the codeword across turns, and read the same thread back. Smoke result: `PASS`.
- The tested integration boundary is the bridge-owned shared Codex App Server WebSocket. The bridge does not attach to the current Codex Desktop private stdio server or use `~/.codex/ipc/ipc.sock` as a message inbox.
- Next implementation boundary: add a Playground-only collab arrival adapter that invokes the external bridge/App Server endpoint; keep collab governance, cwd scope, message truth, and lifecycle ownership above the transport. Do not copy the third-party bridge source into AppSDK.
- Real TUI-to-TUI smoke passed: two tmux-launched Codex TUI clients connected to one shared WebSocket App Server; an external JSON-RPC `turn/start` addressed TUI-B's thread and the TUI-B pane rendered `Message from TUI-A transport test: reply exactly ARRIVED-B.` followed by `ARRIVED-B`. No tmux message injection was used. Both TUI threads were observed idle/connected before delivery.
- Test risk: the remote TUI displayed the App Server process cwd (`/Users/fanzhang/Documents/github/appsdk`) in its thread metadata even though the launcher cwd was a temporary directory. Cwd must be explicitly bound/validated before adopting this transport for collab isolation.

## 2026-08-14

- Current Rust CLI is the only governance implementation, but `pin-lock` binds only the binary digest. The release manifest has a separate contract digest and no installed docs/rules/skills contract.
- Before the current bundle work, `init`/`new` bootstrapped embedded contracts without installing the governance Skill or recording installed resource versions/digests.
- Completed target: the globally installed SDK is a versioned bundle contract (binary + contracts + docs + rules + skills); project initialization installs the Skill/resources and generated resource metadata is verifiable. Manual project files remain AI-owned; generated metadata is SDK-owned and fail-fast validated.
- RouteCodex is not modified in this phase. Its old local binary currently accepts an artifact that the current AppSDK binary rejects, confirming compiler-version drift to solve through the global bundle migration later.
- The release binary is installed at `/Users/fanzhang/.local/bin/appsdk`; the versioned global Bundle resources are installed at `/Users/fanzhang/.local/share/appsdk/0.1.0/`.

## 2026-08-15

- v0.1.2 released (commit `7c0e3b2`, tag `v0.1.2`, asset `appsdk-0.1.2-macos-arm64`):
  previous-active artifact validation no longer compares the immutable
  previous Active artifact's `build` command against the current module
  contract; module identity, `artifact_paths`, and the artifact's own signed
  hash are still verified, and current module artifacts keep the strict build
  comparison. Red test extended in `begin_version_preserves_v1_and_opens_a_version_bound_source_stage`
  (change build args after v2 verify, then compile-module and freeze) - green.
- Version identity bumped to `0.1.2` (Cargo, embedded bundle manifest,
  scaffolds, `version` subcommand, docs). `cli_smoke` 20/20, fmt clean.
- Installed globally at `/Users/fanzhang/.local/bin/appsdk`
  (sha256 3685149eab60ed887737e1ff0c9a6ddbbd0add32424d40595e27296ebf7b8686);
  bundle resources mirrored to `/Users/fanzhang/.local/share/appsdk/0.1.2/`.
- RouteCodex V4 edge re-freeze/publish using this release: verified in a
  scratch worktree first, then the real `v4` lifecycle (pin-lock, freeze
  active-v2, publish-active active-v2, verify, verify --admission).

## 2026-08-15 P2 fix (DSH review pass follow-up)

- DSH review `appsdk-v0.1.2-release-dsh-r1` PASS (VERDICT: PASS, exit 0),
  P2 only: `templates/minimal/.appsdk/sdk.lock` missing the two bundle digest
  placeholder keys, so template-derived draft projects fail
  `INVALID_SDK_BUNDLE_DIGEST` (pre-existing; CI does not exercise templates).
- Fixed in `56518a9`: template lock now emits
  `bundle_digest`/`bundle_manifest_digest` placeholders matching
  `write_project_scaffold`. Red→green reproduced: old lock fails draft verify,
  fixed lock passes.

## 2026-08-15 Fix Lifecycle v2

- Jason approved the required order: clean Git worktree reproduction/fix -> architecture audit -> post-audit effectiveness replay -> mainline merge.
- Current v0.1.2 gap: host worktree contract is unbound; record graph resolves one evidence file per module; architecture review is generic; no post-review effectiveness record; no Git reachability/merge identity gate.
- Chosen design: add Worktree/Reproduction/FixCandidate/Effectiveness/Merge records, extend architecture Review and Promotion references, resolve every evidence ID, and require exact commit/tree/scope ordering before `architecture_stable`.
- Implemented as AppSDK v0.1.3. `architecture_stable` now proves clean isolated worktree, baseline reproduction, committed candidate, positive/negative candidate evidence, exact architecture review inputs/map hashes, and AI confidence. Effectiveness and merge remain explicit later phases; `verify` accepts architecture-only and effectiveness-only legitimate intermediate states.
- Full promotion/freeze/publish graph re-runs architecture, effectiveness, and merge gates. Effectiveness uses post-review positive/negative/blackbox evidence; exact merge requires candidate ancestry and merged Git tree equality with the reviewed candidate tree.
- Compatibility is fail-closed: project SDK version must match the running 0.1.3 binary. Versioned global binaries retained at `~/.local/lib/appsdk/0.1.2/appsdk` and `~/.local/lib/appsdk/0.1.3/appsdk`; latest global entry is `~/.local/bin/appsdk`.
- Verification: JSON parse and diff checks pass; Rust tests 21/21; release build passes; global 0.1.3 new-project/verify smoke passes at `/tmp/appsdk-0.1.3-r4.AOckxE/project`; installed binary SHA-256 before final no-code review was `e3c36ae25c94d0c01c81cfe084fac7de8dc577f5ba3b8f91ae18b9d0587631a5`.
- Final DSH review `appsdk-fix-lifecycle-v2-r4`: `VERDICT: PASS`, no P0/P1. Remaining P2: release binaries are untracked user artifacts; canonical/template record schemas are duplicated semantically; module-registry coverage is still a documentation skeleton; merge negative tests do not yet cover every ancestry/tree variant.

## 2026-08-16 Fix Lifecycle v2 delivery

- Existing v0.1.3 candidate was moved from the dirty main tree into one declared clean Playground worktree, verified, architecture-audited, effectiveness-replayed without source changes, then fast-forwarded to main.
- Main commit `7f62abe393f1e5ccc288d38b1f177ce72c5990b9` pushed to `origin/main`; remote identity verified.
- Global binary and versioned bundle reinstalled. Binary SHA-256: `e3c36ae25c94d0c01c81cfe084fac7de8dc577f5ba3b8f91ae18b9d0587631a5`. Global `new -> pin-lock -> verify` live sample passed.
- DSH review `appsdk-fix-lifecycle-v2-final-20260816`: `VERDICT: PASS`, no P0/P1. Worktree and temporary branches removed only after remote verification; claim released.
- GitHub release `v0.1.3` published from commit `7f62abe`; downloaded `appsdk-0.1.3-macos-arm64` hash exactly matches the installed/reviewed binary.

## 2026-10-08 Collab Master authority delivery

- User requested a GCM implementation worker, main merge, rebuild and restart. PR #16 merged as `bb9ce30b0efe60ab48445fcf4b3efd9c13c40fc4` after independent AGY PASS and six green CI jobs.
- Master authority now has Empty/Assigned states. Typed grants are the sole authority owner. Approved clear/replacement does not probe incumbent liveness. Status/context/board/panel share the grant projection. tmux transport uncertainty does not revoke authority.
- Main official installation produced 0.2.0257. Official down/up succeeded. New canonical daemon PID 46300 answered status. Installed public consumers passed 32 tests; real isolated native AppServer registration passed. Author suites passed 925 Collab and 18 MCP tests, with one ignored Collab test.
- Current Desktop control socket still refuses connections. Direct Desktop identity recovery is not verified; the error remains in the receipt. Installation did not clear or replace formal Master grants. Live message-count observations changed concurrently and are not claimed unchanged.
- Delivery index: `docs/evidence/collab-master-authority-fix-20261007/README.md`; main receipt: `main-runtime.md`; frozen contract and DAG: `docs/design/collab-master-authority-contract-20261007.md` and `docs/dagpipe/collab-master-authority.graph.json`.
- Nine owned worktrees/branches and 21 isolated worker homes were reclaimed without force. Other task worktrees and dirty primary documents were preserved. The clean main clone's final removal and defect closure are recorded in the canonical external task note after the receipt push. Necessary raw result logs remain as task evidence.

## 2026-10-09 SDK rule upgrade and project development guidance

- AppSDK 0.1.0014 was delivered at `9dc90303278ddd2a8be5fab8e835d498057ebe6e`.
  Rule/Skill audit evidence: `docs/evidence/rule-upgrade-audit-20261009/`;
  final installed, review, CI, release and cleanup receipts:
  `/Volumes/Intel/playground/appsdk/.worker-runs/rule-upgrade-audit-20261009/closeout-delivery.md`.
- The release record reports affected local verification and independent review;
  the full tag gate passed 531 AppSDK and 28 DAGPipe tests. Cleanup remains
  PARTIAL: eight test roots were recreated by Collab timers. Product delivery
  does not establish cleanup completion or authority for a shared daemon reset.
- Jason requested root project rules and a development Skill. Added root
  `AGENTS.md` for SDK architecture/features/ownership and
  `.agents/skills/appsdk-dev/SKILL.md` for project commands, affected verification,
  rule-upgrade audit and official product delivery; README links both entrypoints.
- These documents govern source development. They do not initialize a managed
  consumer contract. The CI selector still widens unspecified Rust paths to the
  whole AppSDK package; this limitation is recorded rather than claimed fixed.
- This is a documentation/Skill change under the current fast path. Validation
  scope is Skill structure, references and Git diff; no product tests, release
  build, installer or daemon operation is required by these changes.
- `skill-creator/scripts/quick_validate.py` passed. All local Markdown links in
  the new entrypoints and README resolve; the tracked diff check passed.

## 2026-10-10 Release documentation, platforms and channels

- Jason specified three release concerns: root README introduction/routes/
  governance start/three-module operation, Windows/Linux/macOS, and npm channels.
- Read-only observation confirmed v0.1.0014 has macOS ARM64 AppSDK and Memory
  assets plus Skills/SHA256SUMS. Linux has existing Ubuntu release-gate evidence;
  this release has no Linux/Windows binary assets. No npm package exists.
- Windows source gaps include AppSDK Unix-only/no-op lock branches and reset
  helper compilation boundary, shell installers, and Collab Unix IPC/host
  transport/process management. These are static findings, not new build or
  runtime test results; no platform support is declared from this observation.
- Reworked README into the public product/start/documentation entrypoint and
  added `docs/design/release-distribution.md` with facts, target matrix, owner
  boundaries, fixed artifact/version flow, npm packaging proposal and increments.
  Root AGENTS and appsdk-dev route platform/channel changes to that document.
- This increment delivers documentation and a release implementation proposal.
  Platform ports, matrix workflows, npm packages and registry publishing remain
  unimplemented; Windows host transport capability remains open.
- Jason selected the npm scope/name `@jsonstudio/appsdk`; registry versions and
  publishing account access still need current evidence.
- Public registry metadata query returned E404 on 2026-10-10. This is not proof
  of scope ownership or publishing permission. Skill structure and all local
  Markdown reference targets passed checks; no product tests were run.

## 2026-10-11 — Collab same-pane Context completion owner

- Valid existing master/peer restoration in a nonresident project could commit
  Register but return `registered=true / outcome=partial`. Context completion
  read project binding/default lease from the host owner instead of the selected
  project runtime. It now uses the registered app scope/project owner and the
  host current-thread route. Existing identity, grant and generation fences stay
  with their owners; same-pane restoration requires no additional promotion.
- Removed the wrongly placed host binding/lease checks and kept existing failure
  semantics. The actual outer journal append error is no longer discarded. No
  new recovery policy, approval workflow, fault hook or native creator was added.
- Old installed Collab 0.2.0261 reproduces both opaque partial completion and the
  discarded error (`Null`) through the same public CLI fixtures; the candidate
  passes those counterexamples. Validation: 19 focused source cases, 6 tmux CLI,
  2 recovery wire, 1 authority security wire and 4 failure/replay CLI cases pass.
  One overall independent review and its sole finding recheck completed PASS.
- `PEER_LIFECYCLE_CREATE_NATIVE_REQUIRED` is the existing AppServer-only native
  creation capability boundary for a tmux actor, not host approval rejection.
  Original living panes were verified; old daemon `unknown` is not proof of lost
  registration and is not claimed independently fixed by this owner correction.
- Source and raw evidence:
  `/Volumes/Intel/playground/appsdk/.worker-runs/collab-pane-recovery-20261011/`.
  Installation/shared daemon/live/remote evidence is recorded there separately;
  source tests and review alone do not prove those delivery endpoints.

## 2026-10-12 — Collab durable identity, explicit roles and selected-path registration

- Candidate evidence follows requirements ledger v8 / communication v4.
  Tmux identity uses the persisted socket+pane anchor. PID/session drift,
  busy/idle, capture/probe failures and endpoint reachability no longer revoke
  identity or role. One explicit master/peer intent overrides the current
  role mapping through the existing authority owner.
- Ordinary and committed staged restoration reuse the original identity,
  binding/adaptor and receipt. They perform no new Register, initial admission,
  loopback or binding generation. Manual communication recovery has its own
  loopback; failure retains identity, role, grant and binding.
- Initial registration requires a genuine participant return on the path the
  daemon selected. Async continuation retains exact intent and owner fences
  while allowing unrelated ledger activity. Late AppServer/DSH replies finish
  the original operation. Original manager publication and compensation retain
  terminal failures across duplicate replies and restart. New command IDs are
  scope-qualified; saved legacy IDs stay unchanged.
- Completed normal context repeats return the complete current project state
  without repeating committed effects. Query remains pure. Endpoint and agent
  activity are independent of durable identity through status, context, board,
  dashboard and close/orphan consumers. A reachable tmux pane keeps endpoint
  true while unknown agent activity remains unknown. Only exact missing-target
  probe results permit the existing Missing close exemption; current authority,
  responsibility, task, unread and actor/target fencing stay enforced.
- Pre-integration native receipts: peer244/244, host-route119/119,
  remaining binary586 passed with one preexisting live ignore, timer47/47,
  genuine registration12/12, late native return10/10, AppServer public16/16,
  Context other54/54 plus cancellation2/2, board/HTTP/physical endpoint4/4.
  Old failure logs remain, and socket-denied child execution never counts as
  acceptance. The final declared Collab CI and finding-specific review are
  recorded separately from remote integration, installation and runtime.
- Evidence and DAG audit:
  `/Volumes/Intel/playground/appsdk/.worker-runs/tmux-identity-20261011/`.
  Main and foreign candidates retain their unrelated requirements/governance
  work. No reset, identity impersonation, real-peer message or memory write is
  part of this repair. Exact remote, installed and cleanup receipts are kept
  in the evidence root after their respective actions.

## 2026-10-19 — Collab board queue, claim and display names

- User scope: master/peer publication, self claim, optional child claim,
  queued pending work, completion/blocker continuation and idle recheck.
  Children normally receive peer-parent/master assignments without an extra
  publish/claim sequence. Existing parent/master send authority is retained.
- Added atomic `board claim`, shared execution-slot/resume checks and typed
  MCP adapter. Blocked/waiting retain resource and close responsibilities.
  Managed public work stays visible under parent responsibility; private
  tasks, child names and identity facts stay out of public board projections.
- Added self `worker name <name>|--reset`. Defaults derive from the typed
  current role and bound pane: master Jenny, ordinary tmux peer pane ID.
  Explicit labels persist through reload/compaction and role changes; reset
  and retirement remove them. Task/message/grant IDs and routing are unchanged.
- Author verification: 998 Collab core tests passed, one pre-existing ignore;
  25 MCP, 22 AppServer/board, 5 peer lifecycle and 4 subworker CLI tests passed.
  Original and additional privacy red results were preserved. Formatting,
  JavaScript syntax and Skill validation passed. Updated graphs remain SESE.
- Installed canonical Collab/Collab-MCP and Skill: 0.2.0275. Isolated real tmux
  and browser checked pane/Jenny defaults, explicit labels, filter/search,
  safe text rendering, MCP naming, reset and formal daemon reload persistence.
  Shared daemon was formally reloaded from an existing declared operator
  route after this unregistered source-root route was refused; no identity
  was initialized. Review and remote integration are pending.
- Owner evidence: `/Volumes/Intel/playground/appsdk-board-run-20261019/`.
  `verification.md` distinguishes static Skill walkthroughs from live command
  behavior; this change adds no periodic worker wake or automatic execution.
  Main's pre-existing dirty changes and foreign worktrees remain protected.
- Follow-up: corrected default Jenny in narrowed lifecycle Read using typed
  scoped master authority. Corrected managed Send's inner authorization to
  accept the original parent or current master. Direct dispatch reuses the
  shared execution-capacity predicate; blocked tasks retain their resources.
  Both regressions have failing red evidence. All 246 peer protocol tests
  passed, and the public Create/Bind/MCP Send/Recv test passed with ordinary
  parent dispatch and blocked-next continuation. Refreshed official installed
  binaries/Skill to 0.2.0276 and formally reloaded the shared and isolated
  daemons. Installed worker Read shows Jenny. Independent whole-milestone
  review and follow-up closure review passed with no P0/P1 findings. Local
  guidance audit identified historical digest/candidate-binding instructions;
  removed those retired requirements. Remote integration is pending.
- CI caught two integration omissions: the tmux authority-clear fixture still
  expected master-only publication, and the board graph referenced unregistered
  operator version 2. Updated the fixture to require peer publish success and
  master-only invite rejection; restored the registered version 1 bindings.
  All 7 tmux authority CLI cases and the embedded graph registry consumer test
  passed. These corrections change tests/design bindings only; installed
  runtime code is unchanged.

## 2026-10-20 — r6 review finding: worker status binding diagnosis

- Independent review found one P1 in `collab/src/server/mod_parts/part_10.rs`:
  `identity-mismatch` worker status returned only
  `selected transport does not prove the registered identity; verify its binding`,
  so the typed failure surface did not identify the binding contract.
- Fix: worker status now returns
  `SESSION_THREAD_BINDING_MISMATCH: selected transport does not prove the
  registered identity; preserve the registered binding and use `collab context`
  as the only repair entry; do not edit or infer the binding`.
- Tests in `required_fields_tests.rs` now assert immutable worker-status
  diagnosis: `identity_valid=false`, `status=identity-mismatch`, typed
  `SESSION_THREAD_BINDING_MISMATCH`, binding-preservation wording, `collab
  context` as the repair entry, and no mutation of tasks, project bindings,
  workers, subscriptions, runtime journal, or host journal. Existing
  post-repair identity and board assertions remain.
- Red evidence: `red/worker-status-binding-diagnosis-red.log`.
- Focused green: `green/worker-status-binding-diagnosis-green.log`.
- A full-suite attempt without the CI harness ran binaries in parallel and
  omitted test binaries; its 11 failures were environmental/isolation failures,
  not product findings: `red/public-binaries-without-harness-parallel-red.log`.
- Correct full binary suite (serial, with COLLAB_TEST_BINARY and
  COLLAB_TEST_MCP_BINARY): `collab` 1048 passed, 1 ignored;
  `collab-mcp` 27 passed: `green/post-review-finding-full-binary-suite-green.log`.
- Commit: `2bfc8277 fix(collab): preserve binding in worker status diagnosis`.

## 2026-11-14 — Rex block-anchor integration delivery

- Long-term goal: complete the Rex block-anchor ontology and recovery/adapter
  behavior, validate the public contract, then commit, push, merge to `main`,
  and build the Collab candidate. The block is the identity anchor. Window,
  pane layout, split, resize, move, and swap are layout facts only. A split
  creates a new block; layout changes do not change an existing block identity.
- Current candidate: branch
  `codex/rex-recovery-observation-20261113-integration`, PR `#164`, with
  source baseline `origin/main=56548a85` and current committed head
  `47a14ea5`. The six-file working-tree diff is limited to the Rex recovery,
  projection, task-owner gate, and public contract changes for this goal.
- This round observed the prior PR failure
  `context_names_takeover_keeps_source_name_work_and_continues_target_name_work`.
  The failure was caused by the current holder updating retained source-name
  work without the current-name owner gate. The candidate fix passed the exact
  public integration test.
- A full local suite attempt reached the MCP authority test and failed only
  because inherited Rex environment variables made the fixture's child caller
  fail with `REX_EXECUTION_CALLER_MISMATCH`. Re-running that exact test with
  `REX_SERVER`, `REX_SESSION`, `REX_BLOCK`, and `REX_TRANSPORT` unset passed.
  This is host evidence, not a product failure; the full suite must be rerun
  in the sanitized environment before delivery.
- Remaining gap: current six-file diff still needs independent milestone review,
  sanitized full Collab regression, commit/push, fresh PR CI, merge verification,
  and the authorized candidate build. Do not install or restart the live
  Collab daemon from this task.

### Independent review and finding repair

- Independent milestone review of the six-file diff returned two P1 findings:
  the Rex lookup path still returned a unique agent-session holder without
  comparing it against a unique current Rex block target, and the delivery note
  lacked a sanitized full-suite receipt.
- Fixed the first finding in `collab/src/server/binding_slot.rs`. A unique Rex
  block target is now authoritative: when a unique agent session points at a
  different identity in the same scope, lookup returns the typed
  `IDENTITY_ANCHOR_CONFLICT` before publication. Duplicate block currents and
  the no-block-target session recovery paths are unchanged.
- Updated three prior binding-slot tests that encoded the old "session holder
  overrides block owner" behavior to assert rejection, and added one new
  cross-subject Rex block/session conflict unit test. `collab` binary unit
  tests pass 1494, 0 failed.
- The sanitized full local suite has one unrelated, pre-existing failure:
  `board_cli::recv_explicit_timeout_waits_and_returns_early_on_arrival` times
  out instead of returning early on this macOS host. The same test passes in
  the Ubuntu CI job and fails on a clean `origin/main` checkout on this host,
  so it is a platform timing difference, not a candidate regression. The
  authoritative full-suite evidence is the post-push Ubuntu CI job.

## 2026-10-20 — stable names and runtime closure

Names own project work; the agent sessionID is its current execution carrier.
Current name/session recovery, fixed-pool allocation, confirmed Jenny takeover,
Jenny adjudication, open-task/resource retarget, unread named-mail inheritance,
finite peer patrol recovery and Codex presence/activity now share the declared
owner boundaries. Master and peer orchestrate at different goal levels;
one-shot execution/observation goes to GCM subworkers. Tmux only locates probes
and delivery and never supplies a name or identity key.

Late public consumers exposed and closed role/name delegation and clear,
self-unregister peer recovery, grant-effect receipts, route-less tmux close,
and denied-reset pre-authorization mutation. Current source evidence:
1117 main unit tests, 26 MCP tests, 47 primary consumers, 64 context contracts
and all 14 additional consumer targets pass via affected-scope reuse/retests;
one existing unit test remains ignored. Graph, source-format and raw red/green
receipts are in `~/.collab/runs/name-runtime-closure-20261020/verification.md`.
This entry is source/candidate evidence. Independent milestone review,
integration and formal installation follow. The global daemon is user-managed;
no agent up/down/restart or tmux/pane lifecycle action was performed.

Combined latest main 39d836aa and retained upstream recovery/status and
read-only delivery behavior. Combined coverage passed 1320 Collab cases and
16 graph gates, with one existing ignored case. Snapshot fixture readiness
now waits for its independent background adjudication notices before the
unchanged full-journal purity assertions.

Independent whole review found four P1 gaps. Repairs retain project/name
occupancy revision history across release/replay/snapshot, restore current
daemon route selection before exact read-only credentials, and remove the
remaining tmux identity and peer-all-busy GCM restrictions from source/global
Skills. New public red cases reproduced repeated unread-mail handoff loss and
same-session historical-credential ambiguity; affected green results are in
`finding-mailbox-result.md` and `finding-reader-result.md` under the run.
Independent findings-only follow-up closed all four P1s with no new findings;
host schema classification passed. Final shared units: 1124 main passed,
27 MCP passed, one existing ignored. Integration and installation are recorded
separately in the run, including final-install.log and remote delivery receipt.

Linux CI exposed C13's independent unknown-presence notification racing its
post-restart journal baseline. The test now completes the exact seed name
occupancy/binding notification before making credentials stale. Cancellation,
query/retry and complete journal equality assertions remain intact. Exact C13
and the full 64-case context target pass locally; only the test file changed.
Installed/runtime product version remains 0.2.0300. User restarted the daemon;
new PID57606 responds and the existing RouteCodex project's seven worker
identities are valid. Linux CI confirmation and remote merge remain pending.

User added peer patrol reassessment: peers own patrol tasks/subscriptions for
their ongoing goals and evaluate/update existing patrol scope on every master
assignment. The shared role brief carries this at registration, recovery and
board invitation; source/global Skill and stable-name reference agree.
Registration/recovery public red then 6-case green passed. Formal 0.2.0301
installed and 8 installed registration/endpoint cases passed. Loaded daemon
remains 0.2.0300 until the final user maintenance activation.

Second Linux CI passed C13 and all 64 context cases. Its next first failure
was the endpoint projection test asserting periodic agent facts before the
first observation. Added an exact project/worker/session fact readiness wait;
all endpoint and agent-state assertions remain. Both endpoint cases pass.

Third Linux CI reached Snapshot and exposed a production receipt bug: the
first notification attempt accepted a batch, but a later empty-batch skip
appended a failure for another message already accepted in that batch. The
notification owner now preserves current-carrier acceptance on a skipped
attempt. A pending name-handoff wake still records its own failure. A new
deterministic red reproduced the erroneous journal write; all 15 batch units
and all 8 public peer lifecycle cases pass after repair. The return class and
actual delivery/consumption behavior remain explicit. Further review, final
build activation and Linux confirmation follow in the run.

Receipt repair passed independent targeted review and final shared units
(1126 main, 27 MCP, one existing ignored); official 0.2.0302 installed.
Fourth CI passed Snapshot and reached a second periodic-presence consumer.
The two observation consumers now share one exact current-session readiness
helper. Candidate endpoint2, peer8 and master-authority8 pass. The rebuild
consumer now identifies its exact message among legitimate existing patrol
mail and still checks its true consumption receipt. Release consumers exclude
only the test-build fault-injection case; that case remains required/passing
on the hook-enabled candidate. Final installed evidence is retained separately.

Main feature candidate a6c7b603 passed all applicable remote CI. User then
required active patrol shutdown: master/peer must close owned patrol tasks and
timed subscriptions after completion or when no new task/actionable work
remains, without recreating idle loops. Direct-message reception remains.
One shared runtime rule and source/global Collab/recovery/migration Skills now
state this. Public registration red reproduced the missing rule; registration6
and authority8 pass after the text change. Official 0.2.0303 is installed;
final user activation and this small addition's CI remain pending.

## 2026-10-21 — owner-scoped goals and active prompt ablation

User correction: master and peer are orchestrators at different goal levels.
Each manages its own goal; master proxy registration is invalid. The previous
master-only goal documentation described the defect instead of fixing it.
Runtime now scopes goal records/locks by canonical project and stable name,
shares one current context for identity/role, permits ordinary peer finite goal
deadlines, and keeps peer deadlines separate from master wake. Legacy singleton
data is only imported for the authenticated owner; unusable optional legacy
data is preserved/reported without blocking a new independent goal.

Active source prompt owners, generated references, SDK Skills/templates and
global goal-prompt were audited. Twelve conflict/duplication classes and their
owners are recorded in docs/design/appsdk-prompt-audit-20261021.md. The formal
Collab installer also retires two exact stale reference copies found in the
installed global Skill; arbitrary user references are preserved. Current
stable-name design text now matches the goal/master-idle boundary.

Evidence: ~/.collab/runs/owner-scoped-goals-20261021/verification.md and raw logs.
Latest AppSDK units59; public owner/prompt consumers39; Collab goal units12;
registration6 and authority8; installer6. Canonical installed cross-product
AppSDK -> private daemon -> native fixture passes1 in122.66s: peer owns goal,
deadline consumed, peer cancel preserves master and direct-message reception.
Official binaries and managed Skills installed; Collab0.2.0305. Global daemon
activation remains user-managed. No production registration, message, timer,
daemon lifecycle or tmux lifecycle action was performed. Independent overall
review and main integration follow; shared dirty main/other worktrees protected.

Independent milestone review found three P1 closure gaps: remote pending goal
subscriptions did not follow name handoff; legacy singleton reads omitted the
original invocation worktree; and native consumers asserted polling consumption
without exact native submission. All three now have red/green evidence in
review-fix-* logs. Candidate public consumers5 pass in123.97s, including real
AppSDK same-name A->B status/rearm/cancel, old caller denial, schedule/history
preservation, linked-worktree legacy upgrade and exact native wake/consumption.
Native matcher recognizes start toolOutput and steer/queue input formats;
rejecting-adapter negative case remains. A parent red also caught transport-lost
goal subscriptions omitted from handoff; valid restored schedules now transfer
and rearm without reviving terminal states. Name units60 and final AppSDK units59
pass. Official Collab0.2.0307 installed; final installed consumers/finding recheck
and integration continue in the same run. Global daemon remains user-managed.

## 2026-10-21 Context-owned session recovery migration

Context now evaluates explicit approved targets before archive resolution,
converges duplicate same-session delivery carriers during registration and
restoration, and keeps an ordinary peer's existing name and work. Historical
pane placement cannot select an archive. Cold archives without a current worker
re-register from current facts; foreign-project targets remain isolated.
Migration uses the existing name owner-start/cancellation boundary. Shipped
Collab and AppSDK migration Skills remove agent-owned archive selection,
cleanup and manual migration prerequisites.

Evidence: ~/.collab/runs/session-recovery-replacement-20261021/ contains the
plan, SESE graph validation, red/green cases and independent review/recheck.
Final public context71, name70 and resolver28 pass; prior shared-state1139
pass/one existing ignored. Independent recheck PASS closes all three original
P1 findings. Installation, main integration and user-managed daemon activation
remain separate delivery facts; no global daemon or tmux lifecycle was touched.

## 2026-10-23 DSH public context registration

CLI context and MCP collab_context now accept a typed DSH capability report
and pass it to the existing daemon registration owner. Session-only restoration
reuses a unique saved scoped identity. Explicit gateway API/target conflicts
cannot recover an old credential through the draft path. Missing first-use
facts are reported before operation admission. Initial registration adds no
message challenge; gateway admission still verifies actual reported facts.

The public consumer starts without an identity, checks the committed DSH
binding and default lease, repeats and restarts without a new registration,
rejects API conflict without replacing the saved credential, then verifies
send/receive/linked reply/read acknowledgements. Gateway queue acceptance
remains distinct from receiver consumption. MCP and invalid-report consumers
use the same real CLI/daemon path. All four DSH public cases pass, alongside
identity30, context29, MCP27, DSH/adaptor52, Desktop2 and serial context-public73.
A real current gateway admission plus session-only restore also passes through
an isolated daemon; no target messages or global daemon changes were made.

Evidence: ~/.collab/runs/dsh-registration-delivery-20261023/. The inherited
worktree and tests were preserved, then combined with current main. Shared
units initially passed1154 with six failures: one missing candidate binary
parameter and five fixture failures from an obsolete no-identity error-code
assertion. Scoped rechecks pass12 plus the exact staged-restore consumer1.
The read-only test still rejects identity selection from a fake TMUX string.
Final review, remote CI, main integration and formal installation are recorded
separately; installation does not activate the user-managed global daemon.

Latest main Desktop discovery has been combined. Additional public red/green
cases cover inherited Codex launcher variables and gateway-owned registration
without a CLI archive. Six DSH public cases now pass, including same binding
and master grant across restart without another Register. Desktop6, MCP27
and Node9 pass on the combined source. Formal Collab0.2.0340 installed; installed
DSH6 and Desktop6 plus real gateway registration/restoration pass. The installed
Skill removes duplicate stale host rules and validates. A previous installed
private replay attempt failed before DSH admission; its raw error is retained,
and no root cause is claimed. Real-host receipt completed 2026-10-23: the actual
DSH session 4c7e81d2 (this delivered session) ran recipient-check.py against the
author-owned isolated daemon; send m1792777784974-1 was received, replied
(m1792777831722-2) and acked, status answered=true consumed_by_recv=true
state=read, REAL_DSH_REGISTRATION_ROUNDTRIP_PASS with global_daemon_changed
false. The global daemon is unchanged. Code finding recheck closes the
inherited-launcher P1; the real-host receipt P1 is now closed; final CI/main
integration and resource cleanup remain pending.

## 2026-10-23 Collab 工作角色与指定分工交付

工作角色按规范项目和稳定名字持久化。用户可在 context 中声明多个专长，当前 master
可按用户指令设置他人角色。项目分类默认、目标分类默认和任务明确字段逐项覆盖，
结果物化到任务。分派优先匹配角色；无匹配退选会保存原因；指定执行者不可用时等待。
指定 reviewer 的当前名字持有者可审查，作者和 master 不能代审。返工、再交付和验收
内容变化使旧审查失效，进度更新不失效。人工终止、清理和交付完成使用明确的独立结果。

三张单源单汇 DAG 与唯一 owner 已接入现有图合同、journal、snapshot、任务板、CLI
和 MCP。代码与当前 main 的 Desktop 能力发现修复已组合。PR #62 已合并到 main；
独立整体 Review 通过，零 findings。核心回归 1159 例和公开 integration 197 例通过；
组合最新 main 后的重叠公开入口 138 例、MCP 29 例、Node 9 例、DAGPipe 18 例通过。
新增 reset 清理红测修复后，13 个 reset 相关用例和 5 个角色公开组合场景通过。

远端检查已通过。AppSDK full 曾在未改的 registry reset 测试报锁占用；同候选另一条
CI 和本地单例通过，失败 job 按原断言重跑后通过。原错和各轮验证范围分别保留。
结案规则审计无需新增全局规则或修改受管记忆。详细计划、原错、验证、Review 和资源
核销记录在 `/Volumes/Intel/playground/appsdk/plan-runs/collab-work-roles-20261023/`。
本轮没有执行全局安装或 daemon 重启；用户当前运行进程是否加载新功能未验证。

## 2026-10-23 DSH 注册与 canonical 接收循环接入

NNAnything 的 Bob、Carol 已在 Collab 注册，但 gateway 未持有接收绑定，原消息被
`collab-not-registered: no canonical receive loop` 拒绝。本轮让 context 在已提交绑定上
建立 gateway 接收循环；首次注册与恢复都交接完整 typed runtime context，不增加第二次
Register。enrollment 失败保留身份、角色、route 和任务，允许 context 重试。

配套 gateway 修复持久绑定接管、同 runtime 重启恢复及并发循环启动。两侧 runtime ID
分别保存；legacy 地址从当前权威 transport 读取。公开 DSH 消费者9例、enrollment单测
2例、gateway canonical48例通过。完整 daemon161通过、11项需外部服务的测试跳过；
新增真实 Collab CLI + gateway 组合黑盒覆盖注册、canonical消费、关联回复、恢复及
gateway重启，Register总数保持2。Gemini4 medium独立整体Review无finding。

本条记录的是源码候选验收。正式安装、用户管理服务加载及 NNAnything 实际会话验收
分别记录在 `/Users/fanzhang/.collab/runs/dsh-full-channel-20261023/note.md`，不以本条
记录代替运行证据。无全局daemon或tmux生命周期操作。

## 2026-10-23 agent 无感的绑定与重启恢复

上一轮只覆盖 context 恢复与相同 gateway UUID，不能替代后台生命周期。本轮补齐
daemon 启动/既有维护 tick 读取当前 typed binding、恢复 gateway 接收循环，以及相同
DSH session 在 gateway 重连后换成新 UUID 的自动换绑。Collab 是唯一换绑 owner；
gateway 只按 session/cwd 查询唯一当前宿主。原 worker、角色/master、任务和信箱保持，
旧代际不能覆盖新绑定。`context --recover-communication` 可显式恢复，不需要 UUID、
token 或 agent 消息挑战；不以 self-close/UnregisterSelf 代替恢复。

同宿主 Desktop bridge 的真实 enrollment 保存到私有控制资源；进程重启仍经当前
native host 核实后发布新入口，daemon 后台同步端点。公开 capability 不含 caller turn。
Collab 重启不连带重启 gateway、bridge、DSH、Desktop 或 tmux。

新增生命周期 DAG 与 Desktop service 图通过 validate/inspect，图清单 gate 通过。
旧实现的自动恢复、换 UUID、bridge 重启均有红测；真实 Collab + gateway 组合5例、
Rust DSH公开11例、Desktop公开7例、DSH单测38例、Node bridge11例通过。
gateway全套173通过，15项外部依赖测试跳过（真实组合另行启用）。TUI位置5例通过；
并发巡检 deadline 原有3个时序失败按原断言串行复跑通过，未放宽断言或时间条件。
Gemini4 medium 独立整体审查无 finding。

本条仅记录源码 milestone；远端、正式安装和真实会话加载结果分别写入
`/Users/fanzhang/.collab/runs/transparent-lifecycle-20261023/note.md`。全局 daemon/gateway
由用户管理；本轮没有执行其重启、真实身份注销或任何 tmux server 生命周期操作。

## 2026-10-24 Desktop 新会话注册与旧存储隔离

Desktop bridge 改为每个原生 host pipe 共用一个服务。MCP wrapper 退出不关闭该服务。
新会话的公开 `collab context` 自动核实原生 thread/cwd 并建立独立会话绑定；已有服务
可直接接纳会话，不要求每个会话提供 Node 环境或先调用 MCP。原生拒绝、未知发送结果
和精确 JSON-RPC ID 保持，不自动重放发送。

按用户明确要求“版本隔离，旧数据不载入新运行态”，删除旧项目本地 journal 的自动
导入链。当前中央存储继续保留身份和消息；旧文件不读取、不迁移、不删除。当前中央
journal 自身无效时仍显式失败，不放宽 reducer。

正式 installer 已安装 collab 0.2.0358。用户重启 daemon 后，原失败 humanagent 会话
通过实际公开 CLI 注册为 Alice，原生 session/thread 与中央存储均正确。安装版14项
Desktop消费者测试、合流后3项消费者测试通过；context73、生命周期13、AppServer75、
unit1205、MCP32项通过。原生消息测试使用模拟宿主，不声明真实聊天收发已验收。
候选已组合同期 main 的 CEO 功能，其8项公开用例通过。

原始红测、安装、真实注册、独立审查及远端/资源收口回执由本轮唯一笔记保存：
`/Users/fanzhang/.collab/runs/desktop-runtime-bridge-20261024/note.md`。

## 2026-10-24 原生投递稳定性修复

Collab 0.2.0361 已正式全局安装，用户已重启 daemon。Desktop 共享 enrollment 在
宿主入口变化后由原生 thread/cwd 核实恢复；daemon 可向当前发布者恢复旧 scope。
只有 socket connect 明确零字节未提交的通知自动补派，写出后未知、已接受或已消费
不重放。换绑先保存凭据再公布路由；显式 context 可恢复原 DSH 已退役会话，后台
仍不复活确定缺席的绑定。

gateway 的空 runtime 窗口不再误判 agent 缺席；单条永久失败不再卡住整个 peer。
David、Bob、Carol 的三条原验收消息未重发，均进入原生会话，产生关联回复并由
Alice 消费。Carol 原有用户问答需先解除；不把该等待称为投递失败。

安装版 Desktop 20 项、gateway/Collab 生命周期 6 项、Desktop 公开入口 12 项、
DSH 公开入口 15 项及通知批次 18 项通过。两仓库整体独立审查未发现阻断问题。
DSH Electron 安装器仍有 pnpm store 版本冲突，新原生插件替换未完成；当前真实
验收使用新版 daemon 对现有插件的兼容修复，不声明完整插件 rollout 成功。
任务证据及后续安装边界：
`/Users/fanzhang/.collab/runs/zcam-delivery-stability-20261024/note.md`。

## 2026-10-26 Collab 通信目录与匿名脚本通知

新增只读 `collab directory`，从 daemon 的既有绑定投影 peer、session 与宿主路由信息，
不要求调用者注册，不探测或写 presence。`sendmessage --unknown-sender` 跳过发件人
身份获取，由 daemon 固定来源为 `unknown`；原认证发送沿原链。可用
`--target-session` 固定接收会话，约束随消息持久保存并覆盖异步批次与收件，
同 peer 续接新 session 后不投递或消费旧固定消息。普通消息仍按原语义续接。

分发 Skill 入口和操作手册已补目录、匿名脚本、自通知及项目目录示例。
新增发送 SESE 图与 manifest 绑定。7项定向单测、33项发送回归通过；
TUI公开CLI6项、Desktop bridge公开投递与recv、DSH gateway公开投递与Poll均通过。
固定session组合用例包含真实context续接和daemon重放，不依赖修改产品journal。
随后补足真实retention压缩与快照重放：历史过期消息触发实际压缩，固定约束随
未过期消息保存；会话续接后旧消息仍不可投递或消费，过期消息回收时释放对应约束。
全部既有测试目标编译与格式检查通过；测试使用隔离协议fixture，不代表live agent推理。
正式安装、共享daemon加载与远端交付按各自回执单独记录，不由这些结果推定。

## 2026-10-28 master-workspace-idle-30m-20261027 交付

- 核心 `15b83266`：可信连续 idle 严格超过 30 分钟才首次推送；同段重复至少 30 分钟；
  busy/waiting_user/offline/unknown 不产生输入或补发；board-idle 与 standing
  project-patrol 共用同一 due 规则。
- 扩展 `020318e4`：standing project-patrol 目标节奏 1500000ms（20-30 分钟窗口，
  默认 25 分钟），900000ms 仅兼容旧订阅；四项巡检与 canonical project root
  workspace 同步到官方 skill/operations/reference 和 installer projection。
- 本轮补正：复用旧 900000ms 订阅时，`goal_ensure_project_patrol` 与
  `goal_project_patrol_projection` 投影实际 `every_ms`、`target_every_ms` 和
  `cadence_runtime_gap`，不再把 15 分钟运行节奏报告成 25 分钟。
- 受影响测试：workspace_idle 3、timers 64、board_patrol_policy_contract 22、
  master_status_cli 3、ceo_public_contract 10、appserver_two_tui project_patrol
  15 通过/1 忽略、install_skills 8、cadence gap 1；cargo fmt 与 git diff --check 通过。
- 独立 Review（gpt-6.1-sol）：无 P0/P1。遗留 P2：keepalive 巡检未使用
  name_monitor 最新可信 idle episode（busy→idle 跨 poll 可能复用旧 episode）；
  timers 的持久化 patrol_idle_since_ms 重启后未走 first_observation_since_start；
  name_monitor 端点变化同 session 时 idle 起点未失效；时钟回退按旧 observed_ms
  判断，未跟踪最新样本。上述 P2 不阻断当前源码候选，后续单独修复。
- live 安装、共享 daemon 加载与真实会话激活未验证（UNVERIFIED）；未执行
  daemon 安装/重启或 tmux 生命周期操作。

## 2026-11-07 ticket-system C/D-H 本轮巡检事实

- 身份：`collab context` 在可读 cwd（`collab/src`）恢复成功，当前为 appsdk peer
  `Kate`；daemon PID 43086 live，未重启。
- Git/TCC 阻塞：`git` 在 appsdk 主树与全部 linked worktree 返回
  `Operation not permitted (os error 1)`；`.git/objects/*` 与
  `.git/worktrees/<name>` 不可读。已尝试 `--git-dir` 指定主 `.git` 与从
  `/Volumes` 工作树执行，均失败。按 master 指示不提交、不合并、不推送、不安装。
- 挂起处置：`appserver_two_tui_integration` PID 7599 运行 1h36m、CPU 0%。
  sample 显示 38 条 fixture 线程停在 `appserver_two_tui_integration.rs:1003`
  `UnixListener::accept()`，测试线停在 `command_public_with_session` 的
  `.output()`；子进程 `collab task integrated ...` 阻塞在 daemon socket
  `read_line`，测试 daemon 空闲不回包。已按显式 PID 终止 89193、87343、7599；
  生产 daemon 43086 未动。测试未自然结束，无退出码。
- GREEN 子集：`cargo test --test appserver_two_tui_integration
  board_cli::peer_publication_can_be_claimed_by_self_or_master --
  --test-threads=1` exit=0，1 passed，2.77s。仅证明 claim 入口之一，不等于完整 C。
- 回执：已向 Jenny 发送 m1794076681219-6230、m1794076734918-6237、
  m1794076734863-6236、m1794077141089-6260。
- 下一步：修 fixture accept 收口与 CLI 读边界，重跑 held-git 与完整 C 子集，
  再推进 D-H 最小增量；仅保持本任务。

## 2026-11-09 daemon git 子进程 TCC getcwd 挂起修复

### 长期目标

`collab task integrated` / owner close 等集成回执在生产 daemon 上必须快速、正确
返回，不允许 daemon 派生的 git 子进程在外置卷仓库上无限阻塞。

### 根因证据（修复前）

- 生产 daemon 0.2.0445（launchd，PID 49918）派生 7+ 个 git 子进程长时间挂起：
  `git status`（cwd `/Volumes/extension/code/NNAnything`）与
  `git rev-parse --verify refs/heads/main^{commit}`（cwd
  `/Volumes/extension/code/zterm`），PPID 均为 49918。
- Jenny 同入口实测：`timeout 150 collab task integrated
  collab-ticket-stale-binding-gen-drift-20261109 --commit 8869ccac --evidence ...`
  exit=124 超时、无输出。这就是本修复的失败复现。
- 只读同入口对照：`cd / && git --git-dir=<root>/.git --work-tree=<root>
  rev-parse --verify refs/heads/main^{commit}` 对 Documents appsdk、外置卷
  zterm/NNAnything、linked worktree 均快速成功；阻塞只发生在子进程初始
  cwd 处于受保护外置卷项目时，与 git 语义无关。

### 唯一 owner 与最小修复

- 受影响路径：`Server.root` 的权威 main 解析与 owner close 的资源清理 git 调用。
- 唯一 owner：`run_safe_git` / `safe_git_command`（`collab/src/server/mod_parts/part_13.rs`）。
- 修复：git 子进程 `current_dir("/")`，并显式传
  `--git-dir=<root>/.git`（支持 linked worktree 的 `gitdir:` file 指针）
  与 `--work-tree=<root>`；不改 TCC、不绕权限、不触碰 daemon 生命周期。
- 调用点收敛：`resolve_authoritative_main_head`、`commit_is_integrated_in_main`、
  `close_task_resources`、`cleanup_receipt_is_reusable` 全部改走同一 owner。

### 红测（修复前失败 / 修复后通过）

- 新测试 `git_dir_for_root_resolves_plain_and_worktree_markers` 覆盖 `.git/`
  目录、`gitdir:` file 指针、无仓库三种形态。
- 新测试 `safe_git_runs_outside_the_project_mount_with_explicit_git_dir` 用
  fake `git`（只拦截 `--git-dir` 调用并记录 cwd/args，其余委托真实 git）断言：
  `resolve_authoritative_main_head` 成功、`commit_is_integrated_in_main`
  可达/不可达两分支正确、每次调用 cwd 均为 `/` 且携带显式 repo 参数。
- 红测证据：临时还原旧实现（`current_dir(root)`、无显式 repo 参数）时该测试
  FAILED（`TASK_INTEGRATION_MAIN_UNRESOLVED`）；恢复修复实现后 PASS。

### 回归与候选

- `cargo check --tests`、`cargo fmt --check` 通过（150 个既有 warning，非本次引入）。
- Focused tests：`integrated` 8/8、`pending_merge` 8/8、`cleanup` 18/18、
  `git_dir_for_root` + `safe_git` 3/3 通过。
- 候选构建：`./collab/scripts/build-collab.sh` -> `collab_build_version=0.2.0446`，
  二进制
  `/Volumes/Intel/playground/appsdk/collab-daemon-git-tcc-integration-20261109/collab/target/release/collab`。

### 隔离 daemon 黑盒（同入口 EXIT=0）

- 隔离环境：临时外置卷仓库
  `/Volumes/extension/tmp/collab-tcc-blackbox-1794262421/repo`，隔离
  `COLLAB_STATE_DIR`（`state` / `state2`），不碰生产 `~/.collab` 与 PID 49918。
- 候选 0.2.0446 daemon 上同入口：
  `timeout 120 collab task integrated tccfix --commit 004f3cd8... --evidence ...`
  -> exit=0，elapsed=0s，状态 `merged`。
- daemon 进程级取证：第二个 daemon 用 fake `git` 记录调用，`task integrated`
  exit=0，calls.log 三条调用全部为
  `/ --git-dir=<repo>/.git --work-tree=<repo> <args>`，证明生产形态的 daemon
  进程从 `/` 派生 git 并显式传 repo。
- 对照：黑盒期间 `ps` 中挂在 git `rev-parse/status` 上的进程全部 PPID=49918
  （生产旧 daemon）；候选 daemon 未留下任何挂起 git 子进程。

### 剩余缺口 / 交付边界

- 生产 daemon 0.2.0445 尚未安装/重启为 0.2.0446；按全局规则需用户逐次批准，
  本任务不执行安装，不杀 PID 49918，不动 tmux。
- 生产上已卡的 7+ 个 git 子进程与 zterm pending merge 记录，需用户批准安装/
  重启生产 daemon 后由 master 同入口重放回执；修复源码本身不依赖杀掉这些进程。
- 下一步：请 reviewer 审查候选与黑盒证据；通过后按交付合同提交/集成，再请求
  用户批准生产 daemon 安装。

## 2026-11-09 rework：集成解析改用进程内 gix（消除集成路径 git 子进程）

### 现场真源证据（live launchd，只读）

- 生产 daemon 0.2.0448（launchd PID 63957，`/Users/fanzhang/.local/bin/collab
  serve --service`）实测仍有挂起 git 子进程：PID 36286，PPID=63957，etime>2m。
  命令：
  `/Applications/Xcode.app/Contents/Developer/usr/bin/git
  --git-dir=/Users/fanzhang/Documents/github/appsdk/.git
  --work-tree=/Users/fanzhang/Documents/github/appsdk
  rev-parse --verify refs/heads/main^{commit}`。
- `lsof`：该子进程 cwd=`/`。`sample 36286 3`（2412 帧全在栈顶）显示阻塞在
  `cmd_rev_parse → setup_git_directory_gently → setup_explicit_git_dir →
  is_git_directory → git_open_with_retry → open → __open`。
- 证据支持的结论：`current_dir("/")` + 显式 `--git-dir/--work-tree` 不能消除
  挂起；git 子进程仍要对受 TCC 保护的 Documents `.git` 路径执行 `open()`，而
  子二进制（Xcode git）不具备 daemon 自身的 TCC/FDA 授权，`open()` 不返回。
  与 Jack 更正观察一致：不得再据此前“state 锁等 Git”的结论改锁定。
- 同一时刻多个 `collab recv` 客户端阻塞等 daemon 回包，与该挂起子进程同源。

### 唯一 owner 与最小修复

- 唯一 owner 仍为 `collab/src/server/mod_parts/part_13.rs`。
- 变更：`resolve_authoritative_main_head` 与 `commit_is_integrated_in_main` 改用
  进程内 `gix`（`gix::open` + `rev_parse_single` + `find_commit` +
  `ancestors().all()` 可达性判定），不再派生 git。
- 依赖：`gix = { version = "0.81", default-features = false,
  features = ["revision","sha1"] }`。
- cwd=/ + 显式 repo 的 `run_safe_git` 仍保留给 close/cleanup 路径
  （`close_task_resources`、`cleanup_receipt_is_reusable`），不在本次
  `task integrated` 复现范围内，未改。
- 优点：读操作在 daemon 自身进程内完成，使用 daemon 已获得的 TCC/FDA 上下文；
  集成路径不再依赖无授权的 git 子进程。

### 红测与回归

- 新测试 `integration_git_queries_do_not_spawn_git`：构造真实仓库后 poison `git`
  （任何调用记录并 exit 97），断言 `resolve_authoritative_main_head` 返回真实
  main head、`commit_is_integrated_in_main` 对 main 可达 commit=true、对 orphan
  commit=false，且 fake git 调用日志为空。通过。
- 集成路径回归（全部 pass）：`task_integrated_accepts_the_main_tip`、
  `task_integrated_accepts_a_real_merge_commit_and_the_merged_candidate`、
  `task_integrated_rejects_a_commit_not_reachable_from_main_with_an_actionable_error`、
  `task_integrated_is_correct_when_root_is_not_checked_out_on_main`、
  `delivery_review_and_exact_main_integration_are_durable`、
  `pending_merge_without_candidate_integrates_a_main_reachable_commit`、
  `task_lifecycle_public_masterless_code_integration_requires_main_reachable_commit`、
  `owner_close_uses_integrated_main_not_daemon_head_for_cleanup`。
- 全 bin 单测：1293 pass；8 个 `context_*` FAILED，但隔离单跑均 pass，属并行套件
  既有 flaky，与本变更（仅集成解析）无关。
- `git diff --check`、`cargo fmt --check` 通过。
- 候选：`./collab/scripts/build-collab.sh` -> `collab_build_version=0.2.0450`，
  二进制
  `/Volumes/Intel/playground/appsdk/collab-daemon-git-tcc-integration-20261109/collab/target/release/collab`。

### 交付边界 / 剩余缺口

- live activation UNVERIFIED：0.2.0450 尚未安装到 canonical 路径/重启 launchd；
  全局安装与 daemon 重启需用户逐次批准，本任务不执行。
- 真实验收缺口：需在真实 launchd daemon（canonical
  `/Users/fanzhang/.local/bin/collab`）上用真实任务跑 `collab task integrated ...`
  并取得原始 `EXIT=0` 回执；隔离 shell daemon 结果不作为 live 激活。
- 若不能取得上述 live 黑盒，按停止条件交回精确缺口，不冒充完成。

### PR139 Collab CI rework：held-git fixture 对齐进程内解析

- head `9fdbde53` 的 Collab job `129515148323` 中 4 个
  `task_integration_held_git_*` 用例在 `tests/board/cli.rs:435` 等待
  `/tmp/ct-*/integration-git-entered` 超时。根因是集成解析已改走进程内 `gix`
  后不再派生 git，而旧 fixture 仍依赖 PATH 中的 fake `git` 记录进入点。
- 最小修复：移除 fake git 与子进程探针；在 debug-only
  `held_integration_resolution_test_seam` 中记录
  `.agent-collab/held-integration-resolution-entered`，并由 fixture 创建/删除
  `.agent-collab/held-integration-resolution` 控制窗口。并发语义断言保持不变。
- 本地回归：4 个 held-git 用例并行与串行均通过；`cargo fmt --check`、
  `cargo check --tests`、`git diff --check` 通过。
- 本地完整 `appserver_two_tui_integration` 并发运行在 `ulimit -n=256` 下触发
  `EMFILE` 级联失败，不是被修复用例的断言失败；本轮不以该环境结果冒充 CI。

## 2026-11-11 cross-slot stale Execute recovery

- 目标：闭合 `collab-rex-transport-rebind-20261110` 的剩余生命周期缺口。
  task/assignment 已交接到新 slot 后，旧 slot 上无提交结果的 Running Execute
  phase 不得继续阻止当前 owner 通过公开 `board claim` 恢复和交付。
- 根因：`ticket_stale_active_claim_phase` 只收集当前 slot 的 Execute phase。
  durable owner/assignment handoff 后，旧 slot 的 Claimed/Running phase 被过滤，
  新 owner 因而得到 `BOARD_TASK_NOT_PENDING` 且没有公开恢复路径。
- 唯一 owner：`collab/src/server/work_assignment.rs` 的
  `ticket_stale_active_claim_phase`。收集最旧/最新 Execute phase 时不再限定当前
  slot；同 slot 仍只按旧 binding generation 判定 stale，跨 slot 只在旧 phase
  有 slot、非零 binding generation 且没有提交结果时判定 stale。
  `ticket_recovery_claim_phase` 保留原 slot 语义，不回退 queued recovery。
- 红绿用例：`collab/tests/board/work_roles.rs` 新增
  `cross_slot_stale_execute_phase_is_reclaimed_by_current_assignment`。交接前其他
  peer 仍被 `BOARD_TASK_NOT_PENDING` 拒绝；交接后新 owner 的公开 `board claim`
  通过，旧 phase 变为 `revoked`，新 phase 为 `claimed`，后续 start/deliver
  成功。
- 证据：聚焦用例 1/1 PASS；`cargo fmt --manifest-path collab/Cargo.toml --
  --check` PASS；隔离 harness 的 2/2 stale 回归 PASS。
- 事件：一次未隔离测试环境的 broad Collab test 曾把 fixture 通知投递到真实
  mailbox。测试已停止；本轮未消费、ACK、清理或改写 mailbox，也未再运行 broad
  Collab test。后续只用于本用例的精确 filter、`--test-threads=1` 和隔离 host
  identity 环境。
- 剩余：需要独立 review 后提交/合并/推送；当前 Collab 身份命令在 REX anchor
  冲突下不能安全执行 `task deliver`/`close`，该状态需由后续身份 owner 解决，
  不通过编辑 identity-map、控制状态或 daemon 绕过。

## 2026-11-14 Rex block-anchor delivery follow-up

- The explicit Rex rebind path stays separate from ordinary lookup. A
  user-approved name replacement may select the session holder, while ordinary
  context/query rejects a conflicting unique Rex block/session pair with
  `IDENTITY_ANCHOR_CONFLICT`.
- After this correction the public context contract suite passed `101/101`
  serially, the binding-slot suite passed `52/52`, and the `collab` binary unit
  tests passed `1494`, all with 0 failures.

### Delivery attempt and remaining gaps

- Resumed the same integration worktree. Public context regression passed again;
  the previous CI name-takeover failure passed its exact public test.
- Corrected the concurrent board tests to obtain online presence through the
  public snapshot operation, distinguish offline board projection from durable
  ownership, and compare task-status fields through the same public interface.
  All six current-master targeted tests passed.
- Release candidate build completed with version `0.2.0499`; no global install
  or live daemon restart was performed.
- Sanitized full regression command:
  `env -u REX_SERVER -u REX_SESSION -u REX_BLOCK -u REX_TRANSPORT cargo test --manifest-path collab/Cargo.toml --locked -- --test-threads=1`.
  Evidence: `/Volumes/Intel/playground/appsdk/.worker-runs/rex-recovery-observation-20261113/full-suite-final.log`.
  The appserver integration target ended with 265 passed, two failed and six
  ignored, stopping later targets. Failures: the previously recorded macOS
  explicit-recv timeout and dispatch-gap fixture `reject_as_missing` assertion.
  Exact dispatch-gap rerun passed (`/tmp/rex-dispatch-final.log`); its full-run
  failure remains an unresolved intermittent result, not a full-suite PASS.
- Follow-up independent review accepted the Rex conflict fix and explicit
  rebind separation, but retained the missing full regression evidence finding.
- Commit attempt was rejected by the actual hook: 21 registered worktrees
  exceed the maximum of 20. No bypass or destructive cleanup was used. Jenny
  consumed message `m1794627990629-174` with the original error, cleanup request,
  and request to confirm ownership of concurrent board changes.
- No new commit, push or merge succeeded this round. Keep the staged repair and
  concurrent board changes intact. Next: resolve worktree ownership/cleanup,
  complete regression and review evidence, commit/push PR 164, then merge only
  after applicable CI succeeds.

## 2026-12-11 Governance audit and remediation

- The governance check now reads the current requirements tables and verifies the order of the CLI layout checks. The layout receipt distinguishes missing test commands from configured commands. A successful layout check does not run consumer tests.
- Public CLI tests cover rejected requirement changes without ledger writes, Bug and Loop updates followed by notification failure, and recovery of execution batches after a same-name handoff. Isolated rule changes altered the observed entry results.
- The user chose name-based governance. Distinct directory entries remain independent even when hard-linked to the same symbolic link. The public layout regression checks both independent names and equivalent spellings.

## 2026-12-13 Model cycles and execution dependencies

- Apply DAG validation to one operation's execution dependencies. Review event feedback using correlated triggers, consumption and termination evidence.
- The installed DAGPipe CLI regression covers repeated operator instances, a dependency cycle and an acyclic branch with no path to the declared output. The requirements CLI regression covers revocation, restoration and replacement.

## 2026-12-14 DAGPipe 0.2 and native object flows

- The execution order of requirements apply and verify now comes from DAGPipe ARC bindings. The shared Rust engine executes the frozen plan. The request and ledger reader share the Project owns Requirement binding. Existing permission, transition and lock/recheck gates remain active.
- Notification validation checks its mandatory operator chain before processing a mailbox. A valid SESE graph omitting source validation used to accept an empty mailbox and now fails compilation.
- Evidence in dagpipe/tests/ontology.rs, rust/tests/cli_smoke/main.rs and scripts/tests/test-governance-tables.py covers rewiring, refused writes, replay and bypass checks. The source CLI lacks verify-sdk-source-registry. These tests cover the migrated paths only.
