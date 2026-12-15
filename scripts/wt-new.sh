#!/usr/bin/env bash
#
# AppSDK global standard worktree creator (`wt-new`).
# Creates an exclusive task worktree under <playground>/<project>/<slug>-<yyyymmdd>
# while enforcing slug naming, clean branch creation, and the 20-worktree limit.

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

slug=''
repo_arg='.'
project_arg=''
base_ref='origin/main'
branch_arg=''
branch_prefix='feat'
playground_arg="${APPSDK_PLAYGROUND_ROOT:-/Volumes/extension/playground}"
date_arg=''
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
    --playground)
      playground_arg="${2:-}"
      [[ -n "$playground_arg" ]] || die '--playground requires a value'
      shift 2
      ;;
    --date)
      date_arg="${2:-}"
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

if [[ "$WT_COUNT" -ge "$APPSDK_WORKTREE_MAX" ]]; then
  die "registered worktree count ($WT_COUNT) already reached limit ($APPSDK_WORKTREE_MAX); run wt-clean first"
fi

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
target_path="$project_dir/${slug}-${date_arg}"
if [[ -e "$target_path" || -L "$target_path" ]]; then
  die "target worktree path already exists: $target_path"
fi

if [[ -n "$branch_arg" ]]; then
  branch_name="$branch_arg"
else
  branch_name="${branch_prefix}/${slug}-${date_arg}"
fi

git check-ref-format "refs/heads/$branch_name" >/dev/null 2>&1 || die "invalid Git branch name: $branch_name"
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

collect_worktrees "$main_wt"
printf 'WT_NEW_OK\n'
printf 'repo=%s\n' "$main_wt"
printf 'project=%s\n' "$project_key"
printf 'branch=%s\n' "$branch_name"
printf 'base=%s\n' "$base_ref"
printf 'worktree=%s\n' "$target_canon"
printf 'worktree_count=%s\n' "$WT_COUNT"
