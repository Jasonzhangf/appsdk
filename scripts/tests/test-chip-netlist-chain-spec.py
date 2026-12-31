#!/usr/bin/env python3
"""Hermetic regression test for ChipChainSpec / Chain2..9 parsing in chip-netlist.py."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
CHIP_NETLIST = REPO_ROOT / "scripts" / "chip-netlist.py"


class ChipNetlistChainSpecTests(unittest.TestCase):
    def test_parses_chain2_chain3_chain4_and_resolves_registered_chips(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            src = root / "src"
            src.mkdir(parents=True, exist_ok=True)
            table_marker = "// @" + "table:chips module=chip_registry"
            objects_marker = "// @" + "table:objects module=alpha"
            (src / "registry.rs").write_text(
                f"""{objects_marker}
pub const OBJECTS: &[ObjectRule] = &[
    ObjectRule::new("Item", "id", "items.json", "list", "alpha", true),
];

{table_marker}
pub const CHIP_REGISTRY: &[ChipRegistryRow] = &[
    ChipRegistryRow {{ chip_id: "alpha.circuit", tier: "L1", cold_policy: "P", in_port: "in", out_port: "out", effect: "Pure", owner: "alpha", sealed_ref: "" }},
    ChipRegistryRow {{ chip_id: "beta.circuit", tier: "L1", cold_policy: "P", in_port: "in", out_port: "out", effect: "Pure", owner: "beta", sealed_ref: "" }},
    ChipRegistryRow {{ chip_id: "gamma.circuit", tier: "L2", cold_policy: "P", in_port: "in", out_port: "out", effect: "Pure", owner: "gamma", sealed_ref: "" }},
];
""",
                encoding="utf-8",
            )
            (src / "chains.rs").write_text(
                """
pub const ALPHA_SPEC: ChipChainSpec<2> = ChipChainSpec::new(
    "alpha.circuit",
    "in",
    "out",
    [
        ChipStepSpec::new("a.step1", "in", "mid", Effect::Pure),
        ChipStepSpec::new("a.step2", "mid", "out", Effect::Pure),
    ],
);

pub fn build_alpha() -> Chain2<Ctx, In, Out> {
    Chain2::new(&ALPHA_SPEC, alpha_step_1, alpha_step_2)
}

pub const BETA_SPEC: ChipChainSpec<3> = ChipChainSpec::new(
    "beta.circuit",
    "in",
    "out",
    [
        ChipStepSpec::new("b.step1", "in", "s1", Effect::Pure),
        ChipStepSpec::new("b.step2", "s1", "s2", Effect::Pure),
        ChipStepSpec::new("b.step3", "s2", "out", Effect::Pure),
    ],
);

pub fn build_beta() -> Chain3<Ctx, In, Out> {
    Chain3::new(&BETA_SPEC, beta_step_1, beta_step_2, beta_step_3)
}

pub const GAMMA_SPEC: ChipChainSpec<4> = ChipChainSpec::new(
    "gamma.circuit",
    "in",
    "out",
    [
        ChipStepSpec::new("g.step1", "in", "s1", Effect::Pure),
        ChipStepSpec::new("g.step2", "s1", "s2", Effect::Pure),
        ChipStepSpec::new("g.step3", "s2", "s3", Effect::Pure),
        ChipStepSpec::new("g.step4", "s3", "out", Effect::Pure),
    ],
);

pub fn build_gamma() -> Chain4<Ctx, In, Out> {
    Chain4::new(&GAMMA_SPEC, g1, g2, g3, g4)
}
""",
                encoding="utf-8",
            )
            out_path = root / "netlist.json"
            proc = subprocess.run(
                [
                    sys.executable,
                    str(CHIP_NETLIST),
                    "build",
                    "--root",
                    str(root),
                    "--strict",
                    "--require-registry",
                    "--out",
                    str(out_path),
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(proc.returncode, 0, f"stdout={proc.stdout}\nstderr={proc.stderr}")
            data = json.loads(out_path.read_text(encoding="utf-8"))
            self.assertEqual(data["summary"]["circuits"], 3)
            self.assertEqual(data["summary"]["registry_errors"], 0)
            self.assertEqual(data["summary"]["topology_errors"], 0)
            circuit_ids = {c["id"] for c in data["circuits"]}
            self.assertEqual(circuit_ids, {"alpha.circuit", "beta.circuit", "gamma.circuit"})


if __name__ == "__main__":
    unittest.main()
