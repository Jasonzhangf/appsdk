# Project Rules

Use AppSDK Table Engine through the `appsdk-table-engine` crate or its same-name JSON CLI for governance decisions, tests and CI (`Single PDP / PEP Separation`, `Policy-as-Data`, `Functional Core, Imperative Shell`). Pass the complete table and facts. Execute the returned plan directly. Never copy the evaluator or silently select another rule on failure.

This project uses the **Skeleton + Operators + Config** architecture:

- `src/skeleton/`: Process entry (`Composition Root`), external boundary parsing/auth, `Single-Writer` core state store, and thin dumb-`PEP` dispatch.
- `src/operators/`: Flat domain operators (`(ctx, input, cfg) -> output`, zero-I/O `Functional Core` for policy chips), no wrapper classes or internal DTOs.
- `src/config/`: Declarative `Policy-as-Data` routing tables, pipeline topology, `Narrow Waist` port bindings, and default parameters.

## Single Authority & Canonical Ownership

- `Single PDP / PEP Separation` & `Policy-as-Data`: run all discrete policy, routing, and admission decisions through the single `appsdk-table-engine` PDP and zero-I/O `Functional Core`; `src/skeleton/`, handlers, and UI act only as dumb PEPs with zero secondary decisions.
- `Single-Writer Principle` (`SSOT`) & `Bounded Context`: each feature owns and mutates state through one `Aggregate Root` (no second writable cache; partition by domain to avoid a single `God-Object`).
- `Canonical Port` / `Narrow Waist`, `Unidirectional Data Flow` & `Composition Root`: cross-layer and cross-platform calls cross one backward-compatible canonical port (read-only projections out, typed intents in; non-blocking and non-reentrant), stateful services bind once at the process `Composition Root` (fail-fast on missing or duplicate binding), and boundaries are enforced by automated `Architectural Fitness Functions`.

## Table-driven governance

Apply the DAG check only to causal dependencies between execution instances
within one operation. Relationships, state transitions, lifecycles, protocols,
events and collaboration may contain cycles unless a specific business rule
forbids them. For event cycles, trace the request through consumption and
termination as described in `table-driven-architecture` §3.

Declare new or changed governance rules strictly under the closed 10-kind canonical
table taxonomy in `appsdk-project-governance/references/table-spec.md`
(`@table:objects`, `@table:relations`, `@table:chips`, `@table:transitions`,
`@table:decisions`, `@table:permissions`, `@table:protocols`, `@table:events`,
`@table:resources`, `@table:config`) with zero deprecated aliases. Never annotate
plain constant lists or all-`true` whitelists as `@table:*`, never create
single-field or 2-field KV wrapper structs, and reuse `pipeline_runtime` /
`appsdk-table-engine` generic Row types (`FlagRow`, `RangeBucketRow`,
`RetryBackoffRow`, `TransitionRow`, `EnabledOpRow`, `TransitionRule`,
`PrefixRouteRow`, `AliasRow`) before defining any custom `DecisionRow`.
Use the same operation ID across the applicable tables. Use `.tables/modules/`
maps for legacy code during migration. Run `appsdk table check-standard --root .`
to verify compliance.

Have the public entry execute these tables and call the registered operators.
Extract live rows as described in the governance Skill. Use
`nn-code table query --repo "$PWD" --file "$FILE"` for recorded facts about the
repository-relative file. Check current references and writes. Verify the effect through
the real CLI or API, including an applicable rejected operation.
Run the applicable bypass audit from the governance Skill before merging.
Confirmed bypasses and unresolved coverage in the changed path block merge.

- Search before adding: run `appsdk catalog search <query>` before adding a new table, chip, or helper.
- Two-tier table ownership: place cross-module shared tables in `config/`; single-site local tables may stay in `operators/`. Duplicate tables and near-duplicate code across both tiers are enforced natively by `appsdk verify` (`check_reuse`).
- Waivers and ratchet: never add inline `// @reuse:waiver` comments; record rare exceptions in `.appsdk/reuse-waivers.json` (`fingerprint`, `owner`, `reason >= 12`). Track legacy debt only via shrink-only `.appsdk/reuse-baseline.json`.
- Legitimate chip splits: use `chip-change-gate split` (`record-split` -> `verify-split` -> `check`); never invent fake `BUG-xxx` IDs.
- New chip features: run `appsdk requirements apply . --input request.json`, then `appsdk requirements verify .` and `appsdk requirements show .` to confirm active `appsdk-feature:` declarations. Stage changes to the ledger, implementation and test inputs. Follow `appsdk-project-governance` → `references/chip-spec.md` §8.4.
  - Compare the merge base of `origin/main` and `HEAD` with the index tree, including net changes from earlier commits. Use the same baseline throughout (`--base BASE` if explicit); never fall back to `HEAD`. Every changed path in `file_index` needs active coverage or the Feature gate rejects it with `UNCOVERED_CHIP_FILES`.
  - Run `chip-change-gate record-feature` for every active declaration whose `files` intersect that diff, then `verify-feature` for each on the same index tree and receipt. Include the full declared file list; do not re-stage unchanged files. Run `chip-change-gate check --staged --receipt PATH --commit-msg-file MSG_FILE` with all required IDs in the message. Keep the existing hooks: `pass_non_chip` for a non-chip-only staged change is not `pass_feature_verified`, even with an old receipt.

