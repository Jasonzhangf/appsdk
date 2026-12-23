#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
repo_root="$(cd "$script_dir/../../../.." && pwd -P)"
target_dir="${CARGO_TARGET_DIR:-$repo_root/rust/target}"
appsdk_bin="$target_dir/release/appsdk"
memory_bin="$target_dir/release/project-memory"

usage() {
  cat <<'USAGE'
Usage:
  verify-appsdk.sh doctor
  verify-appsdk.sh drive <init-and-verify|requirements-ledger|project-memory> --run-dir <dir> --evidence-dir <dir>
  verify-appsdk.sh cleanup <run-dir>
USAGE
}

die() {
  echo "ERROR: $*" >&2
  exit 1
}

ensure_separate_dirs() {
  local run_dir="$1"
  local ev_dir="$2"
  mkdir -p "$run_dir" "$ev_dir"
  local abs_run abs_ev
  abs_run="$(cd "$run_dir" && pwd -P)"
  abs_ev="$(cd "$ev_dir" && pwd -P)"
  if [[ "$abs_run" == "$abs_ev" || "$abs_ev" == "$abs_run/"* || "$abs_run" == "$abs_ev/"* ]]; then
    die "--run-dir and --evidence-dir must be separate non-nested directories ($abs_run vs $abs_ev)"
  fi
}

cmd_doctor() {
  [[ -x "$appsdk_bin" ]] || die "missing executable: $appsdk_bin (build with cargo build --release --manifest-path rust/Cargo.toml --locked)"
  [[ -x "$memory_bin" ]] || die "missing executable: $memory_bin (build with cargo build --release --manifest-path rust/Cargo.toml --locked)"
  local expected actual
  expected="appsdk $(tr -d '\r\n' < "$repo_root/rust/release-version") (rust)"
  actual="$("$appsdk_bin" version)"
  [[ "$actual" == "$expected" ]] || die "version mismatch: got '$actual', expected '$expected'"
  "$appsdk_bin" dagpipe inspect >/dev/null || die "appsdk dagpipe inspect failed"
  "$memory_bin" help >/dev/null || die "project-memory help failed"
  echo "DOCTOR_OK appsdk='$actual' repo_root='$repo_root'"
}

run_step() {
  local ev_dir="$1"
  local name="$2"
  local expect_rc="$3"
  shift 3
  local stdout_file="$ev_dir/${name}.stdout"
  local stderr_file="$ev_dir/${name}.stderr"
  local rc=0
  "$@" >"$stdout_file" 2>"$stderr_file" || rc=$?
  printf '[%s] rc=%s expect=%s cmd=%s\n' "$name" "$rc" "$expect_rc" "$*" >>"$ev_dir/transcript.log"
  if [[ "$expect_rc" == "0" && "$rc" -ne 0 ]]; then
    echo "Step $name failed unexpectedly (rc=$rc):" >&2
    cat "$stderr_file" >&2 || true
    exit 1
  fi
  if [[ "$expect_rc" == "nonzero" && "$rc" -eq 0 ]]; then
    die "Step $name unexpectedly succeeded (expected nonzero exit)"
  fi
}

drive_init_and_verify() {
  local run_dir="$1"
  local ev_dir="$2/init-and-verify"
  mkdir -p "$ev_dir" "$run_dir/home" "$run_dir/appsdk-home" "$run_dir/mem-home" "$run_dir/project"
  : >"$ev_dir/transcript.log"

  local env_cmd=(env HOME="$run_dir/home" APPSDK_HOME="$run_dir/appsdk-home" PROJECT_MEMORY_HOME="$run_dir/mem-home")
  run_step "$ev_dir" "init" 0 "${env_cmd[@]}" "$appsdk_bin" init "$run_dir/project"
  cp "$run_dir/project/.appsdk/project.json" "$ev_dir/project.json"
  run_step "$ev_dir" "verify-ok" 0 "${env_cmd[@]}" "$appsdk_bin" verify "$run_dir/project"
  grep -q '"status": "ok"' "$ev_dir/verify-ok.stdout" || grep -q '"status":"ok"' "$ev_dir/verify-ok.stdout" || die "verify-ok missing status=ok"

  # Negative proof: forbidden layer dir must be rejected
  mkdir -p "$run_dir/project/src/ports"
  run_step "$ev_dir" "verify-forbidden-layer" nonzero "${env_cmd[@]}" "$appsdk_bin" verify "$run_dir/project"
  grep -q 'FORBIDDEN_LAYER_DIR' "$ev_dir/verify-forbidden-layer.stderr" || die "expected FORBIDDEN_LAYER_DIR in stderr"
  rmdir "$run_dir/project/src/ports"
  run_step "$ev_dir" "verify-restored" 0 "${env_cmd[@]}" "$appsdk_bin" verify "$run_dir/project"
  echo "DRIVE_OK feature=init-and-verify evidence='$ev_dir'"
}

