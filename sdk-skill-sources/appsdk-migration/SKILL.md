---
name: appsdk-migration
description: "将 AppSDK 消费者迁到极简骨架、统一源码表格式、实证验证环境（appsdk-empirical-verification）、芯片注册制（@table:chips）、L0→L1→L2 自底向上共享重构及绕表审计门禁。"
---

# AppSDK Migration to `0.1.0017`

Legacy AppSDK consumers use the minimal `skeleton / operators / config`
baseline introduced in `0.1.0016`. For governance changes, use the source
table formats and audit gate in Section 4.

## 1. Read-only state inspection

```bash
cd /abs/path/project
appsdk version
git branch --show-current
git status --short --branch
test -f .appsdk/project.json && cat .appsdk/project.json || echo "NO_PROJECT_JSON"
find .appsdk -maxdepth 2 2>/dev/null || true
appsdk verify . || true
```

## 2. State-to-action matrix

| Observed state | Action | Post-check |
| --- | --- | --- |
| `.appsdk/project.json` has valid `project_id`, `skeleton`, `operators`, `config`, and `blackbox_test_command` | Keep the existing configuration and follow Section 4 for the governance paths in scope. | `appsdk verify .` and the applicable audit and public tests pass |
| `.appsdk/project.json` is absent or uses legacy `0.1.5`–`0.1.0015` schema (`sdk.version`, `active/`, `protected/`, `contracts/`, `sdk.lock`, `sdk.bin`, `maps/`, `guidance/`) | Follow Section 3 below on a clean non-`main` branch or worktree. | `appsdk verify .` exits 0 |
| `.appsdk/project.json` is malformed JSON | Stop. Inspect the parse error or restore from Git history before mutating. | Exact parse error reported |

## 3. Legacy Consumer Governance Cleanup SOP

Use this 4-step procedure to slim any existing AppSDK consumer repository down
to the minimal `0.1.0016` layout without losing business requirements:

1. **Preserve business ledgers and remove legacy `.appsdk/` artifacts**
   - Keep `.appsdk/requirements.json` (and `.appsdk/goal.json` if still active).
   - Remove all obsolete ceremony directories and lock/binary files at the repo
     root and any nested subtree (e.g. `v3/.appsdk/`):
     ```bash
     git rm -rf --ignore-unmatch \
       .appsdk/contracts .appsdk/docs .appsdk/guidance .appsdk/maps \
       .appsdk/migrations .appsdk/records .appsdk/rules \
       .appsdk/sdk-resources.json .appsdk/sdk.bin .appsdk/sdk.lock \
       .appsdk/skills .appsdk/templates .appsdk/tmp
     rm -rf .appsdk/sdk.bin .appsdk/tmp
     ```
   - Rewrite `.appsdk/project.json` to the minimal 5-field schema pointing at
     existing directories and a real public blackbox test command:
     ```json
     {
       "project_id": "<project-id>",
       "skeleton": "<existing-skeleton-dir>",
       "operators": "<existing-operators-dir>",
       "config": "<existing-config-dir>",
       "blackbox_test_command": "<public blackbox test command>"
     }
     ```
2. **Remove legacy Collab, map, and source-string gate scripts**
   - Delete obsolete `verify-agent-collab-protocol*`, `agent-collab-protocol-red-fixtures*`,
     and any whitebox scripts that lock internal file layouts, deleted `.appsdk/maps/`,
     or SHA/lockfile digests.
   - Remove their entries from `package.json` / CI config while keeping public
     blackbox test suites intact.
3. **Update `AGENTS.md` and Git hooks**
   - Remove retired commands such as `appsdk verify-git-main-protection`,
     `appsdk pin-lock`, `appsdk resources refresh`, `appsdk guide`, and
     references to pinned `.appsdk/skills/`.
   - Point governance verification to `appsdk verify .` and the installed
     `~/.agents/skills/appsdk-project-governance/SKILL.md`.
4. **Verify, bootstrap empirical verification, and clean stray lock files**
   - Remove any stale parent-directory `.appsdk-reset-transaction-*.lock` files.
   - Bootstrap `.agents/skills/verify-<app>/` using `appsdk-empirical-verification` if absent, and prove one end-to-end Launch → Doctor → Drive → Evidence → Cleanup run (verifying proof artifacts survive cleanup).
   - Run `appsdk verify .` and the repository's CI / blackbox test suite before
     merging and cleaning up the worktree.

## 4. Migrate a governance path to source tables