Set `blackbox_test_command` in `.appsdk/project.json` to a real public test.
`appsdk verify` checks project layout, verification skill structure, and native reuse/table gates. It does not run `blackbox_test_command`.
For incremental staged AST/flow hygiene (silent swallows, production `unwrap`/`expect`/`panic!`, debug stubs, boundary escapes, unhandled errors), configure `.nncode/checks.toml` and run `nn-code check --repo . --staged --compact` via `pre-commit` (`appsdk gate install-hook` or `.githooks/pre-commit`; see `appsdk-project-governance/references/commit-gate.md`). Keep `nn-code` separate from zero-dependency `appsdk verify`.

## Anti-Code-Bloat Governance

Follow `appsdk-project-governance/references/anti-bloat.md` for repository budgets and SSOT gate boundaries:

- `zero_debt` mode (top-level `"zero_debt"` in `.appsdk/project.json`): set `true` on new/rewrite repos (full fail-closed block, zero reuse baseline or waivers, sealed `@table:objects` unless marked `// @ontology:external-dto`, auto-enables `chip-netlist` `--enforce-shell-complexity`, `--enforce-sealed-ontology`, `--enforce-banned-reimpl`, and `--enforce-no-placeholder`). On legacy repos (`zero_debt: false`), keep `net_prod_loc <= 0` for bugfixes/refactors (max `+50` emergency patch).
- `bloat_budget`: enforce single-file caps (`circuit_pure <= 450`, `table <= 550`, `shell <= 400`, `test_or_script <= 600`), module/crate/dependency caps, `max_test_to_prod_ratio <= 0.8`, forbidden file patterns (`*_part[0-9]*`, `*_helpers.*`, `*_utils.*`), table row limits (warn `> 80`, block `> 120`), and name-only `non_goals` (`{"forbidden_crates_or_paths": [...], "forbidden_deps": [...]}`). Do not bump budgets in bugfix PRs.
- `.appsdk/shell-manifest.json`: single source for allowed shell files (`{"files": [{"path", "max_loc", "allowed_effects", "reason"}]}`, where `allowed_effects` is a subset of `["fs", "net", "process", "env", "sync"]`). Run `appsdk verify . --emit-shell-rules` to sync `.nncode/checks.toml` `allowed_scopes`.
- L0 Operator Absorption Flywheel: reusable L0 operators harvested from rewrites (`sealed`, `compat`, `fold::paginate_clamped`/`clamp_page_query`, `identity::validate_non_empty_trimmed`/`check_external_suffix_boundary`/`split_scoped_key`) live in `pipeline_runtime::operators` + `BASE_OPERATORS`. Import them instead of rewriting local copies.
- Dead-code ablation: run `nn-code unused --repo . [--scope <subdir>] --symbol <sym> --ignore-tests --compact` before deleting replaced symbols and at milestones. Delete only when `RC=0` and `allUnused: true`.
- Zero Placeholder / Zero Production Mock: forbid unimplemented stubs, `Mock*`/`Stub*`/`Fake*`/`Dummy*`/`Noop*` production files/symbols/fields, mock fallback wiring, and test mocks (`vi.mock`/`jest.mock`/`sinon.stub`) on internal `operators/`/`chips/`/`fsm/`/`policy`/`table_engine`/`pipeline_runtime`. Allow only strict syntax/semantic whitelists with zero inline waiver comments. Blocks under `zero_debt: true` and warns under `zero_debt: false`; audit via `appsdk verify . --audit-placeholders`, enforce via `chip-netlist build --enforce-no-placeholder`, and sync `no-placeholder-mock` / `no-internal-test-mock` via `appsdk verify . --emit-shell-rules`. See `appsdk-project-governance/references/anti-bloat.md` and `appsdk-project-governance/references/commit-gate.md`.

## Empirical Verification & Feature Upgrade Evidence

Empirical verification in a hermetic environment is a primary delivery gate and is never substituted by unit tests, static checks, or "look, it opens".

