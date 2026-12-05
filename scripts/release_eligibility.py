"""Collect and reconcile release-eligibility evidence for the pinned Platform source."""

import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import platform
import re

from release_eligibility_policy import ignored_dispositions, verify_inventory
from release_eligibility_results import reconcile_results, suite_header, verify_supplement
from release_test_inventory import (
    LOCK, SOURCE, TARGETS, TREE, capture, check_runtime, check_source, query, source_facts, stages,
)


REPO_ID = 1472230006
WORKFLOW_REF = "intgral-ai/intcad-platform/.github/workflows/release-eligibility.yml@refs/heads/main"
SUPPLEMENTS = {
    "supplement-boolean.log": ("boolean_props [tests/boolean_props.rs]", "crossing_cylinders_union_moved_far",
                               ("-p", "solidcraft-kernel", "--test", "boolean_props")),
    "supplement-bounds.log": ("solidcraft_engine [src/lib.rs]",
                              "measure_surface_tests::a_cylinders_bounding_box_is_its_exact_one",
                              ("-p", "solidcraft-engine", "--lib")),
}
RECOVERY_SUITE = "solidcraft_engine [src/lib.rs]"
RECOVERY_PARENTS = (
    "recovery_host::tests::current_key_precedence_and_empty_fall_back",
    "recovery_host::tests::explicit_override_bypasses_adoption_and_keeps_data_dir",
)


class EligibilityError(ValueError):
    """Qualification evidence is missing, inapplicable or inconsistent."""


def require(condition, reason):
    if not condition:
        raise EligibilityError(reason)


def commands(target):
    require(target in TARGETS, "unsupported qualification target")
    order = dict(stages(target)[:2])
    base = ("cargo", "test", "--locked", "--offline", "--profile", "ci")
    native = ("--workspace", "--lib", "--tests", "--target", target)
    docs = ("--workspace", "--doc", "--target", target)
    order["compile-native.log"] = (*base, *native, "--no-run", "--verbose")
    order.update(stages(target)[2:])
    for kind, selection in (("native", native), ("doc", docs)):
        order[f"{kind}-results.log"] = (*base, *selection, "--no-fail-fast", "--", "--format", "pretty")
    for file, (_, case, selection) in SUPPLEMENTS.items():
        order[file] = (*base, *selection, "--target", target, "--", case, "--ignored", "--exact")
    return order


def parse_listing(raw):
    suites, cases = {}, []
    suite = None
    for line in raw.decode("utf-8").splitlines():
        header = suite_header(line)
        if header is not None:
            require(suite is None and header not in suites, "missing or duplicate listed suite")
            suite = header
        elif line.endswith(": test"):
            require(suite is not None, "test identity outside a listed suite")
            cases.append(line.removesuffix(": test"))
        elif (summary := re.fullmatch(r"(\d+) tests?, (\d+) benchmarks?", line)):
            require(suite is not None and int(summary[1]) == len(cases) == len(set(cases)) and summary[2] == "0",
                    "listed identities or benchmark count disagree with summary")
            suites[suite] = sorted(cases)
            suite, cases = None, []
        elif line.startswith("test result:"):
            raise EligibilityError("execution result in test listing")
    require(suite is None and suites, "incomplete or empty test listing")
    return suites


def read_listings(read):
    return {name: parse_listing(read(name + ".log"))
            for name in ("native-all", "native-ignored", "doc-all", "doc-ignored")}


def reconcile(policy, target, read):
    listings = read_listings(read)
    verify_inventory(policy, target, listings)
    rows = ignored_dispositions(policy, target)
    mandatory = {(suite, case) for (_, suite, case), row in rows.items() if row["disposition"] == "required-supplement"}
    require(mandatory == {(suite, case) for suite, case, _ in SUPPLEMENTS.values()},
            "required supplements do not match the reviewed scope")
    outcomes = {kind: reconcile_results(listings[kind + "-all"], listings[kind + "-ignored"],
                                        read(kind + "-results.log")) for kind in ("native", "doc")}
    recovery = outcomes["native"].get(RECOVERY_SUITE, {})
    require(all(recovery.get(case) == "passed" for case in RECOVERY_PARENTS),
            "recovery subprocess evidence is missing")
    for file, (suite, case, _) in SUPPLEMENTS.items():
        verify_supplement(suite, case, read(file))
    return {
        "outcomes": outcomes,
        "supplements": {file: {"suite": suite, "case": case, "status": "passed"}
                        for file, (suite, case, _) in SUPPLEMENTS.items()},
        "recoveryParentProofs": list(RECOVERY_PARENTS),
        "ignoredDispositions": list(rows.values()),
    }


def check_controller(env, commit):
    fields = {
        "GITHUB_EVENT_NAME": "workflow_dispatch", "GITHUB_REPOSITORY_ID": str(REPO_ID),
        "GITHUB_REF": "refs/heads/main", "GITHUB_REF_PROTECTED": "true", "GITHUB_WORKFLOW_REF": WORKFLOW_REF,
        "GITHUB_SHA": commit, "GITHUB_WORKFLOW_SHA": commit, "GITHUB_RUN_ATTEMPT": "1",
    }
    require(re.fullmatch(r"[0-9a-f]{40}", commit) and all(env.get(k) == v for k, v in fields.items()),
            "expected first attempt of the protected Platform qualification controller")
    run = env.get("GITHUB_RUN_ID", "")
    require(re.fullmatch(r"[1-9][0-9]{0,19}", run), "missing or invalid run ID")
    return {"controlSha": commit, "runId": int(run), "runAttempt": 1}


