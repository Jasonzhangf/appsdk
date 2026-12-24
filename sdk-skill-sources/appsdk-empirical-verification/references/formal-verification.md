# Formal Verification & Anti-Stale-Pass Maintenance

> Adapted from `cursor/plugins` (MIT License) `pstack/skills/{create-formal-verification-skill,maintain-formal-verification-skill,statechart}`.

Empirical tests check the cases someone thought to write. Formal verification checks every case within a stated scope: every interleaving of steps in a model, every input up to a bound, or every input. Use this guide for high-cost invariants where tests reach least (FSM transitions, locks/concurrency races, retry/backoff loops, parsers, or unsafe code).

## Part A — Creating a Project-Local Formal Verification Skill

### 1. Choose the target and the tool

Pick the promise where a break harms users most and tests reach least — not the easiest one to verify. Let the question pick the lowest-cost tool:

- **Event interleavings / races / deadlocks / FSM invariants**: Model checker over a small faithful model (`TLA+ / TLC` is the default for any language).
- **Code-level inputs (overflow, memory safety, data-structure invariants)**: Language-native verifier running on the real code. If none exists, test the real code with generated/property inputs rather than hand-modeling it.
- **Unbounded properties where bounds are insufficient**: Proof assistant (e.g., `Lean 4`).

Prefer a tool developers can install and run locally, and state why it was chosen.

### 2. Seven quality bars

1. **True to the code**: Every model element points to openable source (`file:line`), using the repo's real names. One indivisible step in the model equals one indivisible step in the code.
2. **Able to fail**: A check never seen failing proves nothing. Deliberately break a guarded variant (remove a check, reorder a step) and confirm the verifier catches it, then revert the break.
3. **Findings stay findings**: When current code breaks the property, report the counterexample in the code's words. Never weaken the property or model to force a pass, and never silently patch product code.
4. **Honest about scope**: State exact bounds, assumptions, and exclusions. A pass covers the stated model or bound, not the whole system.
5. **Readable without the tool**: State the property and harm in one plain sentence each. Tell any counterexample as short steps in operator/code terms.
6. **Cheap to rerun**: One command, pinned tool version, fast enough to run on relevant changes.
7. **Coverage record + `sync commit`**: Record exact covered files/functions and the commit SHA at which the verification was last confirmed to match the code.

### 3. Visualizing state transitions & counterexamples (`statechart` pattern)

Render TLA+ / FSM verification outputs as human-readable Mermaid diagrams (`flowchart TD` / `stateDiagram-v2`) without exposing raw tool jargon:

- Label states and transitions in operator words (e.g., `"Lease held, write pending"`, `"the connect fails"`), keeping charts compact (≤ 20 arrows when practical by coalescing equivalent non-bug states; never merge states that break different invariants).
- Clearly distinguish `breaks` (every backing state violates an invariant) vs `mayBreak` (some backing states violate it) and highlight the shortest counterexample path.
- Ensure every chart state remains reachable and never hide a step that narrows a transition condition. List any hidden cosmetic steps in the hand-off.

---

## Part B — Maintaining Formal Verification (Anti-Stale-Pass Loop)

When code changes without updating its formal check, the check can keep passing while describing code that no longer exists. That stale pass is the most dangerous failure mode.

### Outcomes

Assign each check one outcome:

- **`in sync`**: No change since `sync commit` alters what the check describes, and the check passes.
- **`updated`**: Covered code changed, the verification now matches the new code, and the check passes (re-proven able to fail).
- **`bug`**: The verification accurately describes the current code, and the code breaks the property. (A check can be both `updated` and `bug`.)
- **`blocked`**: The check could not be brought back in line or could not run; state the exact blocker.

### Edit scope

Edit only verification artifacts (models, harnesses, property files, and the verify skill). Never edit product code during maintenance. Put verification updates in their own change, separate from product fixes.

### 6-step pass

1. **Locate checks & `sync commit`**: Collect each check's property, covered files/functions, bounds/assumptions, run command, and `sync commit` (if absent, fall back to the last commit touching the verification files and say so).
2. **Run as-is**: Run each check before editing anything. Remember: a pass here only proves the old description still holds.
3. **Diff covered code from `sync commit`**: Inspect diffs, commit messages, renamed/split/moved functions, and any new function writing the guarded state. Classify each change:
   - *No effect* (verify against the model, not just the commit message).
   - *Verification no longer describes the code* (step split, branch changed, check moved, range altered).
   - *Promise changed on purpose* (must cite evidence in doc comments, tests, changelog, or commit message).
   - *Promise may be broken* (treat any ensuing failure as a bug candidate).
4. **Update from code, not from result**: Match the model/harness to the real code before rerunning. Only change a property for an intended promise change, recording old wording, new wording, and evidence. Disclose any bound reduction.
5. **Rerun and judge**:
   - **Pass**: Deliberately break the new code in the way the property guards against (remove a new check or reorder a new step) to prove the updated check can still fail, then remove the break.
   - **Fail**: Replay the counterexample step-by-step against real code. Impossible step → modeling error (fix verification). Possible step → real bug (report introducing commit, plain-word step sequence, one-sentence harm, and minimal repro if cheap).
6. **Update the verify skill**: Update covered paths, commands, bounds, assumptions, and advance `sync commit` only for checks that are confirmed in sync (never for `blocked`). Follow the skill once as the next agent would to confirm it runs cleanly.
