#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/../.." && pwd)"
netlist_src="$repo_root/scripts/chip-netlist.py"
gate_src="$repo_root/scripts/chip-change-gate.py"

tmp_root="$(mktemp -d "${TMPDIR:-/tmp}/appsdk-chip-netlist-test.XXXXXX")"
trap 'rm -rf -- "$tmp_root"' EXIT

# 1. Verify symlink/extensionless installed bin layout (mirrors ~/.local/bin)
bin_dir="$tmp_root/bin"
mkdir -p "$bin_dir"
cp "$netlist_src" "$bin_dir/chip-netlist"
cp "$gate_src" "$bin_dir/chip-change-gate"
chmod 0755 "$bin_dir/chip-netlist" "$bin_dir/chip-change-gate"

# Exercise the same extensionless scanner on bound Rust chain specs.
python3 "$script_dir/test-chip-netlist-chain-spec.py" "$bin_dir/chip-netlist"

# 2. Verify live AppSDK repository netlist builds cleanly under --strict --enforce-zero-branch
appsdk_nl="$tmp_root/appsdk.netlist.json"
"$bin_dir/chip-netlist" build --root "$repo_root" --strict --enforce-zero-branch --out "$appsdk_nl"
python3 -c '
import json, sys
data = json.load(open(sys.argv[1]))
assert data["schema"] == "appsdk-chip-netlist/v1"
assert data["summary"]["circuits"] >= 10, data["summary"]
assert data["summary"]["topology_errors"] == 0, data["topology_errors"]
assert data["summary"]["circuit_pure_files"] >= 2, data["circuit_pure_files"]
assert data["summary"]["zero_branch_errors"] == 0, data["zero_branch_errors"]
assert "rust/src/operators/verify.rs" in data["file_index"], list(data["file_index"].keys())
assert "rust/src/operators/requirements/tables.rs" in data["circuit_pure_files"]
assert "rust/src/operators/communication/bug_update.rs" in data["circuit_pure_files"]
' "$appsdk_nl"

# 3. Build an isolated fixture git repo with Rust + TS circuits, @table:* tables, and sealed WASM ref
fx="$tmp_root/fixture"
mkdir -p "$fx/src" "$fx/docs"
git -C "$fx" init -q
git -C "$fx" config user.name "AppSDK Test"
git -C "$fx" config user.email "test@example.com"

cat > "$fx/src/tables.rs" <<'EOF'
// @table:objects module=ticket
pub const OBJECTS: &[ObjectRule] = &[
    ObjectRule::new("Ticket", "id", "tickets.json", "list", "ticket", true),
    ObjectRule::new("SealedRule", "id", "sealed/index.json", "list", "appsdk", false),
];

// @table:relations module=ticket
pub const RELATIONS: &[RelationRule] = &[
    RelationRule::new("Ticket", "uses", "SealedRule", "0..*", "downward", ""),
];

// @table:transitions object=Ticket module=ticket initial=Open terminal=Closed
const TICKET_TRANSITIONS: &[TransitionRule] = &[
    TransitionRule {
        from: TicketState::Open,
        op: TicketOp::Close,
        to: TicketState::Closed,
        guard: owner_guard,
    },
];

// @table:permissions module=ticket
const TICKET_PERMISSIONS: &[PermissionRule] = &[
    PermissionRule {
        actor: Authority::Owner,
        channel: "close_ticket",
        target: "Ticket",
        effect: "allow",
    },
];
EOF

cat > "$fx/src/circuit.rs" <<'EOF'
pub const SEALED_RULE_CHIP_ID: &str = "rule-gate-chip";

#[compile_chips(typed)]
pub fn close_ticket_chain() -> CompositeChip<TicketPolicy, CloseReq, CloseReceipt> {
    StaticChain::bind_chips(
        "ticket.close",
        "request",
        "receipt",
        [
            Chip::new("admit", "request", "admitted", Effect::Pure, admit_step),
            Chip::new("seal_check", "admitted", "checked", Effect::Read, check_sealed),
            Chip::new("commit_close", "checked", "receipt", Effect::Write, commit_step),
        ],
    )
}
EOF

