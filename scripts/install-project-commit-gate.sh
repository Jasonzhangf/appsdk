#!/usr/bin/env bash
#
# Explicit repository-local activation entry for the AppSDK commit gates
# (worktree-limit gate + optional nn-code adaptive AST/flow pre-commit gate).
#
# Installs a repository-local pre-commit hook plus executable sidecars into
# the target repository's common Git hooks directory. It never sets
# core.hooksPath, never writes global or template configuration, and never
# overwrites a hook, symlink, or sidecar it does not own.
#
# Usage: scripts/install-project-commit-gate.sh <target-repository>

set -euo pipefail

umask 077

script_path="${BASH_SOURCE[0]}"
script_dir="$(cd "$(dirname "$script_path")" && pwd -P)"
repo_root="$(cd "$script_dir/.." && pwd -P)"
wt_gate_source="$repo_root/scripts/check-worktree-limit.sh"
nn_gate_source="$repo_root/scripts/check-nn-code-gate.sh"

hook_name='pre-commit'
wt_sidecar_name='appsdk-worktree-limit-gate'
nn_sidecar_name='appsdk-nn-code-gate'

usage() {
  cat <<'USAGE'
Usage: scripts/install-project-commit-gate.sh <target-repository>

Installs the AppSDK commit gates (worktree-limit gate + nn-code check gate)
into <target-repository> as a repository-local pre-commit hook plus executable
sidecars. Refuses to run when core.hooksPath is configured, when the hooks
directory is a symlink, or when an existing pre-commit hook or sidecar is not
one this script already installed.
USAGE
}

die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

# Emit the managed pre-commit wrapper. It resolves both sidecars from this
# hook's own directory so the installed hook stays valid after the candidate
# worktree is removed.
render_hook() {
  cat <<'HOOK'
#!/usr/bin/env bash
# Managed by AppSDK scripts/install-project-commit-gate.sh.
# Runs the worktree-limit and nn-code gate sidecars from this hook's directory.
set -euo pipefail
hook_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
"$hook_dir/appsdk-worktree-limit-gate" "$@"
exec "$hook_dir/appsdk-nn-code-gate" "$@"
HOOK
}