def read_policy(control):
    raw = (control / "scripts/release-eligibility-policy.json").read_bytes()
    policy = json.loads(raw)
    require(policy.get("schemaVersion") == 1 and policy.get("policyVersion") == "platform-native-regression-v1"
            and policy.get("source") == {"revision": SOURCE, "tree": TREE, "lockSha256": LOCK},
            "policy schema or source pin mismatch")
    return policy, sha256(raw).hexdigest()


def collect(source, output, target, env):
    control = Path(__file__).resolve().parent.parent
    context = check_controller(env, query(control, "git", "rev-parse", "HEAD"))
    policy, pin = read_policy(control)
    check_source(*source_facts(source))
    rustc, cargo, rustdoc = (query(source, "rustc", "-vV"), query(source, "cargo", "--version"),
                             query(source, "rustdoc", "--version"))
    distro = platform.freedesktop_os_release() if platform.system() == "Linux" else {}
    check_runtime(env, target, rustc, cargo, rustdoc, distro.get("ID"), distro.get("VERSION_ID"))
    require(not any(value for key, value in env.items()
                    if key.startswith(("CARGO_PROFILE_", "CARGO_TARGET_")) or key in {
                        "RUSTC", "RUSTDOC", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS",
                        "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER",
                    }), "unexpected compiler or Cargo profile override")
    output.mkdir()
    home, build = (output.with_name(output.name + "-cargo"), output.with_name(output.name + "-target"))
    home.mkdir()
    build.mkdir()
    child = dict(env, CARGO_HOME=str(home), CARGO_TARGET_DIR=str(build), CARGO_TERM_COLOR="never",
                 LC_ALL="C", LANG="C")
    read = lambda name: (output / name).read_bytes()
    for file, command in commands(target).items():
        if file == "native-results.log":
            verify_inventory(policy, target, read_listings(read))
        capture(command, source, child | {"CARGO_NET_OFFLINE": "false" if file == "fetch.log" else "true"},
                output / file, merge_stderr=file != "metadata.json")
    check_source(*source_facts(source))
    measured = reconcile(policy, target, read)
    record = {
        "schemaVersion": 1, "kind": "platform-native-regression", "repositoryId": REPO_ID,
        "workflowRef": WORKFLOW_REF, **context, "target": target, "policySha256": pin,
        "source": policy["source"], "profile": "ci", "conclusion": "success",
        "runner": {k: env[k] for k in ("RUNNER_ENVIRONMENT", "RUNNER_OS", "RUNNER_ARCH",
                                        "INVENTORY_RUNNER_LABEL", "ImageOS", "ImageVersion")},
        "tools": {"rustc": rustc, "cargo": cargo, "rustdoc": rustdoc},
        "commands": commands(target),
        "measured": measured,
        "files": {p.name: sha256(p.read_bytes()).hexdigest() for p in sorted(output.iterdir())},
    }
    (output / "lane.json").write_text(json.dumps(record, sort_keys=True, indent=2) + "\n", encoding="utf-8")


def aggregate(context, policy_sha256, receipts):
    require(context.get("runAttempt") == 1 and re.fullmatch(r"[0-9a-f]{64}", policy_sha256),
            "wrong controller attempt or policy digest")
    lanes, jobs, artifacts = {}, set(), set()
    for row in receipts:
        target, jid, aid = row["target"], row["jobId"], row["artifactId"]
        require(target in TARGETS and target not in lanes and type(jid) is int and type(aid) is int
                and jid > 0 and aid > 0 and jid not in jobs and aid not in artifacts,
                "missing or duplicate native job, artifact or target")
        require(all(row.get(key) == value for key, value in context.items())
                and row["policySha256"] == policy_sha256 and row["conclusion"] == "success"
                and re.fullmatch(r"sha256:[0-9a-f]{64}", row["artifactSha256"])
                and re.fullmatch(r"[0-9a-f]{64}", row["recordSha256"]),
                "native receipt does not match the successful same-attempt policy")
        lanes[target] = row
        jobs.add(jid)
        artifacts.add(aid)
    require(lanes.keys() == TARGETS.keys(), "qualification needs exactly three native lanes")
    return {
        "schemaVersion": 1, "kind": "platform-release-eligibility", **context,
        "repositoryId": REPO_ID, "workflowRef": WORKFLOW_REF, "policySha256": policy_sha256,
        "source": {"revision": SOURCE, "tree": TREE, "lockSha256": LOCK}, "lanes": lanes,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--target", choices=TARGETS, required=True)
    args = parser.parse_args()
    try:
        collect(args.source.resolve(), args.output.resolve(), args.target, os.environ)
    except (OSError, ValueError) as exc:
        parser.exit(1, f"Platform eligibility blocked: {exc}\n")


if __name__ == "__main__":
    main()