Maintain a project-local verification skill at `.agents/skills/verify-<app>/`
(covering `Launch`, `Doctor`, `Drive`, `Evidence`, `Cleanup`, and `features/`)
created via the `appsdk-empirical-verification` Skill when onboarding AppSDK.
Declare `"verification_skill": ".agents/skills/verify-<app>"` in
`.appsdk/project.json` to enable strict blocking in `appsdk verify`:

- Run read-only `Doctor` before driving an isolated instance, on each fresh
  session, and after any failed drive.
- On every feature addition or upgrade: update the matching
  `features/<feature>.md` (and `features/README.md` / helper scripts as needed),
  drive the real public entrypoint in an isolated environment, and record fresh
  action + result + side-effect evidence.
- Tear down only processes (by exact recorded PID — never `pkill`/`killall`),
  ports, and scratch dirs started by the run on both pass and failure, and
  confirm proof artifacts survive cleanup.
- Large apps: detect isolated worktrees (`test -f .git`) and require explicit
  checkout isolation (unique port/profile/data dir), maintain
  `features/multi-surface-journeys.md`, and reject "look, it opens" captures.
- High-risk FSM/concurrency/retry/parser invariants: maintain a formal check
  recording covered files + `sync commit`, prove each property can fail on a
  broken variant, and re-sync when covered code changes.
- Tests & state changes: keep tests that fail when observable behavior breaks
  and pass when only internals change; keep state-changing operations
  idempotent (temp + atomic rename, stale lock recovery); back cross-boundary
  safety and performance claims with runnable proof (mark missing limiters or
  error counts `inconclusive`).

## Never Handwrite Control Flow (Mandatory Tables & Operators)

Before writing logic, query existing operators (`appsdk dagpipe operators --query <keyword>` or `appsdk catalog operator --search <keyword>`). Never handwrite these 5 control-flow patterns inside policy or governance logic (full mapping and runnable samples in `appsdk-project-governance` §0 and `references/operators.md`):

1. Binary conditions and `Option`/`Result` branches (`if / else`): encode wires with `cmp::*` + `logic::*`, then select with `mux::*` (`mux2*`, `mux_opt*`, `mux_result_lazy`, `gate_opt`, `demux2`, `require*`, `select_result`).
2. Multi-branch ladders, range bands, and fallback chains (`if / else if / else`): use `flag_lut::*`, `lut::{pla_unique, pla_ordered, ordered_rule_decide, cell_eq, range_bucket_lut, source_fallback}`, `mux::{priority_mux*, priority_some*}`, `budget::select_tier_band`, or `parse_gate::first_non_empty*`.
3. Enum, key, prefix dispatch, and state switching (`switch / case`, `match`): use `lut::{map_key_or, lookup_unique, lookup_ordered, dispatch_ordered}`, `parse_gate::prefix_route_lut`, `identity::resolve_canonical_alias`, and `fsm::{transition_reduce, enabled_ops}` with `@table:transitions`.
4. Collection aggregation, deduplication, partitioning, sorting, pagination, and range scans (handwritten `for` / `while`): use `fold::*`, `logic::{all, any, none}`, `range::*`, and `ring_dedup::{idempotent_seen_check, ring_slot_next}`.
5. Retry, backoff, rate-limit, circuit-breaker, heartbeat, debounce, hysteresis, and ladder loops (handwritten `while retry` / counter loops): extract a single-step pure circuit `(next_reg, control_word)` using `timer::*`, `ring_dedup::watermark_hysteresis_gate`, and `arith::{streak_step, latch_u64, min_latch_*, ladder_step_*}`. Only the outermost thin IO/lock/process shell may mechanically drive iteration and IO.

## Hard Rules

1. **Core layout and explicit observation boundary**: An optional `observation` path in `.appsdk/project.json` declares a distinct IO observation root; only that declared boundary may use the name `adapters`. It must be relative, alias-free, and non-overlapping with the three core roles. A directory name or AGENTS text is not a machine declaration. Do not introduce `ports/`, `adapters/`, `composition/`, `facade/`, or `dto/` pass-through layers.
2. **Zero internal contracts**: Pass native language data directly between in-process operators. Keep schemas only at external process boundaries (CLI / HTTP / RPC / persisted files).
3. **Parse once at boundary**: Validate untrusted external input once in `skeleton/`. Do not duplicate token/ACL/scope checks, read-back SHA256 verification, or defensive deep-clones inside internal operators.
4. **Blackbox acceptance only**: Verify via public entry inputs -> outputs / side effects (`blackbox_test_command` in `.appsdk/project.json`). Delete whitebox tests that lock internal call stacks or private structs.
