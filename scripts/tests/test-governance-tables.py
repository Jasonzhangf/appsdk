"""Exercise the reviewer command on an isolated copy of its source inputs."""
from pathlib import Path
import os
import shutil
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
GATE = Path("scripts/ci/check-governance-tables.py")
TABLE = Path("rust/src/operators/requirements/tables.rs")
VERIFY = Path("rust/src/operators/verify.rs")


class GovernanceGate(unittest.TestCase):
    def test_candidate_evidence(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / GATE.parent).mkdir(parents=True)
            shutil.copy(ROOT / GATE, root / GATE)
            shutil.copytree(ROOT / "rust/src", root / "rust/src")

            def run(**env):
                return subprocess.run([sys.executable, str(root / GATE)], cwd=root,
                                      env={**os.environ, **env}, capture_output=True,
                                      text=True, timeout=200)

            result = run()
            self.assertEqual(result.returncode, 0, result.stderr)
            unavailable = run(HOME=directory)
            self.assertNotEqual(unavailable.returncode, 0)
            for stage in ("requirements", "verify_steps", "state_patterns"):
                self.assertIn(f"[{stage}]", unavailable.stderr)
            for path, old, new, reason in [
                (TABLE, "@table:permissions", "permissions", "permissions"),
                (TABLE, 'effect: "allow",', 'effect: "deny",', "operation mismatch"),
                (VERIFY, "check_layout,", "", "check_layout"),
                (VERIFY, "let root = project_root_or_cwd(args);",
                 'state.status = "active".into();', "WILD_STATE_WRITE"),
            ]:
                with self.subTest(reason=reason):
                    source = (root / path).read_text()
                    self.assertIn(old, source)
                    (root / path).write_text(source.replace(old, new, 1))
                    result = run()
                    (root / path).write_text(source)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn(reason, result.stderr)


if __name__ == "__main__":
    unittest.main()
