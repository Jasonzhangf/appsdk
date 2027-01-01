#!/usr/bin/env python3
"""Hermetic regression tests for anti-bloat AST/structure checks in chip-netlist.py."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
CHIP_NETLIST = REPO_ROOT / "scripts" / "chip-netlist.py"


def run_netlist(root: Path, *extra_args: str) -> tuple[int, dict, str]:
    proc = subprocess.run(
        [sys.executable, str(CHIP_NETLIST), "build", "--root", str(root), *extra_args],
        capture_output=True,
        text=True,
    )
    data = json.loads(proc.stdout) if proc.stdout.strip().startswith("{") else {}
    return proc.returncode, data, proc.stderr


def run_table(root: Path, netlist_path: Path) -> str:
    proc = subprocess.run(
        [sys.executable, str(CHIP_NETLIST), "table", "--root", str(root), "--netlist", str(netlist_path)],
        capture_output=True,
        text=True,
        check=True,
    )
    return proc.stdout


def write_json(path: Path, payload: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")


def write_file(path: Path, content: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")


def write_objects_rs(root: Path, names: list[str], rel: str = "src/config/objects.rs") -> None:
    rows = "\n".join(
        f'    ObjectRule::new("{n}", "id", "{n.lower()}.json", "list", "demo", true),'
        for n in names
    )
    table_tag = "// @" + "table:objects module=demo"
    write_file(
        root / rel,
        f"""// @chip:circuit-pure
{table_tag}
pub const OBJECTS: &[ObjectRule] = &[
{rows}
];
""",
    )


class ChipNetlistAntiBloatTests(unittest.TestCase):
    # --- 1. Shell complexity ---

    def test_shell_complexity_rust_pass_and_else_if_and_cfg_test(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_json(
                root / ".appsdk" / "project.json",
                {"bloat_budget": {"shell_fn_limits": {"max_lines": 20, "max_branches": 6}}},
            )
            write_json(
                root / ".appsdk" / "shell-manifest.json",
                {"files": [{"path": "src/shell.rs", "max_loc": 200, "allowed_effects": ["fs"], "reason": "io"}]},
            )
            # Exactly 6 branches: if + else if + match + for + while + loop
            # Comments, strings, and #[cfg(test)] contain extra branches that must be ignored.
            write_file(
                root / "src" / "shell.rs",
                """pub fn handle_io(xs: &[i32]) -> i32 {
    // if else if match for while loop
    let _s = "if else if match for while loop";
    let mut acc = 0;
    if xs.is_empty() {
        return 0;
    } else if xs.len() == 1 {
        acc += xs[0];
    }
    match acc {
        0 => {}
        _ => {}
    }
    for x in xs { acc += x; }
    while acc > 100 { acc -= 1; }
    loop { break; }
    acc
}

#[cfg(test)]
mod tests {
    fn huge_test_helper(a: bool, b: bool, c: bool, d: bool, e: bool, f: bool, g: bool) {
        if a {} if b {} if c {} if d {} if e {} if f {} if g {}
    }
}
""",
            )
            rc, data, err = run_netlist(root, "--strict", "--enforce-shell-complexity")
            self.assertEqual(rc, 0, f"err={err} data={data['shell_complexity_errors']}")
            self.assertEqual(data["summary"]["shell_complexity_errors"], 0)

    def test_shell_complexity_rust_fail_branches_and_lines(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_json(
                root / ".appsdk" / "project.json",
                {"bloat_budget": {"shell_fn_limits": {"max_lines": 12, "max_branches": 2}}},
            )
            write_json(
                root / ".appsdk" / "shell-manifest.json",
                {"files": [{"path": "src/shell.rs", "max_loc": 200, "allowed_effects": ["fs"], "reason": "io"}]},
            )
            body_lines = "\n".join(f"    let v{i} = {i};" for i in range(13))
            write_file(
                root / "src" / "shell.rs",
                f"""pub fn branchy(a: bool, b: bool, c: bool) -> i32 {{
    if a {{ return 1; }}
    else if b {{ return 2; }}
    else if c {{ return 3; }}
    0
}}

