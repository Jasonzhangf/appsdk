#!/usr/bin/env python3
"""AppSDK static-to-dynamic chip change gate.

Binds every chip, circuit wiring, table, ontology, or sealed-WASM modification
to either:
- Bugfix workflow (auditable Red-Bug-Green lifecycle):
  1. `record-repro`: prove whitebox AND blackbox reproduction both fail (red) before change
  2. `bind-bug`: bind an explicit `bug_id` and `root_cause_layer` to the red receipt
  3. `verify-fix`: re-run whitebox AND blackbox checks (green) + `chip-netlist build --strict`
- Split workflow (first-class chip decomposition without fake `BUG-xxx` IDs):
  1. `record-split`: record `source_chip`, >=2 distinct `target_chips`, and `reason` (>=12 chars)
  2. `verify-split`: verify target registration in `@table:chips`, parity + divergence cmds,
     normalized token-skeleton 5-gram Jaccard similarity (< 0.75 for >= 40 tokens), and netlist
- Feature: record-feature binds active requirements; verify-feature runs only the explicitly
  supplied matching command. Local proofs expire on index changes and failed retries.
- `check`: dynamically resolve touched chip/table files from `chip-netlist`'s live
  `file_index` and enforce a verified bugfix, feature or split receipt and zero topology errors.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import secrets
import tempfile
from datetime import datetime, timezone
from itertools import combinations
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
from typing import Any

RECEIPT_SCHEMA = "appsdk-chip-change-receipt/v1"
RECEIPT_KIND_BUGFIX = "bugfix"
RECEIPT_KIND_SPLIT = "split"
RECEIPT_KIND_FEATURE = "feature"
ROOT_CAUSE_LAYERS = (
    "ontology",
    "fsm_transition",
    "permission",
    "cold_table",
    "chip_operator",
    "circuit_wiring",
)
BUG_ID_RE = re.compile(r"^(?:BUG|bug|Bug)-[A-Za-z0-9._-]+$")
SPLIT_MIN_TARGETS = 2
SPLIT_REASON_MIN_LEN = 12
SPLIT_SIMILARITY_MIN_TOKENS = 40
SPLIT_SIMILARITY_THRESHOLD = 0.75
SPLIT_NGRAM_SIZE = 5

RUST_EXTS = {".rs"}
TS_JS_EXTS = {".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs"}
RUST_KEYWORDS = frozenset(
    {
        "as",
        "async",
        "await",
        "break",
        "const",
        "continue",
        "crate",
        "dyn",
        "else",
        "enum",
        "extern",
        "false",
        "fn",
        "for",
        "if",
        "impl",
        "in",
        "let",
        "loop",
        "match",
        "mod",
        "move",
        "mut",
        "pub",
        "ref",
        "return",
        "self",
        "Self",
        "static",
        "struct",
        "super",
        "trait",
        "true",
        "type",
        "unsafe",
        "use",
        "where",
        "while",
        "bool",
        "char",
        "str",
        "i8",
        "i16",
        "i32",
        "i64",
        "i128",
        "isize",
        "u8",
        "u16",
        "u32",
        "u64",
        "u128",
        "usize",
        "f32",
        "f64",
        "Result",
        "Option",
        "Ok",
        "Err",
        "Some",
        "None",
        "Vec",
        "String",
    }
)
TS_JS_KEYWORDS = frozenset(
    {
        "as",
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "debugger",
        "default",
        "delete",
        "do",
        "else",
        "enum",
        "export",
        "extends",
        "false",
        "finally",
        "for",
        "from",
        "function",
        "if",
        "implements",
        "import",
        "in",
        "instanceof",
        "interface",
        "let",
        "new",
        "null",
        "of",
        "private",
        "protected",
        "public",
        "readonly",
        "return",
        "static",
        "super",
        "switch",
        "this",
        "throw",
        "true",
        "try",
        "type",
        "typeof",
        "undefined",
        "var",
        "void",
        "while",
        "with",
        "yield",
        "boolean",
        "number",
        "string",
        "symbol",
        "bigint",
        "unknown",
        "never",
        "any",
    }
)
MULTI_CHAR_OPS_3 = ("===", "!==", ">>>", "<<=", ">>=", "..=", "...", "&&=", "||=", "??=")
MULTI_CHAR_OPS_2 = (
    "::",
    "->",
    "=>",
    "==",
    "!=",
    "<=",
    ">=",
    "&&",
    "||",
    "??",
    "?.",
    "+=",
    "-=",
    "*=",
    "/=",
    "%=",
    "&=",
    "|=",
    "^=",
    "<<",
    ">>",
    "..",
)
SINGLE_CHAR_OPS = frozenset("{}[]().,;:+-*/%&|^!~?=<@#")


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


def run_shell_cmd(cmd: str, root: Path, *, env=None) -> dict[str, Any]:
    proc = subprocess.run(
        ["bash", {True: "-lc", False: "-c"}[env is None], cmd],
        env=env,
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
    normalized = item.replace("\\", "/")
    p = Path(normalized)
    if p.is_absolute():
        try:
            return p.resolve().relative_to(root.resolve()).as_posix()
        except ValueError:
            return p.as_posix()
    while normalized.startswith("./"):
        normalized = normalized[2:]
    return normalized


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


def emit_error(payload: dict[str, Any], exit_code: int = 2) -> int:
    body = {"ok": False, **payload}
    sys.stderr.write(json.dumps(body, indent=2, ensure_ascii=False) + "\n")
    return exit_code


def check_netlist_gates(
    netlist: dict[str, Any],
    nl_rc: int,
    args: argparse.Namespace,
    touched_chip_files: list[str] | None = None,
) -> int | None:
    extra: dict[str, Any] = {}
    if touched_chip_files is not None:
        extra["touched_chip_files"] = touched_chip_files
    if netlist.get("topology_errors"):
        return emit_error(
            {
                "error": "NETLIST_TOPOLOGY_ERROR",
                **extra,
                "topology_errors": netlist.get("topology_errors", []),
            }
        )
    if args.require_registry and netlist.get("registry_errors"):
        return emit_error(
            {
                "error": "REGISTRY_GATE_FAILED",
                **extra,
                "registry_errors": netlist.get("registry_errors", []),
            }
        )
    if args.enforce_reuse and netlist.get("reuse_errors"):
        return emit_error(
            {
                "error": "REUSE_GATE_FAILED",
                **extra,
                "reuse_errors": netlist.get("reuse_errors", []),
            }
        )
    if args.enforce_zero_branch and netlist.get("zero_branch_errors"):
        return emit_error(
            {
                "error": "ZERO_BRANCH_GATE_FAILED",
                **extra,
                "zero_branch_errors": netlist.get("zero_branch_errors", []),
            }
        )
    if nl_rc != 0:
        payload: dict[str, Any] = {"error": "NETLIST_GATE_FAILED", **extra}
        if touched_chip_files is None:
            payload["summary"] = netlist.get("summary")
        return emit_error(payload)
    return None


def collect_netlist_chip_index(netlist: dict[str, Any]) -> dict[str, Any]:
    registered: dict[str, dict[str, Any]] = {}
    for row in netlist.get("chip_registry") or []:
        cid = str(row.get("chip_id") or "").strip()
        if cid and cid not in registered:
            registered[cid] = row

    circuits: dict[str, dict[str, Any]] = {}
    step_chip_files: dict[str, str] = {}
    for circ in netlist.get("circuits") or []:
        cid = str(circ.get("id") or "").strip()
        cfile = str(circ.get("file") or "").strip()
        if cid and cid not in circuits:
            circuits[cid] = circ
        for step in circ.get("chips") or []:
            sid = str(step.get("id") or "").strip()
            if sid and cfile and sid not in step_chip_files:
                step_chip_files[sid] = cfile

    known_chips = set(registered) | set(circuits) | set(step_chip_files)
    return {
        "registered": registered,
        "circuits": circuits,
        "step_chip_files": step_chip_files,
        "known_chips": known_chips,
    }


def validate_split_inputs(
    source_chip: str,
    target_chips: list[str],
    reason: str,
) -> tuple[str, list[str], str] | dict[str, Any]:
    src = str(source_chip or "").strip()
    if not src:
        return {
            "error": "SPLIT_SOURCE_NOT_FOUND",
            "detail": "--source-chip must be a non-empty chip id",
        }
    targets = [str(t or "").strip() for t in (target_chips or [])]
    if any(not t for t in targets):
        return {
            "error": "SPLIT_INVALID_TARGETS",
            "detail": "all --target-chips entries must be non-empty chip ids",
            "target_chips": targets,
        }
    if len(targets) < SPLIT_MIN_TARGETS:
        return {
            "error": "SPLIT_INVALID_TARGETS",
            "detail": f"split requires at least {SPLIT_MIN_TARGETS} distinct target chips",
            "target_chips": targets,
        }
    seen: set[str] = set()
    dups: list[str] = []
    for t in targets:
        if t in seen:
            dups.append(t)
        seen.add(t)
    if dups:
        return {
            "error": "SPLIT_INVALID_TARGETS",
            "detail": "target_chips must contain distinct chip ids",
            "duplicates": sorted(set(dups)),
            "target_chips": targets,
        }
    cleaned_reason = str(reason or "").strip()
    if len(cleaned_reason) < SPLIT_REASON_MIN_LEN:
        return {
            "error": "SPLIT_INVALID_REASON",
            "detail": f"split reason must be at least {SPLIT_REASON_MIN_LEN} non-whitespace characters",
            "reason_length": len(cleaned_reason),
        }
    return src, targets, cleaned_reason


def parse_target_file_overrides(
    root: Path,
    raw_items: list[str] | None,
    target_chips: list[str],
) -> tuple[dict[str, str], dict[str, Any] | None]:
    overrides: dict[str, str] = {}
    target_set = set(target_chips)
    for item in raw_items or []:
        if "=" not in item:
            return {}, {
                "error": "SPLIT_TARGET_SOURCE_MISSING",
                "detail": f"invalid --target-file '{item}' (expected <chip_id>=<path>)",
            }
        chip_id, raw_path = item.split("=", 1)
        chip_id = chip_id.strip()
        raw_path = raw_path.strip()
        if not chip_id or not raw_path:
            return {}, {
                "error": "SPLIT_TARGET_SOURCE_MISSING",
                "detail": f"invalid --target-file '{item}' (expected non-empty <chip_id>=<path>)",
            }
        if chip_id not in target_set:
            return {}, {
                "error": "SPLIT_INVALID_TARGETS",
                "detail": f"--target-file chip '{chip_id}' is not in receipt target_chips",
                "target_chips": target_chips,
            }
        overrides[chip_id] = normalize_rel(root, raw_path)
    return overrides, None


def resolve_target_files(
    root: Path,
    target_chips: list[str],
    chip_index: dict[str, Any],
    overrides: dict[str, str],
    saved_files: dict[str, str] | None = None,
) -> tuple[dict[str, str], dict[str, Any] | None]:
    resolved: dict[str, str] = {}
    root_resolved = root.resolve()
    circuits = chip_index["circuits"]
    step_chip_files = chip_index["step_chip_files"]
    saved = saved_files or {}
    for cid in target_chips:
        rel_path: str | None = None
        if cid in overrides:
            rel_path = overrides[cid]
        elif cid in saved:
            rel_path = normalize_rel(root, str(saved[cid]))
        elif cid in circuits and circuits[cid].get("file"):
            rel_path = normalize_rel(root, str(circuits[cid]["file"]))
        elif cid in step_chip_files:
            rel_path = normalize_rel(root, step_chip_files[cid])

        if not rel_path:
            return {}, {
                "error": "SPLIT_TARGET_SOURCE_MISSING",
                "detail": (
                    f"unable to resolve source file for target chip '{cid}'; "
                    f"pass --target-file {cid}=<repo-relative-path>"
                ),
                "chip_id": cid,
            }
        candidate = Path(rel_path)
        full_path = (candidate if candidate.is_absolute() else root / candidate).resolve()
        try:
            canonical_rel = full_path.relative_to(root_resolved).as_posix()
        except ValueError:
            return {}, {
                "error": "SPLIT_TARGET_SOURCE_OUTSIDE_ROOT",
                "detail": f"target chip '{cid}' source path escapes repository root: {rel_path}",
                "chip_id": cid,
                "path": rel_path,
            }
        if not full_path.is_file():
            return {}, {
                "error": "SPLIT_TARGET_SOURCE_MISSING",
                "detail": f"target chip '{cid}' source file does not exist: {canonical_rel}",
                "chip_id": cid,
                "path": canonical_rel,
            }
        if full_path.suffix not in RUST_EXTS and full_path.suffix not in TS_JS_EXTS:
            return {}, {
                "error": "SPLIT_UNSUPPORTED_SOURCE_EXT",
                "detail": f"target chip '{cid}' source file '{canonical_rel}' has unsupported extension '{full_path.suffix}'",
                "chip_id": cid,
                "path": canonical_rel,
            }
        try:
            full_path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as exc:
            return {}, {
                "error": "SPLIT_TARGET_SOURCE_MISSING",
                "detail": f"target chip '{cid}' source file is unreadable: {canonical_rel} ({exc})",
                "chip_id": cid,
                "path": canonical_rel,
            }
        resolved[cid] = canonical_rel
    return resolved, None


def _skip_rust_raw_string(text: str, pos: int) -> int | None:
    n = len(text)
    if text.startswith("br", pos):
        cur = pos + 2
    elif text[pos] == "r":
        cur = pos + 1
    else:
        return None
    hashes = 0
    while cur < n and text[cur] == "#":
        hashes += 1
        cur += 1
    if cur >= n or text[cur] != '"':
        return None
    cur += 1
    closing = '"' + ("#" * hashes)
    end = text.find(closing, cur)
    return n if end == -1 else end + len(closing)


def _skip_quoted_literal(text: str, pos: int, quote: str) -> int:
    n = len(text)
    cur = pos + 1
    while cur < n:
        ch = text[cur]
        if ch == "\\":
            cur += 2
            continue
        if ch == quote:
            return cur + 1
        cur += 1
    return n


def _skip_block_comment(text: str, pos: int, nested: bool) -> int:
    n = len(text)
    cur = pos + 2
    depth = 1
    while cur < n and depth > 0:
        if nested and text.startswith("/*", cur):
            depth += 1
            cur += 2
            continue
        if text.startswith("*/", cur):
            depth -= 1
            cur += 2
            continue
        cur += 1
    return cur


def _scan_number_end(text: str, pos: int) -> int:
    n = len(text)
    cur = pos
    if text[cur : cur + 2] in ("0x", "0X", "0b", "0B", "0o", "0O"):
        cur += 2
        while cur < n and (text[cur].isalnum() or text[cur] == "_"):
            cur += 1
        return cur
    while cur < n and (text[cur].isdigit() or text[cur] == "_"):
        cur += 1
    if cur + 1 < n and text[cur] == "." and text[cur + 1].isdigit():
        cur += 1
        while cur < n and (text[cur].isdigit() or text[cur] == "_"):
            cur += 1
    if cur < n and text[cur] in ("e", "E"):
        exp = cur + 1
        if exp < n and text[exp] in ("+", "-"):
            exp += 1
        if exp < n and text[exp].isdigit():
            cur = exp
            while cur < n and (text[cur].isdigit() or text[cur] == "_"):
                cur += 1
    # Consume optional numeric type suffix (e.g. u64, f32, n)
    while cur < n and (text[cur].isalnum() or text[cur] == "_"):
        cur += 1
    return cur


def normalize_token_skeleton(text: str, ext: str) -> list[str]:
    """Normalize Rust or TS/JS source to a deterministic token skeleton.

    Strips comments, maps identifiers/literals/lifetimes to canonical placeholders,
    and preserves language keywords, operators, and structural punctuation.
    """
    is_rust = ext in RUST_EXTS
    keywords = RUST_KEYWORDS if is_rust else TS_JS_KEYWORDS
    tokens: list[str] = []
    n = len(text)
    pos = 0
    while pos < n:
        ch = text[pos]
        if ch.isspace():
            pos += 1
            continue
        if text.startswith("//", pos):
            nl = text.find("\n", pos)
            pos = n if nl == -1 else nl + 1
            continue
        if text.startswith("/*", pos):
            pos = _skip_block_comment(text, pos, nested=is_rust)
            continue
        if is_rust and (ch == "r" or text.startswith("br", pos)):
            prev = text[pos - 1] if pos > 0 else " "
            if not (prev.isalnum() or prev == "_"):
                raw_end = _skip_rust_raw_string(text, pos)
                if raw_end is not None:
                    tokens.append("STR")
                    pos = raw_end
                    continue
        if is_rust and ch == "b" and pos + 1 < n and text[pos + 1] == '"':
            tokens.append("STR")
            pos = _skip_quoted_literal(text, pos + 1, '"')
            continue
        if is_rust and ch == "b" and pos + 1 < n and text[pos + 1] == "'":
            tokens.append("CHAR")
            pos = _skip_quoted_literal(text, pos + 1, "'")
            continue
        if ch == '"':
            tokens.append("STR")
            pos = _skip_quoted_literal(text, pos, '"')
            continue
        if not is_rust and ch in ("'", "`"):
            tokens.append("STR")
            pos = _skip_quoted_literal(text, pos, ch)
            continue
        if is_rust and ch == "'":
            if pos + 1 < n and text[pos + 1] == "\\":
                tokens.append("CHAR")
                pos = _skip_quoted_literal(text, pos, "'")
                continue
            if pos + 2 < n and text[pos + 2] == "'":
                tokens.append("CHAR")
                pos = pos + 3
                continue
            if pos + 1 < n and (text[pos + 1].isalpha() or text[pos + 1] == "_"):
                cur = pos + 2
                while cur < n and (text[cur].isalnum() or text[cur] == "_"):
                    cur += 1
                tokens.append("LT")
                pos = cur
                continue
            tokens.append("'")
            pos += 1
            continue
        if ch.isdigit():
            tokens.append("NUM")
            pos = _scan_number_end(text, pos)
            continue
        if ch.isalpha() or ch in ("_", "$"):
            cur = pos + 1
            while cur < n and (text[cur].isalnum() or text[cur] in ("_", "$")):
                cur += 1
            word = text[pos:cur]
            tokens.append(word if word in keywords else "ID")
            pos = cur
            continue
        if pos + 3 <= n and text[pos : pos + 3] in MULTI_CHAR_OPS_3:
            tokens.append(text[pos : pos + 3])
            pos += 3
            continue
        if pos + 2 <= n and text[pos : pos + 2] in MULTI_CHAR_OPS_2:
            tokens.append(text[pos : pos + 2])
            pos += 2
            continue
        if ch in SINGLE_CHAR_OPS:
            tokens.append(ch)
        pos += 1
    return tokens


def ngram_set(tokens: list[str], k: int = SPLIT_NGRAM_SIZE) -> set[tuple[str, ...]]:
    if len(tokens) < k:
        return set()
    return {tuple(tokens[i : i + k]) for i in range(len(tokens) - k + 1)}


def compute_split_similarity(
    root: Path,
    target_chips: list[str],
    target_files: dict[str, str],
) -> dict[str, Any]:
    token_counts: dict[str, int] = {}
    ngrams_by_chip: dict[str, set[tuple[str, ...]]] = {}
    for cid in target_chips:
        rel = target_files[cid]
        full = root / rel
        text = full.read_text(encoding="utf-8")
        tokens = normalize_token_skeleton(text, full.suffix)
        token_counts[cid] = len(tokens)
        ngrams_by_chip[cid] = ngram_set(tokens, SPLIT_NGRAM_SIZE)

    pairs: list[dict[str, Any]] = []
    too_similar_pairs: list[dict[str, Any]] = []
    for a, b in combinations(target_chips, 2):
        min_tokens = min(token_counts[a], token_counts[b])
        ga = ngrams_by_chip[a]
        gb = ngrams_by_chip[b]
        union_size = len(ga | gb)
        jaccard = (len(ga & gb) / union_size) if union_size > 0 else 0.0
        too_similar = (
            min_tokens >= SPLIT_SIMILARITY_MIN_TOKENS
            and jaccard >= SPLIT_SIMILARITY_THRESHOLD
        )
        entry = {
            "left_chip": a,
            "right_chip": b,
            "left_file": target_files[a],
            "right_file": target_files[b],
            "left_tokens": token_counts[a],
            "right_tokens": token_counts[b],
            "min_tokens": min_tokens,
            "ngram_size": SPLIT_NGRAM_SIZE,
            "jaccard_5gram": round(jaccard, 6),
            "too_similar": too_similar,
        }
        pairs.append(entry)
        if too_similar:
            too_similar_pairs.append(entry)

    return {
        "ngram_size": SPLIT_NGRAM_SIZE,
        "min_tokens": SPLIT_SIMILARITY_MIN_TOKENS,
        "threshold": SPLIT_SIMILARITY_THRESHOLD,
        "token_counts": token_counts,
        "pairs": pairs,
        "too_similar_pairs": too_similar_pairs,
    }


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
        "kind": RECEIPT_KIND_BUGFIX,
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
    gate_err = check_netlist_gates(netlist, nl_rc, args)
    if gate_err is not None:
        return gate_err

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


def cmd_record_split(args: argparse.Namespace) -> int:
    root = Path(args.root).resolve()
    validated = validate_split_inputs(args.source_chip, args.target_chips, args.reason)
    if isinstance(validated, dict):
        return emit_error(validated)
    source_chip, target_chips, reason = validated

    _nl_rc, netlist = run_netlist_build(root, strict=False)
    chip_index = collect_netlist_chip_index(netlist)
    if source_chip not in chip_index["known_chips"]:
        return emit_error(
            {
                "error": "SPLIT_SOURCE_NOT_FOUND",
                "detail": f"source chip '{source_chip}' not found in chip netlist or @table:chips registry",
                "source_chip": source_chip,
                "known_registered_chips": sorted(chip_index["registered"]),
                "known_circuits": sorted(chip_index["circuits"]),
            }
        )

    files = [normalize_rel(root, f) for f in (args.files or [])]
    receipt: dict[str, Any] = {
        "schema": RECEIPT_SCHEMA,
        "kind": RECEIPT_KIND_SPLIT,
        "repo_root": str(root),
        "phase": "split_recorded",
        "source_chip": source_chip,
        "target_chips": target_chips,
        "reason": reason,
        "target_files": {},
        "covered_files": sorted(set(files)),
        "parity": None,
        "divergence": None,
        "similarity": None,
        "source_still_present": True,
        "netlist_summary": netlist.get("summary"),
        "recorded_at": utc_now(),
        "updated_at": utc_now(),
    }
    save_receipt(Path(args.receipt).resolve(), receipt)
    sys.stdout.write(json.dumps(receipt, indent=2, ensure_ascii=False) + "\n")
    return 0


def cmd_verify_split(args: argparse.Namespace) -> int:
    root = Path(args.root).resolve()
    receipt_path = Path(args.receipt).resolve()
    receipt = load_receipt(receipt_path)

    if receipt.get("kind") != RECEIPT_KIND_SPLIT or receipt.get("phase") not in (
        "split_recorded",
        "verified_split",
    ):
        return emit_error(
            {
                "error": "SPLIT_PHASE_REQUIRED",
                "detail": "receipt must be a kind='split' record created by record-split before verify-split",
                "kind": receipt.get("kind"),
                "phase": receipt.get("phase"),
            }
        )

    validated = validate_split_inputs(
        str(receipt.get("source_chip") or ""),
        list(receipt.get("target_chips") or []),
        str(receipt.get("reason") or ""),
    )
    if isinstance(validated, dict):
        return emit_error(validated)
    source_chip, target_chips, _reason = validated

    nl_rc, netlist = run_netlist_build(
        root,
        strict=True,
        require_registry=args.require_registry,
        enforce_reuse=args.enforce_reuse,
        enforce_zero_branch=args.enforce_zero_branch,
    )
    gate_err = check_netlist_gates(netlist, nl_rc, args)
    if gate_err is not None:
        return gate_err

    chip_index = collect_netlist_chip_index(netlist)
    missing_targets = [cid for cid in target_chips if cid not in chip_index["registered"]]
    if missing_targets:
        return emit_error(
            {
                "error": "SPLIT_TARGET_NOT_REGISTERED",
                "detail": "all split target_chips must be registered in @table:chips",
                "missing_targets": missing_targets,
                "target_chips": target_chips,
            }
        )

    overrides, override_err = parse_target_file_overrides(root, args.target_file, target_chips)
    if override_err is not None:
        return emit_error(override_err)

    target_files, resolve_err = resolve_target_files(
        root,
        target_chips,
        chip_index,
        overrides,
        saved_files=receipt.get("target_files") if isinstance(receipt.get("target_files"), dict) else None,
    )
    if resolve_err is not None:
        return emit_error(resolve_err)

    if not str(args.parity_cmd or "").strip():
        return emit_error(
            {
                "error": "SPLIT_PARITY_FAILED",
                "detail": "--parity-cmd must be a non-empty command",
            }
        )
    if not str(args.divergence_cmd or "").strip():
        return emit_error(
            {
                "error": "SPLIT_DIVERGENCE_FAILED",
                "detail": "--divergence-cmd must be a non-empty command",
            }
        )

    parity = run_shell_cmd(args.parity_cmd, root)
    if parity["exit_code"] != 0:
        return emit_error(
            {
                "error": "SPLIT_PARITY_FAILED",
                "detail": "--parity-cmd must exit 0 to prove combined split behavior preserves existing behavior",
                "parity_exit": parity["exit_code"],
                "stderr_tail": parity["stderr_tail"],
            }
        )

    divergence = run_shell_cmd(args.divergence_cmd, root)
    if divergence["exit_code"] != 0:
        return emit_error(
            {
                "error": "SPLIT_DIVERGENCE_FAILED",
                "detail": "--divergence-cmd must exit 0 to prove split chips diverge for the motivating case",
                "divergence_exit": divergence["exit_code"],
                "stderr_tail": divergence["stderr_tail"],
            }
        )

    similarity = compute_split_similarity(root, target_chips, target_files)
    if similarity["too_similar_pairs"]:
        return emit_error(
            {
                "error": "SPLIT_TARGETS_TOO_SIMILAR",
                "detail": (
                    f"split target pair reached 5-gram Jaccard >= {SPLIT_SIMILARITY_THRESHOLD} "
                    f"with >= {SPLIT_SIMILARITY_MIN_TOKENS} normalized tokens"
                ),
                "too_similar_pairs": similarity["too_similar_pairs"],
                "similarity": similarity,
            }
        )

    covered = set(receipt.get("covered_files") or [])
    covered.update(target_files.values())
    if args.files:
        covered.update(normalize_rel(root, f) for f in args.files)
    else:
        try:
            covered.update(git_changed_files(root, "working", None))
        except RuntimeError:
            pass

    receipt["target_files"] = target_files
    receipt["covered_files"] = sorted(covered)
    receipt["parity"] = parity
    receipt["divergence"] = divergence
    receipt["similarity"] = similarity
    receipt["source_still_present"] = source_chip in chip_index["known_chips"]
    receipt["netlist_summary"] = netlist.get("summary")
    receipt["phase"] = "verified_split"
    receipt["verified_at"] = utc_now()
    receipt["updated_at"] = utc_now()
    save_receipt(receipt_path, receipt)
    sys.stdout.write(json.dumps(receipt, indent=2, ensure_ascii=False) + "\n")
    return 0


def check_split_receipt(
    root: Path,
    args: argparse.Namespace,
    netlist: dict[str, Any],
    receipt: dict[str, Any],
    touched_chip_files: list[str],
) -> int:
    if receipt.get("phase") != "verified_split":
        return emit_error(
            {
                "error": "RECEIPT_NOT_VERIFIED",
                "kind": RECEIPT_KIND_SPLIT,
                "phase": receipt.get("phase"),
                "touched_chip_files": touched_chip_files,
            }
        )

    raw_targets = receipt.get("target_chips")
    if not isinstance(raw_targets, list):
        return emit_error(
            {
                "error": "SPLIT_RECORD_INVALID",
                "detail": "target_chips must be a JSON array",
            }
        )
    validated = validate_split_inputs(
        str(receipt.get("source_chip") or ""),
        raw_targets,
        str(receipt.get("reason") or ""),
    )
    if isinstance(validated, dict):
        return emit_error({"error": "SPLIT_RECORD_INVALID", "reason_detail": validated})
    source_chip, target_chips, reason = validated

    parity = receipt.get("parity") or {}
    divergence = receipt.get("divergence") or {}
    parity_cmd = str(parity.get("cmd") or "").strip()
    divergence_cmd = str(divergence.get("cmd") or "").strip()
    if not parity_cmd or parity.get("exit_code", 1) != 0:
        return emit_error(
            {
                "error": "SPLIT_PARITY_FAILED",
                "detail": "split receipt must record a non-empty passing --parity-cmd (exit == 0)",
                "parity_exit": parity.get("exit_code"),
            }
        )
    if not divergence_cmd or divergence.get("exit_code", 1) != 0:
        return emit_error(
            {
                "error": "SPLIT_DIVERGENCE_FAILED",
                "detail": "split receipt must record a non-empty passing --divergence-cmd (exit == 0)",
                "divergence_exit": divergence.get("exit_code"),
            }
        )

    recorded_sim = receipt.get("similarity") or {}
    if recorded_sim.get("too_similar_pairs"):
        return emit_error(
            {
                "error": "SPLIT_TARGETS_TOO_SIMILAR",
                "detail": "split receipt records overly similar target chips",
                "too_similar_pairs": recorded_sim.get("too_similar_pairs"),
            }
        )

    chip_index = collect_netlist_chip_index(netlist)
    missing_targets = [cid for cid in target_chips if cid not in chip_index["registered"]]
    if missing_targets:
        return emit_error(
            {
                "error": "SPLIT_TARGET_NOT_REGISTERED",
                "detail": "all split target_chips must remain registered in @table:chips",
                "missing_targets": missing_targets,
                "target_chips": target_chips,
            }
        )

    saved_files = receipt.get("target_files") if isinstance(receipt.get("target_files"), dict) else {}
    target_files, resolve_err = resolve_target_files(
        root, target_chips, chip_index, {}, saved_files=saved_files
    )
    if resolve_err is not None:
        return emit_error(resolve_err)

    live_similarity = compute_split_similarity(root, target_chips, target_files)
    if live_similarity["too_similar_pairs"]:
        return emit_error(
            {
                "error": "SPLIT_TARGETS_TOO_SIMILAR",
                "detail": (
                    f"live split target pair reached 5-gram Jaccard >= {SPLIT_SIMILARITY_THRESHOLD} "
                    f"with >= {SPLIT_SIMILARITY_MIN_TOKENS} normalized tokens"
                ),
                "too_similar_pairs": live_similarity["too_similar_pairs"],
                "similarity": live_similarity,
            }
        )

    covered = set(receipt.get("covered_files") or [])
    uncovered = [f for f in touched_chip_files if f not in covered]
    if uncovered:
        return emit_error(
            {
                "error": "UNCOVERED_CHIP_FILES",
                "uncovered": uncovered,
                "covered_files": sorted(covered),
            }
        )

    if args.run_live:
        live_parity = run_shell_cmd(parity_cmd, root)
        live_div = run_shell_cmd(divergence_cmd, root)
        if live_parity["exit_code"] != 0 or live_div["exit_code"] != 0:
            return emit_error(
                {
                    "error": "LIVE_REGRESSION_FAILED",
                    "parity_exit": live_parity["exit_code"],
                    "divergence_exit": live_div["exit_code"],
                }
            )

    sys.stdout.write(
        json.dumps(
            {
                "ok": True,
                "gate": "pass_chip_split_verified",
                "kind": RECEIPT_KIND_SPLIT,
                "source_chip": source_chip,
                "target_chips": target_chips,
                "reason": reason,
                "similarity": live_similarity,
                "touched_chip_files": touched_chip_files,
                "netlist_summary": netlist.get("summary"),
            },
            indent=2,
            ensure_ascii=False,
        )
        + "\n"
    )
    return 0


FEATURE_PROJECTION_POLICY = 2
FEATURE_PREFIX = "appsdk-feature:"
FEATURE_ID = re.compile(r"FEAT-[A-Za-z0-9][A-Za-z0-9._-]*")


FEATURE_APPLICABILITY = (
    {"when": {"active": False}, "plan": "ignore"},
    {"when": {"intersects": True}, "plan": "require"},
    {"when": {"intersects": False}, "plan": "register_only"},
    {"when": {}, "plan": "parse"},
)
FEATURE_BASE = (
    {"when": {"explicit": True}, "plan": "BASE_UNRESOLVED"},
    {"when": {}, "plan": "BASE_REF_MISSING"},
)
CHECK_SCOPE = (
    {"when": {"omitted": True}, "plan": "OMITTED_STAGED_CHIP"},
    {"when": {"chip": False}, "plan": "pass_non_chip"},
    {"when": {}, "plan": "check_receipt"},
)


def table_plan(rules, **facts):
    request = {"mode": "ordered", "facts": facts, "rules": rules}
    return json.loads(subprocess.check_output(
        ["appsdk-table-engine"], input=json.dumps(request), text=True))


class FeatureError(ValueError):
    def __init__(self, code, **details):
        super().__init__(code)
        self.payload = {"error": code, **details}


def feature_gate(*, diagnostics=None, **conditions):
    rules = [{"when": {name: False}, "plan": name} for name in conditions]
    decision = table_plan([*rules, {"when": {}, "plan": "pass"}], **conditions)
    if decision != "pass":
        if diagnostics is not None:
            raise FeatureError(decision, **diagnostics)
        raise ValueError(decision)


def feature_base(root, ref):
    explicit = ref is not None
    target = {True: ref, False: "refs/remotes/origin/main"}[explicit]
    resolved = subprocess.run(["git", "rev-parse", "--verify", "--end-of-options", f"{target}^{{commit}}"],
                              cwd=root, capture_output=True, text=True)
    failure = table_plan(FEATURE_BASE, explicit=explicit)
    feature_gate(diagnostics={"ref": target}, **{failure: resolved.returncode == 0})
    common = subprocess.run(["git", "merge-base", resolved.stdout.strip(), "HEAD"],
                            cwd=root, capture_output=True, text=True)
    feature_gate(diagnostics={"ref": target}, NO_MERGE_BASE=common.returncode == 0)
    return common.stdout.strip()


def feature_inputs(root, ref, netlist=None, touched_chip_files=()):
    def output(*argv):
        return subprocess.check_output(argv, cwd=root, text=True)

    base = feature_base(root, ref)
    tree = output("git", "write-tree").strip()
    staged = set(output("git", "diff", "--no-renames", "--name-only", "-z", base, tree, "--").split("\0")) - {""}
    # requirements verify/show append their own invocation log.
    dirty = set(output("git", "diff", "--name-only", "-z").split("\0")) - {""}
    feature_gate(UNSTAGED_CHANGES=not dirty.intersection(staged) and
                 dirty <= {".appsdk-control/command-invocations.jsonl"})
    output("git", "ls-files", "--error-unmatch", ".appsdk/project.json", ".appsdk/requirements.json")
    output("appsdk", "requirements", "verify", ".")
    ledger = json.loads(output("appsdk", "requirements", "show", "."))
    required = {}
    seen = set()
    for req in ledger["requirements"]:
        active = req["status"] == "active"
        for line in map(str.strip, req["text"].splitlines()):
            if not line.startswith(FEATURE_PREFIX):
                continue
            if table_plan(FEATURE_APPLICABILITY, active=active) == "ignore":
                continue
            item = json.loads(line[len(FEATURE_PREFIX):])
            fid, files, cmd = item["feature_id"], item["files"], item["acceptance_cmd"]
            if (not FEATURE_ID.fullmatch(fid) or fid in seen or not isinstance(files, list)
                    or not files or len(set(files)) != len(files) or not cmd.strip()
                    or any(not f or Path(f).is_absolute() or ".." in Path(f).parts
                           or Path(f).as_posix() != f for f in files)):
                raise ValueError(f"INVALID_FEATURE: {fid}")
            seen.add(fid)
            plan = table_plan(FEATURE_APPLICABILITY, active=active,
                              intersects=not staged.isdisjoint(files))
            if plan == "require":
                required[fid] = {"requirement_id": req["requirement_id"],
                                 "files": sorted(files), "acceptance_cmd": cmd}
    covered = set().union(*(row["files"] for row in required.values()))
    if netlist is None:
        rc, netlist = run_netlist_build(root)
        feature_gate(diagnostics={"summary": netlist.get("summary")}, NETLIST_GATE_FAILED=rc == 0)
    touched = staged.intersection(netlist["file_index"])
    uncovered = touched.union(touched_chip_files) - covered
    feature_gate(diagnostics={"files": sorted(uncovered), "feature_ids": sorted(required)},
                 UNCOVERED_CHIP_FILES=not uncovered)
    tracked = set(output("git", "ls-tree", "-r", "--name-only", "-z", tree).split("\0"))
    feature_gate(NO_ACTIVE_FEATURE=bool(required), FILES_NOT_STAGED=covered <= tracked)
    return tree, base, required, touched


def feature_key(root):
    git_dir = subprocess.check_output(["git", "rev-parse", "--absolute-git-dir"], cwd=root, text=True)
    return Path(git_dir.strip()) / "appsdk-feature.key"


def feature_tag(data, key):
    return hashlib.blake2b(json.dumps(data, sort_keys=True).encode(), key=key).hexdigest()


def publish_feature(root, path, data):
    # One live proof per worktree. Rotate before execution so restoring an old green
    # receipt after a failed retry cannot pass. The key never enters the repository.
    key = secrets.token_bytes(32)
    target = feature_key(root)
    with tempfile.NamedTemporaryFile(dir=target.parent, delete=False) as tmp:
        tmp.write(key)
    Path(tmp.name).replace(target)
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="w", dir=path.parent, delete=False) as tmp:
        json.dump(dict(data, proof=feature_tag(data, key)), tmp, indent=2)
    Path(tmp.name).replace(path)


def authenticated_feature(root, receipt, tree, base):
    data = receipt.copy()
    tag = data.pop("proof")
    feature_gate(INVALID_FEATURE_PROOF=secrets.compare_digest(tag, feature_tag(data, feature_key(root).read_bytes())),
                 STALE_FEATURE=(data["tree"] == tree and
                                data.get("projection_policy") == FEATURE_PROJECTION_POLICY),
                 WRONG_KIND=data["kind"] == RECEIPT_KIND_FEATURE)
    feature_gate(diagnostics={"base": base}, BASE_MISMATCH=data.get("base") == base)
    return data


def cmd_record_feature(args):
    root, path = Path(args.root).resolve(), Path(args.receipt).absolute()
    tree, base, required, _ = feature_inputs(root, args.base)
    fid = args.feature_id
    row = required.get(fid, {})
    feature_gate(INVALID_BINDING=row.get("requirement_id") == args.requirement_id,
                 FILES_MISMATCH=row.get("files") == sorted(args.files))
    data = {"schema": RECEIPT_SCHEMA, "kind": RECEIPT_KIND_FEATURE, "tree": tree, "base": base,
            "projection_policy": FEATURE_PROJECTION_POLICY, "features": {}, "results": {}}
    if path.exists():
        data = authenticated_feature(root, load_receipt(path), tree, base)
    data["features"][fid] = row
    data["results"].clear()
    publish_feature(root, path, data)
    print(json.dumps(data))
    return 0


def run_feature_projection(root, tree, cmd):
    # Same version = the recorded index tree, not the caller's checkout.
    # Explicit external tools, models and build caches remain available via
    # the environment. This isolates project inputs, not arbitrary shell code.
    with tempfile.TemporaryDirectory(prefix="appsdk-feature-") as tmp:
        work = Path(tmp).resolve() / "project"
        work.mkdir()
        index_env = dict(os.environ, GIT_INDEX_FILE=str(work.parent / "index"))
        for step in (("read-tree", tree), ("checkout-index", "--all", f"--prefix={work}/")):
            subprocess.run(["git", *step], cwd=root, env=index_env, check=True)
        env = {k: v for k, v in os.environ.items()
               if not k.startswith("GIT_") and k not in {"OLDPWD", "BASH_ENV", "PYTHONPATH", "NODE_PATH"}}
        env.update(PWD=str(work), GIT_CEILING_DIRECTORIES=str(work.parent))
        return run_shell_cmd(cmd, work, env=env)


def cmd_verify_feature(args):
    root, path = Path(args.root).resolve(), Path(args.receipt).absolute()
    tree, base, required, _ = feature_inputs(root, args.base)
    data = authenticated_feature(root, load_receipt(path), tree, base)
    fid = args.feature_id
    feature_gate(INCOMPLETE_FEATURES=data["features"] == required,
                 COMMAND_MISMATCH=required.get(fid, {}).get("acceptance_cmd") == args.acceptance_cmd)
    data["results"].pop(fid, None)
    publish_feature(root, path, data)
    result = run_feature_projection(root, tree, args.acceptance_cmd)
    if result["exit_code"] != 0:
        return emit_error({"error": "FEATURE_ACCEPTANCE_FAILED", "feature_id": fid, "result": result})
    current_tree, current_base, _, _ = feature_inputs(root, args.base)
    feature_gate(STALE_FEATURE=current_tree == tree)
    feature_gate(diagnostics={"base": current_base}, BASE_MISMATCH=current_base == base)
    data["results"][fid] = dict(result, projected_tree=tree)
    publish_feature(root, path, data)
    print(json.dumps(data))
    return 0


def check_feature_receipt(root, args, netlist, receipt, touched_chip_files):
    tree, base, required, touched = feature_inputs(root, args.base, netlist, touched_chip_files)
    data = authenticated_feature(root, receipt, tree, base)
    msg = args.commit_msg
    if args.commit_msg_file is not None:
        msg = Path(args.commit_msg_file).read_text(encoding="utf-8")
    results = data["results"]
    feature_gate(FEATURE_STAGED_ONLY=not args.range and not args.run_live,
                 INCOMPLETE_FEATURES=data["features"] == required,
                 RECEIPT_NOT_VERIFIED=results.keys() == required.keys() and all(
                     results[k].get("projected_tree") == tree and
                     results[k]["exit_code"] == 0 and results[k]["cmd"] == v["acceptance_cmd"]
                     for k, v in required.items()),
                 COMMIT_MSG_MISSING_FEATURE_ID=msg is None or required.keys() <= set(
                     re.findall(r"(?<![A-Za-z0-9._-])FEAT-[A-Za-z0-9._-]+", msg)))
    print(json.dumps({"ok": True, "gate": "pass_feature_verified", "feature_ids": sorted(required),
                      "touched_chip_files": sorted(touched)}))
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
    omitted = set()
    if args.files is not None:
        staged_chips = set(git_changed_files(root, "staged", None)).intersection(file_index)
        omitted = staged_chips.difference(touched_chip_files)
    scope = table_plan(CHECK_SCOPE, omitted=bool(omitted), chip=bool(touched_chip_files))
    if scope == "OMITTED_STAGED_CHIP":
        return emit_error({"error": scope, "files": sorted(omitted)})
    if scope == "pass_non_chip":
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

    gate_err = check_netlist_gates(netlist, nl_rc, args, touched_chip_files=touched_chip_files)
    if gate_err is not None:
        return gate_err

    if not args.receipt:
        return emit_error(
            {
                "error": "RECEIPT_REQUIRED",
                "detail": "changes touch chip/table/ontology files in netlist file_index; --receipt is required",
                "touched_chip_files": touched_chip_files,
            }
        )

    if not Path(args.receipt).is_file():
        return emit_error({"error": "RECEIPT_REQUIRED"})
    receipt = load_receipt(Path(args.receipt))
    checks = {RECEIPT_KIND_SPLIT: check_split_receipt, RECEIPT_KIND_FEATURE: check_feature_receipt,
              RECEIPT_KIND_BUGFIX: check_bug_receipt}
    return checks[receipt.get("kind", RECEIPT_KIND_BUGFIX)](root, args, netlist, receipt, touched_chip_files)


def check_bug_receipt(root, args, netlist, receipt, touched_chip_files):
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
    p = argparse.ArgumentParser(prog="chip-change-gate", description="AppSDK bug-, feature- and split-bound chip change gate")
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

    p_rsplit = sub.add_parser("record-split")
    p_rsplit.add_argument("--root", default=".")
    p_rsplit.add_argument("--receipt", required=True)
    p_rsplit.add_argument("--source-chip", required=True)
    p_rsplit.add_argument("--target-chips", nargs="+", required=True)
    p_rsplit.add_argument("--reason", required=True)
    p_rsplit.add_argument("--files", nargs="*")

    p_vsplit = sub.add_parser("verify-split")
    p_vsplit.add_argument("--root", default=".")
    p_vsplit.add_argument("--receipt", required=True)
    p_vsplit.add_argument("--parity-cmd", required=True)
    p_vsplit.add_argument("--divergence-cmd", required=True)
    p_vsplit.add_argument("--target-file", action="append", help="override mapping <chip_id>=<path>")
    p_vsplit.add_argument("--files", nargs="*")
    p_vsplit.add_argument("--require-registry", action="store_true")
    p_vsplit.add_argument("--enforce-reuse", action="store_true")
    p_vsplit.add_argument("--enforce-zero-branch", action="store_true")

    record = sub.add_parser("record-feature")
    verify = sub.add_parser("verify-feature")
    for command in (record, verify):
        command.add_argument("--root", default=".")
        command.add_argument("--receipt", required=True)
        command.add_argument("--feature-id", required=True)
    record.add_argument("--requirement-id", required=True)
    record.add_argument("--files", nargs="+", required=True)
    verify.add_argument("--acceptance-cmd", required=True)

    p_chk = sub.add_parser("check")
    for command in (record, verify, p_chk):
        command.add_argument("--base", help="Feature baseline commit (default: merge-base of origin/main and HEAD)")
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
        commands = {"record-repro": cmd_record_repro, "bind-bug": cmd_bind_bug,
                    "verify-fix": cmd_verify_fix, "record-split": cmd_record_split,
                    "verify-split": cmd_verify_split, "record-feature": cmd_record_feature,
                    "verify-feature": cmd_verify_feature, "check": cmd_check}
        return commands[args.cmd](args)
    except FeatureError as exc:
        return emit_error(exc.payload)
    except Exception as exc:
        return emit_error({"error": "GATE_ERROR", "detail": str(exc)})


if __name__ == "__main__":
    raise SystemExit(main())
