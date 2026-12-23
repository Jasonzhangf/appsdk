#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
repo_root="$(cd "$script_dir/.." && pwd -P)"

case "${1:-}" in
  --help)
    cat <<'USAGE'
Usage: scripts/install-all.sh

Builds and installs the active workspace products (dagpipe and appsdk +
project-memory) along with their Skills, then verifies every binary and
Skill directory.
USAGE
    exit 0
    ;;
  "")
    ;;
  *)
    echo "error: unknown option '$1' (expected --help)" >&2
    exit 2
    ;;
esac

echo "[1/3] Installing dagpipe..."
"$repo_root/scripts/install-global-dagpipe.sh"

echo "[2/3] Installing appsdk, project-memory, and SDK skills..."
"$repo_root/scripts/install-global-appsdk.sh"

echo "[3/3] Verifying installed binaries and skills..."
cargo_bin_dir="$(dirname "$(command -v cargo)")"
for bin in dagpipe appsdk project-memory; do
  if [[ ! -x "$cargo_bin_dir/$bin" ]]; then
    echo "error: missing installed binary $cargo_bin_dir/$bin" >&2
    exit 1
  fi
done

skills_root="${HOME:?HOME is required}/.agents/skills"
for skill in dagpipe-runtime appsdk-project-governance appsdk-migration appsdk-empirical-verification project-memory; do
  if [[ ! -f "$skills_root/$skill/SKILL.md" ]]; then
    echo "error: missing installed skill $skills_root/$skill/SKILL.md" >&2
    exit 1
  fi
done

if command -v zterm >/dev/null 2>&1; then
  echo "external dependency: zterm found at $(command -v zterm)"
else
  echo "external dependency: zterm not found (optional cross-machine transport unavailable)"
fi

echo "OK: all binaries and skills installed and verified."
