"""Exercise the reviewer command on an isolated copy of its source inputs."""
from pathlib import Path
import json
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


def metadata(rev="a" * 40):
    source = f"git+https://github.com/Jasonzhangf/routecodex.git?rev={rev}#{rev}"
    edge = {"name": "table_engine", "pkg": "engine",
            "dep_kinds": [{"kind": None, "target": None}]}
    return {"resolve": {"root": "consumer", "nodes": [{"id": "consumer", "deps": [edge]}]},
            "packages": [{"id": "engine", "name": "appsdk-table-engine", "source": source}]}


class GovernanceGate(unittest.TestCase):
    def test_candidate_evidence(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / GATE.parent).mkdir(parents=True)
            shutil.copy(ROOT / GATE, root / GATE)
            shutil.copytree(ROOT / "rust/src", root / "rust/src")
            shutil.copytree(ROOT / "dagpipe/src", root / "dagpipe/src")
            # Only Cargo is simulated. The real reviewer command reads the locked graphs.
            cargo = root / "cargo"
            cargo.write_text("""#!/usr/bin/env python3
from pathlib import Path
import sys
assert sys.argv[1] == "metadata" and "--locked" in sys.argv and "--no-deps" not in sys.argv
manifest = Path(sys.argv[sys.argv.index("--manifest-path") + 1])
print(manifest.with_name("metadata.json").read_text())
""")
            cargo.chmod(0o755)
            for package in ("rust", "dagpipe"):
                (root / package / "metadata.json").write_text(json.dumps(metadata()))

            def run(**env):
                return subprocess.run([sys.executable, str(root / GATE)], cwd=root,
                                      env={**os.environ, "PATH": directory + os.pathsep + os.environ["PATH"],
                                           **env}, capture_output=True,
                                      text=True, timeout=200)

            result = run()
            self.assertEqual(result.returncode, 0, result.stderr)
            graph = root / "dagpipe/metadata.json"
            for case in ("different rev", "path patch", "wrong repository", "dev only", "unbound"):
                with self.subTest(case=case):
                    data = metadata()
                    package = data["packages"][0]
                    edge = data["resolve"]["nodes"][0]["deps"][0]
                    if case == "different rev":
                        data = metadata("b" * 40)
                    elif case == "path patch":
                        package["source"] = None
                    elif case == "wrong repository":
                        package["source"] = package["source"].replace("Jasonzhangf", "other")
                    elif case == "dev only":
                        edge["dep_kinds"][0]["kind"] = "dev"
                    elif case == "unbound":
                        edge["pkg"] = "another"
                    graph.write_text(json.dumps(data))
                    result = run()
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("[engine_source]", result.stderr)
            graph.write_text(json.dumps(metadata()))
            unavailable = run(HOME=directory)
            self.assertNotEqual(unavailable.returncode, 0)
            for stage in ("requirements", "verify_steps", "state_patterns", "table_standard"):
                self.assertIn(f"[{stage}]", unavailable.stderr)
            for path, old, new, reason in [
                (Path("rust/src/skeleton/mod.rs"),"row.invoke(args)", "other.invoke(args)", "row.invoke"),
                (Path("rust/src/operators/goal/dispatch.rs"), "bind_command(args,", "local_lookup(args,", "bind_command"),
                (Path("rust/src/operators/communication/store_events.rs"), "let rows = OPERATION_RULES", "let rows = OTHER", "OPERATION_RULES"),
                (Path("rust/src/operators/memory/governance.rs"), "check_count(current.len())", "check_count(1)", "check_count"),
                (VERIFY, "pipeline.run(", "local.run(", "verify_cli"),
                (VERIFY, "Effect::Read,", "Effect::Write,", "load_project"),
                (VERIFY, "let pipeline = pipeline();", "load_project(); let pipeline = pipeline();", "direct call to load_project"),
                (Path("rust/src/skeleton/mod.rs"), "Catalog::bind(COMMANDS", "Catalog::bind(OTHER", "COMMANDS"),
                (VERIFY, "use pipeline_runtime::ontology::", "mod table_engine; use pipeline_runtime::ontology::",
                 "local table_engine"),
                (Path("rust/src/operators/requirements.rs"), "pipeline.run(",
                 "local.run(", "requirements_apply"),
                (Path("dagpipe/src/ontology.rs"), "table_engine::execute(", "local::execute(", "execute"),
                (Path("dagpipe/src/ontology/chips.rs"), "table_engine::execute(", "local::execute(", "execute"),
                (TABLE, '"locked",\n                    "approved"', '"pending", "approved"', "recheck_candidate"),
                (TABLE, 'model.transitions("Requirement", TRANSITIONS)', 'model.transitions("Requirement", OTHER)', "TRANSITIONS"),
                (Path("rust/src/config/ontology.rs"), "Ontology::load(OBJECTS, RELATIONS)", "Ontology::load(OBJECTS, OTHER)", "RELATIONS"),
                (TABLE, "@table:permissions", "permissions", "permissions"),
                (TABLE, 'effect: "allow",', 'effect: "deny",', "operation mismatch"),
                (VERIFY, "check_layout,", "", "check_layout"),
                (VERIFY, "check_verification,", "", "check_verification"),
                (VERIFY, "check_reuse,", "", "check_reuse"),
                (Path("rust/src/operators/verify/empirical_policy.rs"), "lut::pla_unique(", "local_lookup(", "pla_unique"),
                (Path("rust/src/operators/verify/reuse_policy.rs"), "lut::pla_unique(", "local_lookup(", "pla_unique"),
                (VERIFY, "let root = project_root_or_cwd(args);",
                 'state.status = "active".into();', "WILD_STATE_WRITE"),
                (Path("rust/src/operators/verify/empirical_policy.rs"),
                 "pub(crate) const REQUIRED_SKILL_SECTIONS: &[&str] = &[",
                 '// @table:decisions id=test.bad_whitelist\nconst BAD_WHITELIST: &[(&str, bool)] = &[("a", true), ("b", true)];\npub(crate) const REQUIRED_SKILL_SECTIONS: &[&str] = &[',
                 "TABLE_MISCLASSIFIED_CONSTANT_LIST"),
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
