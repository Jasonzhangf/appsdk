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
MODEL = "rust/src/config/ontology.rs"
VERIFY = "rust/src/operators/verify.rs"
GOVERNED = (
    "rust/src/operators/requirements.rs", REQUIREMENTS, VERIFY,
    "rust/src/operators/verify/empirical_policy.rs",
    "rust/src/operators/verify/reuse_policy.rs",
    "rust/src/operators/verify/bloat_policy.rs",
    "rust/src/skeleton/project.rs", "rust/src/skeleton/command_invocation.rs",
)
STEPS = ("load_project", "check_contract", "check_layout", "check_ledger", "check_verification", "check_reuse", "check_bloat", "produce_receipt")
CONSUMERS = ("rust", "dagpipe")
ENGINE_CALLS = {
    "rust/src/operators/requirements.rs": [("requirements_cli", "find_rule", "ACTIONS")],
    "rust/src/operators/catalog.rs": [("catalog_cli", "find_rule", "ACTIONS")],
    "rust/src/operators/dagpipe/mod.rs": [("run_cli", "find_rule", "ACTIONS")],
    "rust/src/operators/memory/cli.rs": [("select", "find_rule", "rules")],
    "dagpipe/src/catalog.rs": [("resolve", "find_rule", "rows")],
    "dagpipe/src/ontology/index.rs": [("compile", "find_rule", "bucket")],
    "dagpipe/src/ontology.rs": [("run", "execute", "steps"),
                                ("load", "find_rule", "relations"),
                                ("object", "find_rule", "objects")],
    "dagpipe/src/ontology/chips.rs": [("run", "execute", "steps")],
    "dagpipe/src/ontology/operators.rs": [
        ("pla_unique", "decide", "rows"),
        ("pla_ordered", "decide", "rows"),
        ("lookup_unique", "find_rule", "rows"),
        ("source_fallback", "decide", "rows"),
        ("map_key_or", "find_rule", "rows"),
        ("dispatch_ordered", "decide", "rows"),
        ("ordered_rule_decide", "decide", "rows"),
        ("lookup_ordered", "decide", "rows"),
        ("range_bucket_lut", "find_rule", "rows"),
        ("contains_key", "find_rule", "rows"),
        ("enabled_key", "find_rule", "rows"),
        ("lookup_value", "find_rule", "rows"),
        ("lookup_key", "find_rule", "rows"),
        ("decide_flag_row", "find_rule", "rows"),
        ("fold_lanes", "find_rule", "rows"),
        ("keyed_diff_status_letter", "find_rule", "ROWS"),
        ("retry_backoff_fold", "find_rule", "rows"),
        ("prefix_route_lut", "find_rule", "rows"),
        ("image_mime_for_ext", "find_rule", "ROWS"),
        ("transition_reduce", "find_rule", "rows"),
        ("canonical_key", "find_rule", "aliases"),
        ("select_tier", "find_rule", "rows"),
    ],
    REQUIREMENTS: [
        ("parse_request", "find_rule", "TOOLS"),
        ("parse_request", "authorize", "PERMISSIONS"),
    ],
    "rust/src/operators/communication/bug_update.rs": [
        ("rule", "find_rule", "UPDATES"),
        ("authorize", "decide", "PERMISSIONS"),
        ("notify_reactivation", "find_rule", "REACTIVATION"),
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


def _strip_rust_noise(line):
    out = []
    i = 0
    n = len(line)
    in_str = False
    while i < n:
        ch = line[i]
        nxt = line[i + 1] if i + 1 < n else ""
        if in_str:
            if ch == "\\":
                i += 2
                continue
            if ch == '"':
                in_str = False
            i += 1
            continue
        if ch == "/" and nxt == "/":
            break
        if ch == '"':
            in_str = True
            i += 1
            continue
        if ch == "'":
            if nxt == "\\":
                close = line.find("'", i + 3)
                if close != -1 and close - i <= 6:
                    i = close + 1
                    continue
            elif i + 2 < n and line[i + 2] == "'":
                i += 3
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def enclosing_rust_fn(lines, target_line_idx):
    fn_re = re.compile(
        r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+([A-Za-z_]\w*)\b"
    )
    depth = 0
    paren_depth = 0
    bracket_depth = 0
    stack = []
    pending_fn = None
    for idx in range(target_line_idx + 1):
        clean = _strip_rust_noise(lines[idx])
        m = fn_re.match(clean)
        if m:
            pending_fn = m.group(1)
        for ch in clean:
            if ch == "(":
                paren_depth += 1
            elif ch == ")":
                paren_depth = max(0, paren_depth - 1)
            elif ch == "[":
                bracket_depth += 1
            elif ch == "]":
                bracket_depth = max(0, bracket_depth - 1)
            elif ch == "{":
                depth += 1
                if pending_fn is not None and paren_depth == 0 and bracket_depth == 0:
                    stack.append((depth, pending_fn))
                    pending_fn = None
            elif ch == "}":
                while stack and stack[-1][0] == depth:
                    stack.pop()
                depth = max(0, depth - 1)
            elif ch == ";" and pending_fn is not None and paren_depth == 0 and bracket_depth == 0:
                pending_fn = None
    return stack[-1][1] if stack else None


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
                if arg:
                    caller = ref["caller"] or enclosing_rust_fn(lines, line)
                    observed.add((caller, item["symbol"], arg[1]))
        missing = {(caller, method, arg) for caller, method, arg in calls
                   if not any(actual_caller == caller and actual_method == method
                              and actual_arg.lstrip("&") == arg.lstrip("&")
                              for actual_caller, actual_method, actual_arg in observed)}
        if missing:
            raise ValueError(f"{path}: missing table_engine calls {sorted(missing)}")
        print(f"{path}: {calls}")


def requirements():
    report = read_report(sys.executable, TABLE_TOOL, "extract", "--root", ROOT,
                         "--paths", f"{MODEL},{REQUIREMENTS}", "--strict", "--json")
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


def references(path, symbols):
    report = read_report(Path.home() / ".local/bin/nn-code", "symbols", "--db-path", ":memory:", "--repo", ROOT,
                         "--scope", path, "--language", "rust", "--symbol", ",".join(symbols))
    matches = {}
    for item in report.get("results", [report]):
        if item["status"] != "achieved" or item["gaps"]:
            raise ValueError(f"{item['symbol']}: {item['status']} {item['gaps']}")
        matches[item["symbol"]] = item["verifiedMatches"]
    return matches


def verify_steps():
    for path, calls in (
        (MODEL, {"load": "Ontology::load(OBJECTS, RELATIONS)"}),
        (REQUIREMENTS, {"relation": 'model.relation("Project", "owns", "Requirement")',
                        "bind": "Ownership::bind(relation.from, relation.rule, relation.to)",
                        "transitions": 'model.transitions("Requirement", TRANSITIONS)',
                        "transition": ".transition(state, self.tool.op, &versions)"}),
        ("rust/src/skeleton/mod.rs", {"resolve": "routes.resolve(key)", "catalog":"let routes = catalog()?",
                                     "bind_command":"bind_command(argv.into_iter().peekable(),",
                                     "bind": "Catalog::bind(COMMANDS, crate::config::ontology::model()?", "invoke": "row.invoke(args)"}),
        ("rust/src/operators/goal/dispatch.rs", {"bind_command": "bind_command(args, |key| ctx.spec.routes.get(key))"}),
        ("dagpipe/src/catalog.rs", {"bind": "row.bind(model)?", "compile_index": "compile_index(&keys,"}),
        ("rust/src/operators/communication/store_events.rs", {"OPERATION_RULES":"let rows = OPERATION_RULES",
            "actions":'.actions("Communication", &rows)', "get":"ops.get(op)"}),
        ("rust/src/operators/memory/governance.rs", {"actions":"model.actions(edge.to.object, POLICY)",
            "check_count":"c.project.check_count(current.len())"}),
        ("rust/src/operators/goal/state.rs", {"transitions":"model.transitions(name, DEADLINES)",
            "actions":"model.actions(name, &cancel)"}),
    ):
        refs = references(path, calls)
        lines = (ROOT / path).read_text().splitlines()
        for symbol, call in calls.items():
            kind = "reference" if symbol == "OPERATION_RULES" else "call_reference"
            if not any(r["kind"] == kind and call in lines[r["line"]-1]
                       for r in refs[symbol]):
                raise ValueError(f"{path}: missing {call}")
    # Ensure pure policy circuits route through lut::pla_unique (not just unit tests).
    for policy_path, caller_name in (
        ("rust/src/operators/verify/empirical_policy.rs", "evaluate_empirical"),
        ("rust/src/operators/verify/reuse_policy.rs", "evaluate_reuse"),
        ("rust/src/operators/verify/bloat_policy.rs", "evaluate_bloat"),
    ):
        ep_lines = (ROOT / policy_path).read_text().splitlines()
        ep_refs = references(policy_path, ("pla_unique",))
        if not any(r["kind"] == "call_reference" and r["caller"] == caller_name
                   and "lut::pla_unique(" in ep_lines[r["line"]-1]
                   for r in ep_refs["pla_unique"]):
            raise ValueError(f"{policy_path}: {caller_name} missing lut::pla_unique(")
    # Check actual function references and ARC wiring, independent of row order.
    for path, caller, names, ports, effects in (
        ("rust/src/skeleton/mod.rs", "pipeline", ("resolve", "invoke"), ("argv", "bound", "result"), ("Pure","External")),
        ("rust/src/operators/init.rs", "pipeline", ("prepare", "validate", "write_files", "produce_receipt"),
         ("request", "prepared", "checked", "written", "receipt"), ("Read","Read","Write","Pure")),
        (VERIFY, "pipeline", STEPS, ("request", "loaded", "contract_checked", "layout_checked", "ledger_checked", "verification_checked", "reuse_checked", "bloat_checked", "receipt"), ("Read",)*7 + ("Pure",)),
        (REQUIREMENTS, "pipeline", ("load_request", "admit_request", "decide_request",
         "lock_candidate", "recheck_candidate", "commit_change"),
         ("input", "loaded", "admitted", "pending", "locked", "approved", "receipt"), ("Read","Pure","Pure","Write","Read","Write")),
    ):
        refs = references(path, ("bind_chips", *names))
        lines = (ROOT / path).read_text().splitlines()
        starts = [r["line"] for r in refs["bind_chips"]
                  if r["kind"] == "call_reference" and r["caller"] == caller]
        if len(starts) != 1:
            raise ValueError(f"{caller}: expected one DAGPipe binding")
        for name, src, dst, effect in zip(names, ports[:-1], ports[1:], effects, strict=True):
            hits = [r for r in refs[name] if r["kind"] == "reference" and r["caller"] == caller]
            if len(hits) != 1:
                raise ValueError(f"{caller}: expected one binding for {name}")
            ref = hits[0]
            prefix = "\n".join(lines[starts[0]-1:ref["line"]-1] + [lines[ref["line"]-1][:ref["col"]-1]])
            if not re.search(rf'Chip::new\(\s*"{name}",\s*"{src}",\s*"{dst}",\s*Effect::{effect},\s*$', prefix):
                raise ValueError(f"{caller}: incorrect ports or effect for {name}")
    for path, caller, chips in (
        ("rust/src/skeleton/mod.rs", "dispatch", ("resolve","invoke")),
        (VERIFY, "verify_cli", STEPS),
        ("rust/src/operators/init.rs","run", ("prepare","validate","write_files","produce_receipt")),
        ("rust/src/operators/requirements.rs", "requirements_apply",
         ("load_request","admit_request","decide_request","lock_candidate","recheck_candidate","commit_change")),
    ):
        lines = (ROOT / path).read_text().splitlines()
        refs = references(path, ("run", *chips))
        for chip in chips:
            if any(r["caller"] == caller and r["kind"] == "call_reference" for r in refs[chip]):
                raise ValueError(f"{caller}: direct call to {chip} bypasses pipeline")
        if not any(r["kind"] == "call_reference" and r["caller"] == caller and
                   lines[r["line"]-1][:r["col"]-1].endswith("pipeline.")
                   for r in refs["run"]):
            raise ValueError(f"{caller}: missing pipeline.run")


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


def table_standard():
    report = read_report(sys.executable, TABLE_TOOL, "check-standard", "--root", ROOT, "--json")
    if report["ok"] is not True or report["findings"]:
        details = [f"{f['code']} {f['target']}: {f['detail']}" for f in report["findings"]]
        raise ValueError("\n".join(details))


def main():
    incomplete = []
    for check in (engine_source, local_engines, engine_calls, requirements, verify_steps, state_patterns, table_standard):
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
