#!/usr/bin/env bash
# Exercise the real installer's governance Skill copy with fixture executables
# that satisfy its version and help interface.
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
repo_root="$(cd "$script_dir/../.." && pwd -P)"
work_dir="$(mktemp -d "${TMPDIR:-/tmp}/governance-reference-distribution.XXXXXX")"
cleanup() {
  rm -r -- "$work_dir"
}
trap cleanup EXIT

fixture_repo="$work_dir/repo"
fixture_bin="$work_dir/bin"
fixture_home="$work_dir/home"
mkdir -p "$fixture_repo/scripts" "$fixture_repo/rust/target/release" \
  "$fixture_bin" "$fixture_home/.agents/skills/appsdk-project-governance" \
  "$work_dir/tmp"
cp "$repo_root/scripts/install-global-appsdk.sh" \
  "$repo_root/scripts/wt-new.sh" \
  "$repo_root/scripts/wt-ship.sh" \
  "$repo_root/scripts/wt-clean.sh" \
  "$repo_root/scripts/chip-netlist.py" \
  "$repo_root/scripts/chip-change-gate.py" \
  "$fixture_repo/scripts/"
cp -R "$repo_root/sdk-skill-sources" "$fixture_repo/"
mkdir -p "$fixture_repo/scripts/ci"
cp "$repo_root/scripts/ci/install-table-engine.py" "$fixture_repo/scripts/ci/"
cp "$repo_root/rust/release-version" "$repo_root/rust/Cargo.toml" \
  "$repo_root/rust/Cargo.lock" "$fixture_repo/rust/"
PYTHON="$(command -v "${PYTHON:-python3}")"
export PYTHON

cat > "$fixture_bin/cargo" <<'FIXTURE'
#!/usr/bin/env bash
set -euo pipefail
[[ "$1" == build ]] && exit 0
[[ "$1" == install && "${!#}" == appsdk-table-engine ]]
engine="${CARGO_INSTALL_ROOT:?}/bin/appsdk-table-engine"
mkdir -p "$(dirname "$engine")"
printf '%s\n' '#!/usr/bin/env bash' 'echo cargo-install-fixture' > "$engine"
chmod 0755 "$engine"
FIXTURE
cat > "$fixture_repo/rust/target/release/appsdk" <<'FIXTURE'
#!/usr/bin/env bash
set -euo pipefail
[[ "${1:-}" == version ]] || exit 2
printf 'appsdk %s (rust)\n' "${APPSDK_REFERENCE_TEST_VERSION:?}"
FIXTURE
cat > "$fixture_repo/rust/target/release/project-memory" <<'FIXTURE'
#!/usr/bin/env bash
[[ "${1:-}" == help ]] || exit 2
printf '{"commands":["help"]}\n'
FIXTURE
chmod 0755 "$fixture_bin/cargo" "$fixture_repo/rust/target/release/appsdk" \
  "$fixture_repo/rust/target/release/project-memory"

installed_skill="$fixture_home/.agents/skills/appsdk-project-governance"
source_skill="$fixture_repo/sdk-skill-sources/appsdk-project-governance/SKILL.md"
printf 'previous governance rules\n' > "$installed_skill/SKILL.md"

install_references() {
  PATH="$fixture_bin:/usr/bin:/bin" HOME="$fixture_home" TMPDIR="$work_dir/tmp" \
    APPSDK_REFERENCE_TEST_VERSION="$(tr -d '\r\n' < "$fixture_repo/rust/release-version")" \
    bash "$fixture_repo/scripts/install-global-appsdk.sh"
}

check_installed_skill() {
  [[ -s "$installed_skill/SKILL.md" ]] &&
    cmp -s "$source_skill" "$installed_skill/SKILL.md"
}

install_references > "$work_dir/install.log" 2>&1 || {
  cat "$work_dir/install.log" >&2
  exit 1
}
check_installed_skill || { echo 'installed governance Skill differs from its source' >&2; exit 1; }
echo 'PASS installation replaces the previous governance Skill'
cmp "$fixture_repo/sdk-skill-sources/appsdk-migration/SKILL.md" \
  "$fixture_home/.agents/skills/appsdk-migration/SKILL.md"
echo 'PASS installation includes the migration Skill'
cmp "$fixture_repo/sdk-skill-sources/appsdk-project-governance/references/table-spec.md" \
  "$fixture_home/.agents/skills/appsdk-project-governance/references/table-spec.md"
echo 'PASS installation includes the table taxonomy spec'
cmp "$fixture_repo/sdk-skill-sources/appsdk-project-governance/references/commit-gate.md" \
  "$fixture_home/.agents/skills/appsdk-project-governance/references/commit-gate.md"
echo 'PASS installation includes the commit gate reference'
cmp "$fixture_repo/sdk-skill-sources/appsdk-project-governance/references/anti-bloat.md" \
  "$fixture_home/.agents/skills/appsdk-project-governance/references/anti-bloat.md"
echo 'PASS installation includes the anti-bloat governance reference'
cmp "$fixture_repo/sdk-skill-sources/appsdk-empirical-verification/SKILL.md" \
  "$fixture_home/.agents/skills/appsdk-empirical-verification/SKILL.md"
cmp "$fixture_repo/sdk-skill-sources/appsdk-empirical-verification/references/bootstrap-and-harness.md" \
  "$fixture_home/.agents/skills/appsdk-empirical-verification/references/bootstrap-and-harness.md"
cmp "$fixture_repo/sdk-skill-sources/appsdk-empirical-verification/references/formal-verification.md" \
  "$fixture_home/.agents/skills/appsdk-empirical-verification/references/formal-verification.md"
cmp "$fixture_repo/sdk-skill-sources/appsdk-empirical-verification/references/large-app-and-audit-trail.md" \
  "$fixture_home/.agents/skills/appsdk-empirical-verification/references/large-app-and-audit-trail.md"
echo 'PASS installation includes the empirical verification Skill'

# The user's python3 can be older than the installer's Python 3.11+.
check_reference_queries() (
  cd "$work_dir"
  export HOME="$fixture_home"
  "$@" "$installed_skill/scripts/chip.py" requirements.apply > chip.out
  grep -q '^# requirements\.apply ' chip.out
  grep -q '^load_request → ' chip.out
  "$@" "$installed_skill/scripts/operator.py" > operator.out
  grep -q '^# AppSDK 基础算子手册' operator.out
  echo "PASS installed governance queries ($*)"
)
check_reference_queries python3
check_reference_queries python3 -S
check_reference_queries "$PYTHON"
check_reference_queries "$PYTHON" -S
check_reference_queries "$PYTHON" -P

unlink "$installed_skill/SKILL.md"
if check_installed_skill; then
  echo 'missing Skill was accepted' >&2
  exit 1
fi
echo 'PASS missing Skill is detected'

install_references > "$work_dir/reinstall.log" 2>&1 || {
  cat "$work_dir/reinstall.log" >&2
  exit 1
}
check_installed_skill || { echo 'reinstalled governance Skill differs from its source' >&2; exit 1; }
printf 'modified governance rules\n' > "$installed_skill/SKILL.md"
if check_installed_skill; then
  echo 'modified installed Skill was accepted' >&2
  exit 1
fi
echo 'PASS modified installed Skill is detected'
echo 'governance Skill distribution: PASS'
