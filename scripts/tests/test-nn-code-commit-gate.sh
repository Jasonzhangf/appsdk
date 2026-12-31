#!/usr/bin/env bash
#
# Hermetic black-box fixture for scripts/check-nn-code-gate.sh and its
# integration into scripts/install-project-commit-gate.sh.
#
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
repo_root="$(cd "$script_dir/../.." && pwd -P)"
installer="$repo_root/scripts/install-project-commit-gate.sh"

work_dir="$(mktemp -d "${TMPDIR:-/tmp}/appsdk-nn-code-gate-test.XXXXXX")"
cleanup() {
  rm -rf -- "$work_dir"
}
trap cleanup EXIT

failures=0
fail() {
  printf 'FAIL [%s]: %s\n' "$scenario" "$*" >&2
  failures=$((failures + 1))
}

init_repo() {
  local dir="$1"
  mkdir -p "$dir"
  git -C "$dir" init -q
  git -C "$dir" config user.email fixture@appsdk.invalid
  git -C "$dir" config user.name 'AppSDK Fixture'
  git -C "$dir" config commit.gpgsign false
  printf 'seed\n' > "$dir/seed.txt"
  git -C "$dir" add seed.txt
  git -C "$dir" commit -q -m 'seed'
  bash "$installer" "$dir" >/dev/null
}

make_mock() {
  local path="$1" rc="$2" payload="$3" marker="$4"
  cat > "$path" <<MOCK
#!/usr/bin/env bash
printf '%s\n' "\$*" >> $(printf '%q' "$marker")
printf '%s\n' $(printf '%q' "$payload")
exit $rc
MOCK
  chmod 0755 "$path"
}

attempt_commit() {
  local dir="$1" file="$2" text="$3" log="$4"
  shift 4
  printf '%s\n' "$text" > "$dir/$file"
  git -C "$dir" add -- "$file"
  env "$@" git -C "$dir" commit -q -m "$text" > "$log" 2>&1
}

# 1. No .nncode/checks.toml -> fast no-op (mock not invoked)
scenario='no-config-skips-nn-code'
repo_none="$work_dir/none"
init_repo "$repo_none"
marker_none="$work_dir/none.marker"
mock_none="$work_dir/mock-none"
make_mock "$mock_none" 1 '{"violationCount":99}' "$marker_none"
if ! attempt_commit "$repo_none" a.txt 'no config commit' "$work_dir/none.log" NN_CODE_BIN="$mock_none"; then
  fail "commit without .nncode/checks.toml was blocked: $(cat "$work_dir/none.log")"
fi
if [[ -e "$marker_none" ]]; then
  fail 'mock nn-code was invoked even though .nncode/checks.toml is absent'
fi

# 2. Config present + RC=0 -> commit succeeds
scenario='rc0-allows'
repo_rc="$work_dir/rc"
init_repo "$repo_rc"
mkdir -p "$repo_rc/.nncode"
printf 'use_defaults = true\n' > "$repo_rc/.nncode/checks.toml"
git -C "$repo_rc" add .nncode/checks.toml
marker_rc0="$work_dir/rc0.marker"
mock_rc0="$work_dir/mock-rc0"
make_mock "$mock_rc0" 0 '{"verdictAuthority":"deterministic_symbolic_receipts","violationCount":0,"gaps":[]}' "$marker_rc0"
if ! attempt_commit "$repo_rc" ok.txt 'rc0 commit' "$work_dir/rc0.log" NN_CODE_BIN="$mock_rc0"; then
  fail "RC=0 commit was blocked: $(cat "$work_dir/rc0.log")"
fi
if ! grep -q -- '--staged --compact' "$marker_rc0"; then
  fail 'nn-code was not invoked with --staged --compact'
fi

# 3. RC=1 -> commit blocked and JSON printed
scenario='rc1-blocks'
mock_rc1="$work_dir/mock-rc1"
make_mock "$mock_rc1" 1 '{"verdictAuthority":"deterministic_symbolic_receipts","violationCount":1,"violations":[{"rule":"panic-unwrap","f":"src/a.rs","l":10}]}' "$work_dir/rc1.marker"
if attempt_commit "$repo_rc" v.txt 'rc1 commit' "$work_dir/rc1.log" NN_CODE_BIN="$mock_rc1"; then
  fail 'RC=1 commit was allowed'
