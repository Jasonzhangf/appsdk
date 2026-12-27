#!/usr/bin/env bash
#
# AppSDK global standard worktree creator (`wt-new`).
# Creates an exclusive task worktree under <playground>/<project>/<slug>-<yyyymmdd>
# while enforcing slug naming, clean branch creation, per-repo concurrency locking,
# wt-meta provenance recording, and the 20-worktree limit.

set -euo pipefail

APPSDK_WORKTREE_MAX=20

usage() {
  cat <<'USAGE'
Usage: wt-new <slug> [options]

Create an exclusive task Git worktree under <playground>/<project>/<slug>-<yyyymmdd>.

Options:
  --repo <dir>         Target Git repository or worktree (default: .)
  --project <key>      Project directory name under playground (default: lowercase main worktree basename)
  --base <ref>         Base Git ref to branch from (default: origin/main)
  --branch <name>      Explicit new branch name (default: <prefix>/<slug>-<yyyymmdd>)
  --prefix <prefix>    Branch prefix when --branch is omitted (default: feat)
  --owner <id>         Owner identity written to wt-meta (default: $WT_OWNER or host task/session env)
  --playground <root>  Playground root directory (default: $APPSDK_PLAYGROUND_ROOT or /Volumes/extension/playground)
  --date <yyyymmdd>    Override YYYYMMDD suffix (default: today)
  --no-fetch           Skip fetching origin/<branch> before creating worktree
  -h, --help           Show this help message
USAGE
}

die() {
  printf 'wt-new error: %s\n' "$*" >&2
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

WT_LOCK_DIR=''
WT_LOCK_HELD=false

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
  local cmd_name="${2:-wt-new}"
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
  release_repo_lock
}
trap cleanup EXIT

slug=''
repo_arg='.'
project_arg=''
base_ref='origin/main'
branch_arg=''
branch_prefix='feat'
owner_arg=''
playground_arg="${APPSDK_PLAYGROUND_ROOT:-/Volumes/extension/playground}"
date_arg=''
date_explicit=false
no_fetch=false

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
    --project)
      project_arg="${2:-}"
      [[ -n "$project_arg" ]] || die '--project requires a value'
      shift 2
      ;;
    --base)
      base_ref="${2:-}"
      [[ -n "$base_ref" ]] || die '--base requires a value'
      shift 2
      ;;
    --branch)
      branch_arg="${2:-}"
      [[ -n "$branch_arg" ]] || die '--branch requires a value'
      shift 2
      ;;
    --prefix)
      branch_prefix="${2:-}"
      [[ -n "$branch_prefix" ]] || die '--prefix requires a value'
      shift 2
      ;;
    --owner)
      owner_arg="${2-}"
      shift 2
      ;;
    --playground)
      playground_arg="${2:-}"
      [[ -n "$playground_arg" ]] || die '--playground requires a value'
      shift 2
      ;;
    --date)
      date_arg="${2:-}"
      date_explicit=true
      [[ -n "$date_arg" ]] || die '--date requires a value'
      shift 2
      ;;
    --no-fetch)
      no_fetch=true
      shift
      ;;
    -*)
      die "unknown option: $1"
      ;;
    *)
      if [[ -z "$slug" ]]; then
        slug="$1"
        shift
      else
        die "unexpected positional argument: $1"
      fi
      ;;
  esac
done

[[ -n "$slug" ]] || {
  usage >&2
  exit 2
}

if [[ ! "$slug" =~ ^[a-z0-9][a-z0-9_-]{1,63}$ ]]; then
  die "invalid slug '$slug': expected 2-64 chars of [a-z0-9_-] starting with [a-z0-9]"
fi
if [[ "$slug" =~ ^[0-9]+$ ]]; then
  die "invalid slug '$slug': bare numeric slugs are forbidden"
fi
if [[ "$slug" =~ ^[0-9a-f]{7,40}$ ]]; then
  die "invalid slug '$slug': bare hex hash slugs are forbidden"
fi

if [[ -z "$date_arg" ]]; then
  date_arg="$(date +%Y%m%d)"
fi
if [[ ! "$date_arg" =~ ^[0-9]{8}$ ]]; then
  die "invalid --date '$date_arg': expected YYYYMMDD"
fi

if [[ -z "$owner_arg" ]]; then
  owner_arg="$(default_owner_id)"
fi

[[ -d "$repo_arg" ]] || die "repo path is not a directory: $repo_arg"
is_work_tree="$(git -C "$repo_arg" rev-parse --is-inside-work-tree 2>/dev/null || true)"
[[ "$is_work_tree" == "true" ]] || die "not a Git working tree: $repo_arg"

collect_worktrees() {
  local target_repo="$1"
  local tmp_out record first_wt count
  tmp_out="$(mktemp "${TMPDIR:-/tmp}/wt-new-list.XXXXXX")"
  if ! git -C "$target_repo" worktree list --porcelain -z >"$tmp_out"; then
    rm -f -- "$tmp_out"
    die "failed to list worktrees for $target_repo"
  fi
  first_wt=''
  count=0
  while IFS= read -r -d '' record; do
    case "$record" in
      'worktree '*)
        count=$((count + 1))
        if [[ -z "$first_wt" ]]; then
          first_wt="${record#worktree }"
        fi
        ;;
    esac
  done <"$tmp_out"
  rm -f -- "$tmp_out"
  [[ -n "$first_wt" ]] || die "failed to resolve main worktree for $target_repo"
  WT_MAIN_RAW="$first_wt"
  WT_COUNT="$count"
}

