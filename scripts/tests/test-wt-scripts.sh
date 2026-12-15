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

# 6. Test wt-clean classification and selective --apply
setup_repo_fixture "case_clean"
"$wt_new" "merged-clean" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215 --no-fetch >/dev/null
wt_cleanable="$FIX_PG/demo-app/merged-clean-20261215"

"$wt_new" "dirty-hold" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215 --no-fetch >/dev/null
wt_dirty_hold="$FIX_PG/demo-app/dirty-hold-20261215"
printf 'dirty\n' > "$wt_dirty_hold/dirty.txt"

"$wt_new" "unmerged-hold" --repo "$FIX_MAIN" --playground "$FIX_PG" --date 20261215 --no-fetch >/dev/null
wt_unmerged_hold="$FIX_PG/demo-app/unmerged-hold-20261215"
printf 'unmerged\n' >> "$wt_unmerged_hold/README.md"
git -C "$wt_unmerged_hold" add README.md
git -C "$wt_unmerged_hold" commit -m "wip: keep unmerged" >/dev/null

dry_out="$("$wt_clean" --repo "$FIX_MAIN")"
grep -q "RECYCLABLE_CLEAN	$(cd "$wt_cleanable" && pwd -P)" <<<"$dry_out" || { echo "expected recyclable in dry run: $dry_out" >&2; exit 1; }
grep -q "PROTECTED_HOLD	$(cd "$wt_dirty_hold" && pwd -P)	dirty_worktree" <<<"$dry_out" || { echo "expected dirty hold: $dry_out" >&2; exit 1; }
grep -q "PROTECTED_HOLD	$(cd "$wt_unmerged_hold" && pwd -P)	unmerged_into_origin/main" <<<"$dry_out" || { echo "expected unmerged hold: $dry_out" >&2; exit 1; }

apply_out="$("$wt_clean" --repo "$FIX_MAIN" --apply)"
grep -q "removed_count=1" <<<"$apply_out" || { echo "expected removed_count=1: $apply_out" >&2; exit 1; }
grep -q "remaining_count=3" <<<"$apply_out" || { echo "expected remaining_count=3: $apply_out" >&2; exit 1; }
[[ ! -e "$wt_cleanable" ]] || { echo "recyclable worktree not deleted" >&2; exit 1; }
[[ -d "$wt_dirty_hold" && -d "$wt_unmerged_hold" ]] || { echo "protected worktrees were deleted!" >&2; exit 1; }
echo "PASS case 6: wt-clean dry-run & selective --apply"
echo "wt-scripts blackbox suite: PASS"
