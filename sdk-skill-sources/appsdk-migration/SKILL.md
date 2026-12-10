---
name: appsdk-migration
description: "将 AppSDK 消费者迁到极简骨架、统一源码表格式和绕表审计门禁。"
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
4. **Verify and clean stray lock files**
   - Remove any stale parent-directory `.appsdk-reset-transaction-*.lock` files.
   - Run `appsdk verify .` and the repository's CI / blackbox test suite before
     merging and cleaning up the worktree.

## 4. Migrate a governance path to source tables

1. Trace one existing CLI or API entry through its decisions, operator call and observable result. Record the legitimate and rejected cases through that entry.
2. Keep the project-specific `AGENTS.md` and its requirements ledger. Add the table-driven rules for the changed path. Use the source annotations and columns in the `appsdk-project-governance` Skill. Keep legacy `.tables/modules/` maps for the paths they still describe.
3. Move applicable object relationships, transitions, permissions and tool bindings to the source tables. Keep operation IDs consistent. Make the existing entry dispatch through those tables, then remove the replaced branching for that path.
4. Use `nn-code table ensure` and the current-source query in the governance Skill to confirm the declarations. Run the applicable bypass audit from that Skill as a required check in the existing CI or pre-merge review. Check both an allowed path and a bypass fixture. Treat unresolved coverage of the changed path as a failed review check.
5. Run `appsdk verify .` and the project's public blackbox command. Confirm that changing a rule row changes the observed result. Remove obsolete maps for the migrated path after validation.

## 5. Error-code recovery

| Error code | Meaning | Recovery |
| --- | --- | --- |
| `PROJECT_CONFIG_READ_FAILED` / `PROJECT_CONFIG_PARSE_FAILED` | `.appsdk/project.json` is missing or invalid JSON | Run `appsdk init .` if uninitialized, or fix JSON syntax |
| `PROJECT_CONFIG_MISSING_FIELD` / `PROJECT_CONFIG_EMPTY_FIELD` | Missing one of the 5 required fields in `.appsdk/project.json` | Update `.appsdk/project.json` to the minimal 5-field schema |
| `PROJECT_TOPOLOGY_DIR_MISSING` | Declared `skeleton`, `operators`, or `config` directory is missing | Create or point to the real existing directory |
| `FORBIDDEN_LAYER_DIR` | `src/` contains `ports`, `adapters`, `composition`, `facade`, or `dto` | Ablate the forbidden pass-through layer into `skeleton` / `operators` / `config` |