cat > "$fx/src/ui_flow.ts" <<'EOF'
export function bindUiTicketFlow() {
  return bindTypedChips("ticket.ui_flow", "click", "rendered", [
    chip("validate_click", "click", "validated", "Pure", validateClick),
    chip("render_ticket", "validated", "rendered", "Write", renderTicket),
  ]);
}
EOF

cat > "$fx/src/chip_logic.py" <<'EOF'
import os, sys
mode = sys.argv[1]
if os.environ.get("FIXED") == "1":
    print(f"ok:{mode}")
    sys.exit(0)
print(f"bug:{mode}", file=sys.stderr)
sys.exit(1)
EOF

cat > "$fx/docs/readme.md" <<'EOF'
# Fixture Repo
EOF

git -C "$fx" add -A
git -C "$fx" commit -q -m "chore: initial fixture"

# 4. Verify netlist build, table, and all 4 render views on fixture
"$bin_dir/chip-netlist" build --root "$fx" --strict --out "$tmp_root/fx.netlist.json"
"$bin_dir/chip-netlist" table --netlist "$tmp_root/fx.netlist.json" --out "$tmp_root/fx.table.md"
grep -q 'ticket.close' "$tmp_root/fx.table.md"
grep -q 'ticket.ui_flow' "$tmp_root/fx.table.md"
grep -q 'rule-gate-chip' "$tmp_root/fx.table.md"

"$bin_dir/chip-netlist" render --netlist "$tmp_root/fx.netlist.json" --view all --out "$tmp_root/fx.diagrams.md"
grep -q 'stateDiagram-v2' "$tmp_root/fx.diagrams.md"
grep -q 'Ticket.Close' "$tmp_root/fx.diagrams.md"
grep -q 'subgraph CIRC_ticket_close' "$tmp_root/fx.diagrams.md"
grep -q 'flowchart TD' "$tmp_root/fx.diagrams.md"
grep -q 'Sealed WASM: rule-gate-chip' "$tmp_root/fx.diagrams.md"
grep -q 'Owner:close_ticket->Ticket' "$tmp_root/fx.diagrams.md"

# 5. Broken topology must fail --strict
cat > "$fx/src/broken.rs" <<'EOF'
pub fn broken_chain() {
    StaticChain::bind_chips(
        "broken.demo",
        "start",
        "done",
        [Chip::new("dangling", "missing_port", "done", Effect::Pure, step_a)],
    );
}
EOF
if "$bin_dir/chip-netlist" build --root "$fx" --strict >/dev/null 2>&1; then
  echo "expected broken wire topology to fail --strict" >&2
  exit 1
fi
rm -f "$fx/src/broken.rs"

# 6. Dynamic gate checks: non-chip file passes without receipt; chip file fails without receipt
"$bin_dir/chip-change-gate" check --root "$fx" --files docs/readme.md >/dev/null
if "$bin_dir/chip-change-gate" check --root "$fx" --files src/circuit.rs >/dev/null 2>&1; then
  echo "expected chip edit without receipt to fail gate" >&2
  exit 1
fi

receipt="$tmp_root/receipt.json"
wb_cmd="python3 src/chip_logic.py whitebox"
bb_cmd="python3 src/chip_logic.py blackbox"

# 7. bind-bug must fail before record-repro, and record-repro must fail if green
if "$bin_dir/chip-change-gate" bind-bug --root "$fx" --receipt "$receipt" --bug-id BUG-0042 --root-cause-layer chip_operator >/dev/null 2>&1; then
  echo "expected bind-bug without receipt to fail" >&2
  exit 1
fi
if FIXED=1 "$bin_dir/chip-change-gate" record-repro --root "$fx" --receipt "$receipt" --whitebox-cmd "$wb_cmd" --blackbox-cmd "$bb_cmd" >/dev/null 2>&1; then
  echo "expected record-repro with passing tests to fail" >&2
  exit 1
fi

