#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
repo_root="$(cd "$script_dir/../.." && pwd -P)"
wt_new="$repo_root/scripts/wt-new.sh"
wt_ship="$repo_root/scripts/wt-ship.sh"
wt_clean="$repo_root/scripts/wt-clean.sh"

for bin in "$wt_new" "$wt_ship" "$wt_clean"; do
  [[ -x "$bin" ]] || { echo "missing executable script: $bin" >&2; exit 1; }
  "$bin" --help >/dev/null
done

root="$(mktemp -d "${TMPDIR:-/tmp}/appsdk-wt-test.XXXXXX")"
cleanup() {
  rm -rf -- "$root"
}
trap cleanup EXIT

setup_repo_fixture() {
  local name="$1"
  local allow_main_push="${2:-false}"
  local base="$root/$name"
  local origin_dir="$base/origin.git"
  local main_dir="$base/demo-app"
  local pg_dir="$base/playground"
  local fake_bin="$base/fake-bin"
  local state_dir="$base/state"

  mkdir -p "$base" "$pg_dir" "$fake_bin" "$state_dir"
  git init --bare --initial-branch=main "$origin_dir" >/dev/null
  git clone "$origin_dir" "$main_dir" >/dev/null 2>&1
  git -C "$main_dir" checkout -B main >/dev/null 2>&1
  git -C "$main_dir" config user.name "Test User"
  git -C "$main_dir" config user.email "test@example.com"

  mkdir -p "$main_dir/.githooks"
  printf 'initial\n' > "$main_dir/README.md"
  cat > "$main_dir/.githooks/pre-push" <<'HOOK'
#!/usr/bin/env bash
set -euo pipefail
count_file="${WT_TEST_PREPUSH_COUNT:?}"
fail_flag="${WT_TEST_PREPUSH_FAIL:-}"
allow_main="${WT_TEST_ALLOW_MAIN_PUSH:-false}"

has_non_delete=false
while read -r local_ref local_sha remote_ref _remote_sha; do
  [[ -n "${local_ref:-}" ]] || continue
  if [[ "$remote_ref" == "refs/heads/main" && "$allow_main" != "true" ]]; then
    echo "blocked direct push to main" >&2
    exit 1
  fi
  if [[ "$local_sha" != "0000000000000000000000000000000000000000" ]]; then
    has_non_delete=true
  fi
done

if [[ "$has_non_delete" == "true" ]]; then
  if [[ -n "$fail_flag" && -e "$fail_flag" ]]; then
    echo "simulated pre-push CI gate failure" >&2
    exit 42
  fi
  prev=0
  if [[ -f "$count_file" ]]; then
    prev="$(cat "$count_file")"
  fi
  printf '%s\n' "$((prev + 1))" > "$count_file"
fi
HOOK
  chmod 0755 "$main_dir/.githooks/pre-push"
  git -C "$main_dir" config core.hooksPath .githooks
  git -C "$main_dir" add README.md .githooks/pre-push
  git -C "$main_dir" commit -m "chore: init fixture" >/dev/null
  WT_TEST_PREPUSH_COUNT="$state_dir/init-push-count" WT_TEST_ALLOW_MAIN_PUSH=true \
    git -C "$main_dir" push -u origin main >/dev/null 2>&1

  cat > "$fake_bin/gh" <<'FAKE_GH'
#!/usr/bin/env python3
import json
import os
import subprocess
import sys

state_dir = os.environ["WT_TEST_GH_STATE"]
prs_file = os.path.join(state_dir, "prs.json")
origin_dir = os.environ["WT_TEST_ORIGIN"]

def load_prs():
    if os.path.exists(prs_file):
        with open(prs_file, "r", encoding="utf-8") as f:
            return json.load(f)
    return []

def save_prs(prs):
    with open(prs_file, "w", encoding="utf-8") as f:
        json.dump(prs, f, indent=2)

args = sys.argv[1:]
if len(args) < 2 or args[0] != "pr":
    sys.stderr.write(f"unsupported fake gh command: {args}\n")
    sys.exit(2)

sub = args[1]
rest = args[2:]

if sub == "list":
    head = None
    base = None
    state = "open"
    i = 0
    while i < len(rest):
        if rest[i] == "--head":
            head = rest[i + 1]; i += 2
        elif rest[i] == "--base":
            base = rest[i + 1]; i += 2
        elif rest[i] == "--state":
            state = rest[i + 1]; i += 2
        elif rest[i] == "--json":
            i += 2
        else:
            i += 1
    prs = [
        {"number": p["number"], "url": p["url"]}
        for p in load_prs()
        if (head is None or p["head"] == head)
        and (base is None or p["base"] == base)
        and p["state"].lower() == state.lower()
    ]
    print(json.dumps(prs))
elif sub == "create":
    base = head = title = body = ""
    i = 0
    while i < len(rest):
        if rest[i] == "--base":
            base = rest[i + 1]; i += 2
        elif rest[i] == "--head":
            head = rest[i + 1]; i += 2
        elif rest[i] == "--title":
            title = rest[i + 1]; i += 2
        elif rest[i] == "--body":
            body = rest[i + 1]; i += 2
        else:
            i += 1
    prs = load_prs()
    num = len(prs) + 1
    pr = {
        "number": num,
        "url": f"https://github.com/example/demo/pull/{num}",
        "base": base,
        "head": head,
        "title": title,
        "body": body,
        "state": "OPEN",
        "mergedAt": None,
        "mergeCommit": None,
    }
    prs.append(pr)
    save_prs(prs)
    print(pr["url"])
elif sub == "merge":
    if "--delete-branch" in rest:
        sys.stderr.write("forbidden --delete-branch flag passed to gh pr merge\n")
        sys.exit(99)
    target = rest[0]
    method = "merge"
    if "--squash" in rest:
        method = "squash"
    elif "--rebase" in rest:
        method = "rebase"
    prs = load_prs()
    pr = next((p for p in prs if str(p["number"]) == str(target) or p["url"] == target), None)
    if not pr:
        sys.stderr.write(f"PR not found: {target}\n")
        sys.exit(1)
    # Perform real merge against origin bare repository in a temporary clone
    tmp_merge = os.path.join(state_dir, f"merge-{pr['number']}")
    subprocess.run(["git", "clone", origin_dir, tmp_merge], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    subprocess.run(["git", "-C", tmp_merge, "config", "user.name", "Merge Bot"], check=True)
    subprocess.run(["git", "-C", tmp_merge, "config", "user.email", "bot@example.com"], check=True)
    subprocess.run(["git", "-C", tmp_merge, "checkout", pr["base"]], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    head_ref = f"origin/{pr['head']}"
    if method == "squash":
        subprocess.run(["git", "-C", tmp_merge, "merge", "--squash", head_ref], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        subprocess.run(["git", "-C", tmp_merge, "commit", "-m", f"{pr['title']} (#{pr['number']})"], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    elif method == "rebase":
        subprocess.run(["git", "-C", tmp_merge, "cherry-pick", f"{pr['base']}..{head_ref}"], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    else:
        subprocess.run(["git", "-C", tmp_merge, "merge", "--no-ff", head_ref, "-m", f"Merge PR #{pr['number']}"], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    subprocess.run(["git", "-C", tmp_merge, "push", "origin", pr["base"]], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    oid = subprocess.check_output(["git", "-C", tmp_merge, "rev-parse", "HEAD"], text=True).strip()
    pr["state"] = "MERGED"
    pr["mergedAt"] = "2026-12-15T15:00:00Z"
    pr["mergeCommit"] = {"oid": oid}
    save_prs(prs)
    print(f"Merged #{pr['number']} ({method})")
elif sub == "view":
    target = rest[0]
    prs = load_prs()
    pr = next((p for p in prs if str(p["number"]) == str(target) or p["url"] == target), None)
    if not pr:
        sys.stderr.write(f"PR not found: {target}\n")
        sys.exit(1)
    print(json.dumps({
        "state": pr["state"],
        "mergedAt": pr["mergedAt"],
        "mergeCommit": pr["mergeCommit"],
        "url": pr["url"],
        "title": pr["title"],
        "body": pr["body"],
    }))
else:
    sys.stderr.write(f"unsupported gh pr subcommand: {sub}\n")
    sys.exit(2)
FAKE_GH
  chmod 0755 "$fake_bin/gh"

  FIX_MAIN="$main_dir"
  FIX_ORIGIN="$origin_dir"
  FIX_PG="$pg_dir"
  FIX_BIN="$fake_bin"
  FIX_STATE="$state_dir"
}

# 1. Test wt-new validation, creation, duplicate rejection, and 20-worktree cap
setup_repo_fixture "case_new"
export APPSDK_PLAYGROUND_ROOT="$FIX_PG"
if "$wt_new" "deadbeef" --repo "$FIX_MAIN" --no-fetch >/dev/null 2>&1; then
  echo "wt-new accepted bare hex slug" >&2; exit 1
fi
if "$wt_new" "12345" --repo "$FIX_MAIN" --no-fetch >/dev/null 2>&1; then
  echo "wt-new accepted bare numeric slug" >&2; exit 1
fi
out_new="$("$wt_new" "feature-alpha" --repo "$FIX_MAIN" --date 20261215)"
wt1="$FIX_PG/demo-app/feature-alpha-20261215"
[[ -d "$wt1" ]] || { echo "wt-new did not create $wt1" >&2; exit 1; }
grep -q "worktree_count=2" <<<"$out_new" || { echo "unexpected worktree count: $out_new" >&2; exit 1; }
if "$wt_new" "feature-alpha" --repo "$FIX_MAIN" --date 20261215 >/dev/null 2>&1; then
  echo "wt-new allowed duplicate path" >&2; exit 1
fi
for idx in $(seq 3 20); do
  "$wt_new" "cap-check-${idx}" --repo "$FIX_MAIN" --date 20261215 --no-fetch >/dev/null
done
if "$wt_new" "cap-overflow" --repo "$FIX_MAIN" --date 20261215 --no-fetch >/dev/null 2>&1; then
  echo "wt-new exceeded 20-worktree limit" >&2; exit 1
fi
echo "PASS case 1: wt-new validation and 20-worktree cap"

# 2. Test wt-ship --mode pr (merge) + single pre-push invocation + zero --delete-branch
setup_repo_fixture "case_pr_merge"
out_new="$("$wt_new" "ship-pr" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215)"
wt_pr="$FIX_PG/demo-app/ship-pr-20261215"
printf 'change from pr\n' >> "$wt_pr/README.md"
git -C "$wt_pr" add README.md
git -C "$wt_pr" commit -m "feat(test): add pr change" -m "Detailed commit body for PR" >/dev/null

push_count_file="$FIX_STATE/prepush.count"
(
  cd "$wt_pr" && \
  PATH="$FIX_BIN:$PATH" \
  WT_TEST_GH_STATE="$FIX_STATE" \
  WT_TEST_ORIGIN="$FIX_ORIGIN" \
  WT_TEST_PREPUSH_COUNT="$push_count_file" \
  "$wt_ship" --mode pr
) > "$FIX_STATE/ship.out"
grep -q '^WT_SHIP_OK$' "$FIX_STATE/ship.out" || { echo "missing WT_SHIP_OK" >&2; exit 1
}
grep -q '^main_pull=ff_updated$' "$FIX_STATE/ship.out" || { echo "main was not ff-updated" >&2; exit 1; }
[[ "$(cat "$push_count_file")" == "1" ]] || { echo "expected pre-push once, got $(cat "$push_count_file")" >&2; exit 1; }
[[ ! -e "$wt_pr" ]] || { echo "worktree was not removed: $wt_pr" >&2; exit 1; }
[[ -z "$(git -C "$FIX_MAIN" ls-remote --heads origin feat/ship-pr-20261215)" ]] || { echo "remote branch still exists" >&2; exit 1; }
if git -C "$FIX_MAIN" show-ref --verify --quiet refs/heads/feat/ship-pr-20261215; then
  echo "local branch was not deleted" >&2; exit 1
fi
python3 - "$FIX_STATE/prs.json" <<'PY'
import json, sys
prs = json.load(open(sys.argv[1]))
assert prs[0]["title"] == "feat(test): add pr change"
assert "Detailed commit body for PR" in prs[0]["body"]
assert prs[0]["state"] == "MERGED"
PY
echo "PASS case 2: wt-ship --mode pr (merge) single hook + full cleanup"

# 3. Test wt-ship --mode pr --merge-method squash
setup_repo_fixture "case_pr_squash"
"$wt_new" "ship-squash" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215 >/dev/null
wt_sq="$FIX_PG/demo-app/ship-squash-20261215"
printf 'squash change\n' >> "$wt_sq/README.md"
git -C "$wt_sq" add README.md
git -C "$wt_sq" commit -m "fix(test): squash ship" >/dev/null
(
  cd "$wt_sq" && \
  PATH="$FIX_BIN:$PATH" \
  WT_TEST_GH_STATE="$FIX_STATE" \
  WT_TEST_ORIGIN="$FIX_ORIGIN" \
  WT_TEST_PREPUSH_COUNT="$FIX_STATE/prepush.count" \
  "$wt_ship" --mode pr --merge-method squash
) >/dev/null
[[ ! -e "$wt_sq" ]] || { echo "squash worktree not removed" >&2; exit 1; }
[[ "$(cat "$FIX_STATE/prepush.count")" == "1" ]] || exit 1
if git -C "$FIX_MAIN" show-ref --verify --quiet refs/heads/feat/ship-squash-20261215; then
  echo "squash local branch not deleted" >&2; exit 1
fi
echo "PASS case 3: wt-ship --mode pr --merge-method squash"

# 4. Test wt-ship --mode ff
setup_repo_fixture "case_ff"
"$wt_new" "ship-ff" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215 >/dev/null
wt_ff="$FIX_PG/demo-app/ship-ff-20261215"
printf 'ff change\n' >> "$wt_ff/README.md"
git -C "$wt_ff" add README.md
git -C "$wt_ff" commit -m "chore(test): ff ship" >/dev/null
(
  cd "$wt_ff" && \
  WT_TEST_PREPUSH_COUNT="$FIX_STATE/prepush.count" \
  WT_TEST_ALLOW_MAIN_PUSH=true \
  "$wt_ship" --mode ff
) > "$FIX_STATE/ff.out"
grep -q '^mode=ff$' "$FIX_STATE/ff.out" || exit 1
grep -q '^main_pull=ff_pushed$' "$FIX_STATE/ff.out" || exit 1
[[ ! -e "$wt_ff" ]] || { echo "ff worktree not removed" >&2; exit 1; }
[[ "$(cat "$FIX_STATE/prepush.count")" == "1" ]] || exit 1
echo "PASS case 4: wt-ship --mode ff"

# 5. Fail-Closed tests: from main, dirty worktree, 0 commits ahead, failing pre-push
setup_repo_fixture "case_fail"
if (cd "$FIX_MAIN" && "$wt_ship" --dry-run >/dev/null 2>&1); then
  echo "wt-ship ran from main worktree" >&2; exit 1
fi
"$wt_new" "fail-cases" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215 >/dev/null
wt_fail="$FIX_PG/demo-app/fail-cases-20261215"
if (cd "$wt_fail" && "$wt_ship" --dry-run >/dev/null 2>&1); then
  echo "wt-ship allowed 0 commits ahead" >&2; exit 1
fi
printf 'untracked\n' > "$wt_fail/dirty.txt"
if (cd "$wt_fail" && "$wt_ship" --dry-run >/dev/null 2>&1); then
  echo "wt-ship allowed dirty worktree" >&2; exit 1
fi
rm -f "$wt_fail/dirty.txt"
printf 'committed\n' >> "$wt_fail/README.md"
git -C "$wt_fail" add README.md
git -C "$wt_fail" commit -m "feat: fail hook case" >/dev/null
touch "$FIX_STATE/fail-hook"
if (
  cd "$wt_fail" && \
  PATH="$FIX_BIN:$PATH" \
  WT_TEST_GH_STATE="$FIX_STATE" \
  WT_TEST_ORIGIN="$FIX_ORIGIN" \
  WT_TEST_PREPUSH_COUNT="$FIX_STATE/prepush.count" \
  WT_TEST_PREPUSH_FAIL="$FIX_STATE/fail-hook" \
  "$wt_ship" --mode pr >/dev/null 2>&1
); then
  echo "wt-ship succeeded despite failing pre-push hook" >&2; exit 1
fi
[[ -d "$wt_fail" ]] || { echo "wt-ship deleted worktree after failed hook" >&2; exit 1; }
echo "PASS case 5: fail-closed refusals keep worktree intact"

# Helper to commit a real change in a worktree and merge it into origin/main via a temp clone
merge_worktree_into_origin() {
  local wt_dir="$1"
  local branch_name="$2"
  local msg="$3"
  local origin_dir="$4"
  local state_dir="$5"
  local merge_tmp="$state_dir/merge-${branch_name//\//-}"

  printf '%s\n' "$msg" > "$wt_dir/${branch_name//\//-}.txt"
  git -C "$wt_dir" add "${branch_name//\//-}.txt"
  git -C "$wt_dir" commit -m "$msg" >/dev/null
  WT_TEST_PREPUSH_COUNT="$state_dir/helper-push.count" git -C "$wt_dir" push origin "$branch_name" >/dev/null 2>&1

  rm -rf -- "$merge_tmp"
  git clone "$origin_dir" "$merge_tmp" >/dev/null 2>&1
  git -C "$merge_tmp" config user.name "Merge Bot"
  git -C "$merge_tmp" config user.email "bot@example.com"
  git -C "$merge_tmp" checkout main >/dev/null 2>&1
  git -C "$merge_tmp" merge --no-ff "origin/$branch_name" -m "Merge $branch_name" >/dev/null 2>&1
  git -C "$merge_tmp" push origin main >/dev/null 2>&1
  rm -rf -- "$merge_tmp"
  git -C "$FIX_MAIN" fetch origin main >/dev/null 2>&1
}

# 6. Test wt-clean classification: fresh zero-commit hold, idle grace window, dirty & unmerged holds
setup_repo_fixture "case_clean"
"$wt_new" "fresh-zero-commit" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215 --no-fetch >/dev/null
wt_fresh="$FIX_PG/demo-app/fresh-zero-commit-20261215"

"$wt_new" "merged-recent" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215 --no-fetch >/dev/null
wt_merged_recent="$FIX_PG/demo-app/merged-recent-20261215"
merge_worktree_into_origin "$wt_merged_recent" "feat/merged-recent-20261215" "feat: real merged change" "$FIX_ORIGIN" "$FIX_STATE"

"$wt_new" "dirty-hold" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215 --no-fetch >/dev/null
wt_dirty_hold="$FIX_PG/demo-app/dirty-hold-20261215"
printf 'dirty\n' > "$wt_dirty_hold/dirty.txt"

"$wt_new" "unmerged-hold" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215 --no-fetch >/dev/null
wt_unmerged_hold="$FIX_PG/demo-app/unmerged-hold-20261215"
printf 'unmerged\n' >> "$wt_unmerged_hold/README.md"
git -C "$wt_unmerged_hold" add README.md
git -C "$wt_unmerged_hold" commit -m "wip: keep unmerged" >/dev/null

# Default dry-run: fresh zero-commit held, merged-recent held by 300s grace window, dirty/unmerged held
dry_out="$("$wt_clean" --repo "$FIX_MAIN")"
grep -q "PROTECTED_HOLD	$(cd "$wt_fresh" && pwd -P)	fresh_zero_commit_worktree" <<<"$dry_out" || { echo "expected fresh zero-commit hold: $dry_out" >&2; exit 1; }
grep -q "PROTECTED_HOLD	$(cd "$wt_merged_recent" && pwd -P)	recent_activity_within_300s" <<<"$dry_out" || { echo "expected grace-window hold: $dry_out" >&2; exit 1; }
grep -q "PROTECTED_HOLD	$(cd "$wt_dirty_hold" && pwd -P)	dirty_worktree" <<<"$dry_out" || { echo "expected dirty hold: $dry_out" >&2; exit 1; }
grep -q "PROTECTED_HOLD	$(cd "$wt_unmerged_hold" && pwd -P)	unmerged_into_origin/main" <<<"$dry_out" || { echo "expected unmerged hold: $dry_out" >&2; exit 1; }

# Default --apply must delete NOTHING (grace window + zero-commit protection)
default_apply="$("$wt_clean" --repo "$FIX_MAIN" --apply)"
grep -q "removed_count=0" <<<"$default_apply" || { echo "expected removed_count=0 under default grace window: $default_apply" >&2; exit 1; }
[[ -d "$wt_fresh" && -d "$wt_merged_recent" && -d "$wt_dirty_hold" && -d "$wt_unmerged_hold" ]] || { echo "default --apply deleted a protected worktree!" >&2; exit 1; }

# With --min-age 0, only the genuinely merged worktree is removed; fresh/dirty/unmerged stay intact
age0_apply="$("$wt_clean" --repo "$FIX_MAIN" --min-age 0 --apply)"
grep -q "removed_count=1" <<<"$age0_apply" || { echo "expected removed_count=1 with --min-age 0: $age0_apply" >&2; exit 1; }
grep -q "remaining_count=4" <<<"$age0_apply" || { echo "expected remaining_count=4: $age0_apply" >&2; exit 1; }
[[ ! -e "$wt_merged_recent" ]] || { echo "merged-recent worktree not deleted with --min-age 0" >&2; exit 1; }
[[ -d "$wt_fresh" && -d "$wt_dirty_hold" && -d "$wt_unmerged_hold" ]] || { echo "protected worktrees were deleted!" >&2; exit 1; }
echo "PASS case 6: wt-clean fresh zero-commit, grace window, dirty/unmerged holds"

# 7. Test targeted --path cleanup, owner isolation, and --allow-fresh
setup_repo_fixture "case_owner"
"$wt_new" "owner-a" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215 --owner worker-a --no-fetch >/dev/null
wt_a="$FIX_PG/demo-app/owner-a-20261215"
merge_worktree_into_origin "$wt_a" "feat/owner-a-20261215" "feat: owner-a merged" "$FIX_ORIGIN" "$FIX_STATE"

"$wt_new" "owner-b" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215 --owner worker-b --no-fetch >/dev/null
wt_b="$FIX_PG/demo-app/owner-b-20261215"
merge_worktree_into_origin "$wt_b" "feat/owner-b-20261215" "feat: owner-b merged" "$FIX_ORIGIN" "$FIX_STATE"

"$wt_new" "fresh-target" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215 --owner worker-a --no-fetch >/dev/null
wt_ft="$FIX_PG/demo-app/fresh-target-20261215"

"$wt_new" "fresh-other" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215 --owner worker-b --no-fetch >/dev/null
wt_fo="$FIX_PG/demo-app/fresh-other-20261215"

# Targeted --path removes ONLY wt_a (even without --min-age 0), leaving wt_b untouched
path_out="$("$wt_clean" --repo "$FIX_MAIN" --path "$wt_a" --no-fetch --apply)"
grep -q "removed_count=1" <<<"$path_out" || { echo "expected targeted removed_count=1: $path_out" >&2; exit 1; }
[[ ! -e "$wt_a" && -d "$wt_b" ]] || { echo "targeted --path did not isolate removal" >&2; exit 1; }

# Global --owner worker-a --min-age 0 must hold worker-b's merged worktree
own_out="$("$wt_clean" --repo "$FIX_MAIN" --owner worker-a --min-age 0 --no-fetch --apply)"
grep -q "PROTECTED_HOLD	$(cd "$wt_b" && pwd -P)	owned_by_worker-b" <<<"$own_out" || { echo "expected owned_by_worker-b hold: $own_out" >&2; exit 1; }
grep -q "removed_count=0" <<<"$own_out" || { echo "expected removed_count=0 for other owner: $own_out" >&2; exit 1; }
[[ -d "$wt_b" ]] || { echo "worker-b worktree deleted by worker-a!" >&2; exit 1; }

# Matching --owner worker-b removes wt_b
own_b_out="$("$wt_clean" --repo "$FIX_MAIN" --owner worker-b --min-age 0 --no-fetch --apply)"
grep -q "removed_count=1" <<<"$own_b_out" || { echo "expected removed_count=1 for matching owner: $own_b_out" >&2; exit 1; }
[[ ! -e "$wt_b" ]] || { echo "worker-b worktree not removed by matching owner" >&2; exit 1; }

# Recreate a merged worktree for worker-c to verify --all-owners works
"$wt_new" "owner-c" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215 --owner worker-c --no-fetch >/dev/null
wt_c="$FIX_PG/demo-app/owner-c-20261215"
merge_worktree_into_origin "$wt_c" "feat/owner-c-20261215" "feat: owner-c merged" "$FIX_ORIGIN" "$FIX_STATE"
all_out="$("$wt_clean" --repo "$FIX_MAIN" --owner worker-a --all-owners --min-age 0 --no-fetch --apply)"
grep -q "removed_count=1" <<<"$all_out" || { echo "expected removed_count=1 with --all-owners: $all_out" >&2; exit 1; }
[[ ! -e "$wt_c" ]] || { echo "worker-c worktree not removed with --all-owners" >&2; exit 1; }

# Targeted --path + --allow-fresh removes only wt_ft, leaving wt_fo intact
fresh_out="$("$wt_clean" --repo "$FIX_MAIN" --path "$wt_ft" --allow-fresh --no-fetch --apply)"
grep -q "removed_count=1" <<<"$fresh_out" || { echo "expected removed_count=1 for targeted allow-fresh: $fresh_out" >&2; exit 1; }
[[ ! -e "$wt_ft" && -d "$wt_fo" ]] || { echo "targeted --allow-fresh did not isolate removal" >&2; exit 1; }
echo "PASS case 7: targeted --path, owner isolation, --all-owners, --allow-fresh"

# 8. Test legacy worktree created without wt-meta (fallback reflog check)
setup_repo_fixture "case_legacy"
wt_legacy="$FIX_PG/demo-app/legacy-fresh-20261215"
mkdir -p "$FIX_PG/demo-app"
git -C "$FIX_MAIN" worktree add -b feat/legacy-fresh-20261215 "$wt_legacy" origin/main >/dev/null 2>&1
legacy_out="$("$wt_clean" --repo "$FIX_MAIN" --min-age 0 --no-fetch --apply)"
grep -q "PROTECTED_HOLD	$(cd "$wt_legacy" && pwd -P)	fresh_zero_commit_worktree" <<<"$legacy_out" || { echo "expected legacy fresh hold: $legacy_out" >&2; exit 1; }
grep -q "removed_count=0" <<<"$legacy_out" || { echo "expected removed_count=0 for legacy fresh worktree: $legacy_out" >&2; exit 1; }
[[ -d "$wt_legacy" ]] || { echo "legacy fresh worktree was deleted!" >&2; exit 1; }
echo "PASS case 8: legacy worktree without wt-meta protected as fresh_zero_commit_worktree"

# 9. Test concurrency stress: 6 parallel wt-new + 2 parallel wt-clean --min-age 0 --apply
setup_repo_fixture "case_concurrency"
pids=()
logs_dir="$FIX_STATE/conc-logs"
mkdir -p "$logs_dir"
for i in 1 2 3 4 5 6; do
  "$wt_new" "conc-wt-${i}" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215 --owner "conc-${i}" --no-fetch \
    >"$logs_dir/new-${i}.out" 2>"$logs_dir/new-${i}.err" &
  pids+=("$!")
done
for j in 1 2; do
  "$wt_clean" --repo "$FIX_MAIN" --min-age 0 --no-fetch --apply \
    >"$logs_dir/clean-${j}.out" 2>"$logs_dir/clean-${j}.err" &
  pids+=("$!")
done

conc_failed=0
for pid in "${pids[@]}"; do
  if ! wait "$pid"; then
    conc_failed=1
  fi
done
if [[ "$conc_failed" -ne 0 ]]; then
  echo "concurrency stress failure; logs:" >&2
  head -n 50 "$logs_dir"/*.err "$logs_dir"/*.out >&2
  exit 1
fi

for i in 1 2 3 4 5 6; do
  wt_dir="$FIX_PG/demo-app/conc-wt-${i}-20261215"
  [[ -d "$wt_dir" ]] || { echo "concurrent worktree missing: $wt_dir" >&2; exit 1; }
  raw_gd="$(git -C "$wt_dir" rev-parse --git-dir)"
  if [[ "$raw_gd" == /* ]]; then gd="$raw_gd"; else gd="$wt_dir/$raw_gd"; fi
  [[ -f "$gd/wt-meta" ]] || { echo "missing wt-meta in $gd" >&2; exit 1; }
  grep -q "^owner=conc-${i}$" "$gd/wt-meta" || { echo "wrong owner in $gd/wt-meta" >&2; exit 1; }
done

actual_wt_count="$(git -C "$FIX_MAIN" worktree list --porcelain | grep -c '^worktree ')"
[[ "$actual_wt_count" -eq 7 ]] || { echo "expected 7 worktrees (main + 6 linked), got $actual_wt_count" >&2; exit 1; }
echo "PASS case 9: concurrency stress (6 parallel wt-new + 2 parallel wt-clean --min-age 0 --apply)"
echo "wt-scripts blackbox suite: PASS"
