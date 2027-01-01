#!/usr/bin/env python3
"""AppSDK schematic circuit netlist builder, table formatter, and Mermaid renderer.

Builds an `appsdk-chip-netlist/v1` machine netlist by combining:
1. `@table:*` governance declarations (via `table_tool.py extract` or built-in fallback)
2. Compiled Rust (`StaticChain::bind_chips`, `CompositeChip`) and TypeScript (`bindTypedChips`) circuits
3. Sealed WASM chip references (`load_from_sealed_catalog`, `SealedChipHost`, `*_CHIP_ID`)

Outputs deterministic schematic tables (`table`) and four auto-generated Mermaid views (`render`):
- `fsm`: global state transition graph
- `execution`: per-transition / circuit execution netlist
- `flow`: global business flow across commands, circuits, objects, and external boundaries
- `permissions`: global permission and trust-boundary graph
"""

from __future__ import annotations

import argparse
from collections import defaultdict, deque
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from typing import Any

NETLIST_SCHEMA = "appsdk-chip-netlist/v1"
NETLIST_GENERATED_BY = "appsdk-chip-netlist"

SKIP_DIRS = {
    ".git",
    "target",
    "node_modules",
    "dist",
    "build",
    "out",
    ".next",
    ".turbo",
    "coverage",
    "__pycache__",
    ".appsdk-control",
    ".ha-scratch",
}

SCAN_EXTS = {".rs", ".ts", ".tsx", ".mts", ".cts", ".js", ".mjs", ".cjs"}
TEST_PATH_HINTS = ("/tests/", "/__tests__/", "_test.rs", ".test.", ".spec.", "/fixtures/")
ONTOLOGY_HINTS = ("ontology", "objects.rs", "relations.rs")
WASM_BRIDGE_HINTS = ("wasm_chips", "sealed", "wasm", "chip_host", "chip-host")


def is_test_path(rel_path: str) -> bool:
    norm = f"/{rel_path.replace(os.sep, '/')}"
    if any(hint in norm for hint in TEST_PATH_HINTS):
        return True
    base = Path(rel_path).name
    return base.startswith("test_") or base.startswith("test-")


def collect_source_files(root: Path, include_tests: bool) -> list[Path]:
    files: list[Path] = []
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = sorted(
            d for d in dirnames if d not in SKIP_DIRS and not d.startswith(".")
        )
        for fname in sorted(filenames):
            fpath = Path(dirpath) / fname
            if fpath.suffix not in SCAN_EXTS:
                continue
            rel = fpath.relative_to(root).as_posix()
            if not include_tests and is_test_path(rel):
                continue
            files.append(fpath)
    return files


def find_table_tool() -> Path | None:
    env_tool = os.environ.get("APPSDK_TABLE_TOOL")
    candidates = []
    if env_tool:
        candidates.append(Path(env_tool))
    candidates.extend(
        [
            Path(__file__).resolve().with_name("table_tool.py"),
            Path.home() / ".agents/skills/table-driven-architecture/scripts/table_tool.py",
            Path.home() / ".codex/skills/table-driven-architecture/scripts/table_tool.py",
            Path.home() / ".gemini/config/skills/table-driven-architecture/scripts/table_tool.py",
        ]
    )
    for cand in candidates:
        if cand.is_file():
            return cand
    return None


def split_source_loc(item: dict[str, Any]) -> tuple[str, int]:
    if isinstance(item.get("file"), str) and item["file"]:
        return item["file"], int(item.get("line") or 0)
    src = str(item.get("Source") or item.get("source") or "").strip()
    if not src:
        return "", 0
    file_part, sep, line_part = src.rpartition(":")
    if sep and line_part.isdigit():
        return file_part, int(line_part)
    return src, 0


def fallback_extract_tables(root: Path, files: list[Path]) -> dict[str, Any]:
    """Minimal fallback scanner for `@table:<kind>` blocks when `table_tool.py` is absent."""
    tables: dict[str, list[dict[str, Any]]] = {
        "objects": [],
        "relations": [],
        "transitions": [],
        "permissions": [],
        "protocols": [],
        "routes": [],
        "decisions": [],
        "events": [],
        "chips": [],
    }
    tag_re = re.compile(r"@table:([a-z_]+)\b(.*)")
    for fpath in files:
        rel = fpath.relative_to(root).as_posix()
        try:
            lines = fpath.read_text(encoding="utf-8", errors="replace").splitlines()
        except OSError:
            continue
        for idx, line in enumerate(lines, start=1):
            m = tag_re.search(line)
            if not m:
                continue
            kind = m.group(1)
            if kind in tables:
                label = m.group(2).strip() or f"{kind}@{rel}:{idx}"
                tables[kind].append(
                    {
                        "name": label,
                        "Object": label if kind in ("objects", "transitions") else "",
                        "Source": f"{rel}:{idx}",
                        "file": rel,
                        "line": idx,
                    }
                )
    return {"ok": True, "parseErrors": [], "tables": tables}


def extract_tables(root: Path, files: list[Path]) -> tuple[dict[str, Any], list[str]]:
    warnings: list[str] = []
    tool = find_table_tool()
    if tool is None:
        warnings.append("table_tool.py not found; using built-in @table:* fallback scanner")
        return fallback_extract_tables(root, files), warnings
    proc = subprocess.run(
        [sys.executable, str(tool), "extract", "--root", str(root), "--json"],
        capture_output=True,
        text=True,
        check=False,
    )
    raw = proc.stdout.strip()
    if not raw:
        warnings.append(
            f"table_tool.py extract produced empty stdout (exit {proc.returncode}); using fallback"
        )
        return fallback_extract_tables(root, files), warnings
    try:
        data = json.loads(raw)
        if isinstance(data, dict) and "tables" in data:
            return data, warnings
    except json.JSONDecodeError as exc:
        warnings.append(f"table_tool.py JSON parse error ({exc}); using fallback")
    return fallback_extract_tables(root, files), warnings


class SourceScanner:
    """Lexical cursor that skips comments and string/char/raw-string literals cleanly."""

    def __init__(self, text: str, is_rust: bool) -> None:
        self.text = text
        self.n = len(text)
        self.is_rust = is_rust
        self.line_starts = [0]
        for idx, ch in enumerate(text):
            if ch == "\n":
                self.line_starts.append(idx + 1)

    def line_of(self, pos: int) -> int:
        lo, hi = 0, len(self.line_starts) - 1
        while lo <= hi:
            mid = (lo + hi) // 2
            if self.line_starts[mid] <= pos:
                lo = mid + 1
            else:
                hi = mid - 1
        return hi + 1

    def _skip_rust_raw_string(self, pos: int) -> int | None:
        if self.text.startswith("br", pos):
            pos += 2
        elif self.text[pos] == "r":
            pos += 1
        else:
            return None
        hashes = 0
        while pos < self.n and self.text[pos] == "#":
            hashes += 1
            pos += 1
        if pos >= self.n or self.text[pos] != '"':
            return None
        pos += 1
        closing = '"' + ("#" * hashes)
        end = self.text.find(closing, pos)
        if end == -1:
            return self.n
        return end + len(closing)

    def _skip_quoted(self, pos: int, quote: str) -> int:
        pos += 1
        while pos < self.n:
            ch = self.text[pos]
            if ch == "\\":
                pos += 2
                continue
            if ch == quote:
                return pos + 1
            pos += 1
        return self.n

    def _skip_rust_lifetime_or_char(self, pos: int) -> int:
        if pos + 1 >= self.n:
            return pos + 1
        if self.text[pos + 1] == "\\":
            return self._skip_quoted(pos, "'")
        if pos + 2 < self.n and self.text[pos + 2] == "'":
            return pos + 3
        return pos + 1

    def advance_code(self, pos: int) -> int:
        if pos >= self.n:
            return self.n
        if self.text.startswith("//", pos):
            nl = self.text.find("\n", pos)
            return self.n if nl == -1 else nl + 1
        if self.text.startswith("/*", pos):
            end = self.text.find("*/", pos + 2)
            return self.n if end == -1 else end + 2
        ch = self.text[pos]
        if ch == '"':
            return self._skip_quoted(pos, '"')
        if not self.is_rust and ch in ("'", "`"):
            return self._skip_quoted(pos, ch)
        if self.is_rust and ch == "'":
            return self._skip_rust_lifetime_or_char(pos)
        if self.is_rust and (ch == "r" or self.text.startswith("br", pos)):
            prev = self.text[pos - 1] if pos > 0 else " "
            if not (prev.isalnum() or prev == "_"):
                raw_end = self._skip_rust_raw_string(pos)
                if raw_end is not None:
                    return raw_end
        return pos + 1

    def find_matching(self, open_pos: int, open_ch: str, close_ch: str) -> int:
        depth = 0
        pos = open_pos
        while pos < self.n:
            nxt = self.advance_code(pos)
            if nxt != pos + 1:
                pos = nxt
                continue
            ch = self.text[pos]
            if ch == open_ch:
                depth += 1
            elif ch == close_ch:
                depth -= 1
                if depth == 0:
                    return pos
            pos += 1
        return -1

    def split_top_level(self, start: int, end: int) -> list[str]:
        parts: list[str] = []
        depth_paren = 0
        depth_brack = 0
        depth_brace = 0
        seg_start = start
        pos = start
        while pos < end:
            nxt = self.advance_code(pos)
            if nxt != pos + 1:
                pos = nxt
                continue
            ch = self.text[pos]
            if ch == "(":
                depth_paren += 1
            elif ch == ")":
                depth_paren = max(0, depth_paren - 1)
            elif ch == "[":
                depth_brack += 1
            elif ch == "]":
                depth_brack = max(0, depth_brack - 1)
            elif ch == "{":
                depth_brace += 1
            elif ch == "}":
                depth_brace = max(0, depth_brace - 1)
            elif ch == "," and depth_paren == 0 and depth_brack == 0 and depth_brace == 0:
                piece = self.text[seg_start:pos].strip()
                if piece:
                    parts.append(piece)
                seg_start = pos + 1
            pos += 1
        tail = self.text[seg_start:end].strip()
        if tail:
            parts.append(tail)
        return parts


def unquote_literal(expr: str) -> str:
    expr = expr.strip()
    if len(expr) >= 2 and expr[0] == expr[-1] and expr[0] in ('"', "'", "`"):
        return expr[1:-1]
    if expr.startswith("r#") and '"' in expr:
        first = expr.find('"')
        last = expr.rfind('"')
        if last > first:
            return expr[first + 1 : last]
    return expr


def clean_effect(expr: str) -> str:
    expr = expr.strip()
    for prefix in ("Effect::", "ChipEffect::"):
        if expr.startswith(prefix):
            expr = expr[len(prefix) :]
    return unquote_literal(expr)


def clean_step_fn(expr: str) -> str:
    expr = expr.strip()
    if len(expr) > 96:
        return expr.splitlines()[0].strip()[:93] + "..."
    return " ".join(expr.split())


def extract_balanced_generic_arg0(text: str, marker_re: re.Pattern[str]) -> str | None:
    m = marker_re.search(text)
    if not m:
        return None
    i = m.end()
    depth = 1
    arg_chars: list[str] = []
    while i < len(text) and depth > 0:
        ch = text[i]
        if ch == "<":
            depth += 1
            arg_chars.append(ch)
        elif ch == ">":
            depth -= 1
            if depth == 0:
                break
            arg_chars.append(ch)
        elif ch == "," and depth == 1:
            break
        elif ch == "(" and depth == 1:
            arg_chars.append(ch)
            # Keep `()` intact
            j = i + 1
            while j < len(text) and text[j] != ")":
                arg_chars.append(text[j])
                j += 1
            if j < len(text):
                arg_chars.append(")")
                i = j
        else:
            arg_chars.append(ch)
        i += 1
    val = "".join(arg_chars).strip()
    return val or None


RUST_BIND_RE = re.compile(r"StaticChain\s*::\s*bind_chips\s*\(")
RUST_CHAIN_SPEC_RE = re.compile(
    r"(?:pub\s+)?const\s+(\w+)\s*:\s*ChipChainSpec\s*<\s*(\d+)\s*>\s*=\s*ChipChainSpec\s*::\s*new\s*\("
)
RUST_CHAIN_NEW_RE = re.compile(r"\bChain([2-9])\s*::\s*new\s*\(")
RUST_CHAIN_STEP_RE = re.compile(r"ChipStepSpec\s*::\s*new\s*\(")
RUST_FN_SIG_RE = re.compile(
    r"(?:#\[compile_chips(?:\((?P<attr>[^)]*)\))?\]\s*)?"
    r"(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(?P<fn>[A-Za-z_][A-Za-z0-9_]*)\s*"
    r"(?:<[^>]*>)?\s*\((?P<params>[^)]*)\)\s*->\s*(?P<ret>[^\n{;]+)",
    re.DOTALL,
)
RUST_GENERIC_RET_RE = re.compile(r"(?:CompositeChip|StaticChain)\s*<\s*")
RUST_CHIP_RE = re.compile(r"(?:Chip|ChipDef)\s*::\s*new\s*\(")
TS_BIND_RE = re.compile(r"bindTypedChips\s*(?:<[^>]*>)?\s*\(")
TS_CHIP_RE = re.compile(r"\bchip\s*(?:<[^>]*>)?\s*\(")
SEALED_CONST_RE = re.compile(
    r"(?:pub\s+)?const\s+([A-Z0-9_]*(?:CHIP_ID|CHIP_VERSION))\s*:\s*&str\s*=\s*\"([^\"]+)\""
)
SEALED_CALL_RE = re.compile(r"load_from_sealed_catalog\s*\(\s*\"([^\"]+)\"")
SEALED_HOST_NEW_RE = re.compile(r"SealedChipHost\s*::\s*new\s*\(\s*([^,)]+)\s*,\s*([^)]+)\s*\)")


