#!/usr/bin/env bash

set -euo pipefail

umask 077

script_path="${BASH_SOURCE[0]}"
script_dir="$(cd "$(dirname "$script_path")" && pwd -P)"
repo_root="$(cd "$script_dir/.." && pwd -P)"
user_home="${HOME:?HOME is required to resolve the user-local install roots}"

if [[ $# -eq 1 && "${1:-}" == "--help" ]]; then
  cat <<'USAGE'
Usage: scripts/install-global-appsdk.sh

Builds the Rust release, atomically installs appsdk and project-memory beside
the active cargo executable, removes exact legacy user-local AppSDK copies,
and links the legacy Memory entry to its canonical executable. Installs the
AppSDK project-governance, migration, empirical-verification, and project-memory Skills, sealed WASM chips,
and global worktree utilities (wt-new, wt-ship, wt-clean) from the same release source.
Installs the pinned appsdk-table-engine beside chip-change-gate in ~/.local/bin.
Use PYTHON to select Python 3.11+ (default: python3).
USAGE
  exit 0
fi

if [[ $# -ne 0 ]]; then
  echo "error: no arguments are supported; run this script from any directory" >&2
  exit 2
fi

cargo_path="$(command -v cargo || true)"
if [[ -z "$cargo_path" || ! -x "$cargo_path" ]]; then
  echo "error: cargo is not available on PATH" >&2
  exit 1
fi

cargo_bin_dir="$(dirname "$cargo_path")"
canonical_bin="$cargo_bin_dir/appsdk"
release_bin="$repo_root/rust/target/release/appsdk"
memory_release="$repo_root/rust/target/release/project-memory"
memory_bin="$cargo_bin_dir/project-memory"

# The Skills are part of the same release surface. Validate and stage them
# before mutating any installed binary so a missing or invalid Skill cannot
# leave a partially upgraded environment.
skills=(appsdk-project-governance appsdk-migration appsdk-empirical-verification project-memory)
skills_root="$user_home/.agents/skills"
skills_stage=''
skills_previous=''
skill_install_committed=false
installed_skills=()
chips_root="$user_home/.local/share/appsdk/chips"
chips_stage=''
chips_previous=''
chips_install_committed=false
wt_scripts=(wt-new wt-ship wt-clean)
chip_tools=(chip-netlist chip-change-gate)
local_bin_root="$user_home/.local/bin"
wt_stage=''
wt_previous=''
wt_install_committed=false
installed_wt=()
stage_file=''

cleanup_skill_install() {
  if [[ -n "$skills_stage" && ( -e "$skills_stage" || -L "$skills_stage" ) ]]; then
    rm -rf -- "$skills_stage"
  fi
  if [[ "$skill_install_committed" != true && -n "$skills_previous" ]]; then
    for skill in "${skills[@]}"; do
      local previous="$skills_previous/$skill"
      local target="$skills_root/$skill"
      if [[ -e "$previous" || -L "$previous" ]]; then
        if [[ -e "$target" || -L "$target" ]]; then
          rm -rf -- "$target"
        fi
        mv -- "$previous" "$target"
      elif ((${#installed_skills[@]} > 0)); then
        for installed in "${installed_skills[@]}"; do
          if [[ "$installed" == "$skill" ]]; then
            if [[ -e "$target" || -L "$target" ]]; then
              rm -rf -- "$target"
            fi
            break
          fi
        done
      fi
    done
  fi
  if [[ -n "$skills_previous" && ( -e "$skills_previous" || -L "$skills_previous" ) ]]; then
    rm -rf -- "$skills_previous"
  fi
}

cleanup_chips_install() {
  if [[ -n "$chips_stage" && ( -e "$chips_stage" || -L "$chips_stage" ) ]]; then
    rm -rf -- "$chips_stage"
  fi
  if [[ "$chips_install_committed" != true && -n "$chips_previous" && ( -e "$chips_previous" || -L "$chips_previous" ) ]]; then
    if [[ -e "$chips_root/sealed" || -L "$chips_root/sealed" ]]; then
      rm -rf -- "$chips_root/sealed"
    fi
    mv -- "$chips_previous" "$chips_root/sealed"
  fi
  if [[ -n "$chips_previous" && ( -e "$chips_previous" || -L "$chips_previous" ) ]]; then
    rm -rf -- "$chips_previous"
  fi
}

cleanup_wt_install() {
  if [[ -n "$wt_stage" && ( -e "$wt_stage" || -L "$wt_stage" ) ]]; then
    rm -rf -- "$wt_stage"
  fi
  if [[ "$wt_install_committed" != true && -n "$wt_previous" ]]; then
    for wt in "${wt_scripts[@]}" "${chip_tools[@]}"; do
      local previous="$wt_previous/$wt"
      local target="$local_bin_root/$wt"
      if [[ -e "$previous" || -L "$previous" ]]; then
        if [[ -e "$target" || -L "$target" ]]; then
          rm -rf -- "$target"
        fi
        mv -- "$previous" "$target"
      elif ((${#installed_wt[@]} > 0)); then
        for installed in "${installed_wt[@]}"; do
          if [[ "$installed" == "$wt" ]]; then
            if [[ -e "$target" || -L "$target" ]]; then
              rm -rf -- "$target"
            fi
            break
          fi
        done
      fi
    done
  fi
  if [[ -n "$wt_previous" && ( -e "$wt_previous" || -L "$wt_previous" ) ]]; then
    rm -rf -- "$wt_previous"
  fi
}

cleanup_install() {
  if [[ -n "$stage_file" && ( -e "$stage_file" || -L "$stage_file" ) ]]; then
    rm -f -- "$stage_file"
  fi
  cleanup_skill_install
  cleanup_chips_install
  cleanup_wt_install
}
trap cleanup_install EXIT

for wt in "${wt_scripts[@]}"; do
  wt_source="$repo_root/scripts/${wt}.sh"
  if [[ ! -s "$wt_source" ]]; then
    echo "error: AppSDK worktree utility source is missing: $wt_source" >&2
    exit 1
  fi
done
for tool in "${chip_tools[@]}"; do
  tool_source="$repo_root/scripts/${tool}.py"
  if [[ ! -s "$tool_source" ]]; then
    echo "error: AppSDK chip utility source is missing: $tool_source" >&2
    exit 1
  fi
done

for skill in "${skills[@]}"; do
  source="$repo_root/sdk-skill-sources/$skill"
  if [[ ! -s "$source/SKILL.md" ]]; then
    echo "error: AppSDK Skill source is missing: $source/SKILL.md" >&2
    exit 1
  fi
done

mkdir -p "$skills_root"
skills_stage="$(mktemp -d "$skills_root/.appsdk-skills.stage.XXXXXX")"
for skill in "${skills[@]}"; do
  cp -R "$repo_root/sdk-skill-sources/$skill" "$skills_stage/$skill"
  if [[ ! -s "$skills_stage/$skill/SKILL.md" ]]; then
    echo "error: staged AppSDK Skill is invalid: $skills_stage/$skill" >&2
    exit 1
  fi
done

skills_previous="$(mktemp -d "$skills_root/.appsdk-skills.previous.XXXXXX")"
for skill in "${skills[@]}"; do
  target="$skills_root/$skill"
  if [[ -e "$target" || -L "$target" ]]; then
    mv -- "$target" "$skills_previous/$skill"
  fi
done

if [[ -d "$repo_root/chips/sealed" ]]; then
  if [[ ! -s "$repo_root/chips/sealed/index.json" ]]; then
    echo "error: sealed chips index is missing: $repo_root/chips/sealed/index.json" >&2
    exit 1
  fi
  mkdir -p "$chips_root"
  chips_stage="$(mktemp -d "$chips_root/.appsdk-chips.stage.XXXXXX")"
  cp -R "$repo_root/chips/sealed/." "$chips_stage/"
  if [[ ! -s "$chips_stage/index.json" ]]; then
    echo "error: staged sealed chips index is invalid" >&2
    exit 1
  fi
  if [[ -e "$chips_root/sealed" || -L "$chips_root/sealed" ]]; then
    chips_previous="$(mktemp -d "$chips_root/.appsdk-chips.previous.XXXXXX")"
    rm -rf -- "$chips_previous"
    mv -- "$chips_root/sealed" "$chips_previous"
  fi
fi

mkdir -p "$local_bin_root"
wt_stage="$(mktemp -d "$local_bin_root/.appsdk-wt.stage.XXXXXX")"
for wt in "${wt_scripts[@]}"; do
  cp "$repo_root/scripts/${wt}.sh" "$wt_stage/$wt"
  chmod 0755 "$wt_stage/$wt"
  "$wt_stage/$wt" --help >/dev/null || {
    echo "error: staged AppSDK worktree utility is invalid: $wt" >&2
    exit 1
  }
done
for tool in "${chip_tools[@]}"; do
  cp "$repo_root/scripts/${tool}.py" "$wt_stage/$tool"
  chmod 0755 "$wt_stage/$tool"
  "$wt_stage/$tool" --help >/dev/null || {
    echo "error: staged AppSDK chip utility is invalid: $tool" >&2
    exit 1
  }
done
wt_previous="$(mktemp -d "$local_bin_root/.appsdk-wt.previous.XXXXXX")"
for wt in "${wt_scripts[@]}" "${chip_tools[@]}"; do
  target="$local_bin_root/$wt"
  if [[ -e "$target" || -L "$target" ]]; then
    mv -- "$target" "$wt_previous/$wt"
  fi
done

echo "Building AppSDK release from $repo_root"
cargo build --release --manifest-path "$repo_root/rust/Cargo.toml"

if [[ ! -x "$memory_release" ]]; then
  echo 'error: project-memory release binary was not produced' >&2
  exit 1
fi
"$memory_release" help >/dev/null

if [[ ! -x "$release_bin" ]]; then
  echo "error: release binary was not produced: $release_bin" >&2
  exit 1
fi

release_version="$($release_bin version)"
if [[ ! "$release_version" =~ ^appsdk[[:space:]][0-9]+\.[0-9]+\.[0-9]+[[:space:]]\(rust\)$ ]]; then
  echo "error: release binary returned an invalid version: $release_version" >&2
  exit 1
fi
expected_release_version="appsdk $(tr -d '\r\n' < "$repo_root/rust/release-version") (rust)"
if [[ "$release_version" != "$expected_release_version" ]]; then
  echo "error: release binary version does not match rust/release-version: $release_version != $expected_release_version" >&2
  exit 1
fi

mkdir -p "$cargo_bin_dir"
stage_file="$(mktemp "$cargo_bin_dir/.appsdk-install.XXXXXX")"

cp "$release_bin" "$stage_file"
chmod 0755 "$stage_file"
staged_version="$($stage_file version)"
if [[ "$staged_version" != "$release_version" ]]; then
  echo "error: staged binary changed during install" >&2
  exit 1
fi

# Use CI's manifest/lock check and install beside the gate before publishing AppSDK.
CARGO_INSTALL_ROOT="$user_home/.local" "${PYTHON:-python3}" "$script_dir/ci/install-table-engine.py"
if [[ ! -x "$local_bin_root/appsdk-table-engine" ]]; then
  echo "error: missing installed Table Engine: $local_bin_root/appsdk-table-engine" >&2
  exit 1
fi

# mv within the cargo bin directory is the only replacement point. A failed
# build, copy, chmod, or version check leaves the previous canonical binary.
mv -f -- "$stage_file" "$canonical_bin"
stage_file="$(mktemp "$cargo_bin_dir/.project-memory-install.XXXXXX")"
cp "$memory_release" "$stage_file"
chmod 0755 "$stage_file"
"$stage_file" help >/dev/null
mv -f -- "$stage_file" "$memory_bin"
mkdir -p "$user_home/.local/bin"
if [[ "$user_home/.local/bin/project-memory" != "$memory_bin" ]]; then
  stage_file="$(mktemp "$user_home/.local/bin/.project-memory-link.XXXXXX")"
  rm -f -- "$stage_file"
  ln -s "$memory_bin" "$stage_file"
  mv -f -- "$stage_file" "$user_home/.local/bin/project-memory"
fi

remove_exact_copy() {
  local candidate="$1"
  if [[ "$candidate" == "$canonical_bin" ]]; then
    return 0
  fi
  if [[ -e "$candidate" || -L "$candidate" ]]; then
    echo "Removing legacy AppSDK copy: $candidate"
    rm -f -- "$candidate"
  fi
}

# These are AppSDK-managed user-local locations only. Do not scan or delete
# arbitrary files under the home directory.
remove_exact_copy "$user_home/.local/bin/appsdk"
remove_exact_copy "$user_home/.cargo/bin/appsdk"
for legacy_copy in "$user_home"/.local/lib/appsdk/*/appsdk; do
  [[ -e "$legacy_copy" || -L "$legacy_copy" ]] || continue
  remove_exact_copy "$legacy_copy"
done

if [[ ! -x "$canonical_bin" || "$($canonical_bin version)" != "$release_version" ]]; then
  echo "error: canonical install verification failed: $canonical_bin" >&2
  exit 1
fi

remaining=()
append_unique_remaining() {
  local candidate="$1"
  local existing
  if ((${#remaining[@]} > 0)); then
    for existing in "${remaining[@]}"; do
      [[ "$existing" == "$candidate" ]] && return 0
    done
  fi
  remaining+=("$candidate")
}

for managed_copy in "$canonical_bin" "$user_home/.local/bin/appsdk" "$user_home/.cargo/bin/appsdk"; do
  [[ "$managed_copy" == "$canonical_bin" ]] && {
    append_unique_remaining "$managed_copy"
    continue
  }
  [[ -e "$managed_copy" || -L "$managed_copy" ]] && append_unique_remaining "$managed_copy"
done
for legacy_copy in "$user_home"/.local/lib/appsdk/*/appsdk; do
  [[ -e "$legacy_copy" || -L "$legacy_copy" ]] || continue
  [[ "$legacy_copy" == "$canonical_bin" ]] || append_unique_remaining "$legacy_copy"
done

if [[ "${#remaining[@]}" -ne 1 || "${remaining[0]}" != "$canonical_bin" ]]; then
  printf '%s\n' "error: more than one managed AppSDK binary remains:" >&2
  printf '  %s\n' "${remaining[@]}" >&2
  exit 1
fi

printf 'Installed: %s\nVersion: %s\n' "$canonical_bin" "$release_version"
printf '%s\n' 'Refresh the current shell command cache with: rehash (zsh) or hash -r (bash)'

for skill in "${skills[@]}"; do
  mv -- "$skills_stage/$skill" "$skills_root/$skill"
  installed_skills+=("$skill")
done
rmdir -- "$skills_stage"
skills_stage=''
skill_install_committed=true
installed_skills=()
rm -rf -- "$skills_previous"
skills_previous=''
for skill in "${skills[@]}"; do
  printf 'Skill installed: %s\n' "$skills_root/$skill"
done
if [[ -n "$chips_stage" ]]; then
  mv -- "$chips_stage" "$chips_root/sealed"
  chips_stage=''
  chips_install_committed=true
  if [[ -n "$chips_previous" && ( -e "$chips_previous" || -L "$chips_previous" ) ]]; then
    rm -rf -- "$chips_previous"
  fi
  chips_previous=''
  printf 'Sealed chips installed: %s\n' "$chips_root/sealed"
fi
for wt in "${wt_scripts[@]}" "${chip_tools[@]}"; do
  mv -f -- "$wt_stage/$wt" "$local_bin_root/$wt"
  installed_wt+=("$wt")
done
rmdir -- "$wt_stage"
wt_stage=''
wt_install_committed=true
installed_wt=()
rm -rf -- "$wt_previous"
wt_previous=''
for wt in "${wt_scripts[@]}" "${chip_tools[@]}"; do
  printf 'Tool installed: %s\n' "$local_bin_root/$wt"
done
printf 'Memory installed: %s (legacy PATH entry links here)\n' "$memory_bin"
