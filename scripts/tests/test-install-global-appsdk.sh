#!/usr/bin/env bash

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
repo_root="$(cd "$script_dir/../.." && pwd -P)"
installer="$repo_root/scripts/install-global-appsdk.sh"
fixture="$repo_root/rust/target/release/appsdk"

for skill in appsdk-migration appsdk-empirical-verification appsdk-project-governance project-memory; do
  [[ ! -e "$repo_root/skills/$skill" ]] || {
    echo "project-local duplicate Skill remains discoverable: $skill" >&2
    exit 1
  }
  [[ -s "$repo_root/sdk-skill-sources/$skill/SKILL.md" ]] || {
    echo "AppSDK Skill source is missing: $skill" >&2
    exit 1
  }
done

if [[ ! -x "$fixture" ]]; then
  echo "build the release binary before running installer tests" >&2
  exit 1
fi
source_version="$(tr -d '\r\n' < "$repo_root/rust/release-version")"
expected_version="appsdk $source_version (rust)"
PYTHON="$(command -v "${PYTHON:-python3}")"
export PYTHON

assert_file_absent() {
  [[ ! -e "$1" && ! -L "$1" ]] || {
    echo "expected absent: $1" >&2
    exit 1
  }
}

assert_file_present() {
  [[ -e "$1" || -L "$1" ]] || {
    echo "expected present: $1" >&2
    exit 1
  }
}

