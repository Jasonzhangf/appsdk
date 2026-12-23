"""Facts from Git, ordered scope decisions from AppSDK Table Engine."""
from fnmatch import fnmatchcase
import json
import os
import subprocess

FULL = "app_sdk_full resources windows_appsdk"
RELEASE = FULL + " installer dagpipe dagpipe_installer rust_ontology_governance windows_dagpipe workflow_contract npm"
LEGACY = "rust/tests/cli_smoke/part_07.rs rust/tests/cli_smoke/part_08.rs rust/tests/sdk_resource_refresh_cli.rs"

# Path patterns, output flags and optional metadata requirements. Order is significant.
PATHS = [
    (".github/workflows/verify.yml scripts/ci/* scripts/tests/test-verify-selector.sh scripts/tests/test-governance-reference-distribution.sh", "workflow_contract"),
    ("npm/*", "npm"),
    ("scripts/install-global-appsdk.sh", "resources installer"),
    ("scripts/tests/test-install-global-appsdk.sh", "installer"),
    ("scripts/install-global-dagpipe.sh", "dagpipe dagpipe_installer windows_dagpipe"),
    ("scripts/tests/test-windows-dagpipe.ps1", "dagpipe_installer windows_dagpipe"),
    ("scripts/tests/test-windows-appsdk-reset.ps1", "windows_appsdk"),
    ("scripts/check-worktree-limit.sh scripts/install-project-commit-gate.sh scripts/tests/test-worktree-commit-gate.sh", "workflow_contract"),
    ("rust/release-version rust/Cargo.toml rust/Cargo.lock rust/build.rs contracts/sdk-bundle.manifest.json contracts/migrations/* templates/minimal/.appsdk/project.json templates/minimal/.appsdk/sdk.lock", FULL),
    ("rust/src/main/producer.rs", "rust_producer rust_cli_smoke rust_platform_lock_cli windows_appsdk"),
    (LEGACY, "rust_verify_foundation", {"deletion_only": True}),
    ("rust/src/guidance/compiler.rs rust/src/guidance/ledger.rs rust/tests/ontology_governance_cli.rs rust/tests/fixtures/ontology-governance/*", "rust_ontology_governance"),
    ("rust/src/main.rs rust/src/main/project.rs rust/src/main/governance.rs rust/src/main/registry.rs rust/src/main/compile.rs rust/src/main/verification.rs rust/src/main/promotion.rs rust/src/main/command_invocation.rs rust/src/dagpipe.rs rust/src/dagpipe_notification.rs rust/src/main/verify_foundation.rs contracts/dagpipe/verify-foundation.graph.json rust/tests/verify_foundation_cli.rs rust/tests/fixtures/verify_foundation/*", "rust_verify_foundation"),
    ("docs/dagpipe/manifest.json", "rust_verify_foundation docs"),
    ("rust/src/guidance.rs rust/src/guidance/* rust/tests/guidance_ablation_cli.rs", "rust_guidance windows_appsdk"),
    ("rust/src/communication.rs rust/src/communication/*", "rust_communication rust_platform_lock_cli windows_appsdk"),
    ("rust/src/memory_governance.rs rust/tests/memory_governance_cli.rs contracts/memory/* docs/dagpipe/graphs/project-memory-rule-promotion.graph.json rust/src/memory.rs rust/src/memory_cli.rs rust/src/bin/project-memory.rs", "rust_memory"),
    ("rust/src/global_registry.rs rust/src/global_registry_communication.rs rust/src/global_registry_tests.rs", "rust_registry rust_communication windows_appsdk"),
    (".appsdk/requirements.json rust/tests/cli_smoke/main.rs rust/tests/cli_smoke/goal_subscribe_rearm.rs rust/tests/cli_smoke/part_0[1-9].rs rust/tests/cli_smoke/part_1[0-9].rs rust/tests/cli_smoke/part_2[0-5].rs", "rust_cli_smoke windows_appsdk"),
    ("rust/tests/communication_cli/main.rs rust/tests/communication_cli/master_wake.rs rust/tests/communication_cli/idle_wakeup.rs rust/tests/communication_cli/routing_discovery.rs rust/tests/communication_cli/rebind_loops.rs rust/tests/communication_cli/runtime_identity.rs rust/tests/communication_cli/delivery_retry.rs rust/tests/communication_event_schema.rs rust/tests/communication_request_schema.rs", "rust_communication windows_appsdk"),
    ("rust/tests/platform_lock_cli.rs", "rust_platform_lock_cli windows_appsdk"),
    ("rust/tests/registry_home_cli.rs", "rust_registry_home_cli windows_appsdk"),
    ("contracts/guidance/guidance-manifest.schema.json", "rust_ontology_governance"),
    ("contracts/maps/module-registry.json contracts/maps/function-map.json contracts/maps/mainline-call-map.json contracts/maps/resource-map.json contracts/maps/verification-map.json", "source_registry"),
    ("rust/tests/reset_platform_cli.rs", "windows_appsdk"),
    ("rust/src/* rust/tests/*", "app_sdk_full windows_appsdk"),
    ("dagpipe/docs/* dagpipe/*.md", "docs"),
    ("dagpipe/src/lib.rs dagpipe/src/governance.rs dagpipe/tests/ontology_governance.rs dagpipe/tests/support/ontology_governance.rs dagpipe/examples/governed_catalog.rs dagpipe/tests/governed_catalog_cli.rs dagpipe/tests/fixtures/ontology-governance/*", "dagpipe windows_dagpipe"),
    ("dagpipe/Cargo.toml dagpipe/Cargo.lock", "dagpipe dagpipe_installer windows_dagpipe windows_appsdk"),
    ("dagpipe/src/bin/*", "dagpipe dagpipe_installer windows_dagpipe"),
    ("dagpipe/src/*", "dagpipe windows_dagpipe windows_appsdk"),
    ("dagpipe/*", "dagpipe dagpipe_installer windows_dagpipe"),
    ("collab/*", "docs"),
    (".agents/skills/appsdk-dev/* .agents/skills/verify-appsdk/*", "docs"),
    ("sdk-skill-sources/appsdk-project-governance/SKILL.md sdk-skill-sources/appsdk-project-governance/references/*.md sdk-skill-sources/appsdk-migration/SKILL.md sdk-skill-sources/appsdk-empirical-verification/SKILL.md sdk-skill-sources/appsdk-empirical-verification/references/*.md sdk-skill-sources/appsdk-empirical-verification/references/feature-map-example/*.md sdk-skill-sources/project-memory/SKILL.md", "docs workflow_contract"),
    ("sdk-skill-sources/project-memory/*", "resources rust_memory installer windows_appsdk"),
    ("sdk-skill-sources/*", "resources rust_guidance installer windows_appsdk"),
    ("templates/minimal/AGENTS.md", "docs rust_cli_smoke windows_appsdk"),
    ("templates/*", "resources rust_guidance windows_appsdk"),
    ("contracts/*", FULL),
    ("docs/* README.md MEMORY.md *.md", "docs"),
    ("*", "app_sdk_full dagpipe_installer windows_appsdk windows_dagpipe"),
]


