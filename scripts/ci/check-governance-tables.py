#!/usr/bin/env python3
"""Check live declarations and known state bypasses before behavioral review."""
import json
from pathlib import Path
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[2]
TABLE_TOOL = Path.home() / ".agents/skills/table-driven-architecture/scripts/table_tool.py"
REQUIREMENTS = "rust/src/operators/requirements/tables.rs"
VERIFY = "rust/src/operators/verify.rs"
GOVERNED = (
    "rust/src/operators/requirements.rs", REQUIREMENTS, VERIFY,
    "rust/src/skeleton/project.rs", "rust/src/skeleton/command_invocation.rs",
)
STEPS = ("load_project", "check_contract", "check_layout", "produce_receipt")


def read_report(*command):
    result = subprocess.run(command, cwd=ROOT, capture_output=True, text=True, timeout=60)
    if result.returncode:
        raise ValueError(result.stderr.strip() or result.stdout.strip() or f"exit {result.returncode}")
    return json.loads(result.stdout)


def requirements():
    report = read_report(sys.executable, TABLE_TOOL, "extract", "--root", ROOT,
                         "--paths", REQUIREMENTS, "--strict", "--json")
    if report["ok"] is not True or report["parseErrors"]:
        raise ValueError(report["parseErrors"])
    tables = report["tables"]
    for kind in ("objects", "relations", "transitions", "permissions", "protocols"):
        if not tables.get(kind):
            raise ValueError(f"{REQUIREMENTS}: missing {kind}")
    routed = {row["TargetOp"] for row in tables["protocols"]}
    allowed = {row["Target"] for row in tables["permissions"] if row["Effect"] == "allow"}
    transitions = {row["Op"] for row in tables["transitions"]}
    if routed != allowed or routed != transitions | {"Cancel"}:
        raise ValueError(f"operation mismatch: routes={routed}, permissions={allowed}, transitions={transitions}")
    print(f"{REQUIREMENTS}: {report['counts']}")


def verify_steps():
    # The live extractor does not parse Rust slices of function pointers.
    # Use symbol locations to distinguish references in the slice from unrelated uses.
    # The reviewer runs read-only. Keep this query's SQLite writes in memory.
    report = read_report(Path.home() / ".local/bin/nn-code", "symbols", "--db-path", ":memory:", "--repo", ROOT,
                         "--scope", VERIFY, "--language", "rust",
                         "--symbol", ",".join(("VERIFY_STEPS", *STEPS)))
    matches = {}
    for item in report["results"]:
        if item["status"] != "achieved" or item["gaps"]:
            raise ValueError(f"{item['symbol']}: {item['status']} {item['gaps']}")
        matches[item["symbol"]] = item["verifiedMatches"]
    refs = matches["VERIFY_STEPS"]
    if not any(r["kind"] == "reference" and r["caller"] == "verify_cli" for r in refs):
        raise ValueError("verify_cli missing VERIFY_STEPS reference")
    declarations = [r["line"] for r in refs if r["kind"] == "declaration"]
    if len(declarations) != 1:
        raise ValueError(f"expected a unique VERIFY_STEPS declaration, found {declarations}")
    start = declarations[0]
    lines = (ROOT / VERIFY).read_text().splitlines()
    end = next((i for i in range(start, len(lines) + 1) if ";" in lines[i - 1]), None)
    if end is None:
        raise ValueError("unterminated VERIFY_STEPS")
    previous = (0, 0)
    for name in STEPS:
        positions = [(r["line"], r["col"]) for r in matches[name]
                     if r["kind"] == "reference" and start <= r["line"] <= end]
        if len(positions) != 1 or positions[0] <= previous:
            raise ValueError(f"VERIFY_STEPS missing, repeated or out of order: {name}")
        previous = positions[0]
    print(f"{VERIFY}:{start}: {' -> '.join(STEPS)}")


def state_patterns():
    report = read_report(sys.executable, TABLE_TOOL, "audit", "--root", ROOT,
                         "--live", "--check-code", "--strict", "--json")
    if report["ok"] is not True or report["errors"]:
        raise ValueError(report["errors"])
    unresolved = []
    for finding in report["warnings"]:
        path = finding["target"].split(":", 1)[0]
        message = f"{finding['code']} {finding['target']}: {finding['detail']}"
        governed = path in GOVERNED or path.startswith("rust/src/operators/requirements/")
        if governed and finding["code"] in {"WILD_STATE_WRITE", "WILD_STATE_BRANCH"}:
            unresolved.append(message)
        else:
            print(f"Review separately: {message}")
    if unresolved:
        raise ValueError("\n".join(unresolved))


def main():
    incomplete = []
    for check in (requirements, verify_steps, state_patterns):
        try:
            check()
        except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
            incomplete.append(f"[{check.__name__}] {error}")
    if incomplete:
        sys.exit("Governance audit incomplete. Merge blocked.\n" + "\n".join(incomplete)
                 + "\nResolve these evidence gaps and rerun scripts/ci/check-governance-tables.py.")
    print("Source tables and state patterns passed. Review actual writes and public CLI results separately.")


if __name__ == "__main__":
    main()