# 8. Record RED whitebox + blackbox repro -> bind BUG-0042 -> verify-fix must fail while still RED
"$bin_dir/chip-change-gate" record-repro --root "$fx" --receipt "$receipt" --whitebox-cmd "$wb_cmd" --blackbox-cmd "$bb_cmd" --files src/circuit.rs >/dev/null
if "$bin_dir/chip-change-gate" verify-fix --root "$fx" --receipt "$receipt" --whitebox-cmd "$wb_cmd" --blackbox-cmd "$bb_cmd" >/dev/null 2>&1; then
  echo "expected verify-fix before bind-bug to fail" >&2
  exit 1
fi

"$bin_dir/chip-change-gate" bind-bug --root "$fx" --receipt "$receipt" --bug-id BUG-0042 --root-cause-layer chip_operator >/dev/null
if "$bin_dir/chip-change-gate" verify-fix --root "$fx" --receipt "$receipt" --whitebox-cmd "$wb_cmd" --blackbox-cmd "$bb_cmd" >/dev/null 2>&1; then
  echo "expected verify-fix while tests still red to fail" >&2
  exit 1
fi

# 9. Apply fix, run verify-fix (GREEN), stage change, and pass check --staged --run-live
python3 -c '
from pathlib import Path
p = Path("'"$fx/src/chip_logic.py"'")
p.write_text("import sys\nprint(f\"fixed:{sys.argv[1]}\")\n", encoding="utf-8")
'
python3 -c '
from pathlib import Path
p = Path("'"$fx/src/circuit.rs"'")
p.write_text(p.read_text() + "\n// fixed BUG-0042\n", encoding="utf-8")
'
git -C "$fx" add src/chip_logic.py src/circuit.rs

"$bin_dir/chip-change-gate" verify-fix --root "$fx" --receipt "$receipt" --whitebox-cmd "$wb_cmd" --blackbox-cmd "$bb_cmd" >/dev/null
"$bin_dir/chip-change-gate" check --root "$fx" --staged --receipt "$receipt" --commit-msg "fix(chip): resolve BUG-0042 wire edge" --run-live >/dev/null

# 10. Commit message missing bug_id OR uncovered chip file must fail check
if "$bin_dir/chip-change-gate" check --root "$fx" --staged --receipt "$receipt" --commit-msg "fix(chip): missing id" >/dev/null 2>&1; then
  echo "expected check to reject commit message missing BUG-0042" >&2
  exit 1
fi
if "$bin_dir/chip-change-gate" check --root "$fx" --files src/circuit.rs src/ui_flow.ts --receipt "$receipt" --commit-msg "fix: BUG-0042" >/dev/null 2>&1; then
  echo "expected check to reject uncovered chip file src/ui_flow.ts" >&2
  exit 1
fi

# 11. Registry (@table:chips) and Bottom-Up L0 Reuse governance suite
reg_fx="$tmp_root/reg_fixture"
mkdir -p "$reg_fx/src"
git -C "$reg_fx" init -q
git -C "$reg_fx" config user.name "AppSDK Test"
git -C "$reg_fx" config user.email "test@example.com"

cat > "$reg_fx/src/registry.rs" <<'EOF'
// @table:objects module=reg
pub const OBJECTS: &[ObjectRule] = &[
    ObjectRule::new("Ticket", "id", "tickets.json", "list", "ticket", true),
];

// @table:chips module=chip_registry
pub const CHIP_REGISTRY: &[ChipRegistryRow] = &[
    ChipRegistryRow {
        chip_id: "l0.validate_scope",
        tier: "L0",
        cold_policy: "ScopePolicy",
        in_port: "req",
        out_port: "scoped",
        effect: "Pure",
        owner: "l0_scope",
        sealed_ref: "",
    },
    ChipRegistryRow {
        chip_id: "ticket.open",
        tier: "L2",
        cold_policy: "OpenPolicy",
        in_port: "req",
        out_port: "receipt",
        effect: "Pure",
        owner: "ticket",
        sealed_ref: "",
    },
    ChipRegistryRow {
        chip_id: "ticket.close",
        tier: "L2",
        cold_policy: "ClosePolicy",
        in_port: "req",
        out_port: "receipt",
        effect: "Pure",
        owner: "ticket",
        sealed_ref: "",
    },
];
EOF