collect_worktrees "$repo_arg"
[[ -d "$WT_MAIN_RAW" ]] || die "resolved main worktree does not exist: $WT_MAIN_RAW"
main_wt="$(cd "$WT_MAIN_RAW" && pwd -P)"

if [[ -n "$project_arg" ]]; then
  project_key="$(printf '%s' "$project_arg" | tr '[:upper:]' '[:lower:]')"
else
  project_key="$(basename "$main_wt" | tr '[:upper:]' '[:lower:]')"
fi
if [[ ! "$project_key" =~ ^[a-z0-9][a-z0-9._-]*$ ]]; then
  die "invalid project key '$project_key'"
fi

case "$playground_arg" in
  /Volumes/*)
    vol_name="${playground_arg#/Volumes/}"
    vol_name="${vol_name%%/*}"
    [[ -n "$vol_name" && -d "/Volumes/$vol_name" ]] || die "playground volume is not mounted: /Volumes/$vol_name"
    ;;
esac

if [[ ! -d "$playground_arg" ]]; then
  parent_pg="$(dirname "$playground_arg")"
  [[ -d "$parent_pg" && -w "$parent_pg" ]] || die "playground root parent is missing or not writable: $parent_pg"
fi

project_dir="$playground_arg/$project_key"
if [[ "$date_explicit" != true && "$slug" =~ -20[0-9]{6}$ ]]; then
  wt_leaf="$slug"
elif [[ "$slug" == *"-${date_arg}" ]]; then
  wt_leaf="$slug"
else
  wt_leaf="${slug}-${date_arg}"
fi
target_path="$project_dir/${wt_leaf}"

if [[ -n "$branch_arg" ]]; then
  branch_name="$branch_arg"
else
  branch_name="${branch_prefix}/${wt_leaf}"
fi

git check-ref-format "refs/heads/$branch_name" >/dev/null 2>&1 || die "invalid Git branch name: $branch_name"

acquire_repo_lock "$main_wt" "wt-new"

collect_worktrees "$main_wt"
if [[ "$WT_COUNT" -ge "$APPSDK_WORKTREE_MAX" ]]; then
  die "registered worktree count ($WT_COUNT) already reached limit ($APPSDK_WORKTREE_MAX); close finished own worktrees with wt-ship or inspect with wt-clean"
fi
if [[ "$WT_COUNT" -ge 15 ]]; then
  printf 'wt-new warning: registered worktree count (%s) approaching limit (%s); close finished own worktrees with wt-ship or inspect with wt-clean\n' "$WT_COUNT" "$APPSDK_WORKTREE_MAX" >&2
fi

if [[ -e "$target_path" || -L "$target_path" ]]; then
  die "target worktree path already exists: $target_path"
fi
if git -C "$main_wt" show-ref --verify --quiet "refs/heads/$branch_name"; then
  die "local branch already exists: $branch_name"
fi

if [[ "$no_fetch" != true && "$base_ref" == origin/* ]]; then
  remote_branch="${base_ref#origin/}"
  git -C "$main_wt" fetch origin "$remote_branch"
fi

git -C "$main_wt" rev-parse --verify --quiet "$base_ref^{commit}" >/dev/null || die "base ref not found: $base_ref"

mkdir -p "$project_dir"
git -C "$main_wt" worktree add -b "$branch_name" "$target_path" "$base_ref" >/dev/null
target_canon="$(cd "$target_path" && pwd -P)"

base_commit="$(git -C "$target_canon" rev-parse HEAD)"
raw_wt_git_dir="$(git -C "$target_canon" rev-parse --git-dir)"
wt_git_dir="$(resolve_abs_dir "$target_canon" "$raw_wt_git_dir")"
created_at="$(date +%s)"
meta_tmp="$wt_git_dir/wt-meta.tmp.$$"
{
  printf 'version=1\n'
  printf 'base_commit=%s\n' "$base_commit"
  printf 'base_ref=%s\n' "$base_ref"
  printf 'branch=%s\n' "$branch_name"
  printf 'created_at=%s\n' "$created_at"
  printf 'owner=%s\n' "$owner_arg"
} >"$meta_tmp"
mv -f -- "$meta_tmp" "$wt_git_dir/wt-meta"

collect_worktrees "$main_wt"
release_repo_lock

printf 'WT_NEW_OK\n'
printf 'repo=%s\n' "$main_wt"
printf 'project=%s\n' "$project_key"
printf 'branch=%s\n' "$branch_name"
printf 'base=%s\n' "$base_ref"
printf 'worktree=%s\n' "$target_canon"
printf 'owner=%s\n' "$owner_arg"
printf 'worktree_count=%s\n' "$WT_COUNT"
