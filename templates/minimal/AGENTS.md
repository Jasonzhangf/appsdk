# Project Rules

Use AppSDK Table Engine through the `appsdk-table-engine` crate or its same-name JSON CLI for governance decisions, tests and CI. Pass the complete table and facts. Execute the returned plan directly. Never copy the evaluator or silently select another rule on failure.

This project uses the **Skeleton + Operators + Config** architecture:

- `src/skeleton/`: Process entry, external boundary parsing/auth, core state store, and thin dispatch.
- `src/operators/`: Flat domain operators (`(ctx, input, cfg) -> output`), no wrapper classes or internal DTOs.
- `src/config/`: Declarative routing tables, pipeline topology, and default parameters.

## Table-driven governance

Apply the DAG check only to causal dependencies between execution instances
within one operation. Relationships, state transitions, lifecycles, protocols,
events and collaboration may contain cycles unless a specific business rule
forbids them. For event cycles, trace the request through consumption and
termination as described in `table-driven-architecture` §3.

Declare new or changed governance rules in the project's normal typed source tables.
Use the formats in the `appsdk-project-governance` Skill. Use `@table:objects` and
`@table:relations` for objects and relationships, `@table:transitions` for state
changes, `@table:permissions` for authorization, and `@table:protocols` with
`direction=route` for tool bindings. Use the same operation ID across the
applicable tables. Use `.tables/modules/` maps for legacy code during migration.

Have the public entry execute these tables and call the registered operators.
Extract live rows as described in the governance Skill. Use
`nn-code table query --repo "$PWD" --file "$FILE"` for recorded facts about the
repository-relative file. Check current references and writes. Verify the effect through
the real CLI or API, including an applicable rejected operation.
Run the applicable bypass audit from the governance Skill before merging.
Confirmed bypasses and unresolved coverage in the changed path block merge.

Set `blackbox_test_command` in `.appsdk/project.json` to a real public test.
`appsdk verify` checks the project layout. It does not run this command.

## Hard Rules

1. **Three-part layout only**: Do not introduce `ports/`, `adapters/`, `composition/`, `facade/`, or `dto/` pass-through layers.
2. **Zero internal contracts**: Pass native language data directly between in-process operators. Keep schemas only at external process boundaries (CLI / HTTP / RPC / persisted files).
3. **Parse once at boundary**: Validate untrusted external input once in `skeleton/`. Do not duplicate token/ACL/scope checks, read-back SHA256 verification, or defensive deep-clones inside internal operators.
4. **Blackbox acceptance only**: Verify via public entry inputs -> outputs / side effects (`blackbox_test_command` in `.appsdk/project.json`). Delete whitebox tests that lock internal call stacks or private structs.
