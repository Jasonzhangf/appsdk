#!/usr/bin/env bash
#
# AppSDK global standard worktree ship & cleanup entry (`wt-ship`).
# Ships the current linked worktree branch via PR (push -> create -> merge -> delete remote branch ->
# ff-pull main -> safe remove worktree & branch) or direct ff-merge into main, reusing repo hooks once,
# and guarding local git mutations with the shared per-repo concurrency lock.

set -euo pipefail

usage() {
  cat <<'USAGE'
Usage: wt-ship [options]

Ship a clean, committed linked task worktree to main and safely remove the temporary worktree.

Options:
  --mode <pr|ff>               Delivery mode (default: pr)
  --merge-method <m|s|r>       PR merge method: merge | squash | rebase (default: merge)
  --admin                      Pass --admin to gh pr merge (pr mode only)
  --base <branch>              Target base branch name (default: main)
  --title <text>               Override PR title (default: HEAD commit subject)
  --body <text>                Override PR body (default: HEAD commit body or commit list)
  --body-file <path>           Read PR body from file
  --keep-worktree              Keep linked worktree and local branch after shipping
  --no-pull-main               Skip git pull --ff-only on main worktree in pr mode
  --dry-run                    Validate preconditions and print planned steps without mutating
  -h, --help                   Show this help message
USAGE
}

die() {
  printf 'wt-ship error: %s\n' "$*" >&2
  exit 1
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
  local cmd_name="${2:-wt-ship}"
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

mode='pr'
merge_method='merge'
use_admin=false
base_branch='main'
title_override=''
body_override=''
body_override_set=false
body_file=''
keep_worktree=false
no_pull_main=false
dry_run=false

while [[ $# -gt 0 ]]; do
  case "$1" in
    -h|--help)
      usage
      exit 0
      ;;
    --mode)
      mode="${2:-}"
      shift 2
      ;;
    --merge-method)
      merge_method="${2:-}"
      shift 2
      ;;
    --admin)
      use_admin=true
      shift
      ;;
    --base)
      base_branch="${2:-}"
      [[ -n "$base_branch" ]] || die '--base requires a value'
      shift 2
      ;;
    --title)
      title_override="${2:-}"
      [[ -n "$title_override" ]] || die '--title requires a value'
      shift 2
      ;;
    --body)
      body_override="${2-}"
      body_override_set=true
      shift 2
      ;;
    --body-file)
      body_file="${2:-}"
      [[ -f "$body_file" ]] || die "--body-file not found: $body_file"
      shift 2
      ;;
    --keep-worktree)
      keep_worktree=true
      shift
      ;;
    --no-pull-main)
      no_pull_main=true
      shift
      ;;
    --dry-run)
      dry_run=true
      shift
      ;;
    *)
      die "unknown argument: $1"
      ;;
  esac
done

case "$mode" in
  pr|ff) ;;
  *) die "invalid --mode '$mode' (expected pr or ff)" ;;
esac

case "$merge_method" in
  merge|squash|rebase) ;;
  *) die "invalid --merge-method '$merge_method' (expected merge, squash, or rebase)" ;;
esac

if [[ "$body_override_set" == true && -n "$body_file" ]]; then
  die '--body and --body-file cannot be used together'
fi

is_work_tree="$(git rev-parse --is-inside-work-tree 2>/dev/null || true)"
[[ "$is_work_tree" == "true" ]] || die 'must run inside a Git working tree'

wt_top_raw="$(git rev-parse --show-toplevel)"
wt_root="$(cd "$wt_top_raw" && pwd -P)"

resolve_worktrees() {
  local tmp_out record first_wt count
  tmp_out="$(mktemp "${TMPDIR:-/tmp}/wt-ship-list.XXXXXX")"
  if ! git worktree list --porcelain -z >"$tmp_out"; then
    rm -f -- "$tmp_out"
    die 'failed to list registered worktrees'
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
  [[ -n "$first_wt" ]] || die 'failed to resolve main worktree'
  MAIN_WT_RAW="$first_wt"
  WT_COUNT="$count"
}

resolve_worktrees
[[ -d "$MAIN_WT_RAW" ]] || die "main worktree directory missing: $MAIN_WT_RAW"
main_wt="$(cd "$MAIN_WT_RAW" && pwd -P)"

if [[ "$wt_root" == "$main_wt" ]]; then
  die "refusing to run wt-ship from main worktree ($main_wt); run from a linked task worktree"
fi

branch="$(git -C "$wt_root" symbolic-ref --quiet --short HEAD || true)"
[[ -n "$branch" ]] || die 'detached HEAD is not supported; checkout a task branch'
if [[ "$branch" == "$base_branch" ]]; then
  die "task branch cannot be the base branch '$base_branch'"
fi

dirty="$(git -C "$wt_root" status --porcelain)"
[[ -z "$dirty" ]] || die "worktree has uncommitted changes; commit or clean before wt-ship"

