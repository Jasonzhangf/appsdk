"""Hermetic unit tests for first-class `split` workflow in scripts/chip-change-gate.py."""

from __future__ import annotations

import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

REPO_ROOT = Path(__file__).resolve().parents[2]
GATE_SCRIPT = REPO_ROOT / "scripts" / "chip-change-gate.py"


def load_gate_module():
    spec = importlib.util.spec_from_file_location("chip_change_gate", GATE_SCRIPT)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def run_gate(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(GATE_SCRIPT), *args],
        capture_output=True,
        text=True,
        check=False,
    )


def init_git_repo(root: Path) -> None:
    subprocess.run(["git", "init", "-q"], cwd=root, check=True)
    subprocess.run(["git", "config", "user.name", "Split Test"], cwd=root, check=True)
    subprocess.run(["git", "config", "user.email", "split-test@example.com"], cwd=root, check=True)


def write_base_registry(root: Path, extra_rows: str = "") -> None:
    src = root / "src"
    src.mkdir(parents=True, exist_ok=True)
    (src / "registry.rs").write_text(
        "// @"
        + "table:objects module=auth\n"
        + """pub const OBJECTS: &[ObjectRule] = &[
    ObjectRule::new("Session", "id", "sessions.json", "list", "auth", true),
];

"""
        + "// @"
        + "table:chips module=chip_registry\n"
        + """pub const CHIP_REGISTRY: &[ChipRegistryRow] = &[
    ChipRegistryRow {
        chip_id: "l0.parse_header",
        tier: "L0",
        cold_policy: "HeaderPolicy",
        in_port: "req",
        out_port: "header",
        effect: "Pure",
        owner: "l0_auth",
        sealed_ref: "",
    },
    ChipRegistryRow {
        chip_id: "auth.handle",
        tier: "L2",
        cold_policy: "AuthPolicy",
        in_port: "req",
        out_port: "session",
        effect: "Pure",
        owner: "auth",
        sealed_ref: "",
    },
"""
        + extra_rows
        + "];\n",
        encoding="utf-8",
    )


def target_registry_row(chip_id: str, policy: str) -> str:
    return f"""    ChipRegistryRow {{
        chip_id: "{chip_id}",
        tier: "L2",
        cold_policy: "{policy}",
        in_port: "req",
        out_port: "session",
        effect: "Pure",
        owner: "auth",
        sealed_ref: "",
    }},
"""


SIMILAR_RUST_A = """// OAuth token verifier chip (comment ignored)
use crate::types::TokenState;

pub fn verify_oauth_token<'a>(raw_token: &'a str, max_age: u64, clock_now: u64) -> Result<u64, &'static str> {
    let trimmed = raw_token.trim();
    if trimmed.is_empty() {
        return Err("empty oauth token");
    }
    let parts: Vec<&str> = trimmed.split('.').collect();
    if parts.len() != 3 {
        return Err("invalid oauth segments");
    }
    let issued_at = parts[1].parse::<u64>().map_err(|_| "bad issued_at")?;
    let age = clock_now.saturating_sub(issued_at);
    if age > max_age {
        return Err("expired oauth token");
    }
    Ok(age)
}

#[compile_chips(typed)]
pub fn oauth_chain() -> CompositeChip<OAuthPolicy, Req, Session> {
    StaticChain::bind_chips(
        "auth.oauth",
        "req",
        "session",
        [
            Chip::new("l0.parse_header", "req", "header", Effect::Pure, parse_header),
            Chip::new("verify_oauth", "header", "session", Effect::Pure, verify_oauth_token),
        ],
    )
}
"""

SIMILAR_RUST_B_RENAMED = """/* API key verifier chip — renamed identifiers and comments only */
use crate::types::KeyState;

pub fn validate_api_key<'k>(input_key: &'k str, ttl_limit: u64, now_ts: u64) -> Result<u64, &'static str> {
    let cleaned = input_key.trim();
    if cleaned.is_empty() {
        return Err("empty api key");
    }
    let chunks: Vec<&str> = cleaned.split('.').collect();
    if chunks.len() != 3 {
        return Err("invalid key segments");
    }
    let created_ts = chunks[1].parse::<u64>().map_err(|_| "bad created_ts")?;
    let elapsed = now_ts.saturating_sub(created_ts);
    if elapsed > ttl_limit {
        return Err("expired api key");
    }
    Ok(elapsed)
}

#[compile_chips(typed)]
pub fn apikey_chain() -> CompositeChip<ApiKeyPolicy, Req, Session> {
    StaticChain::bind_chips(
        "auth.apikey",
        "req",
        "session",
        [
            Chip::new("l0.parse_header", "req", "header", Effect::Pure, parse_header),
            Chip::new("verify_apikey", "header", "session", Effect::Pure, validate_api_key),
        ],
    )
}
"""