pub fn too_long() -> i32 {{
{body_lines}
    v0
}}
""",
            )
            rc, data, _ = run_netlist(root, "--enforce-shell-complexity")
            self.assertEqual(rc, 2)
            errs = data["shell_complexity_errors"]
            self.assertEqual(data["summary"]["shell_complexity_errors"], 2)
            by_fn = {e["function"]: e for e in errs}
            self.assertIn("branchy", by_fn)
            self.assertEqual(by_fn["branchy"]["branches"], 3)
            self.assertIn("too_long", by_fn)
            self.assertGreater(by_fn["too_long"]["lines"], 12)

    def test_shell_complexity_ts_js_pass_and_fail_and_fallback_manifest(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            # Use fallback tools/v4-ast-gate/shell-allowlist.json
            write_json(
                root / "tools" / "v4-ast-gate" / "shell-allowlist.json",
                {"files": ["src/api.ts"]},
            )
            write_file(
                root / "src" / "api.ts",
                """export function okFn(s: string): { ok: boolean } {
  const m = s.match(/foo/);
  const cfg = { switch: 1, if: 2 };
  // if (true) { while (true) {} }
  const txt = "for while switch if else if";
  if (m && cfg && txt) { return { ok: true }; }
  return { ok: false };
}

export const arrowTooComplex = (a: number, b: number, c: number): number => {
  if (a > 0) { a += 1; }
  else if (b > 0) { b += 1; }
  switch (c) { case 1: break; default: break; }
  for (let i = 0; i < 3; i++) { a += i; }
  while (a > 10) { a -= 1; }
  if (b > 5) { b -= 1; }
  if (c > 9) { c -= 1; }
  return a + b + c;
};

class Handler {
  handle(x: number): number {
    if (x === 1) { return 1; }
    else if (x === 2) { return 2; }
    else if (x === 3) { return 3; }
    else if (x === 4) { return 4; }
    else if (x === 5) { return 5; }
    else if (x === 6) { return 6; }
    else if (x === 7) { return 7; }
    return 0;
  }
}
""",
            )
            rc, data, _ = run_netlist(root, "--strict", "--enforce-shell-complexity")
            self.assertEqual(rc, 2)
            fns = {e["function"]: e["branches"] for e in data["shell_complexity_errors"]}
            self.assertNotIn("okFn", fns)
            self.assertEqual(fns.get("arrowTooComplex"), 7)
            self.assertEqual(fns.get("handle"), 7)

    def test_shell_manifest_invalid_fails_closed(self) -> None:
        bad_payloads = [
            "{ broken json",
            '{"entries": [{"path": "src/shell.rs"}]}',
            '{"files": "not-a-list"}',
            '"just-a-string"',
            '{"files": [{"max_loc": 100}]}',
            '{"files": ["   "]}',
        ]
        for payload in bad_payloads:
            with self.subTest(payload=payload), tempfile.TemporaryDirectory() as td:
                root = Path(td)
                write_file(root / ".appsdk" / "shell-manifest.json", payload)
                rc, data, _ = run_netlist(root, "--enforce-shell-complexity")
                self.assertEqual(rc, 2, f"payload={payload} data={data}")
                self.assertEqual(
                    data["shell_complexity_errors"][0]["kind"],
                    "SHELL_MANIFEST_INVALID",
                    f"payload={payload} errs={data['shell_complexity_errors']}",
                )

    # --- 2. Sealed ontology ---

    def test_sealed_ontology_rust_pass_fail_and_external_dto(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_objects_rs(root, ["SealedOrder", "LeakyOrder", "DerivedOrder", "DtoOrder", "TupleOrder", "RefTupleOrder"])
            write_file(
                root / "src" / "models.rs",
                """#[derive(Debug, Clone)]
pub struct SealedOrder {
    id: String,
}
impl SealedOrder {
    pub fn id(&self) -> &str { &self.id }
}

pub struct LeakyOrder {
    pub id: String,
    pub(crate) amount: u64,
}

#[derive(Debug, Deserialize, Default)]
pub struct DerivedOrder {
    id: String,
}

// @ontology:external-dto
#[derive(Debug, Deserialize, Default)]
pub struct DtoOrder {
    pub id: String,
}