if [[ "$mode" == "ff" || "$dry_run" != true ]]; then
  acquire_repo_lock "$main_wt" "wt-ship"
  git -C "$main_wt" fetch origin "$base_branch"
  release_repo_lock
else
  if ! git -C "$wt_root" rev-parse --verify --quiet "origin/$base_branch^{commit}" >/dev/null; then
    acquire_repo_lock "$main_wt" "wt-ship"
    git -C "$main_wt" fetch origin "$base_branch"
    release_repo_lock
  fi
fi

git -C "$wt_root" rev-parse --verify --quiet "origin/$base_branch^{commit}" >/dev/null || \
  die "base ref origin/$base_branch does not exist"

ahead_count="$(git -C "$wt_root" rev-list --count "origin/$base_branch..HEAD")"
[[ "$ahead_count" -gt 0 ]] || die "branch '$branch' has 0 commits ahead of origin/$base_branch"

pr_url='none'
merge_commit=''
main_pull='skipped'
removed_worktree='kept'
deleted_branch='kept'

if [[ "$mode" == "pr" ]]; then
  command -v gh >/dev/null 2>&1 || die 'gh CLI is required for --mode pr'
  command -v python3 >/dev/null 2>&1 || die 'python3 is required to parse gh JSON receipts'

  if [[ -n "$title_override" ]]; then
    pr_title="$title_override"
  else
    pr_title="$(git -C "$wt_root" log -1 --format=%s HEAD)"
  fi
  [[ -n "$pr_title" ]] || die 'PR title is empty'

  if [[ -n "$body_file" ]]; then
    pr_body="$(cat "$body_file")"
  elif [[ "$body_override_set" == true ]]; then
    pr_body="$body_override"
  else
    pr_body="$(git -C "$wt_root" log -1 --format=%b HEAD)"
    trimmed_body="$(printf '%s' "$pr_body" | tr -d '[:space:]')"
    if [[ -z "$trimmed_body" ]]; then
      pr_body="$(git -C "$wt_root" log --reverse --format='- %s' "origin/$base_branch..HEAD")"
    fi
  fi

  if [[ "$dry_run" == true ]]; then
    printf 'WT_SHIP_DRY_RUN\n'
    printf 'mode=pr\n'
    printf 'branch=%s\n' "$branch"
    printf 'base=%s\n' "$base_branch"
    printf 'merge_method=%s\n' "$merge_method"
    printf 'title=%s\n' "$pr_title"
    printf 'plan=push_once -> pr_create_or_reuse -> gh_pr_merge_no_delete_branch -> remote_delete -> ff_pull_main -> remove_worktree\n'
    exit 0
  fi

  git -C "$wt_root" push -u origin "$branch"

  open_pr_json="$(
    cd "$wt_root" && \
    gh pr list --head "$branch" --base "$base_branch" --state open --json number,url
  )"
  pr_info="$(
    python3 -c '
import json, sys
rows = json.loads(sys.argv[1] or "[]")
if rows:
    print(rows[0]["number"])
    print(rows[0]["url"])
' "$open_pr_json"
  )"

  if [[ -n "$pr_info" ]]; then
    pr_num="$(printf '%s\n' "$pr_info" | sed -n '1p')"
    pr_url="$(printf '%s\n' "$pr_info" | sed -n '2p')"
  else
    created_output="$(
      cd "$wt_root" && \
      gh pr create --base "$base_branch" --head "$branch" --title "$pr_title" --body "$pr_body"
    )"
    open_after_json="$(
      cd "$wt_root" && \
      gh pr list --head "$branch" --base "$base_branch" --state open --json number,url
    )"
    pr_info="$(
      python3 -c '
import json, sys
rows = json.loads(sys.argv[1] or "[]")
if rows:
    print(rows[0]["number"])
    print(rows[0]["url"])
' "$open_after_json"
    )"
    if [[ -n "$pr_info" ]]; then
      pr_num="$(printf '%s\n' "$pr_info" | sed -n '1p')"
      pr_url="$(printf '%s\n' "$pr_info" | sed -n '2p')"
    else
      pr_num="$(printf '%s\n' "$created_output" | tail -n 1)"
      pr_url="$pr_num"
    fi
  fi
  [[ -n "$pr_num" ]] || die 'failed to resolve PR number after gh pr create'

  merge_args=("$pr_num" "--$merge_method")
  if [[ "$use_admin" == true ]]; then
    merge_args+=("--admin")
  fi
  (cd "$wt_root" && gh pr merge "${merge_args[@]}")

  receipt_json="$(
    cd "$wt_root" && \
    gh pr view "$pr_num" --json state,mergedAt,mergeCommit,url
  )"
  parsed_receipt="$(
    python3 -c '
