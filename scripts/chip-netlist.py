#!/usr/bin/env python3
"""AppSDK schematic circuit netlist builder, table formatter, and Mermaid renderer.

Builds an `appsdk-chip-netlist/v1` machine netlist by combining:
1. `@table:*` governance declarations (via `table_tool.py extract` or built-in fallback)
2. Compiled Rust (`StaticChain::bind_chips`, `ChipChainSpec` + `Chain2/3/4`, `CompositeChip`) and TypeScript (`bindTypedChips`) circuits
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
            depth = 1
            for delim in re.compile(r"/\*|\*/").finditer(self.text, pos + 2):
                if delim.group() == "*/":
                    depth -= 1
                    if not depth:
                        return delim.end()
                elif self.is_rust:
                    depth += 1
            return self.n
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

    def rust_views(self) -> tuple[str, str]:
        """Offset-preserving views for argument slicing and code-only searches."""
        source = list(self.text)
        code = source.copy()
        specials = re.compile(r"[/\"']|b?r#*\"")
        pos = 0
        while match := specials.search(self.text, pos):
            pos = match.start()
            end = self.advance_code(pos)
            if end > pos + 1:
                blank = re.sub(r"[^\n]", " ", self.text[pos:end])
                if self.text[pos] == "/":
                    source[pos:end] = blank
                    code[pos:end] = blank
                else:
                    code[pos:end] = "@" + blank[1:]
            pos = end
        return "".join(source), "".join(code)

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

    def split_top_level(self, start: int, end: int, *, keep_empty: bool = False) -> list[str]:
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
                if piece or keep_empty:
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


RUST_BIND_RE = re.compile(r"\b(?:StaticChain\s*::\s*bind_chips|Chain(?P<n>\d+)\s*::\s*new)\s*\(")
RUST_SPEC_RE = re.compile(r"\bconst\s+(\w+)\s*:\s*ChipChainSpec\b")
RUST_SPEC_INIT_RE = re.compile(r"\s*<\s*([234])\s*>\s*=\s*ChipChainSpec\s*::\s*new\s*\(")
RUST_STEP_RE = re.compile(r"ChipStepSpec\s*::\s*new\s*\((.*)\)", re.DOTALL)
RUST_PATH_RE = re.compile(r"(?:[a-zA-Z_]\w*\s*::\s*)*[a-zA-Z_]\w*")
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


def chain_label(expr: str) -> str:
    if not re.fullmatch(r'"[^"\\]+"|r(\#*)"[^"]+"\1', expr):
        raise ValueError("expected a non-empty string literal for chip ID or port")
    label = expr[expr.index('"') + 1:expr.rindex('"')]
    if not label.strip():
        raise ValueError("empty chip ID or port")
    return label


def chain_args(expr: str) -> list[str]:
    return SourceScanner(expr, is_rust=True).split_top_level(0, len(expr), keep_empty=True)


def parse_chain_spec(scanner: SourceScanner, start: int) -> tuple[str, str, str, list[dict[str, str]]]:
    init = RUST_SPEC_INIT_RE.match(scanner.text, start)
    if not init:
        raise ValueError("expected ChipChainSpec<2|3|4> = ChipChainSpec::new(...)")
    close = scanner.find_matching(init.end() - 1, "(", ")")
    if close < 0 or not scanner.text[close + 1:].lstrip().startswith(";"):
        raise ValueError("unterminated ChipChainSpec")
    args = chain_args(scanner.text[init.end():close])
    if len(args) != 4 or not args[3].startswith("[") or not args[3].endswith("]"):
        raise ValueError("expected circuit ID, entry, exit and step array")
    cid, entry, exit_port = map(chain_label, args[:3])
    steps = chain_args(args[3][1:-1])
    if len(steps) != int(init[1]):
        raise ValueError(f"expected {init[1]} steps, got {len(steps)}")
    chips = []
    for step in steps:
        ctor = RUST_STEP_RE.fullmatch(step)
        fields = chain_args(ctor[1]) if ctor else []
        if len(fields) != 4:
            raise ValueError("expected ChipStepSpec::new(id, input, output, effect)")
        name, inp, out = map(chain_label, fields[:3])
        effect = re.fullmatch(r"(?:Chip)?Effect\s*::\s*(Pure|Read|Write|External)", fields[3])
        if not effect:
            raise ValueError(f"invalid effect on step {name}")
        chips.append({"id": name, "in_port": inp, "out_port": out, "effect": effect[1]})
    return cid, entry, exit_port, chips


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


def extract_circuits_from_file(
    root: Path, fpath: Path
) -> tuple[list[dict[str, Any]], dict[str, list[dict[str, Any]]]]:
    rel = fpath.relative_to(root).as_posix()
    text = fpath.read_text(encoding="utf-8", errors="replace")
    is_rust = fpath.suffix == ".rs"
    scanner = SourceScanner(text, is_rust=is_rust)
    circuits: list[dict[str, Any]] = []
    sealed_refs: list[dict[str, Any]] = []

    chain_errors: list[dict[str, Any]] = []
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
        code = text
        specs = {}
        declarations = {}
        bound = set()

        def chain_error(kind: str, offset: int, detail: str) -> None:
            chain_errors.append({"kind": kind, "file": rel, "line": scanner.line_of(offset), "detail": detail})

        if "ChipChainSpec" in text or RUST_BIND_RE.search(text):
            text, code = scanner.rust_views()
            scanner = SourceScanner(text, is_rust=True)
            for decl in RUST_SPEC_RE.finditer(code):
                name = decl[1]
                if name in declarations:
                    specs.pop(name, None)
                    chain_error("AMBIGUOUS_CHAIN_SPEC", decl.start(), name)
                    continue
                declarations[name] = decl.start()
                try:
                    spec = parse_chain_spec(scanner, decl.end())
                    cid, entry, exit_port, steps = spec
                    errors = validate_circuit_topology({
                        "id": cid, "entry_port": entry, "exit_port": exit_port, "chips": steps,
                    })
                    if errors:
                        chain_errors.extend(errors)
                        continue
                    # A general DAG may branch; ChainN passes each result to the next step.
                    ports = [entry] + [step["out_port"] for step in steps]
                    if ports != [step["in_port"] for step in steps] + [exit_port] or len(set(ports)) != len(ports):
                        raise ValueError("expected distinct ports wired in declaration order")
                    specs[name] = spec
                except ValueError as exc:
                    chain_error("INVALID_CHAIN_SPEC", decl.start(), f"{name}: {exc}")

        fn_headers: list[tuple[int, int, str, str, bool]] = []
        for fm in RUST_FN_SIG_RE.finditer(code):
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
            m = RUST_BIND_RE.search(code, pos)
            if not m:
                break
            open_paren = m.end() - 1
            close_paren = scanner.find_matching(open_paren, "(", ")")
            if close_paren == -1:
                if m["n"]:
                    chain_error("INVALID_CHAIN_BINDING", m.start(), "unterminated constructor")
                break
            pos = close_paren + 1
            args = scanner.split_top_level(open_paren + 1, close_paren, keep_empty=bool(m["n"]))
            if m["n"]:
                ref = re.fullmatch(r"&\s*(\w+)", args[0]) if args else None
                if not ref or ref[1] not in specs:
                    chain_error("UNRESOLVED_CHAIN_SPEC", m.start(), args[0] if args else "missing reference")
                    continue
                circuit_id, entry_port, exit_port, steps = specs[ref[1]]
                funcs = args[1:]
                if (m["n"] != str(len(steps)) or len(funcs) != len(steps)
                        or not all(RUST_PATH_RE.fullmatch(fn) and fn != "_" for fn in funcs)):
                    chain_error("INVALID_CHAIN_BINDING", m.start(), f"{ref[1]} requires Chain{len(steps)} with {len(steps)} function paths")
                    continue
                bound.add(ref[1])
                chips = [dict(step, step_fn=clean_step_fn(fn)) for step, fn in zip(steps, funcs)]
            elif len(args) >= 4:
                circuit_id = unquote_literal(args[0])
                entry_port = unquote_literal(args[1])
                exit_port = unquote_literal(args[2])
                chips = parse_rust_chips(args[3])
            else:
                continue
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
        for name in specs:
            if name not in bound:
                chain_error("UNBOUND_CHAIN_SPEC", declarations[name], name)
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

    return circuits, {"sealed_refs": sealed_refs, "topology_errors": chain_errors}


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


def scan_zero_branch_violations(
    root: Path, files: list[Path]
) -> tuple[list[str], list[dict[str, Any]]]:
    """Scan files marked `@chip:circuit-pure` for non-test handwritten `if` / `match` branches."""
    pure_files: list[str] = []
    errors: list[dict[str, Any]] = []
    for fpath in files:
        try:
            text = fpath.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        if not CIRCUIT_PURE_MARKER_RE.search(text):
            continue
        rel = fpath.relative_to(root).as_posix()
        pure_files.append(rel)
        is_rust = fpath.suffix == ".rs"
        scanner = SourceScanner(text, is_rust=is_rust)
        n = len(text)
        pos = 0
        while pos < n:
            if is_rust and text[pos] == "#":
                m_cfg = CFG_TEST_ATTR_RE.match(text, pos)
                if m_cfg:
                    # Skip the entire #[cfg(test)] item (module, fn, impl, etc.)
                    cur = m_cfg.end()
                    while cur < n:
                        nxt = scanner.advance_code(cur)
                        if nxt != cur + 1:
                            cur = nxt
                            continue
                        if text[cur] == "{":
                            end_brace = scanner.find_matching(cur, "{", "}")
                            cur = n if end_brace == -1 else end_brace + 1
                            break
                        if text[cur] == ";":
                            cur += 1
                            break
                        cur += 1
                    pos = cur
                    continue
            nxt = scanner.advance_code(pos)
            if nxt != pos + 1:
                pos = nxt
                continue
            ch = text[pos]
            if ch.isalpha() or ch == "_":
                end = pos + 1
                while end < n and (text[end].isalnum() or text[end] == "_"):
                    end += 1
                tok = text[pos:end]
                prev = text[pos - 1] if pos > 0 else " "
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
    return sorted(pure_files), errors


def build_netlist(
    root: Path, include_tests: bool = False, require_registry: bool = False
) -> dict[str, Any]:
    root = root.resolve()
    files = collect_source_files(root, include_tests=include_tests)
    extracted, ext_warnings = extract_tables(root, files)
    tables = extracted.get("tables", {})
    parse_errors = extracted.get("parseErrors", [])

    circuits: list[dict[str, Any]] = []
    sealed_refs: list[dict[str, Any]] = []
    topology_errors: list[dict[str, Any]] = []

    for fpath in files:
        f_circuits, extra = extract_circuits_from_file(root, fpath)
        topology_errors.extend(extra["topology_errors"])
        for circ in f_circuits:
            topology_errors.extend(validate_circuit_topology(circ))
            circuits.append(circ)
        sealed_refs.extend(extra.get("sealed_refs", []))

    chip_registry = normalize_chip_registry(tables.get("chips", []))
    spec_warnings = bind_circuits_and_warnings(circuits, tables, sealed_refs)
    reuse_metrics, registry_errors, reuse_errors, governance_warnings = compute_registry_and_reuse(
        circuits, tables, sealed_refs, chip_registry, require_registry=require_registry
    )
    spec_warnings.extend(governance_warnings)
    for w in ext_warnings:
        spec_warnings.append({"kind": "EXTRACTOR_NOTICE", "detail": w})
    for pe in parse_errors:
        topology_errors.append({"kind": "TABLE_PARSE_ERROR", "detail": str(pe)})

    file_index = build_file_index(root, files, tables, circuits, sealed_refs)
    circuit_pure_files, zero_branch_errors = scan_zero_branch_violations(root, files)
    for pf in circuit_pure_files:
        if pf not in file_index:
            file_index[pf] = {
                "kind": "circuit",
                "circuits": [],
                "tables": [],
                "wasm_chips": [],
            }
    file_index = dict(sorted(file_index.items()))

    return {
        "schema": NETLIST_SCHEMA,
        "generated_by": NETLIST_GENERATED_BY,
        "repo_root": str(root),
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
                f"Zero-branch errors: {s.get('zero_branch_errors', 0)}"
            ),
        ]
    )

    if netlist.get("zero_branch_errors"):
        lines.extend(["", "## Zero-Branch Errors", ""])
        for err in netlist["zero_branch_errors"]:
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
                help="Exit 2 when @chip:circuit-pure files contain handwritten if/match branches",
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
        )
        payload = json.dumps(netlist, indent=2, ensure_ascii=False) + "\n"
        write_output(payload, args.out)
        if args.strict and (netlist["topology_errors"] or netlist["zero_branch_errors"]):
            return 2
        if args.require_registry and netlist["registry_errors"]:
            return 2
        if args.enforce_reuse and netlist["reuse_errors"]:
            return 2
        if args.enforce_zero_branch and netlist["zero_branch_errors"]:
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
