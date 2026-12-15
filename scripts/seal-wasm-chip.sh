#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'USAGE'
Usage: scripts/seal-wasm-chip.sh <chip-dir> [--seal <sealed-root>]

Runs native Rust tests, builds the wasm32-unknown-unknown release binary,
executes the standard WASM chip conformance suite, and optionally seals an
immutable <chip-id>/<version> release directory (refusing overwrites).
USAGE
}

if [[ $# -lt 1 ]]; then
  usage >&2
  exit 2
fi

chip_dir="$1"
shift
seal_root=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --seal)
      seal_root="${2:?missing sealed-root argument}"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
repo_root="$(cd "$script_dir/.." && pwd -P)"
chip_dir_abs="$(cd "$chip_dir" && pwd -P)"
manifest="$chip_dir_abs/Cargo.toml"
spec="$chip_dir_abs/conformance.json"

[[ -s "$manifest" ]] || { echo "error: missing Cargo.toml in $chip_dir_abs" >&2; exit 1; }
[[ -s "$spec" ]] || { echo "error: missing conformance.json in $chip_dir_abs" >&2; exit 1; }

work_target="$(mktemp -d "${TMPDIR:-/tmp}/appsdk-wasm-chip.XXXXXX")"
cleanup() {
  rm -rf -- "$work_target"
}
trap cleanup EXIT

echo "1/3 Running native unit tests for $chip_dir_abs"
CARGO_TARGET_DIR="$work_target" cargo test --manifest-path "$manifest"

echo "2/3 Building wasm32-unknown-unknown release artifact"
CARGO_TARGET_DIR="$work_target" cargo build --release --target wasm32-unknown-unknown --manifest-path "$manifest"

wasm_path="$(find "$work_target/wasm32-unknown-unknown/release" -maxdepth 1 -name '*.wasm' | head -n 1)"
[[ -s "$wasm_path" ]] || { echo "error: no .wasm artifact produced" >&2; exit 1; }

echo "3/3 Running standard WASM conformance suite"
conformance_json="$(node "$repo_root/scripts/tests/wasm-chip-conformance.mjs" "$wasm_path" "$spec")"
printf '%s\n' "$conformance_json"

if [[ -n "$seal_root" ]]; then
  readarray_meta="$(node -e '
    const fs = require("fs");
    const c = JSON.parse(fs.readFileSync(process.argv[1], "utf8"));
    console.log(c.chip_id + "\n" + c.version);
  ' "$spec")"
  chip_id="$(printf '%s\n' "$readarray_meta" | sed -n '1p')"
  version="$(printf '%s\n' "$readarray_meta" | sed -n '2p')"
  [[ -n "$chip_id" && -n "$version" ]] || { echo "error: chip_id/version missing in $spec" >&2; exit 1; }

  dest_dir="$seal_root/$chip_id/$version"
  if [[ -e "$dest_dir" ]]; then
    echo "SEALED_VERSION_ALREADY_EXISTS: $dest_dir is immutable; bump version and re-run conformance" >&2
    exit 1
  fi

  mkdir -p "$seal_root/$chip_id"
  stage_dir="$(mktemp -d "$seal_root/$chip_id/.seal-stage.XXXXXX")"
  cp "$wasm_path" "$stage_dir/$chip_id.wasm"
  chmod 0444 "$stage_dir/$chip_id.wasm"
  node -e '
    const fs = require("fs");
    const report = JSON.parse(process.argv[1]);
    const manifest = {
      chip_id: report.chip_id,
      version: report.version,
      archetype: report.archetype,
      abi_version: report.abi_version,
      pure_no_imports: report.host_imports === 0,
      wasm_file: report.chip_id + ".wasm",
      wasm_bytes: report.wasm_bytes,
      conformance_status: report.status,
      perf_summary: report.perf
    };
    fs.writeFileSync(process.argv[2], JSON.stringify(manifest, null, 2) + "\n");
  ' "$conformance_json" "$stage_dir/manifest.json"
  chmod 0444 "$stage_dir/manifest.json"
  mv "$stage_dir" "$dest_dir"
  echo "SEALED: $dest_dir/$chip_id.wasm"
fi
