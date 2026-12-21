# DAGpipe

This directory is the canonical DAGpipe source inside AppSDK. It remains an
independent Cargo package and `dagpipe` binary. The AppSDK `rust/` crate uses
this package through a local path dependency. Build, review, release and install
from the containing AppSDK repository; do not publish from the former standalone
checkout. `scripts/install.sh` is the module's repeatable local installation
entry point.

Standalone Rust SDK plus a governance CLI for small deterministic DAGs. The
crate has no AppSDK dependency. A project implements and registers its
Operators in Rust, describes a `Graph`, compiles it, then passes only
`CompiledGraph` to `Runtime`. The global `dagpipe` CLI inspects graph
configuration and exact Operator name/version bindings without loading or
executing project code.

```rust
let mut registry = pipeline_runtime::Registry::default();
registry.register(MyOperator)?;
let compiled = pipeline_runtime::compile(graph, &registry, &capabilities)?;
let runtime = pipeline_runtime::Runtime::new(capabilities);
let result = runtime.run(&compiled, identity, input_arcs, &cancellation)?;
```

`Node.inputs` and `Node.output` are the ARC access grant. Operators receive
selected input values and a stable execution/node context. They do not receive
the runtime, graph, scheduler, or ARC store. Compile rejects missing operators,
invalid edges, cycles, undeclared ARC reads, incompatible schemas, dead nodes,
and missing capabilities. Each node pins both operator name and version;
registry versions coexist and compilation rejects an unavailable binding.
Failure returns both the classified error and its execution journal.

## Native object pipelines in 0.4

Construct rows with `Operation::new`. The function pointer is private.
Use `row.bind(&model)?.invoke(input)` to execute the selected chip. Binding
checks object identity and edge direction. The store owner checks cardinality
under its lock using `edge.bind(direction)?.check_count(candidate_count)`.
Count distinct target identities after the change, including retained objects.
For unlimited 0..* edges, `needs_count()` allows skipping a store scan.

`Ontology::actions` compiles an action table for a stateful object. Keep the
binding and resolve the native function by the complete decision key. Use
`Ontology::transitions` for guarded state changes. Both paths reject duplicate
keys during binding.

Declare fixed operations with `catalog::checked`. Rust checks the function
signature and rejects duplicate command names or aliases during const evaluation.
Load object and directed relation tables with `ontology::Ontology::load`.
Use `Catalog::bind` for a fixed command table. It binds every object and
required edge before exposing commands or aliases. A broken relation or a
duplicate key rejects the whole catalog. For a single operation use
`Operation::bind`.
Use `Ontology::transitions` once for each stateful object. At execution time the
index selects a single edge and its guard checks current facts. Duplicate keys
fail at load time. See `tests/chips.rs` for an independent consumer.

Connect fixed Rust functions using `ontology::Chip::new` and `bind_chips`.
Each chip declares its input, output and effect. The effect describes the
function for inspection. It does not enforce I/O permissions. The chain owns
the executable order and exposes the same graph for inspection.

For zero-IO, zero-heap combinational logic and truth-table evaluation inside
policy circuits, reuse `ontology::operators` (`logic`, `mux`, `cmp`, `arith`,
`lut`). `logic` provides `not`/`and`/`and3`/`and4`/`or`/`or3`/`or4`/`nand`/
`nor`/`xor`/`xnor`/`implies` and `SignalBus<N>`; `mux` provides branchless
multiplexers and optional gating; `cmp` provides comparators; `arith` provides
clamps, ratios, EMA, latches, streak counters, and ladder steps; `lut` wraps
`table_engine::decide` (`pla_unique` / `pla_ordered`) fail-closed.

For typed linear pipelines, use `#[appsdk_chip_compiler::compile_chips(typed)]`
on a factory returning `impl CompositeChip<C, I, O>`. Each node is a
`TypedChip<C, Input, Output>`, a native function returning `Result<Output, String>`.
The host macro sorts by ports and connects the Rust types before compilation.
A child circuit can be used as a node via `|ctx, value| child().run(ctx, value)`.
An error stops execution. For early successful exits keep the explicit
`ControlFlow` interface. Both modes use the same static chain executor.

For fixed source declarations, use the host compiler in `src/chip-compiler`.
Add `appsdk-chip-compiler` as a path dependency pointing there alongside
`pipeline_runtime` pointing to this SDK. Apply `#[appsdk_chip_compiler::compile_chips]`
to a factory ending with `StaticChain::bind_chips(id, input, output, [Chip::new(...), ...])`
or `Ok(...)` around this call. Use string literals for names and ports.
The compiler calls DAGPipe topology validation and orders the array by port
dependencies. Rust checks the function signatures and evaluates the binding
at compile time. Only `inspect()` materializes a graph at runtime. See
`rust/tests/static_chips.rs` in the AppSDK repository for a borrowed input.

