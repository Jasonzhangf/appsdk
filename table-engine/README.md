# AppSDK Table Engine

## Install and pin v1

Use the same reviewed RouteCodex commit for every consumer, including CI.
From that checkout run `cargo install --locked --path crates/appsdk-table-engine`.
Check `appsdk-table-engine --version`. Other projects can install directly with
`cargo install --locked --git https://github.com/Jasonzhangf/routecodex.git --rev "$REV" appsdk-table-engine`.
For Rust use `cargo add --git https://github.com/Jasonzhangf/routecodex.git --rev "$REV" appsdk-table-engine`.
Keep the revision in the dependency and commit the lockfile.

Use `decide` for typed decisions and `decide_json` for the identical wire contract
as the CLI. Use `authorize` for permission and evidence, `transition` for a
guarded edge, and `execute` for a finite sequence with an explicit terminal.
State may recur across operations. Keep effects out of predicates and projections.
Send the complete table and current facts. Execute only the returned plan.

## JSON interface

Send one JSON request to `appsdk-table-engine` and close stdin. Run this example
from the RouteCodex repository root.

```sh
cargo run --quiet --manifest-path crates/appsdk-table-engine/Cargo.toml <<'JSON'
{
  "facts": {"role": "owner", "active": true},
  "rules": [
    {"when": {"role": "guest"}, "plan": "skip"},
    {"when": {"role": "owner"}, "plan": {"action": "write"}}
  ]
}
JSON
```

The command writes `{"action":"write"}` to stdout and exits with status 0.
After installation, use `appsdk-table-engine` directly with the same input.

Each key in `when` must exist in `facts` with the same JSON scalar value.
Extra facts are allowed. A missing key differs from an explicit `null`.
Numeric facts match their exact JSON spelling, so `1`, `1.0` and `1e0`
are distinct. Strings compare after JSON decoding. The Rust function
`decide_json` returns serialized JSON, preserving plan numbers verbatim.
An empty `when` matches every request. A plan can be any JSON value.

The CLI calls the library's `decide_json`. By default it uses `find_rule`
to select exactly one row. Zero matches produce `TABLE_NO_MATCH` and
multiple matches produce `TABLE_RULE_AMBIGUOUS`. Explicit `"mode":"ordered"`
selects the first match and `"mode":"all"` returns an array of all matching
plans in declaration order. Each selected row must satisfy its optional
`require` conditions or the entire decision fails with `TABLE_GUARD_DENIED`.

Malformed JSON and unknown request or rule fields produce
`TABLE_INVALID_REQUEST`. On decision failure the CLI exits with a nonzero
status, writes the error code to stderr and leaves stdout empty.

## Rust integration

Inside the source workspace, use the same crate by path.

```toml
[dependencies]
appsdk-table-engine = { path = "../crates/appsdk-table-engine" }
```

```rust
use appsdk_table_engine::find_rule;

fn main() -> Result<(), &'static str> {
    let rules = [("guest", "skip"), ("owner", "write")];
    let row = find_rule(&rules, |row| row.0 == "owner")?.ok_or("TABLE_NO_MATCH")?;
    assert_eq!(row.1, "write");
    Ok(())
}
```