DIVERGENT_RUST_B = """pub struct ApiKeyPolicy {
    pub prefixes: &'static [&'static str],
    pub min_len: usize,
}

pub fn lookup_api_key(policy: &ApiKeyPolicy, raw: &str) -> Option<&'static str> {
    for prefix in policy.prefixes {
        if raw.len() >= policy.min_len && raw.starts_with(prefix) {
            match raw.bytes().nth(prefix.len()) {
                Some(b'A'..=b'Z') | Some(b'0'..=b'9') => return Some(prefix),
                _ => continue,
            }
        }
    }
    None
}

#[compile_chips(typed)]
pub fn apikey_chain() -> CompositeChip<ApiKeyPolicy, Req, Session> {
    StaticChain::bind_chips(
        "auth.apikey",
        "req",
        "session",
        [
            Chip::new("l0.parse_header", "req", "header", Effect::Pure, parse_header),
            Chip::new("lookup_apikey", "header", "session", Effect::Pure, lookup_api_key),
        ],
    )
}
"""

SIMILAR_TS_A = """// Bearer verifier A
export function verifyBearerA(rawHeader: string, nowMs: number, maxSkew: number): boolean {
  const value = rawHeader.trim();
  if (value.length === 0) {
    return false;
  }
  const segs = value.split(":");
  if (segs.length !== 2) {
    return false;
  }
  const ts = Number(segs[1]);
  if (Number.isNaN(ts) || nowMs - ts > maxSkew) {
    return false;
  }
  return segs[0].startsWith("bearer_");
}
"""

SIMILAR_TS_B_RENAMED = """/* Cookie verifier B with renamed symbols and literals */
export function checkCookieB(cookieInput: string, currentTime: number, driftLimit: number): boolean {
  const cleaned = cookieInput.trim();
  if (cleaned.length === 0) {
    return false;
  }
  const pieces = cleaned.split(";");
  if (pieces.length !== 2) {
    return false;
  }
  const stamp = Number(pieces[1]);
  if (Number.isNaN(stamp) || currentTime - stamp > driftLimit) {
    return false;
  }
  return pieces[0].startsWith("cookie_");
}
"""

DIVERGENT_TS_B = """export interface ApiKeyRule {
  scopes: string[];
  requiredHeader: string;
}

export function matchScopes(rule: ApiKeyRule, candidate: Record<string, string>): string[] {
  const found: string[] = [];
  const headerVal = candidate[rule.requiredHeader] ?? "";
  for (const scope of rule.scopes) {
    switch (scope) {
      case "read":
        if (headerVal.includes("r")) found.push(scope);
        break;
      case "write":
        if (headerVal.includes("w")) found.push(scope);
        break;
      default:
        break;
    }
  }
  return found;
}
"""