import json, sys
data = json.loads(sys.argv[1])
state = data.get("state") or ""
commit = (data.get("mergeCommit") or {}).get("oid") or ""
url = data.get("url") or ""
if state != "MERGED" or not commit:
    sys.stderr.write(f"unexpected PR merge receipt: {json.dumps(data)}\n")
    sys.exit(1)
print(commit)
print(url)
' "$receipt_json"
  )" || die 'PR merge verification failed'
  merge_commit="$(printf '%s\n' "$parsed_receipt" | sed -n '1p')"
  pr_url="$(printf '%s\n' "$parsed_receipt" | sed -n '2p')"

  remote_head="$(git -C "$main_wt" ls-remote --heads origin "$branch")"
  if [[ -n "$remote_head" ]]; then
    git -C "$main_wt" push origin --delete "$branch"
  fi

  acquire_repo_lock "$main_wt" "wt-ship"

  # Refresh origin/<base> so remote ancestry checks work even when local main is dirty/diverged.
  git -C "$main_wt" fetch origin "$base_branch" >/dev/null 2>&1 || true

  if [[ "$no_pull_main" == true ]]; then
    main_pull='disabled'
  else
    main_branch="$(git -C "$main_wt" symbolic-ref --quiet --short HEAD || true)"
    main_dirty="$(git -C "$main_wt" status --porcelain)"
    if [[ "$main_branch" == "$base_branch" && -z "$main_dirty" ]]; then
      git -C "$main_wt" pull --ff-only origin "$base_branch"
      main_pull='ff_updated'
    else
      main_pull='skipped_dirty_or_other_branch'
    fi
  fi
  main_head="$(git -C "$main_wt" rev-parse HEAD)"
else
  if ! git -C "$wt_root" merge-base --is-ancestor "origin/$base_branch" HEAD; then
    die "branch '$branch' is not fast-forwardable from origin/$base_branch; rebase onto origin/$base_branch first"
  fi
  main_branch="$(git -C "$main_wt" symbolic-ref --quiet --short HEAD || true)"
  [[ "$main_branch" == "$base_branch" ]] || die "main worktree must be on '$base_branch' for --mode ff (found '$main_branch')"
  main_dirty="$(git -C "$main_wt" status --porcelain)"
  [[ -z "$main_dirty" ]] || die "main worktree ($main_wt) has uncommitted changes; refusing ff merge"

  if [[ "$dry_run" == true ]]; then
    printf 'WT_SHIP_DRY_RUN\n'
    printf 'mode=ff\n'
    printf 'branch=%s\n' "$branch"
    printf 'base=%s\n' "$base_branch"
    printf 'plan=main_ff_merge -> main_push_once -> remove_worktree\n'
    exit 0
  fi

  acquire_repo_lock "$main_wt" "wt-ship"

  git -C "$main_wt" merge --ff-only "$branch"
  git -C "$main_wt" push origin "$base_branch"
  main_head="$(git -C "$main_wt" rev-parse HEAD)"
  origin_head="$(git -C "$main_wt" rev-parse "origin/$base_branch")"
  [[ "$main_head" == "$origin_head" ]] || die "remote verification mismatch: main ($main_head) != origin/$base_branch ($origin_head)"
  merge_commit="$main_head"
  main_pull='ff_pushed'
fi

if [[ "$keep_worktree" != true ]]; then
  dirty_after="$(git -C "$wt_root" status --porcelain)"
  [[ -z "$dirty_after" ]] || die "worktree became dirty during ship; keeping $wt_root"
  cd "$main_wt"
  git -C "$main_wt" worktree remove "$wt_root"
  [[ ! -e "$wt_root" ]] || die "worktree path still exists after remove: $wt_root"
  removed_worktree="$wt_root"

  if git -C "$main_wt" branch -d "$branch" >/dev/null 2>&1; then
    deleted_branch="$branch"
  elif git -C "$main_wt" merge-base --is-ancestor "$branch" "origin/$base_branch" >/dev/null 2>&1; then
    git -C "$main_wt" branch -D "$branch" >/dev/null
    deleted_branch="$branch"
  elif [[ -n "$merge_commit" ]] && git -C "$main_wt" merge-base --is-ancestor "$merge_commit" "origin/$base_branch" >/dev/null 2>&1; then
    git -C "$main_wt" branch -D "$branch" >/dev/null
    deleted_branch="$branch"
  else
    die "refusing force delete for local branch '$branch'; merge verification on 'origin/$base_branch' not satisfied"
  fi
fi

resolve_worktrees
release_repo_lock

printf 'WT_SHIP_OK\n'
printf 'mode=%s\n' "$mode"
printf 'pr_url=%s\n' "$pr_url"
printf 'merge_commit=%s\n' "$merge_commit"
printf 'main_head=%s\n' "$main_head"
printf 'main_pull=%s\n' "$main_pull"
printf 'removed_worktree=%s\n' "$removed_worktree"
printf 'deleted_branch=%s\n' "$deleted_branch"
printf 'remaining_worktrees=%s\n' "$WT_COUNT"