def infer_cold_input(enclosing_header: str) -> str:
    arg0 = extract_balanced_generic_arg0(enclosing_header, RUST_GENERIC_RET_RE)
    if arg0 is not None:
        return "()" if arg0 == "()" else arg0
    m_param = re.search(
        r":\s*&(?:mut\s+)?(?:'[a-zA-Z_]+\s+)?([A-Za-z0-9_:]+(?:<[^>()]+>)?)",
        enclosing_header,
    )
    if m_param:
        return m_param.group(1).strip()
    return "()"


def parse_rust_chips(array_expr: str) -> list[dict[str, Any]]:
    scanner = SourceScanner(array_expr, is_rust=True)
    chips: list[dict[str, Any]] = []
    pos = 0
    while pos < len(array_expr):
        m = RUST_CHIP_RE.search(array_expr, pos)
        if not m:
            break
        open_paren = m.end() - 1
        close_paren = scanner.find_matching(open_paren, "(", ")")
        if close_paren == -1:
            break
        args = scanner.split_top_level(open_paren + 1, close_paren)
        if len(args) >= 5:
            chips.append(
                {
                    "id": unquote_literal(args[0]),
                    "in_port": unquote_literal(args[1]),
                    "out_port": unquote_literal(args[2]),
                    "effect": clean_effect(args[3]),
                    "step_fn": clean_step_fn(args[4]),
                }
            )
        pos = close_paren + 1
    return chips


def parse_ts_chips(array_expr: str) -> list[dict[str, Any]]:
    scanner = SourceScanner(array_expr, is_rust=False)
    chips: list[dict[str, Any]] = []
    pos = 0
    while pos < len(array_expr):
        m = TS_CHIP_RE.search(array_expr, pos)
        if not m:
            break
        open_paren = m.end() - 1
        close_paren = scanner.find_matching(open_paren, "(", ")")
        if close_paren == -1:
            break
        args = scanner.split_top_level(open_paren + 1, close_paren)
        if len(args) >= 5:
            chips.append(
                {
                    "id": unquote_literal(args[0]),
                    "in_port": unquote_literal(args[1]),
                    "out_port": unquote_literal(args[2]),
                    "effect": clean_effect(args[3]),
                    "step_fn": clean_step_fn(args[4]),
                }
            )
        pos = close_paren + 1
    return chips


def parse_rust_chain_specs(text: str, scanner: "SourceScanner") -> dict[str, dict[str, Any]]:
    specs: dict[str, dict[str, Any]] = {}
    pos = 0
    while pos < len(text):
        m = RUST_CHAIN_SPEC_RE.search(text, pos)
        if not m:
            break
        open_paren = m.end() - 1
        close_paren = scanner.find_matching(open_paren, "(", ")")
        if close_paren == -1:
            break
        args = scanner.split_top_level(open_paren + 1, close_paren)
        if len(args) >= 4:
            steps_expr = args[3]
            sub = SourceScanner(steps_expr, is_rust=True)
            steps: list[dict[str, Any]] = []
            spos = 0
            while spos < len(steps_expr):
                sm = RUST_CHAIN_STEP_RE.search(steps_expr, spos)
                if not sm:
                    break
                so = sm.end() - 1
                sc = sub.find_matching(so, "(", ")")
                if sc == -1:
                    break
                sargs = sub.split_top_level(so + 1, sc)
                if len(sargs) >= 4:
                    steps.append(
                        {
                            "id": unquote_literal(sargs[0]),
                            "in_port": unquote_literal(sargs[1]),
                            "out_port": unquote_literal(sargs[2]),
                            "effect": clean_effect(sargs[3]),
                        }
                    )
                spos = sc + 1
            specs[m.group(1)] = {
                "id": unquote_literal(args[0]),
                "entry_port": unquote_literal(args[1]),
                "exit_port": unquote_literal(args[2]),
                "steps": steps,
            }
        pos = close_paren + 1
    return specs


def parse_rust_chain_circuits(
    text: str,
    scanner: "SourceScanner",
    rel: str,
    fn_headers: list[tuple[int, int, str, str, bool]],
    sealed_refs: list[dict[str, Any]],
) -> list[dict[str, Any]]:
    specs = parse_rust_chain_specs(text, scanner)
    circuits: list[dict[str, Any]] = []
    pos = 0
    while pos < len(text):
        m = RUST_CHAIN_NEW_RE.search(text, pos)
        if not m:
            break
        arity = int(m.group(1))
        open_paren = m.end() - 1
        close_paren = scanner.find_matching(open_paren, "(", ")")
        if close_paren == -1:
            break
        args = scanner.split_top_level(open_paren + 1, close_paren)
        spec_ref = args[0].strip().lstrip("&").strip() if args else ""
        spec = specs.get(spec_ref)
        if spec and len(spec["steps"]) == arity and len(args) == arity + 1:
            fn_name = ""
            header_text = ""
            for h_start, _h_end, h_fn, h_txt, _h_comp in fn_headers:
                if h_start <= m.start():
                    fn_name = h_fn
                    header_text = h_txt
                else:
                    break
            step_fns = [clean_step_fn(a) for a in args[1:]]
            chips = [
                {
                    "id": step["id"],
                    "in_port": step["in_port"],
                    "out_port": step["out_port"],
                    "effect": step["effect"],
                    "step_fn": step_fns[i],
                }
                for i, step in enumerate(spec["steps"])
            ]
            body_snippet = text[m.start() : close_paren + 1]
            wasm_calls: list[str] = []
            if (
                "SealedChipHost" in text
                or "load_from_sealed_catalog" in text
                or "SEALED_" in body_snippet
            ):
                for sr in sealed_refs:
                    if sr["chip_id"] not in wasm_calls:
                        wasm_calls.append(sr["chip_id"])
            circuits.append(
                {
                    "id": spec["id"],
                    "language": "rust",
                    "file": rel,
                    "line": scanner.line_of(m.start()),
                    "fn": fn_name or spec["id"],
                    "compiled_macro": False,
                    "cold_input": infer_cold_input(header_text),
                    "entry_port": spec["entry_port"],
                    "exit_port": spec["exit_port"],
                    "chips": chips,
                    "wasm_calls": wasm_calls,
                }
            )
        pos = close_paren + 1
    return circuits


def extract_circuits_from_file(
    root: Path, fpath: Path
) -> tuple[list[dict[str, Any]], dict[str, list[dict[str, Any]]]]:
    rel = fpath.relative_to(root).as_posix()
    text = fpath.read_text(encoding="utf-8", errors="replace")
    is_rust = fpath.suffix == ".rs"
    scanner = SourceScanner(text, is_rust=is_rust)
    circuits: list[dict[str, Any]] = []
    sealed_refs: list[dict[str, Any]] = []

    const_values: dict[str, str] = {}
    for m in SEALED_CONST_RE.finditer(text):
        sym, val = m.group(1), m.group(2)
        const_values[sym] = val
        if sym.endswith("CHIP_ID"):
            sealed_refs.append(
                {
                    "kind": "constant",
                    "symbol": sym,
                    "chip_id": val,
                    "file": rel,
                    "line": scanner.line_of(m.start()),
                }
            )
    for m in SEALED_CALL_RE.finditer(text):
        sealed_refs.append(
            {
                "kind": "catalog_load",
                "symbol": "load_from_sealed_catalog",
                "chip_id": m.group(1),
                "file": rel,
                "line": scanner.line_of(m.start()),
            }
        )
    for m in SEALED_HOST_NEW_RE.finditer(text):
        id_expr = unquote_literal(m.group(1).strip())
        ver_expr = unquote_literal(m.group(2).strip())
        chip_id = const_values.get(id_expr, id_expr)
        chip_ver = const_values.get(ver_expr, ver_expr)
        label = f"{chip_id}@{chip_ver}" if chip_ver and chip_ver != chip_id else chip_id
        sealed_refs.append(
            {
                "kind": "sealed_host",
                "symbol": "SealedChipHost::new",
                "chip_id": label,
                "file": rel,
                "line": scanner.line_of(m.start()),
            }
        )

    if is_rust:
        fn_headers: list[tuple[int, int, str, str, bool]] = []
        for fm in RUST_FN_SIG_RE.finditer(text):
            fn_headers.append(
                (
                    fm.start(),
                    fm.end(),
                    fm.group("fn"),
                    fm.group(0),
                    "compile_chips" in fm.group(0),
                )
            )
        pos = 0
        while pos < len(text):
            m = RUST_BIND_RE.search(text, pos)
            if not m:
                break
            open_paren = m.end() - 1
            close_paren = scanner.find_matching(open_paren, "(", ")")
            if close_paren == -1:
                break
            args = scanner.split_top_level(open_paren + 1, close_paren)
            if len(args) >= 4:
                circuit_id = unquote_literal(args[0])
                entry_port = unquote_literal(args[1])
                exit_port = unquote_literal(args[2])
                chips = parse_rust_chips(args[3])
                fn_name = ""
                header_text = ""
                compiled = False
                for h_start, _h_end, h_fn, h_txt, h_comp in fn_headers:
                    if h_start <= m.start():
                        fn_name = h_fn
                        header_text = h_txt
                        compiled = h_comp
                    else:
                        break
                body_snippet = text[m.start() : close_paren + 1]
                wasm_calls: list[str] = []
                if "SealedChipHost" in text or "load_from_sealed_catalog" in text or "SEALED_" in body_snippet:
                    for sr in sealed_refs:
                        if sr["chip_id"] not in wasm_calls:
                            wasm_calls.append(sr["chip_id"])
                circuits.append(
                    {
                        "id": circuit_id,
                        "language": "rust",
                        "file": rel,
                        "line": scanner.line_of(m.start()),
                        "fn": fn_name or circuit_id,
                        "compiled_macro": compiled,
                        "cold_input": infer_cold_input(header_text),
                        "entry_port": entry_port,
                        "exit_port": exit_port,
                        "chips": chips,
                        "wasm_calls": wasm_calls,
                    }
                )
            pos = close_paren + 1
        circuits.extend(parse_rust_chain_circuits(text, scanner, rel, fn_headers, sealed_refs))
    else:
        pos = 0
        while pos < len(text):
            m = TS_BIND_RE.search(text, pos)
            if not m:
                break
            open_paren = m.end() - 1
            close_paren = scanner.find_matching(open_paren, "(", ")")
            if close_paren == -1:
                break
            args = scanner.split_top_level(open_paren + 1, close_paren)
            if len(args) >= 4:
                circuit_id = unquote_literal(args[0])
                entry_port = unquote_literal(args[1])
                exit_port = unquote_literal(args[2])
                chips = parse_ts_chips(args[3])
                ctx = text[max(0, m.start() - 240) : m.start()]
                fm = re.search(r"(?:function|const)\s+([A-Za-z_][A-Za-z0-9_]*)", ctx)
                fn_name = fm.group(1) if fm else circuit_id
                circuits.append(
                    {
                        "id": circuit_id,
                        "language": "typescript",
                        "file": rel,
                        "line": scanner.line_of(m.start()),
                        "fn": fn_name,
                        "compiled_macro": False,
                        "cold_input": infer_cold_input(ctx),
                        "entry_port": entry_port,
                        "exit_port": exit_port,
                        "chips": chips,
                        "wasm_calls": [],
                    }
                )
            pos = close_paren + 1

    return circuits, {"sealed_refs": sealed_refs}


def validate_circuit_topology(circuit: dict[str, Any]) -> list[dict[str, Any]]:
    chips = circuit["chips"]
    cid = circuit["id"]
    entry = circuit["entry_port"]
    exit_p = circuit["exit_port"]
    errors: list[dict[str, Any]] = []
    if not chips:
        errors.append({"circuit": cid, "kind": "EMPTY_CIRCUIT", "detail": "circuit declares 0 chips"})
        circuit["wires"] = []
        circuit["topo_order"] = []
        return errors

    producers: dict[str, list[int]] = defaultdict(list)
    for idx, ch in enumerate(chips):
        producers[ch["out_port"]].append(idx)

    wires: list[dict[str, str]] = []
    adj: dict[int, list[int]] = defaultdict(list)
    indeg = [0] * len(chips)

    for idx, ch in enumerate(chips):
        in_p = ch["in_port"]
        if in_p == entry:
            wires.append({"from": entry, "to": ch["id"], "port": in_p})
        elif in_p in producers:
            for prev_idx in producers[in_p]:
                wires.append({"from": chips[prev_idx]["id"], "to": ch["id"], "port": in_p})
                adj[prev_idx].append(idx)
                indeg[idx] += 1
        else:
            errors.append(
                {
                    "circuit": cid,
                    "kind": "BROKEN_INPUT_WIRE",
                    "chip": ch["id"],
                    "port": in_p,
                    "detail": f"chip '{ch['id']}' expects input '{in_p}' with no producer or circuit entry",
                }
            )
        if ch["out_port"] == exit_p:
            wires.append({"from": ch["id"], "to": exit_p, "port": exit_p})

    q = deque(i for i in range(len(chips)) if indeg[i] == 0)
    order: list[str] = []
    while q:
        u = q.popleft()
        order.append(chips[u]["id"])
        for v in adj[u]:
            indeg[v] -= 1
            if indeg[v] == 0:
                q.append(v)

    if len(order) != len(chips):
        cycle_nodes = [chips[i]["id"] for i in range(len(chips)) if indeg[i] > 0]
        errors.append(
            {
                "circuit": cid,
                "kind": "CYCLE_DETECTED",
                "chips": cycle_nodes,
                "detail": f"cycle in circuit '{cid}' involving {cycle_nodes}",
            }
        )

    if exit_p and exit_p not in producers and not any(c["out_port"] == exit_p for c in chips):
        errors.append(
            {
                "circuit": cid,
                "kind": "MISSING_EXIT_WIRE",
                "port": exit_p,
                "detail": f"circuit '{cid}' exit port '{exit_p}' is never produced",
            }
        )

    circuit["wires"] = wires
    circuit["topo_order"] = order if len(order) == len(chips) else [c["id"] for c in chips]
    return errors