cat > "$reg_fx/src/circuits.rs" <<'EOF'
#[compile_chips(typed)]
pub fn open_chain() -> CompositeChip<OpenPolicy, Req, Receipt> {
    StaticChain::bind_chips(
        "ticket.open",
        "req",
        "receipt",
        [
            Chip::new("l0.validate_scope", "req", "scoped", Effect::Pure, validate_scope),
            Chip::new("commit_open", "scoped", "receipt", Effect::Pure, commit_open),
        ],
    )
}

#[compile_chips(typed)]
pub fn close_chain() -> CompositeChip<ClosePolicy, Req, Receipt> {
    StaticChain::bind_chips(
        "ticket.close",
        "req",
        "receipt",
        [
            Chip::new("l0.validate_scope", "req", "scoped", Effect::Pure, validate_scope),
            Chip::new("commit_close", "scoped", "receipt", Effect::Pure, commit_close),
        ],
    )
}
EOF

git -C "$reg_fx" add -A
git -C "$reg_fx" commit -q -m "chore: initial registered fixture"

"$bin_dir/chip-netlist" build --root "$reg_fx" --strict --require-registry --enforce-reuse --out "$tmp_root/reg.netlist.json"
python3 -c '
import json, sys
d = json.load(open(sys.argv[1]))
assert d["summary"]["registered_chips"] == 3, d["summary"]
assert d["summary"]["reused_step_fns"] >= 1, d["reuse_metrics"]
assert len(d["reuse_metrics"]["l0_reuse_fanin"]["l0.validate_scope"]) == 2, d["reuse_metrics"]
assert d["registry_errors"] == [], d["registry_errors"]
assert d["reuse_errors"] == [], d["reuse_errors"]
' "$tmp_root/reg.netlist.json"
"$bin_dir/chip-netlist" table --netlist "$tmp_root/reg.netlist.json" | grep -q '## Registry & Reuse Metrics'

# Full chip-change-gate pass with --require-registry --enforce-reuse
reg_receipt="$tmp_root/reg_receipt.json"
"$bin_dir/chip-change-gate" record-repro --root "$reg_fx" --receipt "$reg_receipt" --whitebox-cmd "false" --blackbox-cmd "false" --files src/circuits.rs >/dev/null
"$bin_dir/chip-change-gate" bind-bug --root "$reg_fx" --receipt "$reg_receipt" --bug-id BUG-0099 --root-cause-layer circuit_wiring >/dev/null
"$bin_dir/chip-change-gate" verify-fix --root "$reg_fx" --receipt "$reg_receipt" --whitebox-cmd "true" --blackbox-cmd "true" --require-registry --enforce-reuse >/dev/null
"$bin_dir/chip-change-gate" check --root "$reg_fx" --files src/circuits.rs --receipt "$reg_receipt" --commit-msg "fix: BUG-0099 reuse L0" --require-registry --enforce-reuse >/dev/null

# Negative test: UNREGISTERED_CHIP
cat >> "$reg_fx/src/circuits.rs" <<'EOF'

#[compile_chips(typed)]
pub fn rogue_chain() -> CompositeChip<ClosePolicy, Req, Receipt> {
    StaticChain::bind_chips(
        "ticket.rogue",
        "req",
        "receipt",
        [
            Chip::new("l0.validate_scope", "req", "scoped", Effect::Pure, validate_scope),
            Chip::new("commit_rogue", "scoped", "receipt", Effect::Pure, commit_rogue),
        ],
    )
}
EOF
if "$bin_dir/chip-netlist" build --root "$reg_fx" --require-registry >"$tmp_root/unreg.json" 2>/dev/null; then
  echo "expected UNREGISTERED_CHIP to fail --require-registry" >&2
  exit 1
fi
grep -q 'UNREGISTERED_CHIP' "$tmp_root/unreg.json" && rm -f "$tmp_root/unreg.json"
git -C "$reg_fx" checkout -- src/circuits.rs