if [[ $# -eq 1 && "${1:-}" == "--help" ]]; then
  usage
  exit 0
fi
if [[ $# -ne 1 ]]; then
  usage >&2
  exit 2
fi

target_arg="$1"
[[ -n "$target_arg" ]] || die 'the target repository path must not be empty.'
[[ -d "$target_arg" ]] || die "target is not a directory: $target_arg"
[[ -f "$wt_gate_source" ]] || die "gate source is missing: $wt_gate_source"
[[ -f "$nn_gate_source" ]] || die "gate source is missing: $nn_gate_source"

target="$(cd "$target_arg" && pwd -P)"

# Resolve the repository without changing it. A target must be a real working
# tree; a bare or non-Git directory is rejected.
is_work_tree="$(git -C "$target" rev-parse --is-inside-work-tree 2>/dev/null || true)"
[[ "$is_work_tree" == "true" ]] || die "target is not a Git working tree: $target"

# Detect a configured core.hooksPath by command exit status, not by value. Git
# treats an empty string as configured (it can suppress the repository-local
# hooks), so the installer must refuse whenever the key is set, including
# when it is empty. Propagate any unexpected query failure instead of treating
# it as "not configured".
if configured_hooks="$(git -C "$target" config --get core.hooksPath)"; then
  status=0
else
  status=$?
fi
if [[ "$status" -ne 0 && "$status" -ne 1 ]]; then
  die "failed to query core.hooksPath in $target; refusing to install."
fi
[[ "$status" -eq 1 ]] || die "core.hooksPath is configured ('$configured_hooks'); refusing to install because the effective hooks directory is not the repository-local default."

common_dir="$(git -C "$target" rev-parse --git-common-dir 2>/dev/null)" || die 'failed to resolve the Git common directory.'
case "$common_dir" in
  /*) ;;
  *) common_dir="$target/$common_dir" ;;
esac
common_dir="$(cd "$common_dir" && pwd -P)" || die "failed to resolve the Git common directory: $common_dir"

hooks_dir="$common_dir/hooks"
if [[ -L "$hooks_dir" ]]; then
  die "the hooks directory is a symlink ($hooks_dir); refusing to install into a shared or unexpected location."
fi
if [[ -e "$hooks_dir" ]]; then
  [[ -d "$hooks_dir" ]] || die "the hooks path exists but is not a directory: $hooks_dir"
else
  mkdir -p "$hooks_dir" || die "failed to create the hooks directory: $hooks_dir"
fi

hook_target="$hooks_dir/$hook_name"
wt_sidecar_target="$hooks_dir/$wt_sidecar_name"
nn_sidecar_target="$hooks_dir/$nn_sidecar_name"

check_sidecar() {
  local target_path="$1" source_path="$2" label="$3"
  if [[ -e "$target_path" || -L "$target_path" ]]; then
    [[ -f "$target_path" && ! -L "$target_path" ]] || die "an existing $label at $target_path is not a regular file; refusing to overwrite it."
    [[ -x "$target_path" ]] || die "an existing $label at $target_path is not executable; refusing to overwrite it."
    cmp -s "$source_path" "$target_path" || die "an existing $label at $target_path does not match the AppSDK gate; refusing to overwrite it."
    printf 'managed\n'
  else
    printf 'absent\n'
  fi
}

wt_state="$(check_sidecar "$wt_sidecar_target" "$wt_gate_source" 'sidecar')"
nn_state="$(check_sidecar "$nn_sidecar_target" "$nn_gate_source" 'sidecar')"

hook_exists=false
if [[ -e "$hook_target" || -L "$hook_target" ]]; then
  hook_exists=true
fi

hook_managed=false
if [[ "$hook_exists" == true ]]; then
  [[ -f "$hook_target" && ! -L "$hook_target" ]] || die "an existing pre-commit hook at $hook_target is not a regular file or is a symlink; refusing to replace it."
  [[ -x "$hook_target" ]] || die "an existing pre-commit hook at $hook_target is not executable; refusing to replace it."
  expected_hook="$(render_hook)"
  actual_hook="$(cat "$hook_target")"
  [[ "$actual_hook" == "$expected_hook" ]] || die "an existing pre-commit hook at $hook_target is not managed by AppSDK; refusing to replace it."
  hook_managed=true
fi

if [[ "$wt_state" == managed && "$nn_state" == managed && "$hook_managed" == true ]]; then
  printf 'AppSDK commit gate is already installed in %s\n' "$target"
  printf '  hook:    %s\n' "$hook_target"
  printf '  sidecar: %s\n' "$wt_sidecar_target"
  printf '  sidecar: %s\n' "$nn_sidecar_target"
  exit 0
fi
if [[ "$wt_state" != absent || "$nn_state" != absent || "$hook_exists" == true ]]; then
  die "the AppSDK commit gate is only partially installed in $target (hook present: $hook_exists, worktree sidecar: $wt_state, nn-code sidecar: $nn_state); refusing to change any files. Inspect the existing hook and sidecars and report this partial state to the hook owner; coordinate with the hook owner before retrying."
fi

# Stage all files in the hooks directory, then publish them atomically with
# non-clobbering hard links. If another writer appears between the checks and
# publication, the link fails and this run removes only what it created.
stage_dir="$(mktemp -d "$hooks_dir/.appsdk-commit-gate.XXXXXX")" || die "failed to create a staging directory under $hooks_dir"

created_wt=false
created_nn=false
created_hook=false
cleanup() {
  if [[ -n "${stage_dir:-}" && -d "$stage_dir" ]]; then
    rm -rf "$stage_dir"
  fi
  if [[ "$created_hook" != true ]]; then
    if [[ "$created_wt" == true ]]; then
      rm -f "$wt_sidecar_target"
    fi
    if [[ "$created_nn" == true ]]; then
      rm -f "$nn_sidecar_target"
    fi
  fi
}
trap cleanup EXIT

cp "$wt_gate_source" "$stage_dir/$wt_sidecar_name" || die 'failed to stage the worktree-limit gate sidecar.'
chmod 0755 "$stage_dir/$wt_sidecar_name" || die 'failed to make the staged worktree-limit sidecar executable.'
cp "$nn_gate_source" "$stage_dir/$nn_sidecar_name" || die 'failed to stage the nn-code gate sidecar.'
chmod 0755 "$stage_dir/$nn_sidecar_name" || die 'failed to make the staged nn-code sidecar executable.'
render_hook > "$stage_dir/$hook_name" || die 'failed to stage the pre-commit hook.'
chmod 0755 "$stage_dir/$hook_name" || die 'failed to make the staged hook executable.'

ln "$stage_dir/$wt_sidecar_name" "$wt_sidecar_target" || die "failed to publish the worktree-limit gate sidecar; an entry already exists at $wt_sidecar_target."
created_wt=true
ln "$stage_dir/$nn_sidecar_name" "$nn_sidecar_target" || die "failed to publish the nn-code gate sidecar; an entry already exists at $nn_sidecar_target."
created_nn=true
if ! ln "$stage_dir/$hook_name" "$hook_target"; then
  die "failed to publish the pre-commit hook; an entry already exists at $hook_target. Refusing to replace it."
fi
created_hook=true

trap - EXIT
rm -rf "$stage_dir"
printf 'Installed the AppSDK commit gate in %s\n' "$target"
printf '  hook:    %s\n' "$hook_target"
printf '  sidecar: %s\n' "$wt_sidecar_target"
printf '  sidecar: %s\n' "$nn_sidecar_target"
