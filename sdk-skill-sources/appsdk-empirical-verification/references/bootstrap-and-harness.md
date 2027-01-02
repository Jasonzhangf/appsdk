# Bootstrap & Harness Recipes

> Adapted from `cursor/plugins` (MIT License) `pstack/skills/create-verification-skill`.

Use this guide when onboarding AppSDK or when a repository lacks `.agents/skills/verify-<app>/`. Write the generated skill for the next agent reading it cold mid-task, not for a human already familiar with the repo.

## 1. Interview the repo, not the user

Answer these five dimensions from source, scripts, and docs before asking the user anything:

1. **Surface**: What does a real user touch? (Web UI, CLI/TUI, desktop app, HTTP/API service, mobile app, or library.) Pick the primary surface and note secondary surfaces.
2. **Run**: How does the app start locally from documented repo commands (`package.json`, `Makefile`, `Cargo.toml`, `README.md`)? Record ports, env vars, migrations, seed data, and auth prerequisites.
3. **Drive**: Prefer existing project harnesses first (Playwright/Cypress, expect scripts, PTY helpers, curl-able endpoints, debug ports). Only then pick a generic surface recipe below.
4. **Observe**: What observable evidence proves behavior? (Screenshots, ARIA snapshots, terminal transcripts, stdout/stderr, exit codes, HTTP response bodies, persisted files/DB state.)
5. **Isolate**: Can two instances run side by side using separate ports, disposable data dirs, and browser/user profiles? If not, explicitly declare that in `SKILL.md` and refuse to double-drive a shared user session.

If the checkout does not build or start cleanly, fix or report the exact blocker before generating the verification skill. If an unrelated missing asset blocks startup (e.g., an unused static dir or sample config), the harness may create it marked clearly as verification scaffolding and remove it in `Cleanup`.

## 2. Surface-specific harness recipes

| Surface | Isolation | Launch & Ready Signal | Drive Handle | Evidence |
|---|---|---|---|---|
| **Web / Electron** | Dedicated port + disposable data dir + dedicated browser profile | Dev/preview server started; wait for HTTP readiness AND app-usable state (migrations/seed complete) | Existing Playwright/Cypress first; else `nn-browser` / `ego-browser` / CDP using ARIA roles and stable labels (never raw coordinates) | Action trace + ARIA snapshot + screenshot with app identity + backend/file side-effect readback |
| **CLI / TUI** | Fresh `mktemp -d` workspace + isolated `HOME`/config/state env vars | Build binary once; start each drive in its own isolated sandbox or PTY/tmux session | Literal CLI command flags or stable prompt strings | Exact command, exit code, stdout, stderr, and readback of created/modified files |
| **HTTP / API Service** | Dedicated loopback port + disposable DB/storage dir | Start server recording exact PID; verify health endpoint AND real schema/seed usability | `curl` or typed HTTP client against documented routes | Request method/path/body, HTTP status, response body, and readback via a second GET/query |
| **Desktop** | Dedicated app profile/sandbox dir if supported | Launch app or build bundle; confirm window identity | Existing automation harness or `computer-use` with accessible element labels | Before/after screenshots + accessible tree + persisted state readback |
| **Library** | Isolated temp consumer project / harness binary | Compile consumer against candidate package | Public exported API only (never private modules) | Consumer invocation output, exit code, and observable side effects |

## 3. Required 6-section layout for `.agents/skills/verify-<app>/SKILL.md`

Every generated skill must include YAML frontmatter (`name: verify-<app>` and a `description` naming the app, surface, and trigger) and these six grounded sections (zero leftover placeholders):

- **Launch**: Exact command to build/start from an empty data directory (including migrations/seeds), the exact ready condition meaning *usable* (not just PID alive), and teardown trigger. For short-lived CLIs/TUIs, build once then isolate each drive in its own sandbox/PTY.
- **Doctor**: One read-only check answering "is this instance worth driving?" (process/binary exists, expected version/build, port owned by us, auth valid, writable sandbox). Run before first drive, on each fresh session, and after any failed drive.
- **Drive**: Real harness invocations and stable selectors/commands from this repo (ARIA labels, data attributes, prompt strings, route paths, CLI flags).
- **Evidence**: Exact proof directory outside scratch state, plus proof standards: real user path, action + resulting state + side effects (files written, rows inserted, messages sent), zero mocks on internal core/policy/chip/FSM modules (`operators/`, `chips/`, `fsm/`, `policy`, `table_engine`, `pipeline_runtime`), test doubles allowed only at real external I/O boundaries, and observed verification of what any dry-run/test mode actually skips.
- **Cleanup**: Exact teardown removing processes (by recorded PID only — never `pkill`/`killall`), ports, scratch dirs, and verification scaffolding. **Cleanup MUST NOT remove the evidence directory.**
- **Helpers**: Every shipped script under `scripts/` is executable (`chmod 0755`) and its exact CLI invocation is documented in `SKILL.md`.

### Ready-to-fill skeleton

```markdown
---
name: verify-<app>
description: "Empirical verification skill for <app> (<surface>): isolated launch, health doctor, user-path driving, proof capture, and safe cleanup."
---

# Verify <app>

## Launch
<exact build/start command, isolated env vars/ports/data dir, usable-ready signal>

## Doctor
<single read-only health check command and expected output>

## Drive
<exact harness commands for mapped features under features/>

## Evidence
- Evidence root (survives cleanup): `<path outside run/scratch dir>`
- Capture: action + resulting state + observable side effects.

## Cleanup
<exact command stopping recorded PIDs and deleting scratch run dir while preserving evidence root>

## Helpers
<executable script path(s) and exact flags>
```

## 4. Mandatory end-to-end self-proof before hand-off

Before declaring `.agents/skills/verify-<app>/` ready:

1. Run **Launch** from a clean/empty state (or isolated build + sandbox for CLI).
2. Run **Doctor** and confirm healthy status.
3. Drive **at least one** mapped feature end-to-end from `features/`.
4. Confirm proof artifacts (action + result + side effect) were written to the named evidence directory.
5. Run **Cleanup** and confirm:
   - Processes/ports/scratch run dir started by this run are gone.
   - Evidence artifacts **still exist** at the named location (a cleanup that deletes evidence fails this gate).
6. Run the same cleanup after every failed iteration during setup so broken attempts never leak processes or ports.
7. If proved in a stand-in environment (e.g., container instead of fresh VM, local mock stack instead of remote target), explicitly list every setup step the stand-in performed that the real target will not. Those steps remain unverified until exercised on the real target.
