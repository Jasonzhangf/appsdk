# AppSDK verification map

This directory is the maintained source for verifying the user-facing CLI behavior of AppSDK. Read this index before driving, then follow the matching feature recipe.

## Baseline preconditions

- Release binaries are built at `${CARGO_TARGET_DIR:-rust/target}/release/appsdk` and `${CARGO_TARGET_DIR:-rust/target}/release/project-memory`.
- `bash .agents/skills/verify-appsdk/scripts/verify-appsdk.sh doctor` reports `DOCTOR_OK`.
- `--run-dir` and `--evidence-dir` are two separate, non-nested directories outside the repo tree.

## Driving conventions

- Drive only through `scripts/verify-appsdk.sh` or literal `appsdk` / `project-memory` CLI commands.
- Never write into the real `$HOME`, `~/.appsdk`, or the repository checkout during a drive.
- Every mutation must be verified by a read-only second view or negative rejection case.
- Run `cleanup <run-dir>` after every run (including failed runs). Never delete `<evidence-dir>` during cleanup.

## Proof and skip reporting

- Every feature writes `<evidence-dir>/<feature>/transcript.log`, `*.stdout`, `*.stderr`, and copied JSON snapshots.
- Verify `<run-dir>` is absent and `<evidence-dir>/<feature>/` still exists after cleanup.
- Report any unreachable route with the exact attempted command and unmet prerequisite.

## Feature entry contract

Each feature file starts with an H1 title and one summary paragraph, followed by exactly four H2 sections:

1. `Sub-features`
2. `How to get to it (user POV)`
3. `Driving it with verify-appsdk.sh`
4. `Gotchas`

## Features

- [Init and Verify](./init-and-verify.md) covers minimal skeleton initialization, layout verification, and forbidden-layer rejection.
- [Requirements Ledger](./requirements-ledger.md) covers self-host ledger verification and foreign-project rejection without side effects.
- [Project Memory](./project-memory.md) covers isolated entry creation, standalone vs `appsdk memory` parity, and index verification.