drive_requirements_ledger() {
  local run_dir="$1"
  local ev_dir="$2/requirements-ledger"
  mkdir -p "$ev_dir" "$run_dir/home" "$run_dir/appsdk-home" "$run_dir/mem-home" "$run_dir/project"
  : >"$ev_dir/transcript.log"

  local env_cmd=(env HOME="$run_dir/home" APPSDK_HOME="$run_dir/appsdk-home" PROJECT_MEMORY_HOME="$run_dir/mem-home")
  run_step "$ev_dir" "init" 0 "${env_cmd[@]}" "$appsdk_bin" init "$run_dir/project"
  # Read-only self-host ledger proof on repo root (no writes)
  run_step "$ev_dir" "repo-requirements-verify" 0 "${env_cmd[@]}" "$appsdk_bin" requirements verify "$repo_root"
  # Negative proof: foreign project_id ledger must be rejected without modifying the file
  printf '{"project_id":"foreign","changes":[],"schema_version":1,"version":0}\n' >"$run_dir/project/.appsdk/requirements.json"
  cp "$run_dir/project/.appsdk/requirements.json" "$ev_dir/foreign-before.json"
  run_step "$ev_dir" "verify-foreign-ledger" nonzero "${env_cmd[@]}" "$appsdk_bin" verify "$run_dir/project"
  grep -q 'REQUIREMENTS_PROJECT_MISMATCH' "$ev_dir/verify-foreign-ledger.stderr" || die "expected REQUIREMENTS_PROJECT_MISMATCH"
  cmp -s "$ev_dir/foreign-before.json" "$run_dir/project/.appsdk/requirements.json" || die "rejected verify modified foreign ledger"
  echo "DRIVE_OK feature=requirements-ledger evidence='$ev_dir'"
}

drive_project_memory() {
  local run_dir="$1"
  local ev_dir="$2/project-memory"
  mkdir -p "$ev_dir" "$run_dir/home" "$run_dir/appsdk-home" "$run_dir/mem-home" "$run_dir/project"
  : >"$ev_dir/transcript.log"

  local env_cmd=(env HOME="$run_dir/home" APPSDK_HOME="$run_dir/appsdk-home" PROJECT_MEMORY_HOME="$run_dir/mem-home")
  run_step "$ev_dir" "init" 0 "${env_cmd[@]}" "$appsdk_bin" init "$run_dir/project"
  run_step "$ev_dir" "entry" 0 "${env_cmd[@]}" "$memory_bin" entry "$run_dir/project" --category knowledge --id smoke-1 --title "smoke" --text "empirical verification entry"
  run_step "$ev_dir" "get-standalone" 0 "${env_cmd[@]}" "$memory_bin" get smoke-1 "$run_dir/project"
  run_step "$ev_dir" "get-appsdk" 0 "${env_cmd[@]}" "$appsdk_bin" memory get smoke-1 "$run_dir/project"
  cmp -s "$ev_dir/get-standalone.stdout" "$ev_dir/get-appsdk.stdout" || die "project-memory and appsdk memory get outputs differ"
  run_step "$ev_dir" "verify" 0 "${env_cmd[@]}" "$memory_bin" verify "$run_dir/project"
  echo "DRIVE_OK feature=project-memory evidence='$ev_dir'"
}

cmd_cleanup() {
  local run_dir="${1:-}"
  [[ -n "$run_dir" ]] || die "cleanup requires <run-dir>"
  if [[ ! -e "$run_dir" && ! -L "$run_dir" ]]; then
    echo "CLEANUP_OK already_absent='$run_dir'"
    return 0
  fi
  local abs_run abs_home abs_repo
  abs_run="$(cd "$run_dir" && pwd -P)"
  abs_home="$(cd "$HOME" && pwd -P)"
  abs_repo="$repo_root"
  [[ "$abs_run" != "/" && "$abs_run" != "$abs_home" && "$abs_run" != "$abs_repo" ]] || die "refusing to delete unsafe path: $abs_run"
  rm -rf -- "$abs_run"
  [[ ! -e "$abs_run" ]] || die "failed to remove run dir: $abs_run"
  echo "CLEANUP_OK removed='$abs_run'"
}

main() {
  local action="${1:-}"
  shift || true
  case "$action" in
    doctor)
      cmd_doctor
      ;;
    drive)
      local feature="${1:-}"
      shift || true
      [[ -n "$feature" ]] || { usage >&2; exit 2; }
      local run_dir="" ev_dir=""
      while [[ $# -gt 0 ]]; do
        case "$1" in
          --run-dir) run_dir="${2:-}"; shift 2 ;;
          --evidence-dir) ev_dir="${2:-}"; shift 2 ;;
          *) die "unknown option: $1" ;;
        esac
      done
      [[ -n "$run_dir" && -n "$ev_dir" ]] || { usage >&2; exit 2; }
      ensure_separate_dirs "$run_dir" "$ev_dir"
      cmd_doctor
      case "$feature" in
        init-and-verify) drive_init_and_verify "$run_dir" "$ev_dir" ;;
        requirements-ledger) drive_requirements_ledger "$run_dir" "$ev_dir" ;;
        project-memory) drive_project_memory "$run_dir" "$ev_dir" ;;
        *) die "unknown feature: $feature" ;;
      esac
      ;;
    cleanup)
      cmd_cleanup "${1:-}"
      ;;
    -h|--help|"")
      usage
      ;;
    *)
      die "unknown command: $action"
      ;;
  esac
}

main "$@"
