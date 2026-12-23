# Init and Verify

Init and Verify creates the minimal three-part project skeleton (`skeleton / operators / config`) and validates layout, contract fields, and forbidden pass-through directories.

## Sub-features

- `init-skeleton` initializes `.appsdk/project.json`, `AGENTS.md`, and `src/{skeleton,operators,config}` in an empty workspace.
- `verify-ok` validates a compliant project and returns `status: ok`.
- `verify-reject-forbidden` rejects a project containing `src/ports/` with `FORBIDDEN_LAYER_DIR`.
- `verify-restored` passes again once the forbidden directory is removed.

## How to get to it (user POV)

- Run `appsdk init <workspace>` to scaffold a project.
- Run `appsdk verify <project>` to validate the project contract and layout.

## Driving it with verify-appsdk.sh

Preconditions:

- Release binaries are built and `verify-appsdk.sh doctor` reports `DOCTOR_OK`.
- `RUN_DIR` and `EVIDENCE_DIR` are separate empty directories outside the repository.

- **Drive feature.** Run `bash .agents/skills/verify-appsdk/scripts/verify-appsdk.sh drive init-and-verify --run-dir "$RUN_DIR" --evidence-dir "$EVIDENCE_DIR"`. Expect `DRIVE_OK feature=init-and-verify`.
- **Inspect proof.** Confirm `$EVIDENCE_DIR/init-and-verify/` contains `transcript.log`, `init.stdout`, `project.json`, `verify-ok.stdout` (with `"status": "ok"` or `"status":"ok"`), `verify-forbidden-layer.stderr` (with `FORBIDDEN_LAYER_DIR`), and `verify-restored.stdout`.
- **Cleanup.** Run `bash .agents/skills/verify-appsdk/scripts/verify-appsdk.sh cleanup "$RUN_DIR"`. Confirm `$RUN_DIR` no longer exists and `$EVIDENCE_DIR/init-and-verify/` remains intact.

## Gotchas

- `appsdk verify` checks project layout and ledger ownership; it does NOT execute `blackbox_test_command`.
- Always pass distinct non-nested paths to `--run-dir` and `--evidence-dir`, otherwise the harness refuses to run.
