#!/usr/bin/env bash
#
# AppSDK global safe worktree inventory and cleanup (`wt-clean`).
# Classifies linked worktrees into RECYCLABLE_CLEAN, MISSING_DIR, and PROTECTED_HOLD.
# Enforces per-repo concurrency locking, zero-commit protection, owner isolation,
# idle grace window, targeted --path cleanup, and anti-TOCTOU re-checks before removal.
# Never removes dirty, unmerged, active, in-progress, or fresh zero-commit worktrees
# (unless --allow-fresh is explicitly supplied), and never passes --force.

set -euo pipefail

usage() {
  cat <<'USAGE'
Usage: wt-clean [options]

Classify linked Git worktrees and optionally clean safe RECYCLABLE_CLEAN / MISSING_DIR entries.

Options:
  --repo <dir>     Target Git repository or worktree (default: .)
  --base <branch>  Base branch name for merge ancestry checks (default: main)
  --path <dir>     Restrict classification and cleanup to specified worktree path(s) (repeatable)
  --owner <id>     Caller owner identity for ownership protection (default: $WT_OWNER or host task/session env)
  --all-owners     Allow global cleanup of merged worktrees owned by a different owner
  --min-age <secs> Minimum idle age in seconds before global recycling (default: $WT_CLEAN_GRACE_SECS or 300;
                   defaults to 0 when --path explicitly targets a worktree unless --min-age is passed)
  --allow-fresh    Allow recycling a clean zero-commit worktree (HEAD == base_commit)
  --apply          Remove RECYCLABLE_CLEAN worktrees and prune verified MISSING_DIR entries
  --no-fetch       Skip fetching origin/<base> before classifying merge ancestry
  -h, --help       Show this help message
USAGE
}

die() {
  printf 'wt-clean error: %s\n' "$*" >&2
  exit 1
}

default_owner_id() {
  if [[ -n "${WT_OWNER:-}" ]]; then
    printf '%s' "$WT_OWNER"
  elif [[ -n "${HA_TASK_ID:-}" ]]; then
    printf '%s' "$HA_TASK_ID"
  elif [[ -n "${HUMANAGENT_TASK_ID:-}" ]]; then
    printf '%s' "$HUMANAGENT_TASK_ID"
  elif [[ -n "${CODEX_THREAD_ID:-}" ]]; then
    printf '%s' "$CODEX_THREAD_ID"
  elif [[ -n "${CLAUDE_SESSION_ID:-}" ]]; then
    printf '%s' "$CLAUDE_SESSION_ID"
  else
    printf ''
  fi
}

file_mtime() {
  local p="$1"
  local m=''
  m="$(stat -f %m "$p" 2>/dev/null || true)"
  if [[ ! "$m" =~ ^[0-9]+$ ]]; then
    m="$(stat -c %Y "$p" 2>/dev/null || true)"
  fi
  if [[ "$m" =~ ^[0-9]+$ ]]; then
    printf '%s' "$m"
  else
    printf '0'
  fi
}

