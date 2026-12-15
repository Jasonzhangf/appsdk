#!/usr/bin/env bash
#
# AppSDK global safe worktree inventory and cleanup (`wt-clean`).
# Classifies linked worktrees into RECYCLABLE_CLEAN, MISSING_DIR, and PROTECTED_HOLD.
# Never removes dirty, unmerged, or process-held worktrees, and never passes --force.

set -euo pipefail

usage() {
  cat <<'USAGE'
Usage: wt-clean [options]

Classify linked Git worktrees and optionally clean safe RECYCLABLE_CLEAN / MISSING_DIR entries.

Options:
  --repo <dir>     Target Git repository or worktree (default: .)
  --base <branch>  Base branch name for merge ancestry checks (default: main)
  --apply          Remove RECYCLABLE_CLEAN worktrees and prune verified MISSING_DIR entries
  -h, --help       Show this help message
USAGE
}

die() {
  printf 'wt-clean error: %s\n' "$*" >&2
  exit 1
}

repo_arg='.'
base_branch='main'
apply_mode=false

while [[ $# -gt 0 ]]; do
  case "$1" in
    -h|--help)
      usage
      exit 0
      ;;
    --repo)
      repo_arg="${2:-}"
      [[ -n "$repo_arg" ]] || die '--repo requires a value'
      shift 2
      ;;
    --base)
      base_branch="${2:-}"
      [[ -n "$base_branch" ]] || die '--base requires a value'
      shift 2
      ;;
    --apply)
      apply_mode=true
      shift
      ;;
    *)
      die "unknown option: $1"
      ;;
  esac
done

[[ -d "$repo_arg" ]] || die "repo path is not a directory: $repo_arg"
is_work_tree="$(git -C "$repo_arg" rev-parse --is-inside-work-tree 2>/dev/null || true)"
[[ "$is_work_tree" == "true" ]] || die "not a Git working tree: $repo_arg"

parse_worktrees() {
  local target_repo="$1"
  local tmp_out field wt_path='' wt_branch='' is_prunable=false first_wt='' count=0
  WT_ROWS_FILE="$(mktemp "${TMPDIR:-/tmp}/wt-clean-rows.XXXXXX")"
  tmp_out="$(mktemp "${TMPDIR:-/tmp}/wt-clean-list.XXXXXX")"
  if ! git -C "$target_repo" worktree list --porcelain -z >"$tmp_out"; then
    rm -f -- "$tmp_out" "$WT_ROWS_FILE"
    die "failed to list worktrees for $target_repo"
  fi
  flush_row() {
    if [[ -n "$wt_path" ]]; then
      count=$((count + 1))
      if [[ -z "$first_wt" ]]; then
        first_wt="$wt_path"
      fi
      printf '%s\t%s\t%s\n' "$wt_path" "$wt_branch" "$is_prunable" >>"$WT_ROWS_FILE"
    fi
    wt_path=''
    wt_branch=''
    is_prunable=false
  }
  while IFS= read -r -d '' field; do
    if [[ -z "$field" ]]; then
      flush_row
      continue
    fi
    case "$field" in
      'worktree '*) wt_path="${field#worktree }" ;;
      'branch refs/heads/'*) wt_branch="${field#branch refs/heads/}" ;;
      'branch '*) wt_branch="${field#branch }" ;;
      'prunable'*) is_prunable=true ;;
    esac
  done <"$tmp_out"
  flush_row
  rm -f -- "$tmp_out"
  [[ -n "$first_wt" ]] || {
    rm -f -- "$WT_ROWS_FILE"
    die "failed to resolve main worktree for $target_repo"
  }
  WT_MAIN_RAW="$first_wt"
  WT_TOTAL_COUNT="$count"
}

WT_ROWS_FILE=''
cleanup() {
  if [[ -n "${WT_ROWS_FILE:-}" && -f "$WT_ROWS_FILE" ]]; then
    rm -f -- "$WT_ROWS_FILE"
  fi
}
trap cleanup EXIT

parse_worktrees "$repo_arg"
[[ -d "$WT_MAIN_RAW" ]] || die "main worktree missing: $WT_MAIN_RAW"
main_wt="$(cd "$WT_MAIN_RAW" && pwd -P)"
before_count="$WT_TOTAL_COUNT"

compare_ref=''
if git -C "$main_wt" rev-parse --verify --quiet "origin/$base_branch^{commit}" >/dev/null; then
  compare_ref="origin/$base_branch"
elif git -C "$main_wt" rev-parse --verify --quiet "$base_branch^{commit}" >/dev/null; then
  compare_ref="$base_branch"
else
  die "neither origin/$base_branch nor $base_branch resolves in $main_wt"
fi

pwd_canon="$(pwd -P)"
active_cwds=''
if command -v lsof >/dev/null 2>&1; then
  active_cwds="$(lsof -d cwd -Fn 2>/dev/null | sed -n 's/^n//p' || true)"
