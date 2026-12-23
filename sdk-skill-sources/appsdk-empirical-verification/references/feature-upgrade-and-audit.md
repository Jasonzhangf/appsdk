# Feature Upgrade Evidence Update & Periodic Audit

> Part B adapted from `cursor/plugins` (MIT License) `pstack/skills/maintain-verification-skill`.

## Part A — Feature Upgrade & Evidence Update SOP

Trigger: every PR or commit that adds, changes, or removes a user-facing feature, CLI command, API route, UI flow, or startup prerequisite.

### Workflow

1. **Update the feature map first (or in the same PR)**
   - Modified feature: update `.agents/skills/verify-<app>/features/<feature>.md` so its `Sub-features`, `How to get to it (user POV)`, `Driving it with <harness>`, and `Gotchas` match the new behavior.
   - New feature: add a new `features/<feature>.md` following the 4-H2 contract in [feature-map-example/README.md](feature-map-example/README.md) and register it in `features/README.md`.
   - Changed startup, flags, selectors, or auth: update `.agents/skills/verify-<app>/SKILL.md` and `scripts/verify-<app>.sh` accordingly.
   - Keep `.appsdk/project.json`'s `blackbox_test_command` aligned with the real public test command.

2. **Execute the isolated verification loop**
   - `Launch` an isolated instance (or fresh sandbox/PTY for CLI).
   - Run `Doctor` before driving.
   - `Drive` every affected feature (and any smoke dependency) through its real public entrypoints. Never weaken a journey to make it pass.
   - Capture fresh `Evidence` (action + resulting state + observable side effects such as written files, DB rows, or exit codes) in the evidence directory outside scratch state.

3. **Clean up and prove both zero-leak and evidence survival**
   - Run `Cleanup` to stop exact recorded PIDs and delete the disposable run/scratch directory (also run cleanup after any failed iteration).
   - Explicitly assert:
     1. Run/scratch directory and run-owned processes/ports are gone.
     2. Captured evidence files still exist at their named path.

4. **Record the delivery receipt**
   Include in the PR description / delivery note:
   - Updated feature file(s) under `.agents/skills/verify-<app>/features/`.
   - Exact `Launch` / `Doctor` / `Drive` / `Cleanup` commands executed.
   - Summary of observed action, resulting state, side-effect readback, and proof artifact path.
   - Any `verified-unreachable` path with exact attempted route and missing prerequisite.
   - Post-cleanup confirmation (no leaked processes/ports/scratch dirs; evidence preserved).

---

## Part B — Periodic Maintain / Audit Pass

Use this loop periodically (or when suspecting drift) to keep `.agents/skills/verify-<app>/` honest against the codebase.

### Outcomes

Report exactly one:

- **clean** — every feature received source and live coverage; no corrections needed. No branch, no PR.
- **changed** — one PR ships proven doc, harness, or feature-map corrections.
- **blocked** — coverage could not finish or a proven fix could not ship safely. State the exact blocker.

### Edit scope

Only edit `.agents/skills/verify-<app>/` (`SKILL.md`, `features/`, and its own `scripts/`). **Never edit product code during a maintain pass.** If the app no longer matches the map, classify it as either doc drift (fix the map) or a product regression (report it, do not paper over it in docs).

### 6-step pass

0. **Locate target.** Find `.agents/skills/verify-*/` containing Launch/Drive sections and `features/`. Multiple candidates → ask which one; none → stop and run Bootstrap via `appsdk-empirical-verification`.
1. **Index hygiene.** Read `features/README.md` and compare against sibling `features/*.md` files. Fix missing, extra, duplicate, or dead entries.
2. **Source wave.** Inspect each feature file from source (using parallel read-only subagents when available). Each reader returns: feature summary, source entry points, likely drift (with citations) or none, and one concise live recipe. Readers never drive the app or edit files.
3. **Reconcile.** Merge overlapping recipes into as few app states as practical, spot-check cited drift, and sweep recent repo changes for unmapped user-facing surfaces (require a concrete source path before calling one missing).
4. **Live pass.** Required even when source looks clean. One coordinator owns all driving, following the skill's own Launch model, while holding three invariants:
   - **(1) Doctor gate**: Doctor before first drive, on each fresh session, and after any failed drive; reset/relaunch when state is wedged on a healthy PID.
   - **(2) Evidence survives every cleanup**: Verify proof artifacts still exist at the named location after cleanup.
   - **(3) Zero leaked residue**: Clean failed-iteration residue whether the session is stuck, exited, or shared (on shared instances, clean residue without killing the instance).
   - A doctor failure caused by skill drift is fixed under edit scope and retried once before marking `blocked`.
   - Unreachable routes are marked `verified-unreachable` only with the concrete prerequisite and attempted route; missing prerequisites in the map count as drift.
   - Re-drive any harness fix live before shipping, then run final teardown after the last drive.
5. **Triage.**
   - Wrong/missing user-POV description → **doc drift** (fix in verification skill).
   - Working app behavior the harness cannot drive → **harness gap** (fix script + document invocation + re-drive live).
   - Broken app behavior → **product gap** (record for user, keep out of this PR).
6. **Ship or stop.** If `changed`, re-read every edited file and open one PR of proven corrections. If `clean` or `blocked`, open no PR and report coverage and outcome honestly. Keep temporary run notes outside committed repo files.