class ChipChangeGateSplitTests(unittest.TestCase):
    def _create_source_fixture(self, root: Path, with_targets_registered: bool = False) -> None:
        init_git_repo(root)
        extra = ""
        if with_targets_registered:
            extra = target_registry_row("auth.oauth", "OAuthPolicy") + target_registry_row(
                "auth.apikey", "ApiKeyPolicy"
            )
        write_base_registry(root, extra_rows=extra)
        (root / "src" / "auth_handle.rs").write_text(
            """#[compile_chips(typed)]
pub fn handle_chain() -> CompositeChip<AuthPolicy, Req, Session> {
    StaticChain::bind_chips(
        "auth.handle",
        "req",
        "session",
        [
            Chip::new("l0.parse_header", "req", "header", Effect::Pure, parse_header),
            Chip::new("handle_auth", "header", "session", Effect::Pure, handle_auth),
        ],
    )
}
""",
            encoding="utf-8",
        )
        subprocess.run(["git", "add", "-A"], cwd=root, check=True)
        subprocess.run(["git", "commit", "-q", "-m", "chore: initial fixture"], cwd=root, check=True)

    def test_record_split_rejects_invalid_inputs(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._create_source_fixture(root)
            receipt = root / "split.json"

            # Missing source_chip in netlist/@table:chips
            res = run_gate(
                "record-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--source-chip",
                "auth.nonexistent",
                "--target-chips",
                "auth.oauth",
                "auth.apikey",
                "--reason",
                "Separate OAuth and API key semantics cleanly",
            )
            self.assertNotEqual(res.returncode, 0)
            self.assertEqual(json.loads(res.stderr)["error"], "SPLIT_SOURCE_NOT_FOUND")
            self.assertFalse(receipt.exists())

            # Fewer than 2 target_chips
            res = run_gate(
                "record-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--source-chip",
                "auth.handle",
                "--target-chips",
                "auth.oauth",
                "--reason",
                "Separate OAuth and API key semantics cleanly",
            )
            self.assertNotEqual(res.returncode, 0)
            self.assertEqual(json.loads(res.stderr)["error"], "SPLIT_INVALID_TARGETS")

            # Duplicate target_chips
            res = run_gate(
                "record-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--source-chip",
                "auth.handle",
                "--target-chips",
                "auth.oauth",
                "auth.oauth",
                "--reason",
                "Separate OAuth and API key semantics cleanly",
            )
            self.assertNotEqual(res.returncode, 0)
            self.assertEqual(json.loads(res.stderr)["error"], "SPLIT_INVALID_TARGETS")

            # Reason shorter than 12 chars (after strip)
            res = run_gate(
                "record-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--source-chip",
                "auth.handle",
                "--target-chips",
                "auth.oauth",
                "auth.apikey",
                "--reason",
                "   short   ",
            )
            self.assertNotEqual(res.returncode, 0)
            self.assertEqual(json.loads(res.stderr)["error"], "SPLIT_INVALID_REASON")

    def test_record_split_succeeds_without_bug_id(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._create_source_fixture(root)
            receipt = root / "split.json"

            res = run_gate(
                "record-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--source-chip",
                "auth.handle",
                "--target-chips",
                "auth.oauth",
                "auth.apikey",
                "--reason",
                "Separate OAuth JWT expiry from static API key lookup",
                "--files",
                "src/auth_oauth.rs",
                "src/auth_apikey.rs",
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            data = json.loads(receipt.read_text(encoding="utf-8"))
            self.assertEqual(data["kind"], "split")
            self.assertEqual(data["phase"], "split_recorded")
            self.assertEqual(data["source_chip"], "auth.handle")
            self.assertEqual(data["target_chips"], ["auth.oauth", "auth.apikey"])
            self.assertNotIn("bug_id", data)

    def test_verify_split_rejects_unregistered_target(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            # Only auth.oauth is registered, auth.apikey is NOT registered in @table:chips
            self._create_source_fixture(root, with_targets_registered=False)
            write_base_registry(root, extra_rows=target_registry_row("auth.oauth", "OAuthPolicy"))
            (root / "src" / "auth_oauth.rs").write_text(SIMILAR_RUST_A, encoding="utf-8")
            (root / "src" / "auth_apikey.rs").write_text(DIVERGENT_RUST_B, encoding="utf-8")
            receipt = root / "split.json"

            rec = run_gate(
                "record-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--source-chip",
                "auth.handle",
                "--target-chips",
                "auth.oauth",
                "auth.apikey",
                "--reason",
                "Separate OAuth JWT expiry from static API key lookup",
            )
            self.assertEqual(rec.returncode, 0, rec.stderr)

            ver = run_gate(
                "verify-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--parity-cmd",
                "true",
                "--divergence-cmd",
                "true",
            )
            self.assertNotEqual(ver.returncode, 0)
            err = json.loads(ver.stderr)
            self.assertEqual(err["error"], "SPLIT_TARGET_NOT_REGISTERED")
            self.assertEqual(err["missing_targets"], ["auth.apikey"])

    def test_verify_split_rejects_failed_parity_and_divergence(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._create_source_fixture(root, with_targets_registered=True)
            (root / "src" / "auth_oauth.rs").write_text(SIMILAR_RUST_A, encoding="utf-8")
            (root / "src" / "auth_apikey.rs").write_text(DIVERGENT_RUST_B, encoding="utf-8")
            receipt = root / "split.json"

            rec = run_gate(
                "record-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--source-chip",
                "auth.handle",
                "--target-chips",
                "auth.oauth",
                "auth.apikey",
                "--reason",
                "Separate OAuth JWT expiry from static API key lookup",
            )
            self.assertEqual(rec.returncode, 0, rec.stderr)

            parity_fail = run_gate(
                "verify-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--parity-cmd",
                "false",
                "--divergence-cmd",
                "true",
            )
            self.assertNotEqual(parity_fail.returncode, 0)
            self.assertEqual(json.loads(parity_fail.stderr)["error"], "SPLIT_PARITY_FAILED")

            div_fail = run_gate(
                "verify-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--parity-cmd",
                "true",
                "--divergence-cmd",
                "false",
            )
            self.assertNotEqual(div_fail.returncode, 0)
            self.assertEqual(json.loads(div_fail.stderr)["error"], "SPLIT_DIVERGENCE_FAILED")

    def test_verify_split_rejects_missing_target_source_file_fail_closed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._create_source_fixture(root, with_targets_registered=True)
            (root / "src" / "auth_oauth.rs").write_text(SIMILAR_RUST_A, encoding="utf-8")
            (root / "src" / "auth_apikey.rs").write_text(DIVERGENT_RUST_B, encoding="utf-8")
            receipt = root / "split.json"

            rec = run_gate(
                "record-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--source-chip",
                "auth.handle",
                "--target-chips",
                "auth.oauth",
                "auth.apikey",
                "--reason",
                "Separate OAuth JWT expiry from static API key lookup",
            )
            self.assertEqual(rec.returncode, 0, rec.stderr)

            ver = run_gate(
                "verify-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--parity-cmd",
                "true",
                "--divergence-cmd",
                "true",
                "--target-file",
                "auth.apikey=src/does_not_exist.rs",
            )
            self.assertNotEqual(ver.returncode, 0)
            self.assertEqual(json.loads(ver.stderr)["error"], "SPLIT_TARGET_SOURCE_MISSING")

    def test_verify_split_rejects_near_duplicate_rust_targets_even_renamed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._create_source_fixture(root, with_targets_registered=True)
            (root / "src" / "auth_oauth.rs").write_text(SIMILAR_RUST_A, encoding="utf-8")
            (root / "src" / "auth_apikey.rs").write_text(SIMILAR_RUST_B_RENAMED, encoding="utf-8")
            receipt = root / "split.json"

            rec = run_gate(
                "record-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--source-chip",
                "auth.handle",
                "--target-chips",
                "auth.oauth",
                "auth.apikey",
                "--reason",
                "Separate OAuth JWT expiry from static API key lookup",
            )
            self.assertEqual(rec.returncode, 0, rec.stderr)

            ver = run_gate(
                "verify-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--parity-cmd",
                "true",
                "--divergence-cmd",
                "true",
            )
            self.assertNotEqual(ver.returncode, 0)
            err = json.loads(ver.stderr)
            self.assertEqual(err["error"], "SPLIT_TARGETS_TOO_SIMILAR")
            pair = err["too_similar_pairs"][0]
            self.assertGreaterEqual(pair["min_tokens"], 40)
            self.assertGreaterEqual(pair["jaccard_5gram"], 0.75)

    def test_ts_js_similarity_helper_detects_renamed_clones_and_allows_divergence(self) -> None:
        mod = load_gate_module()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "a.ts").write_text(SIMILAR_TS_A, encoding="utf-8")
            (root / "b_clone.ts").write_text(SIMILAR_TS_B_RENAMED, encoding="utf-8")
            (root / "b_div.ts").write_text(DIVERGENT_TS_B, encoding="utf-8")

            clone_sim = mod.compute_split_similarity(
                root, ["t.a", "t.b"], {"t.a": "a.ts", "t.b": "b_clone.ts"}
            )
            self.assertTrue(clone_sim["too_similar_pairs"])
            self.assertGreaterEqual(clone_sim["pairs"][0]["min_tokens"], 40)
            self.assertGreaterEqual(clone_sim["pairs"][0]["jaccard_5gram"], 0.75)

            div_sim = mod.compute_split_similarity(
                root, ["t.a", "t.b"], {"t.a": "a.ts", "t.b": "b_div.ts"}
            )
            self.assertEqual(div_sim["too_similar_pairs"], [])
            self.assertLess(div_sim["pairs"][0]["jaccard_5gram"], 0.75)

    def test_verify_split_and_check_lifecycle_without_bug_id(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._create_source_fixture(root, with_targets_registered=True)
            (root / "src" / "auth_oauth.rs").write_text(SIMILAR_RUST_A, encoding="utf-8")
            (root / "src" / "auth_apikey.rs").write_text(DIVERGENT_RUST_B, encoding="utf-8")
            receipt = root / "split.json"

            rec = run_gate(
                "record-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--source-chip",
                "auth.handle",
                "--target-chips",
                "auth.oauth",
                "auth.apikey",
                "--reason",
                "Separate OAuth JWT expiry from static API key lookup",
            )
            self.assertEqual(rec.returncode, 0, rec.stderr)

            # Unverified split must be rejected by check
            chk_unverified = run_gate(
                "check",
                "--root",
                str(root),
                "--files",
                "src/auth_oauth.rs",
                "src/auth_apikey.rs",
                "--receipt",
                str(receipt),
            )
            self.assertNotEqual(chk_unverified.returncode, 0)
            self.assertEqual(json.loads(chk_unverified.stderr)["error"], "RECEIPT_NOT_VERIFIED")

            ver = run_gate(
                "verify-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--parity-cmd",
                "true",
                "--divergence-cmd",
                "true",
                "--require-registry",
            )
            self.assertEqual(ver.returncode, 0, ver.stderr)
            ver_data = json.loads(ver.stdout)
            self.assertEqual(ver_data["kind"], "split")
            self.assertEqual(ver_data["phase"], "verified_split")
            self.assertEqual(ver_data["parity"]["exit_code"], 0)
            self.assertEqual(ver_data["divergence"]["exit_code"], 0)
            self.assertEqual(ver_data["similarity"]["too_similar_pairs"], [])
            self.assertTrue(ver_data["verified_at"])

            # Verified split passes check with NO BUG-xxx in receipt or commit message
            chk_ok = run_gate(
                "check",
                "--root",
                str(root),
                "--files",
                "src/auth_oauth.rs",
                "src/auth_apikey.rs",
                "--receipt",
                str(receipt),
                "--commit-msg",
                "refactor(auth): split auth.handle into oauth and apikey chips",
                "--run-live",
                "--require-registry",
            )
            self.assertEqual(chk_ok.returncode, 0, chk_ok.stderr)
            chk_data = json.loads(chk_ok.stdout)
            self.assertEqual(chk_data["gate"], "pass_chip_split_verified")
            self.assertEqual(chk_data["kind"], "split")

            # Tampering after verify-split so targets become identical must fail check
            (root / "src" / "auth_apikey.rs").write_text(SIMILAR_RUST_B_RENAMED, encoding="utf-8")
            chk_tampered = run_gate(
                "check",
                "--root",
                str(root),
                "--files",
                "src/auth_oauth.rs",
                "src/auth_apikey.rs",
                "--receipt",
                str(receipt),
            )
            self.assertNotEqual(chk_tampered.returncode, 0)
            self.assertEqual(json.loads(chk_tampered.stderr)["error"], "SPLIT_TARGETS_TOO_SIMILAR")

            # Removing target registration after verify-split must fail check
            (root / "src" / "auth_apikey.rs").write_text(DIVERGENT_RUST_B, encoding="utf-8")
            write_base_registry(root, extra_rows=target_registry_row("auth.oauth", "OAuthPolicy"))
            chk_unreg = run_gate(
                "check",
                "--root",
                str(root),
                "--files",
                "src/auth_oauth.rs",
                "src/auth_apikey.rs",
                "--receipt",
                str(receipt),
            )
            self.assertNotEqual(chk_unreg.returncode, 0)
            self.assertEqual(json.loads(chk_unreg.stderr)["error"], "SPLIT_TARGET_NOT_REGISTERED")

    def test_existing_bugfix_workflow_regression(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._create_source_fixture(root, with_targets_registered=False)
            receipt = root / "bug.json"

            # record-repro requires red/red
            bad_repro = run_gate(
                "record-repro",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--whitebox-cmd",
                "true",
                "--blackbox-cmd",
                "false",
                "--files",
                "src/auth_handle.rs",
            )
            self.assertNotEqual(bad_repro.returncode, 0)
            self.assertEqual(json.loads(bad_repro.stderr)["error"], "RED_REPRO_REQUIRED")

            repro = run_gate(
                "record-repro",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--whitebox-cmd",
                "false",
                "--blackbox-cmd",
                "false",
                "--files",
                "src/auth_handle.rs",
            )
            self.assertEqual(repro.returncode, 0, repro.stderr)

            bind = run_gate(
                "bind-bug",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--bug-id",
                "BUG-0451",
                "--root-cause-layer",
                "chip_operator",
            )
            self.assertEqual(bind.returncode, 0, bind.stderr)

            ver = run_gate(
                "verify-fix",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--whitebox-cmd",
                "true",
                "--blackbox-cmd",
                "true",
            )
            self.assertEqual(ver.returncode, 0, ver.stderr)

            chk_missing_bug = run_gate(
                "check",
                "--root",
                str(root),
                "--files",
                "src/auth_handle.rs",
                "--receipt",
                str(receipt),
                "--commit-msg",
                "fix: forgot bug id",
            )
            self.assertNotEqual(chk_missing_bug.returncode, 0)
            self.assertEqual(json.loads(chk_missing_bug.stderr)["error"], "COMMIT_MSG_MISSING_BUG_ID")

            chk_ok = run_gate(
                "check",
                "--root",
                str(root),
                "--files",
                "src/auth_handle.rs",
                "--receipt",
                str(receipt),
                "--commit-msg",
                "fix(auth): resolve BUG-0451",
                "--run-live",
            )
            self.assertEqual(chk_ok.returncode, 0, chk_ok.stderr)
            self.assertEqual(json.loads(chk_ok.stdout)["gate"], "pass_chip_verified")

    def test_verify_split_rejects_escape_empty_cmds_and_registry_fallback(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td) / "repo"
            root.mkdir()
            outside = Path(td) / "outside.rs"
            outside.write_text("pub fn external() -> u32 { 42 }\n", encoding="utf-8")
            init_git_repo(root)
            write_base_registry(
                root,
                extra_rows=target_registry_row("auth.oauth", "OAuthPolicy")
                + target_registry_row("auth.apikey", "ApiKeyPolicy"),
            )
            (root / "src" / "auth_oauth.rs").write_text(
                "pub fn oauth_flow() -> u32 { 1 }\n", encoding="utf-8"
            )
            (root / "src" / "auth_apikey.rs").write_text(
                "pub fn apikey_flow() -> u32 { 2 }\n", encoding="utf-8"
            )
            receipt = root / "split.json"

            rec = run_gate(
                "record-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--source-chip",
                "auth.handle",
                "--target-chips",
                "auth.oauth",
                "auth.apikey",
                "--reason",
                "Split authentication into distinct OAuth and API key chips",
            )
            self.assertEqual(rec.returncode, 0, rec.stderr)

            # Outside-root escape must fail closed
            esc = run_gate(
                "verify-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--target-file",
                f"auth.oauth={outside}",
                "--target-file",
                "auth.apikey=src/auth_apikey.rs",
                "--parity-cmd",
                "true",
                "--divergence-cmd",
                "true",
            )
            self.assertNotEqual(esc.returncode, 0)
            self.assertEqual(json.loads(esc.stderr)["error"], "SPLIT_TARGET_SOURCE_OUTSIDE_ROOT")

            # Leaf chips without --target-file must NOT silently fall back to src/registry.rs
            no_src = run_gate(
                "verify-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--parity-cmd",
                "true",
                "--divergence-cmd",
                "true",
            )
            self.assertNotEqual(no_src.returncode, 0)
            self.assertEqual(json.loads(no_src.stderr)["error"], "SPLIT_TARGET_SOURCE_MISSING")

            # Empty parity / divergence commands must fail closed
            empty_parity = run_gate(
                "verify-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--target-file",
                "auth.oauth=src/auth_oauth.rs",
                "--target-file",
                "auth.apikey=src/auth_apikey.rs",
                "--parity-cmd",
                "   ",
                "--divergence-cmd",
                "true",
            )
            self.assertNotEqual(empty_parity.returncode, 0)
            self.assertEqual(json.loads(empty_parity.stderr)["error"], "SPLIT_PARITY_FAILED")

            empty_div = run_gate(
                "verify-split",
                "--root",
                str(root),
                "--receipt",
                str(receipt),
                "--target-file",
                "auth.oauth=src/auth_oauth.rs",
                "--target-file",
                "auth.apikey=src/auth_apikey.rs",
                "--parity-cmd",
                "true",
                "--divergence-cmd",
                "",
            )
            self.assertNotEqual(empty_div.returncode, 0)
            self.assertEqual(json.loads(empty_div.stderr)["error"], "SPLIT_DIVERGENCE_FAILED")

            # normalize_rel must preserve leading dot in hidden directories
            gate_mod = load_gate_module()
            self.assertEqual(gate_mod.normalize_rel(root, "./.appsdk/project.json"), ".appsdk/project.json")
            self.assertEqual(gate_mod.normalize_rel(root, ".appsdk/project.json"), ".appsdk/project.json")


if __name__ == "__main__":
    unittest.main()