run_install_test() {
  local test_root="$1"
  local fake_bin="$test_root/fake-cargo-bin"
  mkdir -p \
    "$fake_bin" \
    "$test_root/home/.local/bin" \
    "$test_root/home/.local/lib/appsdk/0.1.0007" \
    "$test_root/home/.local/share/appsdk/0.1.0007" \
    "$test_root/home/.local/share/appsdk/not-appsdk"
  cp "$fixture" "$test_root/fixture"
  printf '%s\n' 'keep this unrelated file' > "$test_root/home/.local/lib/appsdk/0.1.0007/keep.txt"
  printf '%s\n' '{"version":"0.1.0007"}' > \
    "$test_root/home/.local/share/appsdk/0.1.0007/sdk-bundle.manifest.json"
  printf '%s\n' 'keep this unrelated bundle file' \
    > "$test_root/home/.local/share/appsdk/not-appsdk/keep.txt"

  ln -s "$PYTHON" "$fake_bin/python3"
  "$fake_bin/python3" -c 'import tomllib'
  if PATH="$fake_bin:/usr/bin:/bin" command -v appsdk-table-engine; then
    echo 'installer test requires a PATH without appsdk-table-engine' >&2
    exit 1
  fi
  local APPSDK_TEST_MANIFEST="$repo_root/rust/Cargo.toml"
  export APPSDK_TEST_MANIFEST
  cat > "$fake_bin/cargo" <<'FAKE_CARGO'
#!/usr/bin/env bash
set -euo pipefail
if [[ "$1" == install ]]; then
  "$PYTHON" - "$@" <<'PY'
import os, sys, tomllib
with open(os.environ['APPSDK_TEST_MANIFEST'], 'rb') as manifest:
    dep = tomllib.load(manifest)['dependencies']['table_engine']
expected = ['install', '--locked', '--git', dep['git'], '--rev', dep['rev'], 'appsdk-table-engine']
if sys.argv[1:] != expected:
    sys.exit(f'expected cargo {expected}, got {sys.argv[1:]}')
PY
  if [[ ${APPSDK_TEST_FAIL_ENGINE:-0} == 1 ]]; then
    touch "$HOME/engine-install-failed"
    exit 24
  fi
  engine="${CARGO_INSTALL_ROOT:?}/bin/appsdk-table-engine"
  mkdir -p "$(dirname "$engine")"
  printf '%s\n' '#!/usr/bin/env bash' 'echo cargo-install-fixture' > "$engine"
  chmod 0755 "$engine"
  exit 0
fi
[[ "$1" == build ]]
manifest=''
while [[ $# -gt 0 ]]; do
  if [[ "$1" == "--manifest-path" ]]; then
    manifest="$2"
    shift 2
  else
    shift
  fi
done
root="$(cd "$(dirname "$manifest")" && pwd -P)"
mkdir -p "$root/target/release"
cp "${APPSDK_TEST_FIXTURE:?}" "$root/target/release/appsdk"
FAKE_CARGO
  chmod 0755 "$fake_bin/cargo"

  cp "$test_root/fixture" "$test_root/home/.local/bin/appsdk"
  cp "$repo_root/rust/target/release/project-memory" "$test_root/home/.local/bin/project-memory"
  cp "$test_root/fixture" "$test_root/home/.local/lib/appsdk/0.1.0007/appsdk"
  PATH="$fake_bin:/usr/bin:/bin" HOME="$test_root/home" APPSDK_TEST_FIXTURE="$test_root/fixture" \
    bash "$installer" >/dev/null

  local engine="$test_root/home/.local/bin/appsdk-table-engine"
  [[ -x "$engine" && "$("$engine")" == cargo-install-fixture ]] || {
    echo 'installer did not deliver cargo-installed appsdk-table-engine' >&2
    exit 1
  }
  [[ -x "$fake_bin/appsdk" ]] || { echo 'canonical install missing' >&2; exit 1; }
  [[ -x "$fake_bin/project-memory" ]] || { echo 'memory install missing' >&2; exit 1; }
  [[ "$(readlink "$test_root/home/.local/bin/project-memory")" == "$fake_bin/project-memory" ]] || exit 1
  for wt in wt-new wt-ship wt-clean; do
    local wt_bin="$test_root/home/.local/bin/$wt"
    [[ -x "$wt_bin" ]] || { echo "worktree utility install missing: $wt_bin" >&2; exit 1; }
    cmp -s "$repo_root/scripts/${wt}.sh" "$wt_bin" || {
      echo "installed worktree utility differs from source: $wt" >&2
      exit 1
    }
    "$wt_bin" --help >/dev/null || {
      echo "installed worktree utility --help failed: $wt" >&2
      exit 1
    }
  done
  for tool in chip-netlist chip-change-gate; do
    local tool_bin="$test_root/home/.local/bin/$tool"
    [[ -x "$tool_bin" ]] || { echo "chip utility install missing: $tool_bin" >&2; exit 1; }
    cmp -s "$repo_root/scripts/${tool}.py" "$tool_bin" || {
      echo "installed chip utility differs from source: $tool" >&2
      exit 1
    }
    "$tool_bin" --help >/dev/null || {
      echo "installed chip utility --help failed: $tool" >&2
      exit 1
    }
  done
  for skill in appsdk-project-governance appsdk-migration appsdk-empirical-verification project-memory; do
    diff -qr "$repo_root/sdk-skill-sources/$skill" "$test_root/home/.agents/skills/$skill"
  done
  for ref in \
    "$test_root/home/.agents/skills/appsdk-empirical-verification/SKILL.md" \
    "$test_root/home/.agents/skills/appsdk-empirical-verification/references/bootstrap-and-harness.md" \
    "$test_root/home/.agents/skills/appsdk-empirical-verification/references/feature-upgrade-and-audit.md" \
    "$test_root/home/.agents/skills/appsdk-empirical-verification/references/formal-verification.md" \
    "$test_root/home/.agents/skills/appsdk-empirical-verification/references/large-app-and-audit-trail.md" \
    "$test_root/home/.agents/skills/appsdk-empirical-verification/references/feature-map-example/README.md"
  do
    [[ -s "$ref" ]] || { echo "empirical verification Skill asset missing: $ref" >&2; exit 1; }
  done
  local log_helper="$test_root/home/.agents/skills/appsdk-empirical-verification/scripts/log-decision.sh"
  [[ -x "$log_helper" ]] || { echo "log-decision helper not executable: $log_helper" >&2; exit 1; }
  local tsv_path="$test_root/decisions.tsv"
  bash "$log_helper" "$tsv_path" "wave-1" "=SUM(A1)" "formula guard test" "commit abc" "pass"
  grep -q $'^ts\tphase\tdecision\twhy\tevidence\tresult$' "$tsv_path" || { echo "tsv header missing" >&2; exit 1; }
  grep -q $'\twave-1\t'"'"'=SUM(A1)'$'\tformula guard test\tcommit abc\tpass$' "$tsv_path" || {
    echo "log-decision formula escaping check failed" >&2
    cat "$tsv_path" >&2
    exit 1
  }
  local loader="$test_root/home/.agents/skills/appsdk-project-governance/scripts/chip.py"
  local step
  step="$("$PYTHON" -S "$loader" requirements.apply recheck_candidate)"
  [[ "$step" == *'## recheck_candidate'* && "$step" != *'## commit_change'* ]] || exit 1
  local op_loader="$test_root/home/.agents/skills/appsdk-project-governance/scripts/operator.py"
  local op_overview op_single
  op_overview="$("$PYTHON" -S "$op_loader")"
  [[ "$op_overview" == *'operators/lut.md'* ]] || exit 1
  op_single="$("$PYTHON" -S "$op_loader" lut source_fallback)"
  [[ "$op_single" == *'## source_fallback'* && "$op_single" != *'## pla_unique'* ]] || exit 1
  [[ -s "$test_root/home/.agents/skills/appsdk-migration/SKILL.md" ]] || {
    echo 'migration Skill dependency missing' >&2
    exit 1
  }
  [[ "$($fake_bin/appsdk version)" == "$expected_version" ]] || {
    echo 'canonical version mismatch' >&2
    exit 1
  }
  assert_file_absent "$test_root/home/.local/bin/appsdk"
  assert_file_absent "$test_root/home/.local/lib/appsdk/0.1.0007/appsdk"
  assert_file_present "$test_root/home/.local/share/appsdk/0.1.0007"
  [[ "$(<"$test_root/home/.local/share/appsdk/0.1.0007/sdk-bundle.manifest.json")" == '{"version":"0.1.0007"}' ]] || exit 1
  [[ "$(<"$test_root/home/.local/lib/appsdk/0.1.0007/keep.txt")" == 'keep this unrelated file' ]] || {
    echo 'unrelated file was changed' >&2
    exit 1
  }
  [[ "$(<"$test_root/home/.local/share/appsdk/not-appsdk/keep.txt")" == \
    'keep this unrelated bundle file' ]] || {
    echo 'unrelated bundle directory was changed' >&2
    exit 1
  }

  # A second run is a no-op replacement with the same result.
  PATH="$fake_bin:/usr/bin:/bin" HOME="$test_root/home" APPSDK_TEST_FIXTURE="$test_root/fixture" \
    bash "$installer" >/dev/null
  [[ "$(find "$fake_bin" -maxdepth 1 -name 'appsdk' -type f | wc -l | tr -d ' ')" == 1 ]] || {
    echo 'duplicate canonical entries found' >&2
    exit 1
  }
  [[ "$("$engine")" == cargo-install-fixture ]] || exit 1
  if PATH="$fake_bin:/usr/bin:/bin" HOME="$test_root/home" APPSDK_TEST_FIXTURE="$test_root/fixture" \
    APPSDK_TEST_FAIL_ENGINE=1 bash "$installer" >"$test_root/engine-failure.log" 2>&1; then
    echo 'failed engine installation unexpectedly succeeded' >&2
    exit 1
  fi
  assert_file_present "$test_root/home/engine-install-failed"
  [[ "$("$engine")" == cargo-install-fixture ]] || exit 1
}

run_failed_build_test() {
  local test_root="$1"
  local fake_bin="$test_root/fake-cargo-bin"
  mkdir -p "$fake_bin" "$test_root/home/.local/bin"
  mkdir -p "$test_root/home/.agents/skills/appsdk-project-governance"
  printf '%s\n' 'preserve existing governance skill' \
    > "$test_root/home/.agents/skills/appsdk-project-governance/SKILL.md"
  printf '%s\n' '#!/usr/bin/env bash' 'echo preserve-wt-ship' > "$test_root/home/.local/bin/wt-ship"
  chmod 0755 "$test_root/home/.local/bin/wt-ship"
  cp "$fixture" "$fake_bin/appsdk"
  local before
  before="$(shasum -a 256 "$fake_bin/appsdk")"

  ln -s "$PYTHON" "$fake_bin/python3"
  cat > "$fake_bin/cargo" <<'FAKE_CARGO'
#!/usr/bin/env bash
exit 23
FAKE_CARGO
  chmod 0755 "$fake_bin/cargo"

  if PATH="$fake_bin:/usr/bin:/bin" HOME="$test_root/home" bash "$installer" >/dev/null 2>&1; then
    echo 'failed build unexpectedly installed' >&2
    exit 1
  fi
  [[ "$(shasum -a 256 "$fake_bin/appsdk")" == "$before" ]] || {
    echo 'failed build replaced the canonical binary' >&2
    exit 1
  }
  [[ "$(<"$test_root/home/.agents/skills/appsdk-project-governance/SKILL.md")" == \
    'preserve existing governance skill' ]] || {
    echo 'failed build left the existing Skill absent' >&2
    exit 1
  }
  [[ -z "$(find "$test_root/home/.agents/skills" -maxdepth 1 \( -name '.appsdk-skills.stage.*' -o -name '.appsdk-skills.previous.*' \) -print -quit)" ]] || {
    echo 'failed build leaked staging state' >&2
    exit 1
  }
  grep -q 'preserve-wt-ship' "$test_root/home/.local/bin/wt-ship" || {
    echo 'failed build failed to restore previous wt-ship' >&2
    exit 1
  }
  [[ -z "$(find "$test_root/home/.local/bin" -maxdepth 1 -name '.appsdk-wt.*' -print -quit)" ]] || {
    echo 'failed build leaked wt staging state' >&2
    exit 1
  }
}

run_missing_skill_source_test() {
  local test_root="$1"
  local fake_bin="$test_root/fake-cargo-bin"
  local fake_repo="$test_root/repo"
  mkdir -p "$fake_bin" "$test_root/home" "$fake_repo"
  cp -R "$repo_root/scripts" "$fake_repo/scripts"
  cp -R "$repo_root/sdk-skill-sources" "$fake_repo/sdk-skill-sources"
  rm -f "$fake_repo/sdk-skill-sources/appsdk-migration/SKILL.md"
  mkdir -p "$fake_repo/rust/target/release"
  cp "$fixture" "$fake_repo/rust/target/release/appsdk"
  cp "$repo_root/rust/target/release/project-memory" "$fake_repo/rust/target/release/project-memory"
  cp "$fixture" "$fake_bin/appsdk"
  cp "$repo_root/rust/target/release/project-memory" "$fake_bin/project-memory"
  local before
  before="$(shasum -a 256 "$fake_bin/appsdk")"
  mkdir -p "$test_root/home/.agents/skills/appsdk-project-governance"
  printf '%s\n' 'preserve existing governance skill' \
    > "$test_root/home/.agents/skills/appsdk-project-governance/SKILL.md"

  if PATH="$fake_bin:/usr/bin:/bin" HOME="$test_root/home" \
    bash "$fake_repo/scripts/install-global-appsdk.sh" >/dev/null 2>&1; then
    echo 'missing skill source unexpectedly installed' >&2
    exit 1
  fi
  [[ "$(shasum -a 256 "$fake_bin/appsdk")" == "$before" ]] || {
    echo 'missing skill source replaced the canonical binary' >&2
    exit 1
  }
  [[ "$(<"$test_root/home/.agents/skills/appsdk-project-governance/SKILL.md")" == \
    'preserve existing governance skill' ]] || {
    echo 'missing skill source replaced an existing Skill' >&2
    exit 1
  }
  [[ -z "$(find "$test_root/home/.agents/skills" -maxdepth 1 -name '.appsdk-skills.*' -print -quit)" ]] || {
    echo 'missing skill source leaked staging state' >&2
    exit 1
  }
}

test_root="$(mktemp -d "${TMPDIR:-/tmp}/appsdk-install-test.XXXXXX")"
failed_test_root=''
missing_skill_test_root=''
cleanup() {
  rm -rf -- "$test_root"
  [[ -z "$failed_test_root" ]] || rm -rf -- "$failed_test_root"
  [[ -z "$missing_skill_test_root" ]] || rm -rf -- "$missing_skill_test_root"
}
trap cleanup EXIT
run_install_test "$test_root"
failed_test_root="$(mktemp -d "${TMPDIR:-/tmp}/appsdk-install-failure.XXXXXX")"
run_failed_build_test "$failed_test_root"
missing_skill_test_root="$(mktemp -d "${TMPDIR:-/tmp}/appsdk-install-missing-skill.XXXXXX")"
run_missing_skill_source_test "$missing_skill_test_root"
echo 'installer tests: PASS'