def decide(facts, rows):
    request = {"mode": "ordered", "facts": facts,
               "rules": [{"when": when, "plan": plan} for when, plan in rows]}
    result = subprocess.run(["appsdk-table-engine"], input=json.dumps(request),
                            text=True, stdout=subprocess.PIPE, check=True)
    return json.loads(result.stdout)


def diff(*args):
    return subprocess.check_output(["git", "diff", *args], text=True).splitlines()


def exists(*args):
    return subprocess.run(["git", *args], stderr=subprocess.DEVNULL).returncode == 0


def deletion_only(args, path):
    suffix = ["--find-renames", *args, "--", path]
    status = diff("--name-status", *suffix)
    if status not in ([f"M\t{path}"], [f"D\t{path}"]):
        return False
    stat = diff("--numstat", *suffix)
    fields = stat[0].split("\t") if len(stat) == 1 else []
    return (len(fields) == 3 and fields[2] == path and fields[0] == "0"
            and fields[1].isdigit() and int(fields[1]) > 0)


def main():
    env = os.environ
    event, ref = env.get("EVENT_NAME", ""), env.get("REF_TYPE", "")
    head = env.get("HEAD_SHA", "")
    branch, default = env.get("REF_NAME", ""), env.get("DEFAULT_BRANCH", "")
    remote = "refs/remotes/origin/" + default
    release = decide({"event": event, "ref": ref}, [
        ({"event": "workflow_dispatch"}, True), ({"ref": "tag"}, True), ({}, False)])
    base = decide({"event": event}, [
        ({"event": "pull_request"}, env.get("PR_BASE", "")),
        ({"event": "push"}, env.get("PUSH_BEFORE", "")), ({}, "")])
    facts = {"event": event, "ref": ref, "release": release,
             "feature": bool(branch and default and branch != default),
             "remote": bool(default and exists("show-ref", "--verify", "--quiet", remote)),
             "baseline": bool(base.strip("0") and exists("cat-file", "-e", base + "^{commit}"))}
    base, args = decide(facts, [
        ({"release": False, "event": "push", "ref": "branch", "feature": True, "remote": True},
         [remote, [remote + "..." + head]]),
        ({"baseline": True}, [base, [base, head]]), ({}, ["", []])])
    paths = diff("--name-only", *args) if args else []
    selected = set(decide({"release": release, "empty": not paths}, [
        ({"release": True}, RELEASE), ({"empty": True}, RELEASE + " docs"), ({}, "")]).split())
    rows = [({patterns: True, **dict(*conditions)}, flags)
            for patterns, flags, *conditions in PATHS]
    for path in paths:
        facts = {patterns: any(fnmatchcase(path, p) for p in patterns.split())
                 for patterns, *_ in PATHS}
        facts["deletion_only"] = facts[LEGACY] and deletion_only(args, path)
        selected.update(decide(facts, rows).split())
    flags = {key for _, group, *_ in PATHS for key in group.split()}
    output = [f"{key}={str(key in selected).lower()}" for key in sorted(flags)]
    output.extend([f"release={str(release).lower()}", f"base_sha={base}", f"head_sha={head}"])
    if env.get("GITHUB_OUTPUT"):
        with open(env["GITHUB_OUTPUT"], "a", encoding="utf-8") as stream:
            print("\n".join(output), file=stream)
    else:
        print("\n".join(output))


if __name__ == "__main__":
    main()
