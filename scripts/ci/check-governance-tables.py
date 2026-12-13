#!/usr/bin/env python3
"""Check live declarations and known state bypasses before behavioral review."""
import json
from pathlib import Path
import re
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
CONSUMERS = ("rust", "collab")
ENGINE_CALLS = {
    VERIFY: [("verify_cli", "execute", "VERIFY_STEPS")],
    "rust/src/operators/requirements.rs": [("requirements_apply", "execute", "&ApplyContext::STEPS")],
    REQUIREMENTS: [
        ("parse_request", "find_rule", "TOOLS"),
        ("parse_request", "authorize", "PERMISSIONS"),
        ("next_revision", "transition", "TRANSITIONS"),
        ("ownership", "find_rule", "RELATIONS"),
        ("object", "find_rule", "OBJECTS"),
    ],
    "rust/src/operators/communication/bug_update.rs": [
        ("rule", "find_rule", "UPDATES"),
        ("authorize", "decide", "PERMISSIONS"),
        ("notify_reactivation", "find_rule", "REACTIVATION"),
    ],
    "collab/src/skeleton/server/work_assignment.rs": [
        ("ticket_binding_recovery_events", "find_rule", "phases"),
        ("binding_recovery_eligible", "eval_deny_guards", "facts"),
        ("recovery_transition", "transition", "BINDING_RECOVERY_TRANSITIONS"),
    ],
}


def read_report(*command):
    result = subprocess.run(command, cwd=ROOT, capture_output=True, text=True, timeout=60)
    if result.returncode:
        raise ValueError(result.stderr.strip() or result.stdout.strip() or f"exit {result.returncode}")
    return json.loads(result.stdout)


def engine_source():
    sources = {}
    for consumer in CONSUMERS:
        manifest = f"{consumer}/Cargo.toml"
        graph = read_report("cargo", "metadata", "--locked", "--format-version", "1",
                            "--manifest-path", manifest)
        resolve = graph["resolve"]
        root, = (node for node in resolve["nodes"] if node["id"] == resolve["root"])
        edges = [dep for dep in root["deps"] if dep["name"] == "table_engine"
                 and any(kind["kind"] is None and kind["target"] is None
                         for kind in dep["dep_kinds"])]
        engines = [pkg for pkg in graph["packages"] if pkg["name"] == "appsdk-table-engine"]
        if len(edges) != 1 or len(engines) != 1 or engines[0]["id"] != edges[0]["pkg"]:
            raise ValueError(f"{manifest}: expected one direct table_engine -> appsdk-table-engine")
        source = engines[0]["source"]
        pin = re.fullmatch(r"git\+https://github\.com/Jasonzhangf/routecodex(?:\.git)?"
                           r"\?rev=([0-9a-f]{7,40})#([0-9a-f]{40})", source or "")
        if not pin or not pin[2].startswith(pin[1]):
            raise ValueError(f"{manifest}: expected RouteCodex git rev matching resolved commit")
        sources[consumer] = source
    if len(set(sources.values())) != 1:
        raise ValueError(f"table_engine sources differ: {sources}")
    print(f"table_engine: {sources}")


def local_engines():
    for consumer in CONSUMERS:
        for path in (ROOT / consumer / "src").rglob("*.rs"):
            if path.name == "table_engine.rs" or path.parent.name == "table_engine":
                raise ValueError(f"{path.relative_to(ROOT)}: local table_engine")
            text = path.read_text()
            if re.search(r"\bmod\s+table_engine\b|\bas\s+table_engine\b|\bcrate::table_engine\b", text):
                raise ValueError(f"{path.relative_to(ROOT)}: local table_engine reference")


def engine_calls():
    for path, calls in ENGINE_CALLS.items():
        lines = (ROOT / path).read_text().splitlines(keepends=True)
        symbols = sorted({method for _, method, _ in calls})
        report = read_report(Path.home() / ".local/bin/nn-code", "symbols", "--db-path", ":memory:",
                             "--repo", ROOT, "--scope", path, "--language", "rust",
                             "--symbol", ",".join(symbols))
        observed = set()
        for item in report.get("results", [report]):
            if item["status"] != "achieved" or item["gaps"]:
                raise ValueError(f"{path}: {item['symbol']} {item['gaps']}")
            for ref in item["verifiedMatches"]:
                if ref["kind"] != "call_reference":
                    continue
                line, col = ref["line"] - 1, ref["col"] - 1
                if not re.search(r"(?<![\w:])table_engine::$", lines[line][:col]):
                    continue
                call = "".join(lines[line:])[col:]
                arg = re.match(r"\w+\s*\(\s*(&?[\w:]+)\s*,", call)
                if item["symbol"] == "eval_deny_guards":
                    arg = re.match(r"eval_deny_guards\s*\(\s*(facts)\s*,\s*BINDING_RECOVERY_REQUIREMENTS\s*\)", call)
                if arg:
                    observed.add((ref["caller"], item["symbol"], arg[1]))
        missing = {(caller, method, arg) for caller, method, arg in calls
                   if not any(actual_caller == caller and actual_method == method
                              and actual_arg.lstrip("&") == arg.lstrip("&")
                              for actual_caller, actual_method, actual_arg in observed)}
        if missing:
            raise ValueError(f"{path}: missing table_engine calls {sorted(missing)}")
        print(f"{path}: {calls}")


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
    for check in (engine_source, local_engines, engine_calls, requirements, verify_steps, state_patterns):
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
