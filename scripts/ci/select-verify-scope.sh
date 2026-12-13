#!/usr/bin/env bash
# Preserve the workflow entry and the caller's Git working directory.
set -euo pipefail
exec python3 "$(dirname "$0")/verify_scope.py"