1. Trace one existing CLI or API entry through its decisions, operator call and observable result. Record the legitimate and rejected cases through that entry.
2. Keep the project-specific `AGENTS.md` and its requirements ledger. Add the table-driven rules for the changed path. Use the source annotations and columns in the `appsdk-project-governance` Skill. Keep legacy `.tables/modules/` maps for the paths they still describe.
3. Move applicable object relationships, transitions, permissions and tool bindings to the source tables. Keep operation IDs consistent. Make the existing entry dispatch through those tables, then remove the replaced branching for that path.
4. Follow the governance Skill to extract live declarations and trace their consumers. Run its applicable bypass audit in the existing CI or pre-merge review. Check both an allowed path and a bypass fixture. Treat unresolved coverage of the changed path as a failed review check.
5. Run `appsdk verify .` and the project's public blackbox command. Update `.agents/skills/verify-<app>/features/` (or bootstrap it via `appsdk-empirical-verification`), run Launch → Doctor → Drive → Evidence → Cleanup, and confirm proof survives cleanup. Confirm that changing a rule row changes the observed result. Remove obsolete maps for the migrated path after validation.

Sequencing, idempotency, and audit trail for migrations:

- Sequence work in verifiable units: known-good state → single change → verify green → proceed (`subtraction before reshape`, `failing test before fix`, `baseline before optimization`).
- Make migration steps idempotent and crash-safe (derive deltas from current observed state, detect stale locks/partials, write temp + atomic rename).
- For multi-wave migrations, record decisions in an append-only TSV trail via `appsdk-empirical-verification/scripts/log-decision.sh` and audit rows against the run transcript before hand-off.

## 4.5 Migrate Top-Down Bespoke Chips to Bottom-Up Shared L0/L1/L2 Registry

When an existing codebase already has many bespoke circuits with low reuse (for example, `reused_step_fns == 0`, empty `cold_input = ()`, `1-chip` shells, or unregistered frontend/backend chips), follow this 4-wave migration strictly inside exclusive worktrees (full contract in `appsdk-project-governance/references/chip-spec.md` §10–§11):

1. **Wave 1 — Registry, Ontology & Dynamic Gate**
   - Export `@table:objects` from the project ontology table and add a single authoritative `@table:chips` registry declaring `ChipId`, `Tier` (`L0` / `L1` / `L2`), `ColdPolicy`, `InPort`, `OutPort`, `Effect`, `Owner`, `SealedRef`.
   - Replace hardcoded regex chip-freeze scripts with `~/.local/bin/chip-change-gate` wired into `.githooks/pre-commit` and CI (enforcing `record-repro` red whitebox+blackbox -> `bind-bug` -> `verify-fix` -> `check` against live `chip-netlist` `file_index`).
   - Replace manual port-size test lists with compile-time `const { assert!(size_of::<Port>() <= 128); }` assertions.
   - Exit check: `chip-netlist build --root . --strict --require-registry` passes with zero topology or registry errors.

2. **Wave 2 — Bottom-Up L0 Extraction (Fan-In >= 2 Proof)**
   - Cluster duplicated private `step_fn` implementations across circuits (typical L0 candidates: scope/identity validation, FSM guard/transition, dispatch dedupe/idempotency, DAG topology/cascade, threshold/anomaly folding, filter/sort projection).
   - Extract one minimal domain-agnostic `L0` chip at a time with zero IO, a typed cold policy `&C` (or explicit `Stateless`), and hot ports <= 64 bytes.
   - Within the same commit/PR, wire at least 2 distinct circuits to consume that `L0` chip, delete the replaced private `step_fn` copies, and pass `chip-change-gate` (red repro -> bug bind -> green fix).

3. **Wave 3 — L2 Slimming, Cold Tables & Frontend Unification**
   - Remove `1-chip` wrapper circuits (call pure functions directly) and collapse disposable `Validate -> Build` 2-chip glue shells that hold no independent reuse boundary.
   - Externalize discrete rules out of `cold = ()` circuits into typed `&PolicyTable` cold inputs.
   - Migrate frontend `*-chips.js` modules to `bindTypedChips` and register them in `@table:chips`.
   - Exit check: `chip-netlist build --root . --strict --require-registry --enforce-reuse` exits 0 (`topology_errors == 0`, `registry_errors == 0`, `reuse_errors == 0`).

4. **Wave 4 — Seal General L0 Primitives**
   - Promote mature, business-agnostic `L0` chips with >= 2 consumers into AppSDK `appsdk-chip-wasm/v1` sealed artifacts (`scripts/seal-wasm-chip.sh`), switch business repos to read-only loading, and ablate old source copies.

## 4.6 Refactor Existing Chips to Zero-Handwritten-Logic Circuits (`@chip:circuit-pure`)

After a chip is registered, eliminate handwritten `if` / `match` business branching inside pure strategy chips so the chip source reads directly as a gate-level circuit (full contract in `appsdk-project-governance/references/chip-spec.md` §12; zero-source-code layered manual in `appsdk-project-governance/references/operators.md`, per-operator lookup via `python3 scripts/operator.py <category> [name]` or `appsdk dagpipe operators [--category <cat>] [--name <op>]`):

