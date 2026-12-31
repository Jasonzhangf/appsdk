#!/usr/bin/env bash
#
# AppSDK project-local nn-code adaptive pre-commit gate.
#
# Runs `nn-code check --repo "$repo_root" --staged --compact` only when the
# target repository declares `.nncode/checks.toml`.
#
# Verdict authority stays deterministic (`verdictAuthority:
# "deterministic_symbolic_receipts"`):
#   - Exit 0: pass
#   - Exit 1 (confirmed violations) or 4 (invalid config/args): fail-closed block
#   - Exit 2 (incomplete / gaps, 0 confirmed violations): warn and allow unless
#     NN_CODE_CHECK_STRICT_INCOMPLETE=1
#   - Missing nn-code binary: warn and allow unless NN_CODE_REQUIRED=1
#
# This file is the single runtime owner of the nn-code commit-gate policy.

set -euo pipefail

nn_code_gate_resolve_bin() {
  if [[ -n "${NN_CODE_BIN:-}" ]]; then
    if [[ -x "${NN_CODE_BIN}" ]]; then
      printf '%s\n' "${NN_CODE_BIN}"
      return 0
    fi
    return 1
  fi
  if command -v nn-code >/dev/null 2>&1; then
    command -v nn-code
    return 0
  fi
  if [[ -n "${HOME:-}" && -x "${HOME}/.local/bin/nn-code" ]]; then
    printf '%s\n' "${HOME}/.local/bin/nn-code"
    return 0
  fi
  return 1
}

nn_code_gate_main() {
  local repo_root nn_bin nn_out nn_rc

  repo_root="$(git rev-parse --show-toplevel 2>/dev/null)" || {
    printf 'AppSDK nn-code gate error: failed to resolve Git repository root.\n' >&2
    return 1
  }

  if [[ ! -f "$repo_root/.nncode/checks.toml" ]]; then
    return 0
  fi

  if ! nn_bin="$(nn_code_gate_resolve_bin)"; then
    if [[ "${NN_CODE_REQUIRED:-0}" == "1" ]]; then
      printf 'AppSDK nn-code gate blocked: nn-code is required (NN_CODE_REQUIRED=1) but not installed.\n' >&2
      return 1
    fi
    printf '[pre-commit] nn-code not installed, skipping local AST/flow check\n' >&2
    return 0
  fi

  set +e
  nn_out="$("$nn_bin" check --repo "$repo_root" --staged --compact 2>&1)"
  nn_rc=$?
  set -e

  case "$nn_rc" in
    0)
      return 0
      ;;
    1|4)
      if [[ -n "$nn_out" ]]; then
        printf '%s\n' "$nn_out" >&2
      fi
      printf 'AppSDK nn-code gate blocked commit (exit %d). Fix reported violations or .nncode/checks.toml.\n' "$nn_rc" >&2
      return "$nn_rc"
      ;;
    2)
      printf '[pre-commit] nn-code check incomplete (gaps)\n' >&2
      if [[ -n "$nn_out" ]]; then
        printf '%s\n' "$nn_out" >&2
      fi
      if [[ "${NN_CODE_CHECK_STRICT_INCOMPLETE:-0}" == "1" ]]; then
        return 2
      fi
      return 0
      ;;
    *)
      if [[ -n "$nn_out" ]]; then
        printf '%s\n' "$nn_out" >&2
      fi
      printf 'AppSDK nn-code gate failed unexpectedly (exit %d).\n' "$nn_rc" >&2
      return "$nn_rc"
      ;;
  esac
}

if [[ "${BASH_SOURCE[0]}" == "${0}" ]]; then
  nn_code_gate_main "$@"
  exit $?
fi
