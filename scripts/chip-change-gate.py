#!/usr/bin/env python3
"""AppSDK static-to-dynamic chip change gate.

Binds every chip, circuit wiring, table, ontology, or sealed-WASM modification
to an auditable Red-Bug-Green lifecycle:
1. `record-repro`: prove whitebox AND blackbox reproduction both fail (red) before change
2. `bind-bug`: bind an explicit `bug_id` and `root_cause_layer` to the red receipt
3. `verify-fix`: re-run whitebox AND blackbox checks (green) + `chip-netlist build --strict`
4. `check`: dynamically resolve touched chip/table files from `chip-netlist`'s live
   `file_index` and enforce verified receipt, bug ID, coverage, and zero topology errors.
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
from typing import Any

RECEIPT_SCHEMA = "appsdk-chip-change-receipt/v1"
ROOT_CAUSE_LAYERS = (
    "ontology",
    "fsm_transition",
    "permission",
    "cold_table",
    "chip_operator",
    "circuit_wiring",
)
BUG_ID_RE = re.compile(r"^(?:BUG|bug|Bug)-[A-Za-z0-9._-]+$")


def utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def resolve_chip_netlist_cmd() -> list[str]:
    here = Path(__file__).resolve().parent
    sibling_bin = here / "chip-netlist"
    if sibling_bin.is_file() and os_access_exec(sibling_bin):
        return [str(sibling_bin)]
    sibling_py = here / "chip-netlist.py"
    if sibling_py.is_file():
        return [sys.executable, str(sibling_py)]
    for name in ("chip-netlist", "chip-netlist.py"):
        found = shutil.which(name)
        if found:
            return [found] if not found.endswith(".py") else [sys.executable, found]
    raise RuntimeError("unable to locate chip-netlist alongside script or in PATH")


def os_access_exec(path: Path) -> bool:
    import os

    return os.access(path, os.X_OK)


def run_shell_cmd(cmd: str, root: Path) -> dict[str, Any]:
    proc = subprocess.run(
        ["bash", "-lc", cmd],
        cwd=str(root),
        capture_output=True,
        text=True,
        check=False,
    )
    return {
        "cmd": cmd,
        "exit_code": proc.returncode,
        "stdout_tail": proc.stdout[-1200:],
        "stderr_tail": proc.stderr[-1200:],
        "ran_at": utc_now(),
    }


def run_netlist_build(
    root: Path,
    strict: bool = False,
    require_registry: bool = False,
    enforce_reuse: bool = False,
    enforce_zero_branch: bool = False,
) -> tuple[int, dict[str, Any]]:
    base = resolve_chip_netlist_cmd()
    cmd = [*base, "build", "--root", str(root)]
    if strict:
        cmd.append("--strict")
    if require_registry:
        cmd.append("--require-registry")
    if enforce_reuse:
        cmd.append("--enforce-reuse")
    if enforce_zero_branch:
        cmd.append("--enforce-zero-branch")
    proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
    if not proc.stdout.strip():
        raise RuntimeError(
            f"chip-netlist build returned empty output (exit {proc.returncode}): {proc.stderr.strip()}"
        )
    data = json.loads(proc.stdout)
    return proc.returncode, data


def normalize_rel(root: Path, item: str) -> str:
    p = Path(item)
    if p.is_absolute():
        try:
            return p.resolve().relative_to(root.resolve()).as_posix()
        except ValueError:
            return p.as_posix()
    return item.lstrip("./").replace("\\", "/")


def git_changed_files(root: Path, mode: str, rev_range: str | None) -> list[str]:
    if mode == "staged":
        args = ["git", "diff", "--cached", "--name-only", "--diff-filter=ACMRTUXB"]
    elif mode == "range":
        assert rev_range is not None
        args = ["git", "diff", "--name-only", "--diff-filter=ACMRTUXB", rev_range]
    else:
        args = ["git", "status", "--porcelain"]
    proc = subprocess.run(args, cwd=str(root), capture_output=True, text=True, check=False)
    if proc.returncode != 0:
        raise RuntimeError(f"git command failed ({' '.join(args)}): {proc.stderr.strip()}")
    if mode in ("staged", "range"):
        return sorted({normalize_rel(root, line.strip()) for line in proc.stdout.splitlines() if line.strip()})
    out: set[str] = set()
    for line in proc.stdout.splitlines():
        if len(line) >= 4:
            raw_path = line[3:].strip()
            if " -> " in raw_path:
                raw_path = raw_path.split(" -> ", 1)[1].strip()
            out.add(normalize_rel(root, raw_path))
    return sorted(out)


def load_receipt(path: Path) -> dict[str, Any]:
    if not path.is_file():
        raise RuntimeError(f"receipt file does not exist: {path}")
    data = json.loads(path.read_text(encoding="utf-8"))
    if data.get("schema") != RECEIPT_SCHEMA:
        raise RuntimeError(f"invalid receipt schema: expected {RECEIPT_SCHEMA}, got {data.get('schema')}")
    return data


def save_receipt(path: Path, data: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def cmd_record_repro(args: argparse.Namespace) -> int:
    root = Path(args.root).resolve()
    wb = run_shell_cmd(args.whitebox_cmd, root)
    bb = run_shell_cmd(args.blackbox_cmd, root)
    if wb["exit_code"] == 0 or bb["exit_code"] == 0:
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "RED_REPRO_REQUIRED",
                    "detail": "both --whitebox-cmd and --blackbox-cmd must fail (exit != 0) before bug binding",
                    "whitebox_exit": wb["exit_code"],
                    "blackbox_exit": bb["exit_code"],
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2

    files = [normalize_rel(root, f) for f in (args.files or [])]
    receipt: dict[str, Any] = {
        "schema": RECEIPT_SCHEMA,
        "repo_root": str(root),
        "phase": "repro_red",
        "bug_id": None,
        "root_cause_layer": None,
        "covered_files": sorted(set(files)),
        "whitebox_repro": wb,
        "blackbox_repro": bb,
        "whitebox_green": None,
        "blackbox_green": None,
        "netlist_summary": None,
        "updated_at": utc_now(),
    }
    save_receipt(Path(args.receipt).resolve(), receipt)
    sys.stdout.write(json.dumps(receipt, indent=2, ensure_ascii=False) + "\n")
    return 0


def cmd_bind_bug(args: argparse.Namespace) -> int:
    receipt_path = Path(args.receipt).resolve()
    receipt = load_receipt(receipt_path)
    if receipt.get("phase") not in ("repro_red", "bug_bound"):
        raise RuntimeError(f"cannot bind bug from phase '{receipt.get('phase')}'; record-repro must run first")

    wb = receipt.get("whitebox_repro") or {}
    bb = receipt.get("blackbox_repro") or {}
    if wb.get("exit_code", 0) == 0 or bb.get("exit_code", 0) == 0:
        raise RuntimeError("receipt does not contain valid red whitebox + blackbox reproduction")

    if not BUG_ID_RE.match(args.bug_id):
        raise RuntimeError(f"invalid --bug-id '{args.bug_id}' (expected e.g. BUG-0001)")
    if args.root_cause_layer not in ROOT_CAUSE_LAYERS:
        raise RuntimeError(f"invalid --root-cause-layer '{args.root_cause_layer}'")

    receipt["bug_id"] = args.bug_id
    receipt["root_cause_layer"] = args.root_cause_layer
    receipt["phase"] = "bug_bound"
    receipt["bug_bound_at"] = utc_now()
    receipt["updated_at"] = utc_now()
    save_receipt(receipt_path, receipt)
    sys.stdout.write(json.dumps(receipt, indent=2, ensure_ascii=False) + "\n")
    return 0


def cmd_verify_fix(args: argparse.Namespace) -> int:
    root = Path(args.root).resolve()
    receipt_path = Path(args.receipt).resolve()
    receipt = load_receipt(receipt_path)

    if receipt.get("phase") not in ("bug_bound", "verified_green") or not receipt.get("bug_id"):
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "BUG_BINDING_REQUIRED",
                    "detail": "receipt must be at phase 'bug_bound' with valid bug_id before verify-fix",
                    "phase": receipt.get("phase"),
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2

    wb_green = run_shell_cmd(args.whitebox_cmd, root)
    bb_green = run_shell_cmd(args.blackbox_cmd, root)
    if wb_green["exit_code"] != 0 or bb_green["exit_code"] != 0:
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "GREEN_VERIFICATION_FAILED",
                    "detail": "both --whitebox-cmd and --blackbox-cmd must exit 0 after fix",
                    "whitebox_exit": wb_green["exit_code"],
                    "blackbox_exit": bb_green["exit_code"],
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2

    nl_rc, netlist = run_netlist_build(
        root,
        strict=True,
        require_registry=args.require_registry,
        enforce_reuse=args.enforce_reuse,
        enforce_zero_branch=args.enforce_zero_branch,
    )
    if netlist.get("topology_errors"):
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "NETLIST_TOPOLOGY_ERROR",
                    "topology_errors": netlist.get("topology_errors", []),
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2
    if args.require_registry and netlist.get("registry_errors"):
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "REGISTRY_GATE_FAILED",
                    "registry_errors": netlist.get("registry_errors", []),
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2
    if args.enforce_reuse and netlist.get("reuse_errors"):
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "REUSE_GATE_FAILED",
                    "reuse_errors": netlist.get("reuse_errors", []),
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2
    if args.enforce_zero_branch and netlist.get("zero_branch_errors"):
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "ZERO_BRANCH_GATE_FAILED",
                    "zero_branch_errors": netlist.get("zero_branch_errors", []),
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2
    if nl_rc != 0:
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "NETLIST_GATE_FAILED",
                    "summary": netlist.get("summary"),
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2

    covered = set(receipt.get("covered_files") or [])
    if args.files:
        covered.update(normalize_rel(root, f) for f in args.files)
    else:
        try:
            covered.update(git_changed_files(root, "working", None))
        except RuntimeError:
            pass

    receipt["covered_files"] = sorted(covered)
    receipt["whitebox_green"] = wb_green
    receipt["blackbox_green"] = bb_green
    receipt["netlist_summary"] = netlist.get("summary")
    receipt["phase"] = "verified_green"
    receipt["verified_at"] = utc_now()
    receipt["updated_at"] = utc_now()
    save_receipt(receipt_path, receipt)
    sys.stdout.write(json.dumps(receipt, indent=2, ensure_ascii=False) + "\n")
    return 0


def cmd_check(args: argparse.Namespace) -> int:
    root = Path(args.root).resolve()
    nl_rc, netlist = run_netlist_build(
        root,
        strict=False,
        require_registry=args.require_registry,
        enforce_reuse=args.enforce_reuse,
        enforce_zero_branch=args.enforce_zero_branch,
    )
    file_index: dict[str, Any] = netlist.get("file_index", {})

    if args.files is not None:
        changed = [normalize_rel(root, f) for f in args.files]
    elif args.staged:
        changed = git_changed_files(root, "staged", None)
    elif args.range:
        changed = git_changed_files(root, "range", args.range)
    else:
        changed = git_changed_files(root, "staged", None)

    touched_chip_files = [f for f in changed if f in file_index]
    if not touched_chip_files:
        sys.stdout.write(
            json.dumps(
                {
                    "ok": True,
                    "gate": "pass_non_chip",
                    "changed_files": changed,
                    "touched_chip_files": [],
                    "netlist_summary": netlist.get("summary"),
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 0

    if netlist.get("topology_errors"):
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "NETLIST_TOPOLOGY_ERROR",
                    "touched_chip_files": touched_chip_files,
                    "topology_errors": netlist.get("topology_errors", []),
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2
    if args.require_registry and netlist.get("registry_errors"):
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "REGISTRY_GATE_FAILED",
                    "touched_chip_files": touched_chip_files,
                    "registry_errors": netlist.get("registry_errors", []),
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2
    if args.enforce_reuse and netlist.get("reuse_errors"):
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "REUSE_GATE_FAILED",
                    "touched_chip_files": touched_chip_files,
                    "reuse_errors": netlist.get("reuse_errors", []),
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2
    if args.enforce_zero_branch and netlist.get("zero_branch_errors"):
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "ZERO_BRANCH_GATE_FAILED",
                    "touched_chip_files": touched_chip_files,
                    "zero_branch_errors": netlist.get("zero_branch_errors", []),
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2
    if nl_rc != 0:
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "NETLIST_GATE_FAILED",
                    "touched_chip_files": touched_chip_files,
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2

    if not args.receipt:
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "RECEIPT_REQUIRED",
                    "detail": "changes touch chip/table/ontology files in netlist file_index; --receipt is required",
                    "touched_chip_files": touched_chip_files,
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2

    receipt = load_receipt(Path(args.receipt).resolve())
    if receipt.get("phase") != "verified_green":
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "RECEIPT_NOT_VERIFIED",
                    "phase": receipt.get("phase"),
                    "touched_chip_files": touched_chip_files,
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2

    bug_id = str(receipt.get("bug_id") or "")
    layer = str(receipt.get("root_cause_layer") or "")
    if not BUG_ID_RE.match(bug_id) or layer not in ROOT_CAUSE_LAYERS:
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "INVALID_BUG_METADATA",
                    "bug_id": bug_id,
                    "root_cause_layer": layer,
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2

    wb_red = receipt.get("whitebox_repro") or {}
    bb_red = receipt.get("blackbox_repro") or {}
    wb_green = receipt.get("whitebox_green") or {}
    bb_green = receipt.get("blackbox_green") or {}
    if (
        wb_red.get("exit_code", 0) == 0
        or bb_red.get("exit_code", 0) == 0
        or wb_green.get("exit_code", 1) != 0
        or bb_green.get("exit_code", 1) != 0
    ):
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "INCOMPLETE_REPRO_OR_VERIFICATION",
                    "detail": "receipt must show both whitebox & blackbox RED (exit != 0) and GREEN (exit == 0)",
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2

    covered = set(receipt.get("covered_files") or [])
    uncovered = [f for f in touched_chip_files if f not in covered]
    if uncovered:
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "UNCOVERED_CHIP_FILES",
                    "uncovered": uncovered,
                    "covered_files": sorted(covered),
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2

    commit_msg = args.commit_msg or ""
    if args.commit_msg_file:
        commit_msg = Path(args.commit_msg_file).read_text(encoding="utf-8", errors="replace")
    if (args.commit_msg is not None or args.commit_msg_file is not None) and bug_id not in commit_msg:
        sys.stderr.write(
            json.dumps(
                {
                    "ok": False,
                    "error": "COMMIT_MSG_MISSING_BUG_ID",
                    "bug_id": bug_id,
                },
                indent=2,
                ensure_ascii=False,
            )
            + "\n"
        )
        return 2

    if args.run_live:
        live_wb = run_shell_cmd(str(wb_green.get("cmd", "")), root)
        live_bb = run_shell_cmd(str(bb_green.get("cmd", "")), root)
        if live_wb["exit_code"] != 0 or live_bb["exit_code"] != 0:
            sys.stderr.write(
                json.dumps(
                    {
                        "ok": False,
                        "error": "LIVE_REGRESSION_FAILED",
                        "whitebox_exit": live_wb["exit_code"],
                        "blackbox_exit": live_bb["exit_code"],
                    },
                    indent=2,
                    ensure_ascii=False,
                )
                + "\n"
            )
            return 2

    sys.stdout.write(
        json.dumps(
            {
                "ok": True,
                "gate": "pass_chip_verified",
                "bug_id": bug_id,
                "root_cause_layer": layer,
                "touched_chip_files": touched_chip_files,
                "netlist_summary": netlist.get("summary"),
            },
            indent=2,
            ensure_ascii=False,
        )
        + "\n"
    )
    return 0


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(prog="chip-change-gate", description="AppSDK bug-bound chip change gate")
    sub = p.add_subparsers(dest="cmd", required=True)

    p_repro = sub.add_parser("record-repro")
    p_repro.add_argument("--root", default=".")
    p_repro.add_argument("--receipt", required=True)
    p_repro.add_argument("--whitebox-cmd", required=True)
    p_repro.add_argument("--blackbox-cmd", required=True)
    p_repro.add_argument("--files", nargs="*")

    p_bind = sub.add_parser("bind-bug")
    p_bind.add_argument("--root", default=".")
    p_bind.add_argument("--receipt", required=True)
    p_bind.add_argument("--bug-id", required=True)
    p_bind.add_argument("--root-cause-layer", required=True, choices=ROOT_CAUSE_LAYERS)

    p_ver = sub.add_parser("verify-fix")
    p_ver.add_argument("--root", default=".")
    p_ver.add_argument("--receipt", required=True)
    p_ver.add_argument("--whitebox-cmd", required=True)
    p_ver.add_argument("--blackbox-cmd", required=True)
    p_ver.add_argument("--files", nargs="*")
    p_ver.add_argument("--require-registry", action="store_true")
    p_ver.add_argument("--enforce-reuse", action="store_true")
    p_ver.add_argument("--enforce-zero-branch", action="store_true")

    p_chk = sub.add_parser("check")
    p_chk.add_argument("--root", default=".")
    p_chk.add_argument("--receipt")
    p_chk.add_argument("--staged", action="store_true")
    p_chk.add_argument("--range")
    p_chk.add_argument("--files", nargs="*")
    p_chk.add_argument("--commit-msg-file")
    p_chk.add_argument("--commit-msg")
    p_chk.add_argument("--run-live", action="store_true")
    p_chk.add_argument("--require-registry", action="store_true")
    p_chk.add_argument("--enforce-reuse", action="store_true")
    p_chk.add_argument("--enforce-zero-branch", action="store_true")
    return p


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    try:
        if args.cmd == "record-repro":
            return cmd_record_repro(args)
        if args.cmd == "bind-bug":
            return cmd_bind_bug(args)
        if args.cmd == "verify-fix":
            return cmd_verify_fix(args)
        if args.cmd == "check":
            return cmd_check(args)
        return 1
    except Exception as exc:
        sys.stderr.write(json.dumps({"ok": False, "error": "GATE_ERROR", "detail": str(exc)}) + "\n")
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