1. **Separate IO shell and lock baseline**: Keep disk/network/lock/process IO outside the pure circuit and record passing whitebox + blackbox baselines preserving public outputs and error codes.
2. **Convert comparisons and booleans to wires**: Replace inline comparisons and boolean expressions with `pipeline_runtime::operators::{cmp, logic}`.
3. **Flatten branching into disjoint tables**: Convert `if/else if` ladders and `match` enum dispatch into static `const` truth tables evaluated by `lut::pla_unique`, `lut::pla_ordered`, or `lut::lookup_unique`.
4. **Replace remaining selects with mux/arith gates**: Replace ternary selects, error mapping, guards, and lazy side-effect dispatch with `mux::{mux2, mux2_lazy, demux2, require, select_result, priority_mux}` and `arith::*`, deleting handwritten `if` / `match` outside `#[cfg(test)]`.
5. **Opt in and gate**: Add `// @chip:circuit-pure` at the top of the file and verify `chip-netlist build --root . --strict --enforce-zero-branch` and `chip-change-gate verify-fix --enforce-zero-branch` exit 0.

## 4.7 Remediate Existing Tables to Canonical Taxonomy v1

Before asking downstream repos to clean up duplicated tables or bespoke `*Row`/`*Rule` wrappers, run `python3 ~/.agents/skills/table-driven-architecture/scripts/table_tool.py check-standard --root .` to capture the baseline scorecard (full contract in [table-spec.md](../appsdk-project-governance/references/table-spec.md)):

1. **Remove non-tables and empty wrappers**: Drop `@table:*` from plain constant lists and all-`true` whitelists (`TABLE_MISCLASSIFIED_CONSTANT_LIST`) and delete single-field wrapper structs (`TABLE_SINGLE_FIELD_WRAPPER`), reverting them to `const &[T]`.
2. **Fix misclassifications and banned aliases**: Replace all 14 deprecated aliases (`TABLE_ALIAS_DEPRECATED`) and unknown kinds (`TABLE_UNKNOWN_KIND`) with the closed 10 plural canonical names; move FSM/enabled-ops tables out of `@table:decisions` into `@table:transitions` (`TABLE_BESPOKE_FSM_ROW`) and wire/UI/key mappings into `@table:protocols`.
3. **Collapse duplicated wrapper structs**: Replace custom `[Option<bool>; N]` rows with `pipeline_runtime::operators::flag_lut::FlagRow<O, N>` (`TABLE_BESPOKE_FLAG_ROW`), FSM rows with `TransitionRow` / `EnabledOpRow` / `TransitionRule`, and 2-field KV wrapper structs with `&[(K, V)]`, `AliasRow`, or `PrefixRouteRow` (`TABLE_KV_WRAPPER_STRUCT`).
4. **Discover, baseline, waive, and gate CI**:
   - Before adding or refactoring tables, chips, or helpers, run `appsdk catalog search <query>` (zero-disk live catalog) to reuse existing declarations.
   - For legacy consumers adopting the native `appsdk verify` (`check_reuse`) gate, generate the initial shrink-only ratchet baseline with `appsdk catalog baseline [project] --write` (writes `.appsdk/reuse-baseline.json`; absent means zero-debt default).
   - Remove any inline `// @reuse:waiver` comments and inspect/record rare approved exceptions in centralized `.appsdk/reuse-waivers.json` (`fingerprint`, `owner`, `reason >= 12`).
   - Resolve duplicate `id` / `(kind, object, module)` declarations (`TABLE_DUPLICATE_ID`) and gate CI with `appsdk verify .` and `table_tool.py check-standard --root . --strict`.

## 5. Error-code recovery

| Error code | Meaning | Recovery |
| --- | --- | --- |
| `PROJECT_CONFIG_READ_FAILED` / `PROJECT_CONFIG_PARSE_FAILED` | `.appsdk/project.json` is missing or invalid JSON | Run `appsdk init .` if uninitialized, or fix JSON syntax |
| `PROJECT_CONFIG_MISSING_FIELD` / `PROJECT_CONFIG_EMPTY_FIELD` | Missing one of the 5 required fields in `.appsdk/project.json` | Update `.appsdk/project.json` to the minimal 5-field schema |
| `PROJECT_TOPOLOGY_DIR_MISSING` | Declared `skeleton`, `operators`, or `config` directory is missing | Create or point to the real existing directory |
| `FORBIDDEN_LAYER_DIR` | `src/` contains `ports`, `adapters`, `composition`, `facade`, or `dto` | Ablate the forbidden pass-through layer into `skeleton` / `operators` / `config` |
