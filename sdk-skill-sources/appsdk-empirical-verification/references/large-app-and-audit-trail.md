# Large-App Verification Patterns & Append-Only Decision Trail

> Part A adapted from `poteto/verification-skill-example` (MIT License).
> Part B adapted from `cursor/plugins` (MIT License) `pstack/skills/show-me-your-work`.

## Part A — Large-App Verification Patterns (~20–30+ features)

When a project grows beyond a handful of flows (e.g., multi-pane desktop apps, large web consoles, or multi-surface platforms), add these four conventions to `.agents/skills/verify-<app>/`:

### 1. Worktree / Checkout Isolation Gate

Distinguish isolated checkouts (`test -f .git`, where `.git` is a gitdir pointer file) from the primary workspace (`test -d .git`):

- **Primary workspace**: Uses the documented default port / profile only when explicitly intended.
- **Isolated worktree**: Require a `--checkout` flag (or explicit isolated endpoint) so the harness automatically derives a unique port and disposable user-data/profile directory for this tree.
- **Fail closed**: From an isolated worktree, refuse any connect/launch command that omits `--checkout` (or an explicit override) rather than fighting the user's running session or corrupting auth/state.

### 2. Grouped Feature Index as Sweep Order

Organize `features/README.md` into logical user areas (e.g., Account/Chrome, Navigation/Lists, Primary Actions, Layout/Splits, Source/Data Control, Panes, Hosted/Remote, Settings, System UX, Multi-surface Journeys):

- Use the index top-to-bottom as the canonical regression sweep order.
- Match targeted changes to only the affected feature files instead of reading the entire corpus (token-scoped, behavior-level, split any file whose sections need different preconditions).
- Keep entries behavior-level so an agent can drive them without reading source code.

### 3. Multi-Surface Journeys (`features/multi-surface-journeys.md`)

Maintain one dedicated file for cross-feature journeys that single-feature checks miss:

- **Concurrent multi-session isolation**: Drive a long-running action in session A while switching to and driving session B; confirm neither corrupts the other's state, scroll, or output.
- **Optimistic create + queued follow-ups**: Submit a follow-up before an async create returns; assert the follow-up is delivered exactly once (neither dropped nor duplicated).
- **Focus-context shortcut sweep**: Exercise global keybindings across each supported focus context and verify active selection/draft survives.
- **Honest manual-gap disclosure**: Never count synthetic helper actions (e.g., file-upload API or split command) as coverage for native OS drag-and-drop. Explicitly record which surface, source, and target remain manual.

### 4. Strict Proof Bar (Anti-Fake-Proof)

- Reject "look, it opens" screenshots or empty smoke captures.
- Drive through real user-facing UI, keybindings, menus, CLI flags, and normal backend plumbing. Use `eval` or direct DB/file reads only as **read-only inspection after** the user path ran — never to invoke internal handlers as primary proof.
- Show the trigger and the settled end state together, plus side-effect confirmation (DOM attributes, clipboard, network/RPC log, persisted file bytes, or reload / switch-away round-trip).

---

## Part B — Append-Only TSV Decision Trail & Cross-Model Audit

For long-running, unattended, or multi-wave tasks (migrations, cross-language ports, major refactors), keep one canonical append-only TSV log so a human reviewer can reconstruct decisions without reading the entire transcript.

### Format & helper

Columns: `ts`, `phase`, `decision`, `why`, `evidence`, `result`.

- Single-line cells in plain words (no prose paragraphs, no jargon tags).
- `evidence` is always a pointer (`commit SHA`, PR number, `file:line`, screenshot/artifact path).
- Append-only: a wrong call gets a new superseding row; never edit or delete history.
- Use the bundled helper [`scripts/log-decision.sh`](../scripts/log-decision.sh) (sanitizes stray tabs/newlines and prefixes cells starting with `=`, `+`, `-`, or `@` with `'` to prevent spreadsheet formula injection):

```bash
bash ~/.agents/skills/appsdk-empirical-verification/scripts/log-decision.sh \
  .audit/migration.tsv \
  "wave-1" \
  "registered 12 chips in @table:chips" \
  "single source of truth for netlist gate" \
  "commit 3a9f1c2, chip-netlist.json" \
  "strict registry check pass"
```

### Where it lives

- Local working artifact by default (`decisions.tsv` or `.audit/<task-slug>.tsv`, untracked/gitignored).
- Commit it only when reviewers need the audit trail in the PR to trust a large migration or multi-phase run.

### Two-stage end-of-run gate

1. **Transcript self-audit**: Walk the TSV against the real run transcript:
   - Every row maps to a real action (remove invented or aspirational entries).
   - Every evidence pointer resolves and proves what the row claims.
   - Add missing forks, pivots, reverts, or blocked gates; remove padding.
   - Fix the log, never the story.
2. **Cross-model blind review**: Spawn one read-only reviewer from a **different model family** to scan the trail and transcript for weak/missing evidence, skipped verification, risky shortcuts, or unnoticed gaps. End the hand-off reply with an `Attention` section starting with `reviewed by <model>` followed by specific row/moment flags (`No flags` is valid; omitting the model name is not).
