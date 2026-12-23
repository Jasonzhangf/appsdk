# Project Memory

Project Memory writes, retrieves, and verifies local memory entries through both the standalone `project-memory` binary and `appsdk memory`, proving both entrypoints share one owner.

## Sub-features

- `memory-entry` writes a `knowledge` entry into an isolated `PROJECT_MEMORY_HOME`.
- `memory-parity` proves `project-memory get` and `appsdk memory get` return byte-identical JSON.
- `memory-verify` verifies index schema integrity via `project-memory verify`.

## How to get to it (user POV)

- Run `project-memory <entry|get|verify> ...` directly.
- Run `appsdk memory <entry|get|verify> ...` through the unified CLI.

## Driving it with verify-appsdk.sh

Preconditions:

- Release binaries are built and `verify-appsdk.sh doctor` reports `DOCTOR_OK`.
- `RUN_DIR` and `EVIDENCE_DIR` are separate directories outside the repository.

- **Drive feature.** Run `bash .agents/skills/verify-appsdk/scripts/verify-appsdk.sh drive project-memory --run-dir "$RUN_DIR" --evidence-dir "$EVIDENCE_DIR"`. Expect `DRIVE_OK feature=project-memory`.
- **Inspect proof.** Confirm `$EVIDENCE_DIR/project-memory/` contains `entry.stdout`, `get-standalone.stdout`, `get-appsdk.stdout` (byte-identical), and `verify.stdout`.
- **Cleanup.** Run `bash .agents/skills/verify-appsdk/scripts/verify-appsdk.sh cleanup "$RUN_DIR"` and confirm `$EVIDENCE_DIR/project-memory/` survives cleanup.

## Gotchas

- Always isolate `HOME` and `PROJECT_MEMORY_HOME` so drives never read or modify the user's real memory store.
