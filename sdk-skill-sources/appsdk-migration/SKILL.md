---
name: appsdk-migration
description: "AppSDK 消费者项目迁移到极简骨架（skeleton / operators / config）与 0.1.0016 配置的最小操作手册。"
---

# AppSDK Migration (`0.1.x` -> `0.1.0016`)

All legacy AppSDK consumers (`0.1.5`–`0.1.0015`) migrate to the minimal
`skeleton / operators / config` baseline (`0.1.0016`). No pre-release SHA,
lockfile digest, or multi-phase ceremony is used.

## 1. Read-only state inspection

```bash
cd /abs/path/project
appsdk version
git branch --show-current
git status --short --branch
test -f .appsdk/project.json && cat .appsdk/project.json || echo "NO_PROJECT_JSON"
appsdk verify . || true
```

## 2. State-to-action matrix

| Observed state | Action | Post-check |
| --- | --- | --- |
| `.appsdk/project.json` has valid `project_id`, `skeleton`, `operators`, `config`, and `blackbox_test_command` | Run `appsdk verify .` and the declared `blackbox_test_command`. | `appsdk verify .` exits 0 |
| `.appsdk/project.json` is absent or uses legacy `0.1.5`–`0.1.0015` schema (`sdk.version`, `active/`, `protected/`, `contracts/`) | On a clean non-`main` branch, remove legacy `.appsdk/` ceremony files, run `appsdk init .`, and organize business modules into `src/skeleton`, `src/operators`, and `src/config` per `appsdk-project-governance`. | `appsdk verify .` exits 0 |
| `.appsdk/project.json` is malformed JSON | Stop. Inspect the parse error or restore from Git history before mutating. | Exact parse error reported |

## 3. Error-code recovery

| Error code | Meaning | Recovery |
| --- | --- | --- |
| `PROJECT_CONFIG_READ_FAILED` / `PROJECT_CONFIG_PARSE_FAILED` | `.appsdk/project.json` is missing or invalid JSON | Run `appsdk init .` if uninitialized, or fix JSON syntax |
| `PROJECT_CONFIG_MISSING_FIELD` / `PROJECT_CONFIG_EMPTY_FIELD` | Missing one of the 5 required fields in `.appsdk/project.json` | Update `.appsdk/project.json` to the minimal 5-field schema |
| `PROJECT_TOPOLOGY_DIR_MISSING` | Declared `skeleton`, `operators`, or `config` directory is missing | Create the directory or run `appsdk init .` |
| `FORBIDDEN_LAYER_DIR` | `src/` contains `ports`, `adapters`, `composition`, `facade`, or `dto` | Ablate the forbidden pass-through layer into `skeleton` / `operators` / `config` |