STOP_TOKENS = {
    "chip",
    "chips",
    "op",
    "mod",
    "src",
    "lib",
    "rs",
    "ts",
    "tsx",
    "js",
    "mjs",
    "wasm",
    "crates",
    "packages",
    "rust",
    "operators",
    "subjects",
    "config",
    "table",
    "tables",
    "main",
    "index",
}


def tokenize_hint(value: str) -> set[str]:
    return {
        tok
        for tok in re.split(r"[^a-zA-Z0-9]+", value.lower())
        if len(tok) >= 3 and tok not in STOP_TOKENS
    }


def perm_label(p: dict[str, Any]) -> str:
    actor = str(p.get("Actor") or "").strip()
    channel = str(p.get("Channel") or "").strip()
    target = str(p.get("Target") or "").strip()
    effect = str(p.get("Effect") or "").strip()
    if actor or channel:
        rhs = target or effect
        base = f"{actor}:{channel}" if channel else actor
        return f"{base}->{rhs}".strip(":->")
    return str(p.get("name") or p.get("_module") or "permission")


def table_row_label(kind: str, item: dict[str, Any]) -> str:
    if kind == "permissions":
        return perm_label(item)
    for key in ("Object", "From", "TargetOp", "Protocol", "name", "_module"):
        val = str(item.get(key) or "").strip()
        if val:
            if kind == "transitions" and item.get("From") and item.get("To"):
                return f"{val}:{item.get('From')}->{item.get('To')}"
            if kind == "relations" and item.get("To"):
                return f"{val}->{item.get('To')}"
            return val
    return kind


def bind_circuits_and_warnings(
    circuits: list[dict[str, Any]],
    tables: dict[str, Any],
    sealed_refs: list[dict[str, Any]],
) -> list[dict[str, Any]]:
    warnings: list[dict[str, Any]] = []
    objects = tables.get("objects", [])
    permissions = tables.get("permissions", [])
    transitions = tables.get("transitions", [])
    decisions = tables.get("decisions", [])
    routes = tables.get("routes", [])

    object_names = [
        str(o.get("Object") or o.get("name") or "").strip()
        for o in objects
        if (o.get("Object") or o.get("name"))
    ]

    for circ in circuits:
        cid_tokens = tokenize_hint(circ["id"]) | tokenize_hint(circ["file"]) | tokenize_hint(circ["fn"])
        matched_objs: list[str] = []
        for obj_name in object_names:
            if obj_name.lower() in cid_tokens or tokenize_hint(obj_name) & cid_tokens:
                matched_objs.append(obj_name)
        circ["bound_objects"] = sorted(set(matched_objs))

        bound_perms: list[str] = []
        for p in permissions:
            p_file, _ = split_source_loc(p)
            plabel = perm_label(p)
            p_tokens = (
                tokenize_hint(str(p.get("Actor", "")))
                | tokenize_hint(str(p.get("Channel", "")))
                | tokenize_hint(str(p.get("_module", "")))
                | tokenize_hint(p_file)
            )
            if p_file == circ["file"] or (p_tokens & cid_tokens) or any(
                o.lower() in plabel.lower() or o.lower() in str(p.get("Target", "")).lower()
                for o in matched_objs
            ):
                bound_perms.append(plabel)
        circ["bound_permissions"] = sorted(set(bound_perms))

        bound_tables: list[str] = []
        for t in transitions + decisions + routes:
            t_file, _ = split_source_loc(t)
            t_obj = str(t.get("Object") or t.get("name") or t.get("_module") or "").strip()
            if t_file == circ["file"] or (
                t_obj and (tokenize_hint(t_obj) & cid_tokens or t_obj in matched_objs)
            ):
                if t_obj:
                    bound_tables.append(t_obj)
        circ["bound_tables"] = sorted(set(bound_tables))

        for sr in sealed_refs:
            sr_tokens = tokenize_hint(sr["chip_id"]) | tokenize_hint(sr["file"])
            if sr["file"] == circ["file"] or (sr_tokens & cid_tokens):
                if sr["chip_id"] not in circ["wasm_calls"]:
                    circ["wasm_calls"].append(sr["chip_id"])

        effects = {c["effect"] for c in circ["chips"]}
        if circ["cold_input"] == "()" and any(e not in ("Pure", "Compute") for e in effects):
            warnings.append(
                {
                    "circuit": circ["id"],
                    "file": circ["file"],
                    "line": circ["line"],
                    "kind": "EMPTY_COLD_SLOT_WITH_IO",
                    "detail": f"circuit '{circ['id']}' performs non-pure effects ({sorted(effects)}) with empty cold slot ()",
                }
            )
        if any(e in ("Write", "External") for e in effects) and not circ["bound_permissions"] and permissions:
            warnings.append(
                {
                    "circuit": circ["id"],
                    "file": circ["file"],
                    "line": circ["line"],
                    "kind": "UNGATED_WRITE_OR_EXTERNAL",
                    "detail": f"circuit '{circ['id']}' declares Write/External effect with no matched permission rule",
                }
            )
    return warnings


def build_file_index(
    root: Path,
    files: list[Path],
    tables: dict[str, Any],
    circuits: list[dict[str, Any]],
    sealed_refs: list[dict[str, Any]],
) -> dict[str, dict[str, Any]]:
    index: dict[str, dict[str, Any]] = {}

    def ensure(rel: str) -> dict[str, Any]:
        if rel not in index:
            index[rel] = {
                "kind": "unknown",
                "circuits": [],
                "tables": [],
                "wasm_chips": [],
            }
        return index[rel]

    for circ in circuits:
        entry = ensure(circ["file"])
        entry["kind"] = "circuit"
        if circ["id"] not in entry["circuits"]:
            entry["circuits"].append(circ["id"])
        for wc in circ.get("wasm_calls", []):
            if wc not in entry["wasm_chips"]:
                entry["wasm_chips"].append(wc)

    for kind, items in tables.items():
        if not isinstance(items, list):
            continue
        for item in items:
            rel, _line = split_source_loc(item)
            if not rel:
                continue
            entry = ensure(rel)
            if entry["kind"] == "unknown":
                if kind in ("objects", "relations") or any(h in rel.lower() for h in ONTOLOGY_HINTS):
                    entry["kind"] = "ontology"
                elif kind == "chips":
                    entry["kind"] = "chip_registry"
                else:
                    entry["kind"] = "table"
            tname = f"{kind}:{table_row_label(kind, item)}"
            if tname not in entry["tables"]:
                entry["tables"].append(tname)

    for sr in sealed_refs:
        entry = ensure(sr["file"])
        if entry["kind"] == "unknown":
            entry["kind"] = "wasm_bridge"
        if sr["chip_id"] not in entry["wasm_chips"]:
            entry["wasm_chips"].append(sr["chip_id"])

    # Index ontology source files even if objects table lacks per-row Source lines
    for fpath in files:
        rel = fpath.relative_to(root).as_posix()
        lower = rel.lower()
        if any(h in lower for h in ONTOLOGY_HINTS):
            entry = ensure(rel)
            if entry["kind"] == "unknown":
                entry["kind"] = "ontology"
        elif any(h in lower for h in WASM_BRIDGE_HINTS) and rel in index:
            if index[rel]["kind"] == "unknown":
                index[rel]["kind"] = "wasm_bridge"

    return dict(sorted(index.items()))


def normalize_chip_registry(rows: list[dict[str, Any]]) -> list[dict[str, Any]]:
    registry: list[dict[str, Any]] = []
    for row in rows:
        rel, line = split_source_loc(row)
        chip_id = str(row.get("ChipId") or row.get("name") or "").strip()
        if not chip_id:
            continue
        registry.append(
            {
                "chip_id": chip_id,
                "tier": str(row.get("Tier") or "").strip().upper(),
                "cold_policy": str(row.get("ColdPolicy") or "").strip(),
                "in_port": str(row.get("InPort") or "").strip(),
                "out_port": str(row.get("OutPort") or "").strip(),
                "effect": str(row.get("Effect") or "").strip(),
                "owner": str(row.get("Owner") or row.get("_module") or "").strip(),
                "sealed_ref": str(row.get("SealedRef") or "").strip(),
                "file": rel,
                "line": line,
            }
        )
    return sorted(registry, key=lambda r: (r["tier"], r["chip_id"], r["file"], r["line"]))


def compute_registry_and_reuse(
    circuits: list[dict[str, Any]],
    tables: dict[str, Any],
    sealed_refs: list[dict[str, Any]],
    chip_registry: list[dict[str, Any]],
    require_registry: bool = False,
) -> tuple[dict[str, Any], list[dict[str, Any]], list[dict[str, Any]], list[dict[str, Any]]]:
    registry_errors: list[dict[str, Any]] = []
    reuse_errors: list[dict[str, Any]] = []
    extra_warnings: list[dict[str, Any]] = []

    step_fn_circuits: dict[str, set[str]] = defaultdict(set)
    chip_id_circuits: dict[str, set[str]] = defaultdict(set)
    ref_to_circuits: dict[str, set[str]] = defaultdict(set)

    single_chip_circuits: list[str] = []
    two_chip_circuits = 0
    empty_cold_circuits = 0

    circuit_ids = {c["id"] for c in circuits}
    sealed_ids = set()
    for sr in sealed_refs:
        raw_id = str(sr.get("chip_id") or "")
        if raw_id:
            sealed_ids.add(raw_id)
            sealed_ids.add(raw_id.split("@", 1)[0])

    for c in circuits:
        cid = c["id"]
        chips = c["chips"]
        if len(chips) == 1:
            single_chip_circuits.append(cid)
            err = {
                "circuit": cid,
                "file": c["file"],
                "line": c["line"],
                "kind": "SINGLE_CHIP_SHELL",
                "detail": f"circuit '{cid}' wraps only 1 chip; call the pure function directly instead of StaticChain",
            }
            reuse_errors.append(err)
            extra_warnings.append(err)
        elif len(chips) == 2:
            two_chip_circuits += 1
        if c.get("cold_input") == "()":
            empty_cold_circuits += 1

        for ch in chips:
            step_fn = str(ch.get("step_fn") or "").strip()
            ch_id = str(ch.get("id") or "").strip()
            if step_fn:
                step_fn_circuits[step_fn].add(cid)
                ref_to_circuits[step_fn].add(cid)
                ref_to_circuits[step_fn.split("::")[-1]].add(cid)
            if ch_id:
                chip_id_circuits[ch_id].add(cid)
                ref_to_circuits[ch_id].add(cid)
        for wc in c.get("wasm_calls", []):
            raw_wc = str(wc or "").strip()
            if raw_wc:
                ref_to_circuits[raw_wc].add(cid)
                ref_to_circuits[raw_wc.split("@", 1)[0]].add(cid)

    if require_registry and not chip_registry:
        registry_errors.append(
            {
                "kind": "MISSING_CHIP_REGISTRY",
                "detail": "no @table:chips registry declarations found",
            }
        )
    if require_registry and not tables.get("objects", []):
        registry_errors.append(
            {
                "kind": "MISSING_OBJECTS_TABLE",
                "detail": "no @table:objects ontology declarations found",
            }
        )

    tier_counts = {"L0": 0, "L1": 0, "L2": 0}
    l0_reuse_fanin: dict[str, list[str]] = {}
    seen_reg: dict[str, dict[str, Any]] = {}

    if chip_registry:
        for reg in chip_registry:
            rid = reg["chip_id"]
            tier = reg["tier"]
            if rid in seen_reg:
                registry_errors.append(
                    {
                        "kind": "DUPLICATE_REGISTERED_CHIP",
                        "chip_id": rid,
                        "file": reg["file"],
                        "line": reg["line"],
                        "detail": f"chip '{rid}' is registered more than once in @table:chips",
                    }
                )
            else:
                seen_reg[rid] = reg

            if tier not in tier_counts:
                registry_errors.append(
                    {
                        "kind": "INVALID_CHIP_TIER",
                        "chip_id": rid,
                        "tier": tier,
                        "detail": f"chip '{rid}' has invalid tier '{tier}' (expected L0, L1, or L2)",
                    }
                )
            else:
                tier_counts[tier] += 1

            sealed_base = reg["sealed_ref"].split("@", 1)[0] if reg["sealed_ref"] else ""
            fanin_circuits = set(ref_to_circuits.get(rid, set()))
            if sealed_base:
                fanin_circuits.update(ref_to_circuits.get(sealed_base, set()))
                fanin_circuits.update(ref_to_circuits.get(reg["sealed_ref"], set()))

            is_alive = (
                rid in circuit_ids
                or bool(fanin_circuits)
                or rid in sealed_ids
                or (bool(sealed_base) and sealed_base in sealed_ids)
            )
            if not is_alive:
                registry_errors.append(
                    {
                        "kind": "DEAD_REGISTERED_CHIP",
                        "chip_id": rid,
                        "file": reg["file"],
                        "line": reg["line"],
                        "detail": f"registered chip '{rid}' has no matching circuit, step, or sealed reference",
                    }
                )

            if tier == "L0":
                sorted_fanin = sorted(fanin_circuits)
                l0_reuse_fanin[rid] = sorted_fanin
                cold = reg["cold_policy"]
                if (not cold or cold == "()") and cold.lower() != "stateless":
                    err = {
                        "kind": "L0_EMPTY_COLD_POLICY",
                        "chip_id": rid,
                        "file": reg["file"],
                        "line": reg["line"],
                        "detail": f"L0 chip '{rid}' must declare a typed cold policy table (or 'Stateless')",
                    }
                    reuse_errors.append(err)
                    extra_warnings.append(err)
                if len(sorted_fanin) < 2:
                    reuse_errors.append(
                        {
                            "kind": "UNDERUSED_L0_CHIP",
                            "chip_id": rid,
                            "fanin": len(sorted_fanin),
                            "circuits": sorted_fanin,
                            "detail": f"L0 chip '{rid}' is reused by {len(sorted_fanin)} circuit(s); minimum fan-in is 2",
                        }
                    )

        for cid in sorted(circuit_ids):
            if cid not in seen_reg:
                registry_errors.append(
                    {
                        "kind": "UNREGISTERED_CHIP",
                        "chip_id": cid,
                        "detail": f"circuit '{cid}' is not registered in @table:chips",
                    }
                )

    reuse_metrics = {
        "total_circuits": len(circuits),
        "total_chips": sum(len(c["chips"]) for c in circuits),
        "unique_step_fns": len(step_fn_circuits),
        "reused_step_fns": sum(1 for v in step_fn_circuits.values() if len(v) >= 2),
        "reused_chip_ids": sum(1 for v in chip_id_circuits.values() if len(v) >= 2),
        "single_chip_circuits": sorted(single_chip_circuits),
        "two_chip_circuits": two_chip_circuits,
        "empty_cold_circuits": empty_cold_circuits,
        "registered_chips": len(chip_registry),
        "tier_counts": tier_counts,
        "l0_reuse_fanin": l0_reuse_fanin,
    }
    return reuse_metrics, registry_errors, reuse_errors, extra_warnings


