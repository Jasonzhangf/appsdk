#!/usr/bin/env python3
"""Check current source-table evidence and state bypasses for AppSDK governance."""

import json
from pathlib import Path
import subprocess
import sys
import time


ROOT = Path(__file__).resolve().parents[2]
REQUIREMENTS_TABLE = "rust/src/operators/requirements/tables.rs"
REQUIRED_TABLES = {"objects", "relations", "transitions", "permissions", "protocols"}
GOVERNANCE_PATHS = (
    "rust/src/operators/requirements.rs",
    "rust/src/operators/requirements/",
    "rust/src/operators/verify.rs",
    "rust/src/skeleton/project.rs",
    "rust/src/skeleton/command_invocation.rs",
)
BYPASS_CODES = {"WILD_STATE_WRITE", "WILD_STATE_BRANCH"}


def query_current_table():
    table_cli = ["nn-code", "table"]
    repo = ["--repo", str(ROOT)]
    subprocess.run([*table_cli, "ensure", *repo], check=True, timeout=30)
    query = [
        *table_cli, "query", *repo, "--file", REQUIREMENTS_TABLE,
        "--evidence", "source_table", "--current", "--limit", "1000",
    ]
    deadline = time.monotonic() + 60
    while True:
        result = subprocess.run(query, capture_output=True, text=True, timeout=15)
        receipt = json.loads(result.stdout)
        if receipt.get("code") != "CURRENT_PENDING" or time.monotonic() >= deadline:
            print(result.stdout, end="", flush=True)
            result.check_returncode()
            return receipt
        time.sleep(2)


def main():
    receipt = query_current_table()
    kinds = {row["kind"] for row in receipt.get("rows", [])}
    if (
        receipt["result"] != "complete"
        or receipt["gapCount"] != 0
        or receipt["nextOffset"] is not None
        or not REQUIRED_TABLES <= kinds
    ):
        raise ValueError(f"incomplete source-table evidence for {REQUIREMENTS_TABLE}")

    table_tool = Path.home() / ".agents/skills/table-driven-architecture/scripts/table_tool.py"
    result = subprocess.run(
        [sys.executable, str(table_tool), "audit", "--root", str(ROOT),
         "--live", "--check-code", "--strict", "--json"],
        stdout=subprocess.PIPE, text=True, timeout=60,
    )
    print(result.stdout, end="", flush=True)
    result.check_returncode()
    for finding in json.loads(result.stdout)["warnings"]:
        path = finding["target"].split(":", 1)[0]
        governed = path in GOVERNANCE_PATHS or any(
            path.startswith(directory) for directory in GOVERNANCE_PATHS if directory.endswith("/")
        )
        if governed and finding["code"] in BYPASS_CODES:
            print(f"governance bypass: {finding['target']}: {finding['detail']}", file=sys.stderr)
            return 1

    print("AppSDK source-table and state-pattern checks passed")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        sys.exit(f"AppSDK governance table audit incomplete: {error}")