fi

path_has_active_cwd() {
  local target="$1"
  local line
  [[ "$pwd_canon" == "$target" || "$pwd_canon" == "$target/"* ]] && return 0
  if [[ -n "$active_cwds" ]]; then
    while IFS= read -r line; do
      [[ -z "$line" ]] && continue
      if [[ "$line" == "$target" || "$line" == "$target/"* ]]; then
        return 0
      fi
    done <<<"$active_cwds"
  fi
  return 1
}

parent_mount_accessible() {
  local p="$1"
  case "$p" in
    /Volumes/*)
      local vol="${p#/Volumes/}"
      vol="${vol%%/*}"
      [[ -n "$vol" && -d "/Volumes/$vol" ]]
      ;;
    *)
      local dir
      dir="$(dirname "$p")"
      [[ -d "$dir" ]]
      ;;
  esac
}

removed_count=0
pruned_missing=0
missing_count=0
all_missing_accessible=true
held_notes=()
recyclable_paths=()
recyclable_branches=()

row_idx=0
while IFS=$'\t' read -r wt_path wt_branch _is_prunable; do
  [[ -n "$wt_path" ]] || continue
  if [[ "$row_idx" -eq 0 ]]; then
    row_idx=$((row_idx + 1))
    continue
  fi
  row_idx=$((row_idx + 1))
  if [[ ! -d "$wt_path" ]]; then
    missing_count=$((missing_count + 1))
    if parent_mount_accessible "$wt_path"; then
      printf 'MISSING_DIR\t%s\tmount_accessible\n' "$wt_path"
    else
      all_missing_accessible=false
      printf 'PROTECTED_HOLD\t%s\tparent_mount_unaccessible\n' "$wt_path"
      held_notes+=("$wt_path (parent_mount_unaccessible)")
    fi
    continue
  fi

  wt_canon="$(cd "$wt_path" && pwd -P)"
  if [[ "$wt_canon" == "$main_wt" ]]; then
    continue
  fi
  reasons=()
  if path_has_active_cwd "$wt_canon"; then
    reasons+=("active_cwd_or_process")
  fi
  if [[ -n "$(git -C "$wt_canon" status --porcelain)" ]]; then
    reasons+=("dirty_worktree")
  fi
  if ! git -C "$wt_canon" merge-base --is-ancestor HEAD "$compare_ref" 2>/dev/null; then
    reasons+=("unmerged_into_${compare_ref}")
  fi

  if ((${#reasons[@]} > 0)); then
    joined=''
    for r in "${reasons[@]}"; do
      if [[ -z "$joined" ]]; then
        joined="$r"
      else
        joined="$joined,$r"
      fi
    done
    printf 'PROTECTED_HOLD\t%s\t%s\n' "$wt_canon" "$joined"
    held_notes+=("$wt_canon ($joined)")
  else
    printf 'RECYCLABLE_CLEAN\t%s\tmerged_into_%s\n' "$wt_canon" "$compare_ref"
    recyclable_paths+=("$wt_canon")
    recyclable_branches+=("$wt_branch")
  fi
done <"$WT_ROWS_FILE"

if [[ "$apply_mode" == true ]]; then
  if ((${#recyclable_paths[@]} > 0)); then
    idx=0
    while [[ "$idx" -lt "${#recyclable_paths[@]}" ]]; do
      r_path="${recyclable_paths[$idx]}"
      r_branch="${recyclable_branches[$idx]}"
      git -C "$main_wt" worktree remove "$r_path"
      if [[ -n "$r_branch" && "$r_branch" != "$base_branch" ]]; then
        git -C "$main_wt" branch -d "$r_branch" >/dev/null 2>&1 || true
      fi
      removed_count=$((removed_count + 1))
      idx=$((idx + 1))
    done
  fi
  if [[ "$missing_count" -gt 0 && "$all_missing_accessible" == true ]]; then
    git -C "$main_wt" worktree prune
    pruned_missing="$missing_count"
  fi
fi

rm -f -- "$WT_ROWS_FILE"
WT_ROWS_FILE=''
parse_worktrees "$main_wt"
remaining_count="$WT_TOTAL_COUNT"

if [[ "$apply_mode" == true ]]; then
  printf 'WT_CLEAN_OK\n'
else
  printf 'WT_CLEAN_DRY_RUN\n'
fi
printf 'repo=%s\n' "$main_wt"
printf 'compare_ref=%s\n' "$compare_ref"
printf 'before_count=%s\n' "$before_count"
printf 'removed_count=%s\n' "$removed_count"
printf 'pruned_missing=%s\n' "$pruned_missing"
printf 'remaining_count=%s\n' "$remaining_count"
if ((${#held_notes[@]} > 0)); then
  for note in "${held_notes[@]}"; do
    printf 'held=%s\n' "$note"
  done
fi
