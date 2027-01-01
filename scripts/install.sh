#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
cargo install --path "$repo_root/rust" --force --locked
exec appsdk install-assets --source "$repo_root" "$@"