# Negative test: DEAD_REGISTERED_CHIP
cat > "$reg_fx/src/dead_reg.rs" <<'EOF'
// @table:chips module=chip_registry_extra
pub const EXTRA_CHIPS: &[ChipRegistryRow] = &[
    ChipRegistryRow {
        chip_id: "ticket.ghost",
        tier: "L2",
        cold_policy: "GhostPolicy",
        in_port: "req",
        out_port: "receipt",
        effect: "Pure",
        owner: "ticket",
        sealed_ref: "",
    },
];
EOF
if "$bin_dir/chip-netlist" build --root "$reg_fx" --require-registry >"$tmp_root/dead.json" 2>/dev/null; then
  echo "expected DEAD_REGISTERED_CHIP to fail --require-registry" >&2
  exit 1
fi
grep -q 'DEAD_REGISTERED_CHIP' "$tmp_root/dead.json" && rm -f "$tmp_root/dead.json"
rm -f "$reg_fx/src/dead_reg.rs"

# Negative test: SINGLE_CHIP_SHELL & UNDERUSED_L0_CHIP
cat >> "$reg_fx/src/circuits.rs" <<'EOF'

#[compile_chips(typed)]
pub fn shell_chain() -> CompositeChip<ClosePolicy, Req, Receipt> {
    StaticChain::bind_chips(
        "ticket.shell",
        "req",
        "receipt",
        [Chip::new("l0.lonely", "req", "receipt", Effect::Pure, lonely_step)],
    )
}
EOF
cat > "$reg_fx/src/extra_reg.rs" <<'EOF'
// @table:chips module=chip_registry_extra
pub const EXTRA_CHIPS: &[ChipRegistryRow] = &[
    ChipRegistryRow {
        chip_id: "l0.lonely",
        tier: "L0",
        cold_policy: "LonelyPolicy",
        in_port: "req",
        out_port: "receipt",
        effect: "Pure",
        owner: "ticket",
        sealed_ref: "",
    },
    ChipRegistryRow {
        chip_id: "ticket.shell",
        tier: "L2",
        cold_policy: "ClosePolicy",
        in_port: "req",
        out_port: "receipt",
        effect: "Pure",
        owner: "ticket",
        sealed_ref: "",
    },
];
EOF
if "$bin_dir/chip-netlist" build --root "$reg_fx" --enforce-reuse >"$tmp_root/reuse.json" 2>/dev/null; then
  echo "expected SINGLE_CHIP_SHELL / UNDERUSED_L0_CHIP to fail --enforce-reuse" >&2
  exit 1
fi
grep -q 'SINGLE_CHIP_SHELL' "$tmp_root/reuse.json"
grep -q 'UNDERUSED_L0_CHIP' "$tmp_root/reuse.json"
rm -f "$tmp_root/reuse.json"

# 12. Zero-branch (@chip:circuit-pure) positive (tests allowed) & negative (non-test if/match rejected)
zb_fx="$tmp_root/zb_fixture"
mkdir -p "$zb_fx/src"
cat > "$zb_fx/src/pure_ok.rs" <<'EOF'
// @chip:circuit-pure
pub fn pick(sel: bool, a: u8, b: u8) -> u8 {
    mux::mux2(sel, a, b)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn allows_if_in_tests() {
        if pick(true, 1, 2) != 1 { panic!("bad"); }
    }
}
EOF
"$bin_dir/chip-netlist" build --root "$zb_fx" --enforce-zero-branch >/dev/null

cat > "$zb_fx/src/pure_bad.rs" <<'EOF'
// @chip:circuit-pure
pub fn bad(sel: bool, a: u8, b: u8) -> u8 {
    if sel { a } else { b }
}
EOF
if "$bin_dir/chip-netlist" build --root "$zb_fx" --enforce-zero-branch >"$tmp_root/zb.json" 2>/dev/null; then
  echo "expected handwritten if in @chip:circuit-pure file to fail --enforce-zero-branch" >&2
  exit 1
fi
grep -q 'HANDWRITTEN_BRANCH_IN_CHIP' "$tmp_root/zb.json"
rm -f "$tmp_root/zb.json"

echo "PASS: test-chip-netlist-and-gate"