For wiring first known at load time, declare one `static PLAN: FixedChips<N> = FixedChips::new();`
per fixed wiring and call `PLAN.bind_chips(...)`. The first call caches the
topology or its compilation error for the lifetime of the slot. Later binds
check the graph ID, ports, node names, declaration order and effects. Function
pointers and request borrows stay local to each binding. Keep one compiled
chain and call `run` directly where its types allow it. Use the free
`bind_chips` function for changing wiring.

`appsdk dagpipe inspect` keeps the original `graphs` and adds `execution`
keyed by graph ID. Each list is the compiled success path with declared
effects. An early return or error can stop before the final step.
Measure binding and execution separately with
`cargo test --release --test chips binding_cost -- --ignored --nocapture`
from this directory.

Use `ontology::Ownership::load` to resolve a downward `owns` relation with
cardinality `0..*` from the object and relation tables. Reuse the binding for
each incoming pair of IDs. Keep current state and authorization facts in the
request. The Rust Table Engine handles rule selection and transitions.

`ontology::bind_chain` compiles a single-input, single-output flow for native
state such as a borrowed request or an open file lock. Each row binds a chip
name, input ARC, output ARC and Rust function. DAGPipe derives the edges and
checks the graph with `graph_topology`. Only the resulting topological order
drives `CompiledChain::run`. Reuse that plan for successive inputs and inspect
the same graph with `graph()`. An early receipt, cancellation or error ends
the invocation without dispatching later stages. See `tests/ontology.rs` for
a rewiring example and AppSDK's `requirements apply` and `verify` for consumers.

For JSON objects with mandatory whole-object stages, compile with
`ontology::ObjectFlow::compile` and a trusted operator signature. It rejects
skipped or reordered stages and projections before the first input. General
branching graphs continue to use `compile` and `Runtime::run`.

## Install the global CLI and Skill

From the AppSDK checkout on macOS or Linux, run:

```sh
scripts/install-global-dagpipe.sh
```

From PowerShell on native Windows, run:

```powershell
.\dagpipe\scripts\install.ps1
```

Both entries build a temporary candidate with Cargo and call the same
`dagpipe install --source <checkout>` owner. The owner installs the CLI, the SDK
crate source, and the packaged usage Skill. It preserves the previous SDK for
rollback and refuses to replace unrelated or modified SDK/Skill content.

The SDK location is `~/.local/share/dagpipe/sdk` on macOS and Linux. On Windows,
it is `%LOCALAPPDATA%\dagpipe\sdk`. The Skill is installed at
`~/.agents/skills/dagpipe-runtime/SKILL.md` on macOS and Linux, and
`%USERPROFILE%\.agents\skills\dagpipe-runtime\SKILL.md` on Windows.

Run `dagpipe sdk path` to print the absolute SDK path for a consuming project's
Cargo.toml (`~` is not expanded in TOML). On Windows, the command prints forward
slashes so the path can be pasted directly into a TOML string.

The CLI's built-in governance modules are static:

```sh
dagpipe modules list
dagpipe sdk path
dagpipe graph validate examples/governance_graph.json
dagpipe graph inspect examples/governance_graph.json
```

CLI validation checks DAG acyclicity, that every node can reach the declared
output, and that each Graph has exactly one source/input ARC and one output ARC
(SESE). The source ARC's schema remains project-defined; SESE does not require a
JSON object payload. Audit multi-object projects by validating a separate Graph
for every business-object source. This constrains the externally exposed module
dependency DAG; project-internal module implementation need not itself be a
DAG. Inspection lists each node's `operator@version` binding and deterministic
topological waves. These commands
do not prove that the project has registered those Operators or that
schemas/effects match; the project's SDK `compile()` is the authoritative gate
for those contracts.

Run the executable examples:

```sh
cargo run --example data_pipeline
cargo run --example control_lifecycle
cargo run --example effect_pipeline
cargo run --example concurrent_pipeline
```

The compiler parses typed JSON configuration with `parse_graph_json`; it does
not load YAML. The current selector supports include/exclude fields and bounded
record predicates (`exists`, `equals`, and `is_type`). ARC schemas support primitive
JSON types and arrays with an item type. Iterator modes are whole-value and
array-item. A general expression language, durable checkpoints, distributed
scheduling, and persistent ARC storage remain outside this first cut.

The compiled graph is opaque and immutable to callers. Runtime defaults to one
worker; `with_max_parallelism(NonZeroUsize)` opts into bounded parallel execution
of independent nodes. Scheduling uses deterministic topological waves, and
journal order is stable by wave and node ID. Operators and node hooks must be
safe for concurrent calls when parallelism is enabled. A failed wave drains its
already-scheduled nodes and prevents later waves from starting.

An attempt is one `Runtime::run`; callers create a new `execution_id` and
`attempt_id` for retry. The runtime does not automatically repeat operators or
external effects. Effect and replay declarations are recorded in the journal
for the caller's policy layer.

See [docs/usage.md](docs/usage.md) for the authoring/run guide, concurrency and
side-effect semantics. The project-local Codex skill is in
`.agents/skills/dagpipe-runtime/`.

## Release ownership

The containing AppSDK main branch owns future version changes and releases.
The former standalone release command is intentionally retired.