pub struct TupleOrder(pub String);
pub struct RefTupleOrder(pub &'static str);

#[cfg(test)]
mod tests {
    #[derive(Deserialize, Default)]
    pub struct LeakyOrder { pub id: String }
}
""",
            )
            rc, data, _ = run_netlist(root, "--enforce-sealed-ontology")
            self.assertEqual(rc, 2)
            errs = data["sealed_ontology_errors"]
            objs_and_kinds = [(e["object"], e["kind"]) for e in errs]
            self.assertIn(("LeakyOrder", "SEALED_ONTOLOGY_PUBLIC_FIELD"), objs_and_kinds)
            self.assertIn(("DerivedOrder", "SEALED_ONTOLOGY_FORBIDDEN_DERIVE"), objs_and_kinds)
            self.assertIn(("TupleOrder", "SEALED_ONTOLOGY_PUBLIC_FIELD"), objs_and_kinds)
            self.assertIn(("RefTupleOrder", "SEALED_ONTOLOGY_PUBLIC_FIELD"), objs_and_kinds)
            self.assertFalse(any(o in ("SealedOrder", "DtoOrder") for o, _ in objs_and_kinds), errs)

    def test_sealed_ontology_ts_pass_fail_and_external_dto(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_objects_rs(root, ["SealedUser", "LeakyUser", "AsiLeakyUser", "CtorUser", "DtoUser"])
            write_file(
                root / "src" / "models.ts",
                """export class SealedUser {
  private name: string;
  public readonly id: string;
  constructor(private rawId: string, name: string) {
    this.id = rawId;
    this.name = name;
  }
  public get display(): string { return this.name; }
  public describe(): string { return this.id; }
}

export class LeakyUser {
  public email: string = "";
  public static count: number = 0;
}

export class AsiLeakyUser {
  private internal: string
  public exposed: string
}

export class CtorUser {
  constructor(public token: string) {}
}

// @ontology:external-dto
export class DtoUser {
  public payload: string = "";
}
""",
            )
            rc, data, _ = run_netlist(root, "--strict", "--enforce-sealed-ontology")
            self.assertEqual(rc, 2)
            errs = data["sealed_ontology_errors"]
            objs = {e["object"] for e in errs}
            self.assertEqual(objs, {"LeakyUser", "AsiLeakyUser", "CtorUser"}, errs)

    # --- 3. Banned local operator reimplementation ---

    def test_banned_reimpl_rust_and_ts_and_allowlisted_crates(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            # Allowed via Cargo.toml name = "pipeline_runtime"
            write_file(root / "dagpipe" / "Cargo.toml", '[package]\nname = "pipeline_runtime"\n')
            write_file(
                root / "dagpipe" / "src" / "ops.rs",
                "pub fn find_rule() {}\npub fn eval_pla() {}\npub fn transition_reduce() {}\n",
            )
            # Allowed via path hint table-engine
            write_file(root / "crates" / "table-engine" / "src" / "lib.rs", "pub fn lookup_unique() {}\n")
            # Forbidden in app crates (Rust + TS)
            write_file(root / "src" / "app.rs", "fn find_rule() {}\npub fn retry_backoff() {}\n#[cfg(test)]\nfn eval_pla() {}\n")
            write_file(root / "src" / "app.ts", "export function lookup_unique() {}\nexport const transition_reduce = () => { return 1; };\n")
            rc, data, _ = run_netlist(root, "--enforce-banned-reimpl")
            self.assertEqual(rc, 2)
            hits = {(e["file"], e["function"]) for e in data["banned_reimpl_errors"]}
            self.assertEqual(
                hits,
                {
                    ("src/app.rs", "find_rule"),
                    ("src/app.rs", "retry_backoff"),
                    ("src/app.ts", "lookup_unique"),
                    ("src/app.ts", "transition_reduce"),
                },
            )

    # --- 4. Enhanced zero-branch check ---

    def test_zero_branch_catches_iter_search_in_circuit_pure(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_json(root / ".appsdk" / "project.json", {"zero_debt": True})
            write_file(
                root / "src" / "pure.rs",
                """// @chip:circuit-pure
pub fn bad(items: &[i32]) -> bool {
    let _a = items.iter().find(|x| **x == 1);
    let _b = items.iter_mut().position(|x| *x == 2);
    items.into_iter().any(|x| *x == 3)
}

#[cfg(test)]
mod tests {
    fn ok(items: &[i32]) -> bool {
        items.iter().any(|x| *x == 1)
    }
}
""",
            )
            rc, data, _ = run_netlist(root, "--enforce-zero-branch")
            self.assertEqual(rc, 2)
            kinds = [e["kind"] for e in data["zero_branch_errors"]]
            self.assertEqual(kinds.count("HANDWRITTEN_ITER_SEARCH_IN_CHIP"), 3, data["zero_branch_errors"])

    def test_zero_branch_allows_iter_search_in_legacy_non_zero_debt(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_file(
                root / "src" / "pure.rs",
                """// @chip:circuit-pure
pub fn legacy(items: &[i32]) -> bool {
    let _a = items.iter().find(|x| **x == 1);
    let _b = items.iter_mut().position(|x| *x == 2);
    items.into_iter().any(|x| *x == 3)
}
""",
            )
            rc, data, _ = run_netlist(root, "--strict", "--enforce-zero-branch")
            self.assertEqual(rc, 0, data)
            self.assertEqual(data["zero_branch_errors"], [])

    # --- 5. zero_debt: true auto-enables all checks + missing marker ---

    def test_zero_debt_auto_enables_all_checks_and_requires_marker(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_json(
                root / ".appsdk" / "project.json",
                {
                    "zero_debt": True,
                    "skeleton": "src/skeleton",
                    "operators": "src/operators",
                    "config": "src/config",
                },
            )
            write_json(
                root / ".appsdk" / "shell-manifest.json",
                {"files": [{"path": "src/operators/shell.rs", "max_loc": 200, "allowed_effects": ["fs"], "reason": "io"}]},
            )
            write_objects_rs(root, ["Ticket"], rel="src/config/objects.rs")
            # Missing // @chip:circuit-pure marker
            write_file(root / "src" / "operators" / "logic.rs", "pub fn pure_calc() -> i32 { 1 }\n")
            # Shell file (exempt from marker, but checked for complexity)
            write_file(
                root / "src" / "operators" / "shell.rs",
                "pub fn ok_shell() -> i32 { 1 }\n",
            )
            # build.rs and test files exempt from marker
            write_file(root / "src" / "operators" / "build.rs", "fn main() {}\n")
            write_file(root / "src" / "operators" / "logic_test.rs", "fn t() {}\n")
            # Violations for sealed ontology and banned reimpl
            write_file(root / "src" / "skeleton" / "bad.rs", "// @chip:circuit-pure\npub struct Ticket { pub id: String }\npub fn find_rule() {}\n")

            # No --enforce-* or --strict flags passed; zero_debt auto-enables them.
            rc, data, _ = run_netlist(root)
            self.assertEqual(rc, 2)
            self.assertTrue(data["zero_debt"])
            self.assertEqual(
                [e["kind"] for e in data["zero_branch_errors"]],
                ["MISSING_CIRCUIT_PURE_MARKER"],
            )
            self.assertEqual(data["zero_branch_errors"][0]["file"], "src/operators/logic.rs")
            self.assertEqual(data["summary"]["sealed_ontology_errors"], 1)
            self.assertEqual(data["summary"]["banned_reimpl_errors"], 1)

            # Verify table output includes new sections
            nl_path = root / "netlist.json"
            write_json(nl_path, data)
            table_md = run_table(root, nl_path)
            self.assertIn("## Zero-Branch Errors", table_md)
            self.assertIn("## Sealed Ontology Errors", table_md)
            self.assertIn("## Banned Reimpl Errors", table_md)
            self.assertIn("Shell complexity errors:", table_md)

            # Fix violations -> passes cleanly with zero flags
            write_file(root / "src" / "operators" / "logic.rs", "// @chip:circuit-pure\npub fn pure_calc() -> i32 { 1 }\n")
            write_file(root / "src" / "skeleton" / "bad.rs", "// @chip:circuit-pure\npub struct Ticket { id: String }\n")
            rc2, data2, err2 = run_netlist(root)
            self.assertEqual(rc2, 0, f"err={err2} data={data2}")
            self.assertEqual(data2["summary"]["zero_branch_errors"], 0)
            self.assertEqual(data2["summary"]["sealed_ontology_errors"], 0)
            self.assertEqual(data2["summary"]["banned_reimpl_errors"], 0)
            self.assertEqual(data2["summary"]["shell_complexity_errors"], 0)

    # --- 6. Non-zero_debt backward compatibility ---

    def test_non_zero_debt_backward_compatible(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_json(
                root / ".appsdk" / "project.json",
                {
                    "skeleton": "src/skeleton",
                    "operators": "src/operators",
                    "config": "src/config",
                },
            )
            write_json(
                root / ".appsdk" / "shell-manifest.json",
                {"files": [{"path": "src/operators/shell.rs", "max_loc": 200, "allowed_effects": ["fs"], "reason": "io"}]},
            )
            write_objects_rs(root, ["Legacy"], rel="src/config/objects.rs")
            write_file(
                root / "src" / "operators" / "shell.rs",
                "pub fn huge(a: bool, b: bool, c: bool, d: bool, e: bool, f: bool, g: bool) { if a {} if b {} if c {} if d {} if e {} if f {} if g {} }\n",
            )
            write_file(
                root / "src" / "skeleton" / "legacy.rs",
                "#[derive(Default)]\npub struct Legacy { pub id: String }\npub fn find_rule() {}\n",
            )
            rc, data, err = run_netlist(root, "--strict")
            self.assertEqual(rc, 0, f"err={err}")
            self.assertFalse(data["zero_debt"])
            self.assertEqual(data["summary"]["shell_complexity_errors"], 0)
            self.assertEqual(data["summary"]["sealed_ontology_errors"], 0)
            self.assertEqual(data["summary"]["banned_reimpl_errors"], 0)
            self.assertEqual(data["summary"]["zero_branch_errors"], 0)


if __name__ == "__main__":
    unittest.main()