CIRCUIT_PURE_MARKER_RE = re.compile(r"(?://|/\*)\s*@chip:circuit-pure\b")
CFG_TEST_ATTR_RE = re.compile(r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]")
EXTERNAL_DTO_MARKER_RE = re.compile(r"(?://|/\*)\s*@ontology:external-dto\b")
ITER_SEARCH_RE = re.compile(
    r"\.(?:iter|iter_mut|into_iter)\s*\(\s*\)\s*\.\s*(?:find|any|position)\s*\("
)

DEFAULT_SHELL_MANIFEST = ".appsdk/shell-manifest.json"
FALLBACK_SHELL_ALLOWLIST = "tools/v4-ast-gate/shell-allowlist.json"
DEFAULT_SHELL_MAX_LINES = 50
DEFAULT_SHELL_MAX_BRANCHES = 6

BANNED_REIMPL_FN_NAMES = frozenset(
    {
        "find_rule",
        "eval_pla",
        "transition_reduce",
        "lookup_unique",
        "retry_backoff",
    }
)
BANNED_REIMPL_ALLOW_PATH_HINTS = (
    "pipeline_runtime",
    "table-engine",
    "table_engine",
    "routecodex-v3-fsm",
)
BANNED_REIMPL_ALLOW_CRATES = frozenset(
    {
        "pipeline_runtime",
        "appsdk-table-engine",
        "table-engine",
        "routecodex-v3-fsm",
    }
)

JS_NON_METHOD_KEYWORDS = frozenset(
    {
        "if",
        "else",
        "for",
        "while",
        "do",
        "switch",
        "case",
        "default",
        "catch",
        "try",
        "finally",
        "with",
        "return",
        "throw",
        "new",
        "typeof",
        "void",
        "delete",
        "await",
        "yield",
        "super",
        "function",
        "class",
        "import",
        "export",
        "extends",
        "implements",
    }
)

RUST_BRANCH_RE = re.compile(r"\b(else\s+if|if|match|for|while|loop)\b")
JS_BRANCH_RE = re.compile(r"\b(else\s+if|if|switch|for|while)\b")
RUST_STRUCT_RE = re.compile(r"(?:\bpub(?:\([^)]*\))?\s+)?\bstruct\s+([A-Za-z_][A-Za-z0-9_]*)\b")
TS_CLASS_RE = re.compile(
    r"(?:\bexport\s+)?(?:\bdefault\s+)?(?:\babstract\s+)?\bclass\s+([A-Za-z_$][A-Za-z0-9_$]*)\b"
)
RUST_FN_DEF_RE = re.compile(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)\b")
TS_FN_DECL_RE = re.compile(r"\bfunction\s*\*?\s*([A-Za-z_$][A-Za-z0-9_$]*)\b")
TS_ARROW_DECL_RE = re.compile(
    r"\b(?:const|let|var)\s+([A-Za-z_$][A-Za-z0-9_$]*)\b"
)
TS_METHOD_CAND_RE = re.compile(r"\b([A-Za-z_$][A-Za-z0-9_$]*)\s*(?:<|\()")


def normalize_rel_path(raw: str) -> str:
    norm = raw.strip().replace("\\", "/")
    while norm.startswith("./"):
        norm = norm[2:]
    return norm.lstrip("/")


