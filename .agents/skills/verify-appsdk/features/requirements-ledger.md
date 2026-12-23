# Requirements Ledger

Requirements Ledger verifies project ownership of `.appsdk/requirements.json` and ensures rejected foreign ledgers are never mutated on disk.

## Sub-features

- `repo-verify` runs read-only `appsdk requirements verify` against the AppSDK repository ledger.
- `foreign-reject` rejects a ledger whose `project_id` disagrees with `.appsdk/project.json` with `REQUIREMENTS_PROJECT_MISMATCH`.
- `no-mutation-on-reject` proves the rejected file bytes remain identical before and after the failed verification.

## How to get to it (user POV)

- Run `appsdk requirements verify [project]` to validate ledger ownership.
- Run `appsdk verify [project]` to validate both layout and ledger ownership together.

## Driving it with verify-appsdk.sh

Preconditions:

- Release binaries are built and `verify-appsdk.sh doctor` reports `DOCTOR_OK`.
- `RUN_DIR` and `EVIDENCE_DIR` are separate directories outside the repository.

- **Drive feature.** Run `bash .agents/skills/verify-appsdk/scripts/verify-appsdk.sh drive requirements-ledger --run-dir "$RUN_DIR" --evidence-dir "$EVIDENCE_DIR"`. Expect `DRIVE_OK feature=requirements-ledger`.
- **Inspect proof.** Confirm `$EVIDENCE_DIR/requirements-ledger/` contains `repo-requirements-verify.stdout`, `foreign-before.json`, and `verify-foreign-ledger.stderr` (containing `REQUIREMENTS_PROJECT_MISMATCH`).
- **Cleanup.** Run `bash .agents/skills/verify-appsdk/scripts/verify-appsdk.sh cleanup "$RUN_DIR"` and confirm `$EVIDENCE_DIR/requirements-ledger/` survives cleanup.

## Gotchas

- Never run mutating `requirements apply` against the live repository ledger during smoke verification; use the isolated `$RUN_DIR/project` sandbox.