resolve_abs_dir() {
  local base="$1"
  local raw="$2"
  if [[ "$raw" == /* ]]; then
    (cd "$raw" && pwd -P)
  else
    (cd "$base/$raw" && pwd -P)
  fi
}

canon_target_path() {
  local p="$1"
  if [[ -d "$p" ]]; then
    (cd "$p" && pwd -P)
  else
    local parent base
    parent="$(dirname "$p")"
    base="$(basename "$p")"
    if [[ -d "$parent" ]]; then
      printf '%s/%s' "$(cd "$parent" && pwd -P)" "$base"
    else
      printf '%s' "$p"
    fi
  fi
}

WT_LOCK_DIR=''
WT_LOCK_HELD=false
WT_ROWS_FILE=''

release_repo_lock() {
  if [[ "$WT_LOCK_HELD" == true && -n "$WT_LOCK_DIR" ]]; then
    rm -f -- "$WT_LOCK_DIR/owner.tmp.$$" "$WT_LOCK_DIR/owner" 2>/dev/null || true
    rmdir -- "$WT_LOCK_DIR" 2>/dev/null || rm -rf -- "$WT_LOCK_DIR" 2>/dev/null || true
  fi
  WT_LOCK_HELD=false
  WT_LOCK_DIR=''
}

acquire_repo_lock() {
  local repo_dir="$1"
  local cmd_name="${2:-wt-clean}"
  local raw_common common_dir lock_dir timeout_secs start_ts now_ts lock_age owner_pid owner_tmp
  raw_common="$(git -C "$repo_dir" rev-parse --git-common-dir)"
  common_dir="$(resolve_abs_dir "$repo_dir" "$raw_common")"
  lock_dir="$common_dir/wt-lifecycle.lock.d"
  timeout_secs="${WT_LOCK_TIMEOUT_SECS:-30}"
  if [[ ! "$timeout_secs" =~ ^[0-9]+$ || "$timeout_secs" -lt 1 ]]; then
    timeout_secs=30
  fi
  start_ts="$(date +%s)"
  while true; do
    if mkdir "$lock_dir" 2>/dev/null; then
      WT_LOCK_DIR="$lock_dir"
      WT_LOCK_HELD=true
      owner_tmp="$lock_dir/owner.tmp.$$"
      {
        printf 'pid=%s\n' "$$"
        printf 'cmd=%s\n' "$cmd_name"
        printf 'started_at=%s\n' "$(date +%s)"
      } >"$owner_tmp"
      mv -f -- "$owner_tmp" "$lock_dir/owner"
      return 0
    fi
    now_ts="$(date +%s)"
    owner_pid=''
    if [[ -d "$lock_dir" ]]; then
      lock_age=$((now_ts - $(file_mtime "$lock_dir")))
      if [[ -f "$lock_dir/owner" ]]; then
        owner_pid="$(sed -n 's/^pid=//p' "$lock_dir/owner" 2>/dev/null | head -n 1 || true)"
        if [[ "$owner_pid" =~ ^[0-9]+$ ]] && ! kill -0 "$owner_pid" 2>/dev/null && [[ "$lock_age" -ge 2 ]]; then
          rm -rf -- "$lock_dir" 2>/dev/null || true
          continue
        fi
      elif [[ "$lock_age" -ge 5 ]]; then
        rm -rf -- "$lock_dir" 2>/dev/null || true
        continue
      fi
    fi
    if (( now_ts - start_ts >= timeout_secs )); then
      die "timed out after ${timeout_secs}s waiting for repo lock ${lock_dir} (owner_pid=${owner_pid:-unknown})"
    fi
    sleep 0.1
  done
}

cleanup() {
  if [[ -n "${WT_ROWS_FILE:-}" && -f "$WT_ROWS_FILE" ]]; then
    rm -f -- "$WT_ROWS_FILE"
  fi
  release_repo_lock
}
trap cleanup EXIT

repo_arg='.'
base_branch='main'
apply_mode=false
no_fetch=false
all_owners=false
allow_fresh=false
owner_arg=''
min_age_arg=''
min_age_explicit=false
target_paths=()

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
    --path)
      path_val="${2:-}"
      [[ -n "$path_val" ]] || die '--path requires a value'
      target_paths+=("$(canon_target_path "$path_val")")
      shift 2
      ;;
    --owner)
      owner_arg="${2-}"
      shift 2
      ;;
    --all-owners)
      all_owners=true
      shift
      ;;
    --min-age)
      min_age_arg="${2:-}"
      [[ "$min_age_arg" =~ ^[0-9]+$ ]] || die "--min-age requires a non-negative integer: $min_age_arg"
      min_age_explicit=true
      shift 2
      ;;
    --allow-fresh)
      allow_fresh=true
      shift
      ;;
    --apply)
      apply_mode=true
      shift
      ;;
    --no-fetch)
      no_fetch=true
      shift
      ;;
    *)
      die "unknown option: $1"
      ;;
  esac
done

targeted_mode=false
if ((${#target_paths[@]} > 0)); then
  targeted_mode=true
fi

if [[ -z "$owner_arg" ]]; then
  owner_arg="$(default_owner_id)"
fi

if [[ "$min_age_explicit" == true ]]; then
  effective_min_age="$min_age_arg"
elif [[ "$targeted_mode" == true ]]; then
  effective_min_age=0
else
  effective_min_age="${WT_CLEAN_GRACE_SECS:-300}"
  if [[ ! "$effective_min_age" =~ ^[0-9]+$ ]]; then
    effective_min_age=300
  fi
fi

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
    WT_ROWS_FILE=''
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
    WT_ROWS_FILE=''
    die "failed to resolve main worktree for $target_repo"
  }
  WT_MAIN_RAW="$first_wt"
  WT_TOTAL_COUNT="$count"
}

is_targeted_path() {
  local candidate_canon="$1"
  local candidate_raw="$2"
  local tp
  if [[ "$targeted_mode" != true ]]; then
    return 0
  fi
  for tp in "${target_paths[@]}"; do
    if [[ "$candidate_canon" == "$tp" || "$candidate_raw" == "$tp" ]]; then
      return 0
    fi
  done
  return 1
}

read_wt_meta() {
  local meta_file="$1"
  WT_META_PRESENT=false
  WT_META_BASE_COMMIT=''
  WT_META_CREATED_AT=''
  WT_META_OWNER=''
  [[ -f "$meta_file" ]] || return 0
  WT_META_PRESENT=true
  local k v
  while IFS='=' read -r k v || [[ -n "${k:-}" ]]; do
    v="${v%$'\r'}"
    case "$k" in
      base_commit) WT_META_BASE_COMMIT="$v" ;;
      created_at) WT_META_CREATED_AT="$v" ;;
      owner) WT_META_OWNER="$v" ;;
    esac
  done <"$meta_file"
}

is_legacy_zero_commit() {
  local head_log="$1"
  local wt_head="$2"
  [[ -f "$head_log" && -s "$head_log" ]] || return 1
  local line_count=0
  local _old new_sha _rest
  while IFS=' ' read -r _old new_sha _rest || [[ -n "${_old:-}" ]]; do
    [[ -z "${_old:-}" && -z "${new_sha:-}" ]] && continue
    line_count=$((line_count + 1))
    if [[ "$new_sha" != "$wt_head" ]]; then
      return 1
    fi
  done <"$head_log"
  [[ "$line_count" -ge 1 ]]
}

git_op_in_progress() {
  local gd="$1"
  [[ -e "$gd/index.lock" ]] && return 0
  [[ -e "$gd/MERGE_HEAD" ]] && return 0
  [[ -e "$gd/REBASE_HEAD" ]] && return 0
  [[ -e "$gd/CHERRY_PICK_HEAD" ]] && return 0
  [[ -e "$gd/rebase-merge" ]] && return 0
  [[ -e "$gd/rebase-apply" ]] && return 0
  return 1
}

latest_worktree_activity_ts() {
  local gd="$1"
  local meta_created="$2"
  local max_ts=0
  local cand
  if [[ "$meta_created" =~ ^[0-9]+$ && "$meta_created" -gt "$max_ts" ]]; then
    max_ts="$meta_created"
  fi
  for p in "$gd/HEAD" "$gd/index" "$gd/logs/HEAD" "$gd/wt-meta"; do
    if [[ -e "$p" ]]; then
      cand="$(file_mtime "$p")"
      if [[ "$cand" =~ ^[0-9]+$ && "$cand" -gt "$max_ts" ]]; then
        max_ts="$cand"
      fi
    fi
  done
  printf '%s' "$max_ts"
}

parse_worktrees "$repo_arg"
[[ -d "$WT_MAIN_RAW" ]] || die "main worktree missing: $WT_MAIN_RAW"
main_wt="$(cd "$WT_MAIN_RAW" && pwd -P)"
rm -f -- "$WT_ROWS_FILE"
WT_ROWS_FILE=''

if [[ "$apply_mode" == true ]]; then
  acquire_repo_lock "$main_wt" "wt-clean"
fi

if [[ "$no_fetch" != true ]]; then
  git -C "$main_wt" fetch origin "$base_branch" >/dev/null 2>&1 || true
fi

parse_worktrees "$main_wt"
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
refresh_active_cwds() {
  active_cwds=''
  if command -v lsof >/dev/null 2>&1; then
    active_cwds="$(lsof -d cwd -Fn 2>/dev/null | sed -n 's/^n//p' || true)"
  fi
}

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

active_cwds=''
refresh_active_cwds
now_ts="$(date +%s)"

removed_count=0
pruned_missing=0
missing_count=0
total_repo_missing_count=0
skipped_race_count=0
all_missing_accessible=true
held_notes=()
recyclable_paths=()
recyclable_branches=()
recyclable_git_dirs=()

row_idx=0
while IFS=$'\t' read -r wt_path wt_branch _is_prunable; do
  [[ -n "$wt_path" ]] || continue
  if [[ "$row_idx" -eq 0 ]]; then
    row_idx=$((row_idx + 1))
    continue
  fi
  row_idx=$((row_idx + 1))

  if [[ ! -d "$wt_path" ]]; then
    total_repo_missing_count=$((total_repo_missing_count + 1))
    wt_missing_canon="$(canon_target_path "$wt_path")"
    if ! is_targeted_path "$wt_missing_canon" "$wt_path"; then
      continue
    fi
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
  if ! is_targeted_path "$wt_canon" "$wt_path"; then
    continue
  fi

  raw_wt_git_dir="$(git -C "$wt_canon" rev-parse --git-dir)"
  wt_git_dir="$(resolve_abs_dir "$wt_canon" "$raw_wt_git_dir")"
  read_wt_meta "$wt_git_dir/wt-meta"
  wt_head="$(git -C "$wt_canon" rev-parse HEAD 2>/dev/null || true)"

  reasons=()
  if path_has_active_cwd "$wt_canon"; then
    reasons+=("active_cwd_or_process")
  fi
  if git_op_in_progress "$wt_git_dir"; then
    reasons+=("git_operation_in_progress")
  fi
  if [[ -n "$(git -C "$wt_canon" status --porcelain)" ]]; then
    reasons+=("dirty_worktree")
  fi
  if ! git -C "$wt_canon" merge-base --is-ancestor HEAD "$compare_ref" 2>/dev/null; then
    reasons+=("unmerged_into_${compare_ref}")
  fi
  if [[ "$allow_fresh" != true ]]; then
    if [[ "$WT_META_PRESENT" == true && -n "$WT_META_BASE_COMMIT" ]]; then
      if [[ -n "$wt_head" && "$wt_head" == "$WT_META_BASE_COMMIT" ]]; then
        reasons+=("fresh_zero_commit_worktree")
      fi
    elif [[ -n "$wt_head" ]] && is_legacy_zero_commit "$wt_git_dir/logs/HEAD" "$wt_head"; then
      reasons+=("fresh_zero_commit_worktree")
    fi
  fi
  if [[ "$targeted_mode" != true && "$all_owners" != true && -n "$WT_META_OWNER" && "$WT_META_OWNER" != "$owner_arg" ]]; then
    reasons+=("owned_by_${WT_META_OWNER}")
  fi
  if [[ "$effective_min_age" -gt 0 ]]; then
    last_ts="$(latest_worktree_activity_ts "$wt_git_dir" "$WT_META_CREATED_AT")"
    if [[ "$last_ts" -gt 0 ]]; then
      idle_age=$((now_ts - last_ts))
      if [[ "$idle_age" -lt "$effective_min_age" ]]; then
        reasons+=("recent_activity_within_${effective_min_age}s")
      fi
    fi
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
    recyclable_git_dirs+=("$wt_git_dir")
  fi
done <"$WT_ROWS_FILE"

if [[ "$apply_mode" == true ]]; then
  if ((${#recyclable_paths[@]} > 0)); then
    idx=0
    while [[ "$idx" -lt "${#recyclable_paths[@]}" ]]; do
      r_path="${recyclable_paths[$idx]}"
      r_branch="${recyclable_branches[$idx]}"
      r_git_dir="${recyclable_git_dirs[$idx]}"
      idx=$((idx + 1))

      if [[ ! -d "$r_path" ]]; then
        printf 'SKIPPED_RACE\t%s\tpath_disappeared\n' "$r_path"
        skipped_race_count=$((skipped_race_count + 1))
        continue
      fi

      refresh_active_cwds
      race_reason=''
      if path_has_active_cwd "$r_path"; then
        race_reason='active_cwd_or_process'
      elif git_op_in_progress "$r_git_dir"; then
        race_reason='git_operation_in_progress'
      elif [[ -n "$(git -C "$r_path" status --porcelain)" ]]; then
        race_reason='dirty_worktree'
      fi
      if [[ -n "$race_reason" ]]; then
        printf 'SKIPPED_RACE\t%s\t%s\n' "$r_path" "$race_reason"
        skipped_race_count=$((skipped_race_count + 1))
        continue
      fi

      git -C "$main_wt" worktree remove "$r_path"
      if [[ -n "$r_branch" && "$r_branch" != "$base_branch" ]]; then
        if ! git -C "$main_wt" branch -d "$r_branch" >/dev/null 2>&1; then
          if git -C "$main_wt" merge-base --is-ancestor "$r_branch" "$compare_ref" >/dev/null 2>&1; then
            git -C "$main_wt" branch -D "$r_branch" >/dev/null 2>&1 || true
          fi
        fi
      fi
      removed_count=$((removed_count + 1))
    done
  fi
  if [[ "$missing_count" -gt 0 && "$all_missing_accessible" == true ]]; then
    if [[ "$targeted_mode" != true || "$missing_count" -eq "$total_repo_missing_count" ]]; then
      git -C "$main_wt" worktree prune
      pruned_missing="$missing_count"
    else
      printf 'SKIPPED_PRUNE_UNRELATED_MISSING\tcount=%s\ttotal_missing=%s\n' "$missing_count" "$total_repo_missing_count"
    fi
  fi
fi

rm -f -- "$WT_ROWS_FILE"
WT_ROWS_FILE=''
parse_worktrees "$main_wt"
remaining_count="$WT_TOTAL_COUNT"
rm -f -- "$WT_ROWS_FILE"
WT_ROWS_FILE=''

release_repo_lock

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
printf 'skipped_race=%s\n' "$skipped_race_count"
printf 'remaining_count=%s\n' "$remaining_count"
if ((${#held_notes[@]} > 0)); then
  for note in "${held_notes[@]}"; do
    printf 'held=%s\n' "$note"
  done
fi

# Read-only non-git clutter scan under <playground>/<project-key>/ (never auto-deleted).
if [[ "$targeted_mode" != true ]]; then
  playground_root="${APPSDK_PLAYGROUND_ROOT:-/Volumes/extension/playground}"
  project_key="$(basename "$main_wt" | tr '[:upper:]' '[:lower:]')"
  project_pg_dir="$playground_root/$project_key"
  non_git_count=0
  if [[ -d "$project_pg_dir" ]]; then
    for entry in "$project_pg_dir"/*; do
      [[ -d "$entry" ]] || continue
      if [[ ! -e "$entry/.git" ]]; then
        printf 'NON_GIT_DIR\t%s\tmove_to_tmp_or_clean\n' "$entry"
        non_git_count=$((non_git_count + 1))
      fi
    done
  fi
  printf 'non_git_dirs=%s\n' "$non_git_count"
fi