def load_project_governance(root: Path) -> dict[str, Any]:
    """Read `.appsdk/project.json` and shell manifest for anti-bloat governance."""
    proj_path = root / ".appsdk" / "project.json"
    zero_debt = False
    max_lines = DEFAULT_SHELL_MAX_LINES
    max_branches = DEFAULT_SHELL_MAX_BRANCHES
    manifest_rel = DEFAULT_SHELL_MANIFEST
    declared_dirs: list[str] = []
    warnings: list[dict[str, Any]] = []

    if proj_path.is_file():
        try:
            cfg = json.loads(proj_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as exc:
            cfg = {}
            warnings.append(
                {
                    "kind": "PROJECT_JSON_PARSE_ERROR",
                    "detail": f"failed to parse .appsdk/project.json: {exc}",
                }
            )
        if isinstance(cfg, dict):
            zero_debt = cfg.get("zero_debt") is True
            for key in ("skeleton", "operators", "config"):
                val = cfg.get(key)
                if isinstance(val, str) and val.strip():
                    declared_dirs.append(normalize_rel_path(val).rstrip("/"))
            bb = cfg.get("bloat_budget")
            if isinstance(bb, dict):
                sm = bb.get("shell_manifest")
                if isinstance(sm, str) and sm.strip():
                    manifest_rel = normalize_rel_path(sm)
                limits = bb.get("shell_fn_limits")
                if isinstance(limits, dict):
                    ml = limits.get("max_lines")
                    if isinstance(ml, int) and not isinstance(ml, bool) and ml > 0:
                        max_lines = ml
                    mb = limits.get("max_branches")
                    if isinstance(mb, int) and not isinstance(mb, bool) and mb >= 0:
                        max_branches = mb

    shell_files: list[str] = []
    manifest_source = ""
    manifest_error = ""
    primary_manifest = root / manifest_rel
    fallback_manifest = root / FALLBACK_SHELL_ALLOWLIST

    target_manifest: Path | None = None
    if primary_manifest.is_file():
        target_manifest = primary_manifest
        manifest_source = manifest_rel
    elif fallback_manifest.is_file():
        target_manifest = fallback_manifest
        manifest_source = FALLBACK_SHELL_ALLOWLIST

    if target_manifest is not None:
        try:
            raw_m = json.loads(target_manifest.read_text(encoding="utf-8"))
            entries: list[Any] | None = None
            if isinstance(raw_m, list):
                entries = raw_m
            elif isinstance(raw_m, dict):
                matched_key: str | None = None
                for key in ("files", "allowlist", "paths"):
                    if key in raw_m:
                        matched_key = key
                        val = raw_m[key]
                        if not isinstance(val, list):
                            manifest_error = (
                                f"invalid shell manifest '{manifest_source}': "
                                f"key '{key}' must be a list"
                            )
                        else:
                            entries = val
                        break
                if matched_key is None:
                    manifest_error = (
                        f"invalid shell manifest '{manifest_source}': "
                        "expected list or object with 'files', 'allowlist', or 'paths' array"
                    )
            else:
                manifest_error = (
                    f"invalid shell manifest '{manifest_source}': "
                    "top-level JSON value must be a list or object"
                )
            if not manifest_error and entries is not None:
                seen: set[str] = set()
                for idx, entry in enumerate(entries):
                    p_str = ""
                    if isinstance(entry, str):
                        p_str = entry
                    elif isinstance(entry, dict) and isinstance(entry.get("path"), str):
                        p_str = entry["path"]
                    else:
                        manifest_error = (
                            f"invalid shell manifest '{manifest_source}': "
                            f"entry[{idx}] must be a path string or object with string 'path'"
                        )
                        shell_files = []
                        break
                    norm_p = normalize_rel_path(p_str)
                    if not norm_p:
                        manifest_error = (
                            f"invalid shell manifest '{manifest_source}': "
                            f"entry[{idx}] has empty path"
                        )
                        shell_files = []
                        break
                    if norm_p not in seen:
                        seen.add(norm_p)
                        shell_files.append(norm_p)
        except (OSError, json.JSONDecodeError) as exc:
            manifest_error = f"failed to parse shell manifest '{manifest_source}': {exc}"

    return {
        "zero_debt": zero_debt,
        "max_lines": max_lines,
        "max_branches": max_branches,
        "manifest_source": manifest_source,
        "manifest_error": manifest_error,
        "shell_files": shell_files,
        "declared_dirs": sorted(set(declared_dirs)),
        "warnings": warnings,
    }


def _mask_span(chars: list[str], start: int, end: int) -> None:
    for idx in range(start, min(end, len(chars))):
        if chars[idx] != "\n":
            chars[idx] = " "


def mask_non_code_and_cfg_test(text: str, is_rust: bool) -> str:
    """Replace comments, string/char literals, and Rust `#[cfg(test)]` items with spaces."""
    scanner = SourceScanner(text, is_rust=is_rust)
    chars = list(text)
    n = len(text)
    pos = 0
    while pos < n:
        if is_rust and text[pos] == "#":
            m_cfg = CFG_TEST_ATTR_RE.match(text, pos)
            if m_cfg:
                cur = m_cfg.end()
                while cur < n:
                    nxt = scanner.advance_code(cur)
                    if nxt != cur + 1:
                        cur = nxt
                        continue
                    ch = text[cur]
                    if ch.isspace():
                        cur += 1
                        continue
                    if ch == "#" and cur + 1 < n and text[cur + 1] == "[":
                        end_attr = scanner.find_matching(cur + 1, "[", "]")
                        cur = n if end_attr == -1 else end_attr + 1
                        continue
                    if ch == "{":
                        end_brace = scanner.find_matching(cur, "{", "}")
                        cur = n if end_brace == -1 else end_brace + 1
                        break
                    if ch == ";":
                        cur += 1
                        break
                    cur += 1
                _mask_span(chars, pos, cur)
                pos = cur
                continue
        nxt = scanner.advance_code(pos)
        if nxt != pos + 1:
            _mask_span(chars, pos, nxt)
            pos = nxt
            continue
        pos += 1
    return "".join(chars)


def _find_matching_delim(text: str, open_pos: int, open_ch: str, close_ch: str) -> int:
    depth = 0
    n = len(text)
    pos = open_pos
    while pos < n:
        ch = text[pos]
        if ch == open_ch:
            depth += 1
        elif ch == close_ch:
            depth -= 1
            if depth == 0:
                return pos
        pos += 1
    return -1


def _skip_ws(text: str, pos: int) -> int:
    n = len(text)
    while pos < n and text[pos].isspace():
        pos += 1
    return pos


def _find_body_brace(text: str, start: int, allow_inline_type_brace: bool = False) -> int:
    """Advance from after `)` to the function body `{`, stopping at `;`."""
    n = len(text)
    pos = start
    depth_angle = 0
    depth_paren = 0
    depth_brack = 0
    while pos < n:
        ch = text[pos]
        if ch == "<":
            depth_angle += 1
        elif ch == ">":
            if depth_angle > 0:
                depth_angle -= 1
        elif ch == "(":
            depth_paren += 1
        elif ch == ")":
            depth_paren = max(0, depth_paren - 1)
        elif ch == "[":
            depth_brack += 1
        elif ch == "]":
            depth_brack = max(0, depth_brack - 1)
        elif depth_angle == 0 and depth_paren == 0 and depth_brack == 0:
            if ch == ";":
                return -1
            if ch == "{":
                if allow_inline_type_brace:
                    end_b = _find_matching_delim(text, pos, "{", "}")
                    if end_b != -1:
                        after = _skip_ws(text, end_b + 1)
                        if after < n and text[after] == "{":
                            pos = after
                            continue
                return pos
        pos += 1
    return -1


def _skip_optional_generics(text: str, pos: int) -> int:
    pos = _skip_ws(text, pos)
    if pos < len(text) and text[pos] == "<":
        end_g = _find_matching_delim(text, pos, "<", ">")
        if end_g != -1:
            return _skip_ws(text, end_g + 1)
    return pos


def extract_rust_functions(masked: str, line_of: Any) -> list[dict[str, Any]]:
    funcs: list[dict[str, Any]] = []
    n = len(masked)
    pos = 0
    while pos < n:
        m = RUST_FN_DEF_RE.search(masked, pos)
        if not m:
            break
        prev = masked[m.start() - 1] if m.start() > 0 else " "
        if prev == "." or prev.isalnum() or prev == "_":
            pos = m.end()
            continue
        name = m.group(1)
        cur = _skip_optional_generics(masked, m.end())
        if cur >= n or masked[cur] != "(":
            pos = m.end()
            continue
        end_paren = _find_matching_delim(masked, cur, "(", ")")
        if end_paren == -1:
            break
        open_brace = _find_body_brace(masked, end_paren + 1)
        if open_brace == -1:
            pos = end_paren + 1
            continue
        close_brace = _find_matching_delim(masked, open_brace, "{", "}")
        if close_brace == -1:
            break
        funcs.append(
            {
                "name": name,
                "start_line": line_of(m.start()),
                "end_line": line_of(close_brace),
                "body_start": open_brace + 1,
                "body_end": close_brace,
            }
        )
        pos = close_brace + 1
    return funcs


def _extract_ts_arrow_at(masked: str, m: re.Match[str], line_of: Any) -> dict[str, Any] | None:
    n = len(masked)
    cur = _skip_ws(masked, m.end())
    # Skip optional type annotation `: Type =`
    if cur < n and masked[cur] == ":":
        cur += 1
        d_angle = d_paren = d_brack = d_brace = 0
        while cur < n:
            ch = masked[cur]
            if ch == "<":
                d_angle += 1
            elif ch == ">":
                if d_angle > 0:
                    d_angle -= 1
            elif ch == "(":
                d_paren += 1
            elif ch == ")":
                d_paren = max(0, d_paren - 1)
            elif ch == "[":
                d_brack += 1
            elif ch == "]":
                d_brack = max(0, d_brack - 1)
            elif ch == "{":
                d_brace += 1
            elif ch == "}":
                d_brace = max(0, d_brace - 1)
            elif d_angle == 0 and d_paren == 0 and d_brack == 0 and d_brace == 0:
                if ch == "=":
                    break
                if ch == ";":
                    return None
            cur += 1
    if cur >= n or masked[cur] != "=" or masked.startswith("==", cur):
        return None
    cur = _skip_ws(masked, cur + 1)
    if masked.startswith("async", cur) and (cur + 5 == n or not (masked[cur + 5].isalnum() or masked[cur + 5] in "_$")):
        cur = _skip_ws(masked, cur + 5)
    cur = _skip_optional_generics(masked, cur)
    if cur >= n:
        return None
    if masked[cur] == "(":
        end_p = _find_matching_delim(masked, cur, "(", ")")
        if end_p == -1:
            return None
        cur = _skip_ws(masked, end_p + 1)
    elif masked[cur].isalpha() or masked[cur] in "_$":
        while cur < n and (masked[cur].isalnum() or masked[cur] in "_$"):
            cur += 1
        cur = _skip_ws(masked, cur)
    else:
        return None
    # Scan optional return type until `=>` (stop at `;` or top-level `=`)
    d_angle = d_paren = d_brack = d_brace = 0
    arrow_pos = -1
    while cur < n:
        if d_angle == 0 and d_paren == 0 and d_brack == 0 and d_brace == 0 and masked.startswith("=>", cur):
            arrow_pos = cur
            break
        ch = masked[cur]
        if ch == "<":
            d_angle += 1
        elif ch == ">":
            if d_angle > 0:
                d_angle -= 1
        elif ch == "(":
            d_paren += 1
        elif ch == ")":
            d_paren = max(0, d_paren - 1)
        elif ch == "[":
            d_brack += 1
        elif ch == "]":
            d_brack = max(0, d_brack - 1)
        elif ch == "{":
            d_brace += 1
        elif ch == "}":
            d_brace = max(0, d_brace - 1)
        elif d_angle == 0 and d_paren == 0 and d_brack == 0 and d_brace == 0 and ch in (";", "="):
            return None
        cur += 1
    if arrow_pos == -1:
        return None
    open_brace = _skip_ws(masked, arrow_pos + 2)
    if open_brace >= n or masked[open_brace] != "{":
        return None
    close_brace = _find_matching_delim(masked, open_brace, "{", "}")
    if close_brace == -1:
        return None
    return {
        "name": m.group(1),
        "start_line": line_of(m.start()),
        "end_line": line_of(close_brace),
        "body_start": open_brace + 1,
        "body_end": close_brace,
    }


def extract_ts_functions(masked: str, line_of: Any) -> list[dict[str, Any]]:
    funcs: list[dict[str, Any]] = []
    occupied: list[tuple[int, int]] = []
    n = len(masked)

    def overlaps(start: int, end: int) -> bool:
        return any(not (end < s or start > e) for s, e in occupied)

    # 1. `function name(...) { ... }`
    pos = 0
    while pos < n:
        m = TS_FN_DECL_RE.search(masked, pos)
        if not m:
            break
        prev = masked[m.start() - 1] if m.start() > 0 else " "
        if prev == "." or prev.isalnum() or prev in "_$":
            pos = m.end()
            continue
        cur = _skip_optional_generics(masked, m.end())
        if cur >= n or masked[cur] != "(":
            pos = m.end()
            continue
        end_p = _find_matching_delim(masked, cur, "(", ")")
        if end_p == -1:
            break
        open_b = _find_body_brace(masked, end_p + 1, allow_inline_type_brace=True)
        if open_b == -1:
            pos = end_p + 1
            continue
        close_b = _find_matching_delim(masked, open_b, "{", "}")
        if close_b == -1:
            break
        funcs.append(
            {
                "name": m.group(1),
                "start_line": line_of(m.start()),
                "end_line": line_of(close_b),
                "body_start": open_b + 1,
                "body_end": close_b,
            }
        )
        occupied.append((m.start(), close_b))
        pos = close_b + 1

    # 2. `const/let/var name = (...) => { ... }`
    pos = 0
    while pos < n:
        m = TS_ARROW_DECL_RE.search(masked, pos)
        if not m:
            break
        if overlaps(m.start(), m.end()):
            pos = m.end()
            continue
        fn_info = _extract_ts_arrow_at(masked, m, line_of)
        if fn_info is not None:
            funcs.append(fn_info)
            occupied.append((m.start(), fn_info["body_end"]))
            pos = fn_info["body_end"] + 1
        else:
            pos = m.end()

    # 3. Class / object method declarations `name(...) { ... }`
    pos = 0
    while pos < n:
        m = TS_METHOD_CAND_RE.search(masked, pos)
        if not m:
            break
        name = m.group(1)
        if name in JS_NON_METHOD_KEYWORDS or overlaps(m.start(), m.end()):
            pos = m.end()
            continue
        prev = masked[m.start() - 1] if m.start() > 0 else " "
        if prev == ".":
            pos = m.end()
            continue
        # Ensure previous non-whitespace token is not an operator/punctuation implying a call expression
        p_idx = m.start() - 1
        while p_idx >= 0 and masked[p_idx].isspace():
            p_idx -= 1
        if p_idx >= 0 and masked[p_idx] in ("=", "(", "[", "!", "&", "|", "+", "-", "*", "/", "?", ":"):
            pos = m.end()
            continue
        cur = _skip_optional_generics(masked, m.start() + len(name))
        if cur >= n or masked[cur] != "(":
            pos = m.end()
            continue
        end_p = _find_matching_delim(masked, cur, "(", ")")
        if end_p == -1:
            break
        after_p = _skip_ws(masked, end_p + 1)
        if after_p >= n or masked[after_p] not in (":", "{"):
            pos = end_p + 1
            continue
        open_b = _find_body_brace(masked, end_p + 1, allow_inline_type_brace=True)
        if open_b == -1:
            pos = end_p + 1
            continue
        # Reject `foo(...) =>` or `foo(...); bar {`
        between = masked[end_p + 1 : open_b]
        if ";" in between or "=>" in between or "=" in between:
            pos = end_p + 1
            continue
        close_b = _find_matching_delim(masked, open_b, "{", "}")
        if close_b == -1:
            break
        funcs.append(
            {
                "name": name,
                "start_line": line_of(m.start()),
                "end_line": line_of(close_b),
                "body_start": open_b + 1,
                "body_end": close_b,
            }
        )
        occupied.append((m.start(), close_b))
        pos = close_b + 1

    return sorted(funcs, key=lambda f: (f["start_line"], f["body_start"]))


def count_branch_keywords(body: str, is_rust: bool) -> int:
    pat = RUST_BRANCH_RE if is_rust else JS_BRANCH_RE
    count = 0
    for m in pat.finditer(body):
        prev_idx = m.start() - 1
        while prev_idx >= 0 and body[prev_idx].isspace():
            prev_idx -= 1
        if prev_idx >= 0 and body[prev_idx] == ".":
            continue
        if not is_rust:
            # Skip JS object literal property key like `{ switch: 1 }`
            after_idx = _skip_ws(body, m.end())
            if after_idx < len(body) and body[after_idx] == ":" and not body.startswith("::", after_idx):
                continue
        count += 1
    return count


def scan_shell_complexity(
    root: Path,
    shell_files: list[str],
    max_lines: int,
    max_branches: int,
    manifest_error: str = "",
) -> list[dict[str, Any]]:
    errors: list[dict[str, Any]] = []
    if manifest_error:
        errors.append({"kind": "SHELL_MANIFEST_INVALID", "detail": manifest_error})
    for rel in shell_files:
        if is_test_path(rel):
            continue
        fpath = root / rel
        if not fpath.is_file() or fpath.suffix not in SCAN_EXTS:
            continue
        try:
            text = fpath.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        is_rust = fpath.suffix == ".rs"
        scanner = SourceScanner(text, is_rust=is_rust)
        masked = mask_non_code_and_cfg_test(text, is_rust=is_rust)
        funcs = (
            extract_rust_functions(masked, scanner.line_of)
            if is_rust
            else extract_ts_functions(masked, scanner.line_of)
        )
        for fn in funcs:
            lines = fn["end_line"] - fn["start_line"] + 1
            branches = count_branch_keywords(masked[fn["body_start"] : fn["body_end"]], is_rust=is_rust)
            if lines > max_lines or branches > max_branches:
                errors.append(
                    {
                        "kind": "SHELL_FN_COMPLEXITY_EXCEEDED",
                        "file": rel,
                        "line": fn["start_line"],
                        "function": fn["name"],
                        "lines": lines,
                        "max_lines": max_lines,
                        "branches": branches,
                        "max_branches": max_branches,
                        "detail": (
                            f"shell function '{fn['name']}' at '{rel}:{fn['start_line']}' "
                            f"exceeds limits (lines={lines}/{max_lines}, branches={branches}/{max_branches})"
                        ),
                    }
                )
    return errors


def _has_external_dto_exemption(raw_lines: list[str], first_def_line: int) -> bool:
    lo = max(0, first_def_line - 4)
    hi = max(0, first_def_line - 1)
    return any(EXTERNAL_DTO_MARKER_RE.search(line) for line in raw_lines[lo:hi])


def _collect_preceding_rust_attrs(masked: str, struct_start: int) -> tuple[int, list[str]]:
    """Walk backward over whitespace and `#[...]` attributes immediately before a struct."""
    attrs: list[str] = []
    earliest = struct_start
    pos = struct_start
    while pos > 0:
        end_ws = pos
        while end_ws > 0 and masked[end_ws - 1].isspace():
            end_ws -= 1
        if end_ws == 0 or masked[end_ws - 1] != "]":
            break
        # Find matching `[` walking backward
        depth = 0
        idx = end_ws - 1
        while idx >= 0:
            if masked[idx] == "]":
                depth += 1
            elif masked[idx] == "[":
                depth -= 1
                if depth == 0:
                    break
            idx -= 1
        if depth != 0:
            break
        hash_idx = idx - 1
        while hash_idx >= 0 and masked[hash_idx].isspace():
            hash_idx -= 1
        if hash_idx < 0 or masked[hash_idx] != "#":
            break
        attrs.append(masked[hash_idx:end_ws])
        earliest = hash_idx
        pos = hash_idx
    return earliest, list(reversed(attrs))


def _strip_leading_rust_attrs(piece: str) -> str:
    cur = _skip_ws(piece, 0)
    n = len(piece)
    while cur < n and piece[cur] == "#":
        if cur + 1 < n and piece[cur + 1] == "[":
            end_b = _find_matching_delim(piece, cur + 1, "[", "]")
            if end_b == -1:
                break
            cur = _skip_ws(piece, end_b + 1)
            continue
        break
    return piece[cur:].strip()


def _split_top_level_plain(text: str, sep: str) -> list[str]:
    parts: list[str] = []
    d_paren = d_brack = d_brace = d_angle = 0
    seg_start = 0
    for idx, ch in enumerate(text):
        if ch == "(":
            d_paren += 1
        elif ch == ")":
            d_paren = max(0, d_paren - 1)
        elif ch == "[":
            d_brack += 1
        elif ch == "]":
            d_brack = max(0, d_brack - 1)
        elif ch == "{":
            d_brace += 1
        elif ch == "}":
            d_brace = max(0, d_brace - 1)
        elif ch == "<":
            d_angle += 1
        elif ch == ">":
            d_angle = max(0, d_angle - 1)
        elif ch == sep and d_paren == 0 and d_brack == 0 and d_brace == 0 and d_angle == 0:
            part = text[seg_start:idx].strip()
            if part:
                parts.append(part)
            seg_start = idx + 1
    tail = text[seg_start:].strip()
    if tail:
        parts.append(tail)
    return parts


def _split_ts_class_members(body: str) -> list[tuple[int, str]]:
    """Split TS class body into top-level member texts with their body offsets."""
    members: list[tuple[int, str]] = []
    d_paren = d_brack = d_brace = d_angle = 0
    seg_start = 0
    i = 0
    n = len(body)
    while i < n:
        ch = body[i]
        if ch == "(":
            d_paren += 1
        elif ch == ")":
            d_paren = max(0, d_paren - 1)
        elif ch == "[":
            d_brack += 1
        elif ch == "]":
            d_brack = max(0, d_brack - 1)
        elif ch == "{":
            d_brace += 1
        elif ch == "}":
            d_brace = max(0, d_brace - 1)
            if d_paren == 0 and d_brack == 0 and d_brace == 0:
                piece = body[seg_start : i + 1].strip()
                if piece:
                    members.append((seg_start, piece))
                seg_start = i + 1
        elif ch == "<":
            d_angle += 1
        elif ch == ">":
            if i > 0 and body[i - 1] == "=":
                pass
            elif d_angle > 0:
                d_angle -= 1
        elif ch == "\n" and d_paren == 0 and d_brack == 0 and d_brace == 0 and d_angle == 0:
            cur = body[seg_start:i].strip()
            if cur and not cur.endswith((",", "=", ":", "?", "|", "&", ".")):
                nxt_i = _skip_ws(body, i + 1)
                if nxt_i < n and not body[nxt_i] in ("?", ":", "|", "&", ".", ")"):
                    members.append((seg_start, cur))
                    seg_start = i + 1
        elif ch == ";" and d_paren == 0 and d_brack == 0 and d_brace == 0 and d_angle == 0:
            piece = body[seg_start:i].strip()
            if piece:
                members.append((seg_start, piece))
            seg_start = i + 1
        i += 1
    tail = body[seg_start:].strip()
    if tail:
        members.append((seg_start, tail))
    return members


def _collect_ontology_object_names(tables: dict[str, Any]) -> set[str]:
    names: set[str] = set()
    for obj in tables.get("objects", []):
        val = str(obj.get("Object") or "").strip()
        if val and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", val):
            names.add(val)
            continue
        raw = str(obj.get("name") or "").strip()
        if raw and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", raw):
            names.add(raw)
    return names


def _check_rust_sealed_struct(
    rel: str,
    name: str,
    m: re.Match[str],
    masked: str,
    raw_lines: list[str],
    line_of: Any,
) -> list[dict[str, Any]]:
    errors: list[dict[str, Any]] = []
    earliest_pos, attrs = _collect_preceding_rust_attrs(masked, m.start())
    def_line = line_of(m.start())
    earliest_line = line_of(earliest_pos)
    if _has_external_dto_exemption(raw_lines, def_line) or _has_external_dto_exemption(
        raw_lines, earliest_line
    ):
        return errors

    for attr in attrs:
        dm = re.search(r"derive\s*\(([^)]*)\)", attr)
        if not dm:
            continue
        for trait in ("Deserialize", "Default"):
            if re.search(rf"\b{trait}\b", dm.group(1)):
                errors.append(
                    {
                        "kind": "SEALED_ONTOLOGY_FORBIDDEN_DERIVE",
                        "object": name,
                        "trait": trait,
                        "file": rel,
                        "line": def_line,
                        "detail": (
                            f"@table:objects struct '{name}' at '{rel}:{def_line}' derives forbidden "
                            f"trait '{trait}'; seal behind constructors or mark // @ontology:external-dto"
                        ),
                    }
                )

    cur = _skip_optional_generics(masked, m.end())
    # Skip optional `where ...` clause until `{`, `(`, or `;`
    d_angle = d_paren = d_brack = 0
    while cur < len(masked):
        ch = masked[cur]
        if ch == "<":
            d_angle += 1
        elif ch == ">":
            if d_angle > 0:
                d_angle -= 1
        elif ch == "(":
            if d_angle == 0 and d_brack == 0 and d_paren == 0:
                break
            d_paren += 1
        elif ch == ")":
            d_paren = max(0, d_paren - 1)
        elif ch == "[":
            d_brack += 1
        elif ch == "]":
            d_brack = max(0, d_brack - 1)
        elif d_angle == 0 and d_paren == 0 and d_brack == 0 and ch in ("{", ";"):
            break
        cur += 1

    if cur >= len(masked) or masked[cur] == ";":
        return errors

    open_ch = masked[cur]
    close_ch = "}" if open_ch == "{" else ")"
    end_pos = _find_matching_delim(masked, cur, open_ch, close_ch)
    if end_pos == -1:
        return errors

    body = masked[cur + 1 : end_pos]
    for field in _split_top_level_plain(body, ","):
        cleaned = _strip_leading_rust_attrs(field)
        pm = re.match(r"^pub(?:\([^)]*\))?\s+(.+)$", cleaned, re.DOTALL)
        if not pm:
            continue
        after_pub = pm.group(1).lstrip()
        kw_m = re.match(r"^([A-Za-z_][A-Za-z0-9_]*)\b", after_pub)
        if kw_m and kw_m.group(1) in ("fn", "const", "type"):
            continue
        field_label = kw_m.group(1) if kw_m else after_pub[:32].strip()
        errors.append(
            {
                "kind": "SEALED_ONTOLOGY_PUBLIC_FIELD",
                "object": name,
                "field": field_label,
                "file": rel,
                "line": def_line,
                "detail": (
                    f"@table:objects struct '{name}' at '{rel}:{def_line}' exposes public field "
                    f"'{cleaned[:48]}'; fields must be private or mark // @ontology:external-dto"
                ),
            }
        )
    return errors


def _check_ts_sealed_class(
    rel: str,
    name: str,
    m: re.Match[str],
    masked: str,
    raw_lines: list[str],
    line_of: Any,
) -> list[dict[str, Any]]:
    errors: list[dict[str, Any]] = []
    def_line = line_of(m.start())
    if _has_external_dto_exemption(raw_lines, def_line):
        return errors

    open_b = _find_body_brace(masked, m.end())
    if open_b == -1:
        return errors
    close_b = _find_matching_delim(masked, open_b, "{", "}")
    if close_b == -1:
        return errors

    body = masked[open_b + 1 : close_b]
    for off, raw_member in _split_ts_class_members(body):
        member_line = line_of(open_b + 1 + off)
        member = raw_member.strip()
        # Strip leading decorators `@foo(...)`
        while member.startswith("@"):
            nm = re.match(r"^@[A-Za-z_$][A-Za-z0-9_$.]*", member)
            if not nm:
                break
            rest_idx = _skip_ws(member, nm.end())
            if rest_idx < len(member) and member[rest_idx] == "(":
                ep = _find_matching_delim(member, rest_idx, "(", ")")
                rest_idx = len(member) if ep == -1 else ep + 1
            member = member[rest_idx:].strip()

        cm = re.match(r"^constructor\s*\(", member)
        if cm:
            ep = _find_matching_delim(member, cm.end() - 1, "(", ")")
            if ep != -1:
                params_str = member[cm.end() : ep]
                for param in _split_top_level_plain(params_str, ","):
                    if re.match(r"^(?:@\S+\s+)*public\b", param.strip()):
                        errors.append(
                            {
                                "kind": "SEALED_ONTOLOGY_PUBLIC_FIELD",
                                "object": name,
                                "field": param.strip().split(":")[0].strip(),
                                "file": rel,
                                "line": member_line,
                                "detail": (
                                    f"@table:objects class '{name}' constructor at '{rel}:{member_line}' "
                                    f"declares public parameter property '{param.strip()[:48]}'; "
                                    f"use private fields or mark // @ontology:external-dto"
                                ),
                            }
                        )
            continue

        # Class field declarations starting with `public`
        fm = re.match(
            r"^public\b((?:\s+(?:static|override|declare|readonly|abstract|accessor|get|set))*)\s+([A-Za-z_$#][A-Za-z0-9_$]*)(.*)$",
            member,
            re.DOTALL,
        )
        if not fm:
            continue
        mods = set(fm.group(1).split())
        field_name = fm.group(2)
        rest = fm.group(3).lstrip()
        # Skip methods and getters/setters
        if "get" in mods or "set" in mods:
            continue
        if rest.startswith("(") or rest.startswith("<"):
            continue
        if "readonly" in mods:
            continue
        errors.append(
            {
                "kind": "SEALED_ONTOLOGY_PUBLIC_FIELD",
                "object": name,
                "field": field_name,
                "file": rel,
                "line": member_line,
                "detail": (
                    f"@table:objects class '{name}' at '{rel}:{member_line}' exposes mutable public "
                    f"field '{field_name}'; mark readonly/private or add // @ontology:external-dto"
                ),
            }
        )
    return errors


def scan_sealed_ontology(
    root: Path, files: list[Path], tables: dict[str, Any]
) -> list[dict[str, Any]]:
    object_names = _collect_ontology_object_names(tables)
    if not object_names:
        return []
    errors: list[dict[str, Any]] = []
    for fpath in files:
        rel = fpath.relative_to(root).as_posix()
        if is_test_path(rel):
            continue
        try:
            text = fpath.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        is_rust = fpath.suffix == ".rs"
        raw_lines = text.splitlines()
        scanner = SourceScanner(text, is_rust=is_rust)
        masked = mask_non_code_and_cfg_test(text, is_rust=is_rust)
        if is_rust:
            for m in RUST_STRUCT_RE.finditer(masked):
                name = m.group(1)
                if name in object_names:
                    errors.extend(
                        _check_rust_sealed_struct(rel, name, m, masked, raw_lines, scanner.line_of)
                    )
        else:
            for m in TS_CLASS_RE.finditer(masked):
                name = m.group(1)
                if name in object_names:
                    errors.extend(
                        _check_ts_sealed_class(rel, name, m, masked, raw_lines, scanner.line_of)
                    )
    return errors


def _crate_name_for_file(root: Path, fpath: Path, cache: dict[Path, str]) -> str:
    cur = fpath.parent
    while True:
        if cur in cache:
            return cache[cur]
        cargo = cur / "Cargo.toml"
        if cargo.is_file():
            try:
                content = cargo.read_text(encoding="utf-8", errors="replace")
                in_pkg = False
                pkg_name = ""
                for line in content.splitlines():
                    s = line.strip()
                    if s.startswith("["):
                        in_pkg = s == "[package]"
                        continue
                    if in_pkg:
                        nm = re.match(r'^name\s*=\s*"([^"]+)"', s)
                        if nm:
                            pkg_name = nm.group(1)
                            break
                cache[cur] = pkg_name
                return pkg_name
            except OSError:
                cache[cur] = ""
                return ""
        if cur == root or cur.parent == cur:
            cache[cur] = ""
            return ""
        cur = cur.parent


def scan_banned_reimpl(root: Path, files: list[Path]) -> list[dict[str, Any]]:
    errors: list[dict[str, Any]] = []
    crate_cache: dict[Path, str] = {}
    for fpath in files:
        rel = fpath.relative_to(root).as_posix()
        if is_test_path(rel):
            continue
        rel_lower = rel.lower()
        if any(hint in rel_lower for hint in BANNED_REIMPL_ALLOW_PATH_HINTS):
            continue
        if fpath.suffix == ".rs":
            crate_name = _crate_name_for_file(root, fpath, crate_cache)
            if crate_name in BANNED_REIMPL_ALLOW_CRATES:
                continue
        try:
            text = fpath.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        is_rust = fpath.suffix == ".rs"
        scanner = SourceScanner(text, is_rust=is_rust)
        masked = mask_non_code_and_cfg_test(text, is_rust=is_rust)
        funcs = (
            extract_rust_functions(masked, scanner.line_of)
            if is_rust
            else extract_ts_functions(masked, scanner.line_of)
        )
        for fn in funcs:
            if fn["name"] in BANNED_REIMPL_FN_NAMES:
                errors.append(
                    {
                        "kind": "BANNED_LOCAL_OPERATOR_REIMPL",
                        "function": fn["name"],
                        "file": rel,
                        "line": fn["start_line"],
                        "detail": (
                            f"banned local operator reimplementation '{fn['name']}' at "
                            f"'{rel}:{fn['start_line']}'; reuse pipeline_runtime / table-engine operator"
                        ),
                    }
                )
    return errors


def scan_zero_branch_violations(
    root: Path,
    files: list[Path],
    zero_debt: bool = False,
    declared_dirs: list[str] | None = None,
    shell_files: set[str] | None = None,
) -> tuple[list[str], list[dict[str, Any]]]:
    """Scan files marked `@chip:circuit-pure` for non-test handwritten `if`/`match`/iter-search."""
    pure_files: list[str] = []
    errors: list[dict[str, Any]] = []
    shell_set = shell_files or set()
    dir_prefixes = [f"{d.rstrip('/')}/" for d in (declared_dirs or []) if d.strip()]

    for fpath in files:
        rel = fpath.relative_to(root).as_posix()
        try:
            text = fpath.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        has_marker = bool(CIRCUIT_PURE_MARKER_RE.search(text))
        if not has_marker:
            if (
                zero_debt
                and dir_prefixes
                and fpath.suffix in (".rs", ".ts", ".tsx")
                and fpath.name != "build.rs"
                and not is_test_path(rel)
                and rel not in shell_set
                and any(rel.startswith(pref) for pref in dir_prefixes)
            ):
                errors.append(
                    {
                        "kind": "MISSING_CIRCUIT_PURE_MARKER",
                        "file": rel,
                        "line": 1,
                        "detail": (
                            f"zero_debt production file '{rel}' under declared "
                            f"config/operators/skeleton dir must contain '// @chip:circuit-pure' "
                            f"or be listed in shell manifest"
                        ),
                    }
                )
            continue

        pure_files.append(rel)
        is_rust = fpath.suffix == ".rs"
        scanner = SourceScanner(text, is_rust=is_rust)
        masked = mask_non_code_and_cfg_test(text, is_rust=is_rust)
        n = len(masked)
        pos = 0
        while pos < n:
            ch = masked[pos]
            if ch.isalpha() or ch == "_":
                end = pos + 1
                while end < n and (masked[end].isalnum() or masked[end] == "_"):
                    end += 1
                tok = masked[pos:end]
                prev = masked[pos - 1] if pos > 0 else " "
                if tok in ("if", "match") and prev != ".":
                    line = scanner.line_of(pos)
                    errors.append(
                        {
                            "kind": "HANDWRITTEN_BRANCH_IN_CHIP",
                            "file": rel,
                            "line": line,
                            "keyword": tok,
                            "detail": (
                                f"@chip:circuit-pure file '{rel}:{line}' contains handwritten "
                                f"'{tok}' branch; replace with @table:* + pipeline_runtime::operators"
                            ),
                        }
                    )
                pos = end
                continue
            pos += 1

        if zero_debt:
            for im in ITER_SEARCH_RE.finditer(masked):
                line = scanner.line_of(im.start())
                snippet = " ".join(im.group(0).split())
                errors.append(
                    {
                        "kind": "HANDWRITTEN_ITER_SEARCH_IN_CHIP",
                        "file": rel,
                        "line": line,
                        "pattern": snippet,
                        "detail": (
                            f"@chip:circuit-pure file '{rel}:{line}' contains '{snippet}'; "
                            f"replace with @table:* + pipeline_runtime::operators"
                        ),
                    }
                )
    return sorted(pure_files), errors


def build_netlist(
    root: Path,
    include_tests: bool = False,
    require_registry: bool = False,
    enforce_shell_complexity: bool = False,
    enforce_sealed_ontology: bool = False,
    enforce_banned_reimpl: bool = False,
    enforce_zero_branch: bool = False,
) -> dict[str, Any]:
    root = root.resolve()
    gov = load_project_governance(root)
    zero_debt = gov["zero_debt"]
    eff_shell = enforce_shell_complexity or zero_debt
    eff_sealed = enforce_sealed_ontology or zero_debt
    eff_banned = enforce_banned_reimpl or zero_debt
    _eff_zero_branch = enforce_zero_branch or zero_debt

    files = collect_source_files(root, include_tests=include_tests)
    extracted, ext_warnings = extract_tables(root, files)
    tables = extracted.get("tables", {})
    parse_errors = extracted.get("parseErrors", [])

    circuits: list[dict[str, Any]] = []
    sealed_refs: list[dict[str, Any]] = []
    topology_errors: list[dict[str, Any]] = []

    for fpath in files:
        f_circuits, extra = extract_circuits_from_file(root, fpath)
        for circ in f_circuits:
            topology_errors.extend(validate_circuit_topology(circ))
            circuits.append(circ)
        sealed_refs.extend(extra.get("sealed_refs", []))

    chip_registry = normalize_chip_registry(tables.get("chips", []))
    spec_warnings = bind_circuits_and_warnings(circuits, tables, sealed_refs)
    spec_warnings.extend(gov["warnings"])
    reuse_metrics, registry_errors, reuse_errors, governance_warnings = compute_registry_and_reuse(
        circuits, tables, sealed_refs, chip_registry, require_registry=require_registry
    )
    spec_warnings.extend(governance_warnings)
    for w in ext_warnings:
        spec_warnings.append({"kind": "EXTRACTOR_NOTICE", "detail": w})
    for pe in parse_errors:
        topology_errors.append({"kind": "TABLE_PARSE_ERROR", "detail": str(pe)})

    file_index = build_file_index(root, files, tables, circuits, sealed_refs)
    shell_set = set(gov["shell_files"])
    circuit_pure_files, zero_branch_errors = scan_zero_branch_violations(
        root,
        files,
        zero_debt=zero_debt,
        declared_dirs=gov["declared_dirs"],
        shell_files=shell_set,
    )
    for pf in circuit_pure_files:
        if pf not in file_index:
            file_index[pf] = {
                "kind": "circuit",
                "circuits": [],
                "tables": [],
                "wasm_chips": [],
            }
    file_index = dict(sorted(file_index.items()))

    shell_complexity_errors = (
        scan_shell_complexity(
            root,
            gov["shell_files"],
            gov["max_lines"],
            gov["max_branches"],
            manifest_error=gov["manifest_error"],
        )
        if eff_shell
        else []
    )
    sealed_ontology_errors = (
        scan_sealed_ontology(root, files, tables) if eff_sealed else []
    )
    banned_reimpl_errors = (
        scan_banned_reimpl(root, files) if eff_banned else []
    )

    return {
        "schema": NETLIST_SCHEMA,
        "generated_by": NETLIST_GENERATED_BY,
        "repo_root": str(root),
        "zero_debt": zero_debt,
        "tables": {
            "objects": tables.get("objects", []),
            "relations": tables.get("relations", []),
            "transitions": tables.get("transitions", []),
            "permissions": tables.get("permissions", []),
            "protocols": tables.get("protocols", []),
            "routes": tables.get("routes", []),
            "decisions": tables.get("decisions", []),
            "events": tables.get("events", []),
            "chips": tables.get("chips", []),
        },
        "chip_registry": chip_registry,
        "reuse_metrics": reuse_metrics,
        "circuit_pure_files": circuit_pure_files,
        "circuits": sorted(circuits, key=lambda c: (c["file"], c["line"], c["id"])),
        "sealed_refs": sorted(sealed_refs, key=lambda s: (s["file"], s["line"], s["chip_id"])),
        "file_index": file_index,
        "topology_errors": topology_errors,
        "registry_errors": registry_errors,
        "reuse_errors": reuse_errors,
        "zero_branch_errors": zero_branch_errors,
        "shell_complexity_errors": shell_complexity_errors,
        "sealed_ontology_errors": sealed_ontology_errors,
        "banned_reimpl_errors": banned_reimpl_errors,
        "spec_warnings": spec_warnings,
        "summary": {
            "files_scanned": len(files),
            "circuits": len(circuits),
            "chips": sum(len(c["chips"]) for c in circuits),
            "registered_chips": len(chip_registry),
            "circuit_pure_files": len(circuit_pure_files),
            "objects": len(tables.get("objects", [])),
            "relations": len(tables.get("relations", [])),
            "transitions": len(tables.get("transitions", [])),
            "permissions": len(tables.get("permissions", [])),
            "sealed_refs": len(sealed_refs),
            "indexed_files": len(file_index),
            "reused_step_fns": reuse_metrics["reused_step_fns"],
            "single_chip_circuits": len(reuse_metrics["single_chip_circuits"]),
            "empty_cold_circuits": reuse_metrics["empty_cold_circuits"],
            "topology_errors": len(topology_errors),
            "registry_errors": len(registry_errors),
            "reuse_errors": len(reuse_errors),
            "zero_branch_errors": len(zero_branch_errors),
            "shell_complexity_errors": len(shell_complexity_errors),
            "sealed_ontology_errors": len(sealed_ontology_errors),
            "banned_reimpl_errors": len(banned_reimpl_errors),
            "spec_warnings": len(spec_warnings),
        },
    }


def format_schematic_table(netlist: dict[str, Any]) -> str:
    s = netlist["summary"]
    lines = [
        "# Schematic Circuit Netlist",
        "",
        (
            f"- Repo: `{netlist['repo_root']}`  |  Circuits: {s['circuits']}  |  "
            f"Chips: {s['chips']}  |  Objects: {s['objects']}  |  Transitions: {s['transitions']}  |  "
            f"Permissions: {s['permissions']}  |  Sealed refs: {s['sealed_refs']}  |  "
            f"Topology errors: {s['topology_errors']}"
        ),
        "",
        "## Circuit Schematic Table",
        "",
        "| Circuit ID | Object / Table | Cold Input | Entry -> Wire Chain -> Exit | Effects | Sealed WASM | Source |",
        "|---|---|---|---|---|---|---|",
    ]
    for c in netlist["circuits"]:
        objs = ", ".join(sorted(set(c.get("bound_objects", []) + c.get("bound_tables", [])))) or "-"
        chain_parts = [c["entry_port"]]
        chip_map = {ch["id"]: ch for ch in c["chips"]}
        for cid in c.get("topo_order", []):
            ch = chip_map.get(cid)
            if ch:
                chain_parts.append(f"`{ch['id']}`({ch['out_port']})")
        if c["exit_port"] and c["exit_port"] not in chain_parts[-1]:
            chain_parts.append(c["exit_port"])
        wire_chain = " -> ".join(chain_parts)
        effects = ", ".join(sorted({ch["effect"] for ch in c["chips"]})) or "-"
        wasm = ", ".join(c.get("wasm_calls", [])) or "-"
        src = f"{c['file']}:{c['line']}"
        lines.append(
            f"| `{c['id']}` | {objs} | `{c['cold_input']}` | {wire_chain} | {effects} | {wasm} | `{src}` |"
        )

    rm = netlist.get("reuse_metrics") or {}
    tiers = rm.get("tier_counts") or {"L0": 0, "L1": 0, "L2": 0}
    lines.extend(
        [
            "",
            "## Registry & Reuse Metrics",
            "",
            (
                f"- Registered chips: {rm.get('registered_chips', 0)} "
                f"(L0: {tiers.get('L0', 0)}, L1: {tiers.get('L1', 0)}, L2: {tiers.get('L2', 0)})  |  "
                f"Reused step fns: {rm.get('reused_step_fns', 0)}  |  "
                f"1-chip shells: {len(rm.get('single_chip_circuits', []))}  |  "
                f"Empty cold `()`: {rm.get('empty_cold_circuits', 0)}  |  "
                f"Circuit-pure files: {s.get('circuit_pure_files', 0)}  |  "
                f"Zero-branch errors: {s.get('zero_branch_errors', 0)}  |  "
                f"Shell complexity errors: {s.get('shell_complexity_errors', 0)}  |  "
                f"Sealed ontology errors: {s.get('sealed_ontology_errors', 0)}  |  "
                f"Banned reimpl errors: {s.get('banned_reimpl_errors', 0)}"
            ),
        ]
    )

    if netlist.get("zero_branch_errors"):
        lines.extend(["", "## Zero-Branch Errors", ""])
        for err in netlist["zero_branch_errors"]:
            lines.append(f"- `{err.get('kind', 'ERROR')}`: {err.get('detail', '')}")

    if netlist.get("shell_complexity_errors"):
        lines.extend(["", "## Shell Complexity Errors", ""])
        for err in netlist["shell_complexity_errors"]:
            lines.append(f"- `{err.get('kind', 'ERROR')}`: {err.get('detail', '')}")

    if netlist.get("sealed_ontology_errors"):
        lines.extend(["", "## Sealed Ontology Errors", ""])
        for err in netlist["sealed_ontology_errors"]:
            lines.append(f"- `{err.get('kind', 'ERROR')}`: {err.get('detail', '')}")

    if netlist.get("banned_reimpl_errors"):
        lines.extend(["", "## Banned Reimpl Errors", ""])
        for err in netlist["banned_reimpl_errors"]:
            lines.append(f"- `{err.get('kind', 'ERROR')}`: {err.get('detail', '')}")

    if netlist.get("registry_errors"):
        lines.extend(["", "## Registry Errors", ""])
        for err in netlist["registry_errors"]:
            lines.append(f"- `{err.get('kind', 'ERROR')}`: {err.get('detail', '')}")

    if netlist.get("reuse_errors"):
        lines.extend(["", "## Reuse Errors", ""])
        for err in netlist["reuse_errors"]:
            lines.append(f"- `{err.get('kind', 'ERROR')}`: {err.get('detail', '')}")

    if netlist["topology_errors"]:
        lines.extend(["", "## Topology Errors", ""])
        for err in netlist["topology_errors"]:
            lines.append(f"- `{err.get('kind', 'ERROR')}`: {err.get('detail', '')}")

    if netlist["spec_warnings"]:
        lines.extend(["", "## Spec Warnings", ""])
        for w in netlist["spec_warnings"]:
            lines.append(f"- `{w.get('kind', 'WARN')}`: {w.get('detail', '')}")

    return "\n".join(lines) + "\n"


def safe_node_id(prefix: str, raw: str) -> str:
    slug = re.sub(r"[^A-Za-z0-9_]", "_", raw)
    return f"{prefix}_{slug}"[:64]


def qlabel(text: str) -> str:
    return text.replace('"', "'").replace("\n", " ").strip()


def render_fsm_view(netlist: dict[str, Any], obj_filter: str | None) -> str:
    transitions = netlist["tables"].get("transitions", [])
    objects = netlist["tables"].get("objects", [])
    lines = ["```mermaid", "stateDiagram-v2"]

    grouped: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for tr in transitions:
        obj = str(tr.get("Object") or tr.get("name") or "StateMachine").strip()
        src_file = str(tr.get("Source") or tr.get("file") or "")
        if obj_filter and obj_filter.lower() not in obj.lower() and obj_filter.lower() not in src_file.lower():
            continue
        grouped[obj].append(tr)

    emitted = 0
    for obj, rows in grouped.items():
        initials: set[str] = set()
        terminals: set[str] = set()
        for r in rows:
            for st in str(r.get("_initial") or "").split(","):
                if st.strip():
                    initials.add(st.strip())
            for st in str(r.get("_terminal") or "").split(","):
                if st.strip():
                    terminals.add(st.strip())
        obj_prefix = safe_node_id("M", obj)
        for st in sorted(initials):
            lines.append(f"    [*] --> {obj_prefix}_{safe_node_id('S', st)}")
        for r in rows:
            fr = str(r.get("From") or "").strip()
            to = str(r.get("To") or "").strip()
            op = str(r.get("Op") or r.get("name") or "step").strip()
            guard = str(r.get("Guard") or "").strip()
            if fr and to:
                lbl = f"{obj}.{op}" + (f" [{guard}]" if guard and guard != "-" else "")
                lines.append(
                    f'    {obj_prefix}_{safe_node_id("S", fr)} --> {obj_prefix}_{safe_node_id("S", to)}: "{qlabel(lbl)}"'
                )
                emitted += 1
            else:
                nid = safe_node_id(obj_prefix, op)
                lines.append(f'    state "{qlabel(obj)}: {qlabel(op)}" as {nid}')
                lines.append(f"    [*] --> {nid}")
                lines.append(f"    {nid} --> [*]")
                emitted += 1
        for st in sorted(terminals):
            lines.append(f"    {obj_prefix}_{safe_node_id('S', st)} --> [*]")

    if emitted == 0:
        for obj in objects:
            oname = str(obj.get("Object") or obj.get("name") or "Object").strip()
            if obj_filter and obj_filter.lower() != oname.lower():
                continue
            oid = safe_node_id("OBJ", oname)
            lines.append(f'    state "{qlabel(oname)}" as {oid}')
            lines.append(f"    [*] --> {oid}")
            emitted += 1

    if emitted == 0:
        lines.append('    state "No @table:transitions found" as EMPTY')

    lines.append("```")
    return "\n".join(lines) + "\n"


def render_execution_view(netlist: dict[str, Any], circuit_filter: str | None) -> str:
    lines = ["```mermaid", "flowchart LR"]
    shown = 0
    for c in netlist["circuits"]:
        if circuit_filter and c["id"] != circuit_filter:
            continue
        shown += 1
        sub_id = safe_node_id("CIRC", c["id"])
        cold = qlabel(c.get("cold_input", "()"))
        lines.append(f'    subgraph {sub_id}["{qlabel(c["id"])} (cold: {cold})"]')
        entry_id = safe_node_id(sub_id, f'IN_{c["entry_port"]}')
        exit_id = safe_node_id(sub_id, f'OUT_{c["exit_port"]}')
        lines.append(f'        {entry_id}(["{qlabel(c["entry_port"])}"])')
        chip_nodes: dict[str, str] = {}
        for ch in c["chips"]:
            nid = safe_node_id(sub_id, ch["id"])
            chip_nodes[ch["id"]] = nid
            lbl = f'{ch["id"]} [{ch["effect"]}]'
            lines.append(f'        {nid}["{qlabel(lbl)}"]')
        lines.append(f'        {exit_id}(["{qlabel(c["exit_port"])}"])')
        for w in c.get("wires", []):
            src_id = entry_id if w["from"] == c["entry_port"] else chip_nodes.get(w["from"], safe_node_id(sub_id, w["from"]))
            dst_id = exit_id if w["to"] == c["exit_port"] else chip_nodes.get(w["to"], safe_node_id(sub_id, w["to"]))
            lines.append(f'        {src_id} -->|"{qlabel(w["port"])}"| {dst_id}')
        lines.append("    end")
    if shown == 0:
        lines.append('    EMPTY["No matching circuits found"]')
    lines.append("```")
    return "\n".join(lines) + "\n"


def render_flow_view(netlist: dict[str, Any]) -> str:
    lines = ["```mermaid", "flowchart TD"]
    routes = netlist["tables"].get("routes", [])
    objects = netlist["tables"].get("objects", [])
    relations = netlist["tables"].get("relations", [])

    for r in routes[:20]:
        rname = str(r.get("name") or r.get("Route") or r.get("_module") or "route").strip()
        rid = safe_node_id("RT", rname)
        lines.append(f'    {rid}["Route: {qlabel(rname)}"]')

    for obj in objects:
        oname = str(obj.get("Object") or obj.get("name") or "Object").strip()
        oid = safe_node_id("OBJ", oname)
        lines.append(f'    {oid}[("{qlabel(oname)}")]')

    for rel in relations:
        fr = str(rel.get("From") or "").strip()
        to = str(rel.get("To") or "").strip()
        label = str(rel.get("Relation") or rel.get("name") or "rel").strip()
        if fr and to:
            lines.append(f'    {safe_node_id("OBJ", fr)} -->|"{qlabel(label)}"| {safe_node_id("OBJ", to)}')

    for c in netlist["circuits"]:
        cid = safe_node_id("FLOW_C", c["id"])
        effects = sorted({ch["effect"] for ch in c["chips"]})
        lines.append(f'    {cid}["Circuit: {qlabel(c["id"])}"]')
        for obj in c.get("bound_objects", []):
            lines.append(f'    {cid} --> {safe_node_id("OBJ", obj)}')
        if any(e in ("External", "Write") for e in effects):
            ext_id = safe_node_id("EXT", "ExternalBoundary")
            lines.append(f'    {ext_id}{{"External / Write Boundary"}}')
            lines.append(f'    {cid} -.->|"{qlabel(", ".join(effects))}"| {ext_id}')
        for wc in c.get("wasm_calls", []):
            wid = safe_node_id("WASM", wc)
            lines.append(f'    {wid}[["Sealed WASM: {qlabel(wc)}"]]')
            lines.append(f"    {cid} --> {wid}")

    if not netlist["circuits"] and not objects and not routes:
        lines.append('    EMPTY["Empty netlist flow"]')
    lines.append("```")
    return "\n".join(lines) + "\n"


def render_permissions_view(netlist: dict[str, Any]) -> str:
    lines = ["```mermaid", "flowchart LR"]
    perms = netlist["tables"].get("permissions", [])
    circuits = netlist["circuits"]
    nodes_emitted = False

    for p in perms:
        plabel = perm_label(p)
        actor = str(p.get("Actor") or "Actor").strip()
        channel = str(p.get("Channel") or p.get("_module") or "op").strip()
        target = str(p.get("Target") or "Target").strip()
        effect = str(p.get("Effect") or "allow").strip()
        aid = safe_node_id("ACT", actor)
        pid = safe_node_id("PERM", plabel)
        tid = safe_node_id("TGT", target)
        lines.append(f'    {aid}(["{qlabel(actor)}"])')
        lines.append(f'    {pid}{{"{qlabel(plabel)}"}}')
        lines.append(f'    {tid}[("{qlabel(target)}")]')
        lines.append(f'    {aid} -->|"{qlabel(channel)}"| {pid}')
        lines.append(f'    {pid} -->|"{qlabel(effect)}"| {tid}')
        nodes_emitted = True

    for c in circuits:
        effects = sorted({ch["effect"] for ch in c["chips"]})
        if not c.get("bound_permissions") and not any(e in ("Write", "External") for e in effects):
            continue
        cid = safe_node_id("PCIRC", c["id"])
        lines.append(f'    {cid}["{qlabel(c["id"])} ({qlabel(", ".join(effects))})"]')
        nodes_emitted = True
        for bp in c.get("bound_permissions", []):
            lines.append(f'    {safe_node_id("PERM", bp)} -->|allows| {cid}')
        if not c.get("bound_permissions"):
            lines.append('    UNGATED["UNGATED WRITE/EXTERNAL"] -.->|warning| ' + cid)

    if not nodes_emitted:
        lines.append('    SAFE["All circuits Pure/Read or no permission gates required"]')
    lines.append("```")
    return "\n".join(lines) + "\n"


def render_views(
    netlist: dict[str, Any], view: str, obj_filter: str | None, circuit_filter: str | None
) -> str:
    sections: list[str] = []
    if view in ("fsm", "all"):
        sections.append("## Global State Transition Graph (FSM)\n\n" + render_fsm_view(netlist, obj_filter))
    if view in ("execution", "all"):
        sections.append("## Execution Netlist Graph\n\n" + render_execution_view(netlist, circuit_filter))
    if view in ("flow", "all"):
        sections.append("## Global Business Flow Graph\n\n" + render_flow_view(netlist))
    if view in ("permissions", "all"):
        sections.append("## Global Permission & Trust Boundary Graph\n\n" + render_permissions_view(netlist))
    return "\n".join(sections)


def load_or_build_netlist(root: Path, netlist_path: Path | None, include_tests: bool) -> dict[str, Any]:
    if netlist_path is not None:
        return json.loads(netlist_path.read_text(encoding="utf-8"))
    return build_netlist(root, include_tests=include_tests)


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(prog="chip-netlist", description="AppSDK schematic chip netlist & graph tool")
    sub = p.add_subparsers(dest="cmd", required=True)

    for name in ("build", "table", "render"):
        sp = sub.add_parser(name)
        sp.add_argument("--root", default=".", help="Repository root to inspect")
        sp.add_argument("--out", help="Output file path (writes stdout when omitted)")
        sp.add_argument("--include-tests", action="store_true", help="Include test/fixture files in circuit scan")
        if name == "build":
            sp.add_argument("--strict", action="store_true", help="Exit 2 when topology_errors is non-empty")
            sp.add_argument(
                "--require-registry",
                action="store_true",
                help="Exit 2 when @table:chips / @table:objects registry checks fail",
            )
            sp.add_argument(
                "--enforce-reuse",
                action="store_true",
                help="Exit 2 when reuse checks fail (1-chip shells, empty L0 cold policy, L0 fan-in < 2)",
            )
            sp.add_argument(
                "--enforce-zero-branch",
                action="store_true",
                help="Exit 2 when @chip:circuit-pure files contain handwritten if/match/iter-search branches",
            )
            sp.add_argument(
                "--enforce-shell-complexity",
                action="store_true",
                help="Exit 2 when shell manifest functions exceed max_lines or max_branches",
            )
            sp.add_argument(
                "--enforce-sealed-ontology",
                action="store_true",
                help="Exit 2 when @table:objects structs/classes expose public fields or forbidden derives",
            )
            sp.add_argument(
                "--enforce-banned-reimpl",
                action="store_true",
                help="Exit 2 when banned local operator reimplementations are found outside runtime crates",
            )
        else:
            sp.add_argument("--netlist", help="Existing netlist JSON file (rebuilt from --root when omitted)")
        if name == "render":
            sp.add_argument(
                "--view",
                default="all",
                choices=("fsm", "execution", "flow", "permissions", "all"),
                help="Diagram view to render",
            )
            sp.add_argument("--object", help="Filter FSM view by object or table name")
            sp.add_argument("--circuit", help="Filter execution view by circuit ID")
    return p


def write_output(text: str, out_path: str | None) -> None:
    if out_path:
        dest = Path(out_path)
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(text, encoding="utf-8")
    else:
        sys.stdout.write(text)


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    root = Path(args.root).resolve()

    if args.cmd == "build":
        netlist = build_netlist(
            root,
            include_tests=args.include_tests,
            require_registry=args.require_registry,
            enforce_shell_complexity=args.enforce_shell_complexity,
            enforce_sealed_ontology=args.enforce_sealed_ontology,
            enforce_banned_reimpl=args.enforce_banned_reimpl,
            enforce_zero_branch=args.enforce_zero_branch,
        )
        payload = json.dumps(netlist, indent=2, ensure_ascii=False) + "\n"
        write_output(payload, args.out)
        zero_debt = bool(netlist.get("zero_debt"))
        if args.strict and (
            netlist["topology_errors"]
            or netlist["zero_branch_errors"]
            or netlist["shell_complexity_errors"]
            or netlist["sealed_ontology_errors"]
            or netlist["banned_reimpl_errors"]
        ):
            return 2
        if args.require_registry and netlist["registry_errors"]:
            return 2
        if args.enforce_reuse and netlist["reuse_errors"]:
            return 2
        if (args.enforce_zero_branch or zero_debt) and netlist["zero_branch_errors"]:
            return 2
        if (args.enforce_shell_complexity or zero_debt) and netlist["shell_complexity_errors"]:
            return 2
        if (args.enforce_sealed_ontology or zero_debt) and netlist["sealed_ontology_errors"]:
            return 2
        if (args.enforce_banned_reimpl or zero_debt) and netlist["banned_reimpl_errors"]:
            return 2
        return 0

    netlist_path = Path(args.netlist).resolve() if getattr(args, "netlist", None) else None
    netlist = load_or_build_netlist(root, netlist_path, include_tests=args.include_tests)

    if args.cmd == "table":
        write_output(format_schematic_table(netlist), args.out)
        return 0

    if args.cmd == "render":
        rendered = render_views(netlist, args.view, args.object, args.circuit)
        write_output(rendered, args.out)
        return 0

    return 1


if __name__ == "__main__":
    raise SystemExit(main())