else
  grep -q 'panic-unwrap' "$work_dir/rc1.log" || fail 'RC=1 output missing violation detail'
  grep -q 'blocked commit (exit 1)' "$work_dir/rc1.log" || fail 'RC=1 output missing block notice'
fi
git -C "$repo_rc" reset -q

# 4. RC=4 -> commit blocked
scenario='rc4-blocks'
mock_rc4="$work_dir/mock-rc4"
make_mock "$mock_rc4" 4 '{"errorCode":"CHECK_CONFIG_INVALID"}' "$work_dir/rc4.marker"
if attempt_commit "$repo_rc" cfg.txt 'rc4 commit' "$work_dir/rc4.log" NN_CODE_BIN="$mock_rc4"; then
  fail 'RC=4 commit was allowed'
else
  grep -q 'CHECK_CONFIG_INVALID' "$work_dir/rc4.log" || fail 'RC=4 output missing error code'
  grep -q 'blocked commit (exit 4)' "$work_dir/rc4.log" || fail 'RC=4 output missing block notice'
fi
git -C "$repo_rc" reset -q

# 5. RC=2 -> warns and allows by default; blocks with NN_CODE_CHECK_STRICT_INCOMPLETE=1
scenario='rc2-warn-default-strict-blocks'
mock_rc2="$work_dir/mock-rc2"
make_mock "$mock_rc2" 2 '{"status":"incomplete","violationCount":0,"gaps":[{"code":"CHECK_AST_CANDIDATE_LIMIT"}]}' "$work_dir/rc2.marker"
if ! attempt_commit "$repo_rc" gap-ok.txt 'rc2 allow' "$work_dir/rc2-allow.log" NN_CODE_BIN="$mock_rc2"; then
  fail "RC=2 default commit was blocked: $(cat "$work_dir/rc2-allow.log")"
else
  grep -q 'nn-code check incomplete (gaps)' "$work_dir/rc2-allow.log" || fail 'RC=2 default missing warning'
fi
if attempt_commit "$repo_rc" gap-block.txt 'rc2 strict' "$work_dir/rc2-strict.log" NN_CODE_BIN="$mock_rc2" NN_CODE_CHECK_STRICT_INCOMPLETE=1; then
  fail 'RC=2 strict commit was allowed'
else
  grep -q 'CHECK_AST_CANDIDATE_LIMIT' "$work_dir/rc2-strict.log" || fail 'RC=2 strict missing gap detail'
fi
git -C "$repo_rc" reset -q

# 6. Missing binary -> warns and allows by default; blocks with NN_CODE_REQUIRED=1
scenario='missing-bin-warn-default-required-blocks'
if ! attempt_commit "$repo_rc" miss-ok.txt 'missing allow' "$work_dir/miss-allow.log" PATH=/usr/bin:/bin HOME=/nonexistent; then
  fail "missing nn-code default commit was blocked: $(cat "$work_dir/miss-allow.log")"
else
  grep -q '\[pre-commit\] nn-code not installed, skipping local AST/flow check' "$work_dir/miss-allow.log" || fail 'missing nn-code default missing exact warning line'
fi
if attempt_commit "$repo_rc" miss-req.txt 'missing req' "$work_dir/miss-req.log" PATH=/usr/bin:/bin HOME=/nonexistent NN_CODE_REQUIRED=1; then
  fail 'missing nn-code with NN_CODE_REQUIRED=1 was allowed'
else
  grep -q 'NN_CODE_REQUIRED=1' "$work_dir/miss-req.log" || fail 'missing nn-code required error missing hint'
fi
git -C "$repo_rc" reset -q

if (( failures > 0 )); then
  printf 'nn-code commit gate fixture: %d failure(s)\n' "$failures" >&2
  exit 1
fi
printf 'nn-code commit gate fixture: PASS\n'
