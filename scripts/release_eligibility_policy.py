"""Verify a native Platform test listing against the reviewed eligibility policy."""

import hashlib
import json
import re


STAGES = {"native-all", "native-ignored", "doc-all", "doc-ignored"}
DISPOSITIONS = {
    "required-supplement", "known-limitation", "manual-measurement", "manual-diagnostic",
    "external-corpus", "native-trash-lane", "child-of-required-case", "documentation-only",
}
SELECTION_STAGES = (
    "compile-native.log",
    "doc-all.log",
    "compile-supplement-boolean.log",
    "compile-supplement-bounds.log",
)
SELECTION_KEYS = {"units", "buildScripts", "rustdoc", "sha256"}
HEX64 = re.compile(r"[0-9a-f]{64}")


class PolicyError(ValueError):
    """The listing or ignored-case disposition does not match policy."""


def require(condition, reason):
    if not condition:
        raise PolicyError(reason)


def inventory_digest(listing):
    payload = json.dumps(listing, ensure_ascii=False, sort_keys=True, separators=(",", ":")) + "\n"
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()


def selection_manifest_pins(policy):
    """Return the exact per-target selection-manifest pins or fail closed."""
    pins = policy.get("selectionManifests")
    targets = policy.get("targets")
    require(isinstance(pins, dict) and isinstance(targets, dict) and set(pins) == set(targets),
            "selection manifest targets differ from policy targets")
    for target, rows in pins.items():
        require(isinstance(rows, dict) and set(rows) == set(SELECTION_STAGES),
                f"{target}: selection manifest stages are incomplete or unexpected")
        for stage, row in rows.items():
            require(isinstance(row, dict) and set(row) == SELECTION_KEYS
                    and all(type(row[key]) is int and row[key] >= 0
                            for key in ("units", "buildScripts", "rustdoc"))
                    and isinstance(row["sha256"], str) and HEX64.fullmatch(row["sha256"]) is not None,
                    f"{target} {stage}: invalid selection manifest pin")
    return pins


def selection_manifest_pin(policy, target):
    pins = selection_manifest_pins(policy)
    require(target in pins, "selection manifest target is missing")
    return pins[target]


def require_selection_manifests(policy, target, summary):
    """Require the recomputed per-stage summary to equal the reviewed pin exactly."""
    pin = selection_manifest_pin(policy, target)
    require(isinstance(summary, dict) and summary == pin,
            "selection manifests differ from policy")
    return pin


def ignored_dispositions(policy, target):
    targets = set(policy["targets"])
    require(target in targets, "unknown disposition target")
    result = {}
    for row in policy["ignored"]:
        stage, suite, case = row["stage"], row["suite"], row["case"]
        applies = row["targets"]
        require(stage in {"native-ignored", "doc-ignored"} and suite and case
                and row["disposition"] in DISPOSITIONS and row["reason"].strip(),
                "invalid ignored disposition")
        require((row["disposition"] == "documentation-only") == (stage == "doc-ignored"),
                "ignored disposition belongs to the wrong stage")
        require(applies == "all" or (isinstance(applies, list) and applies
                and len(applies) == len(set(applies)) and set(applies) <= targets),
                "invalid ignored disposition target")
        if applies == "all" or target in applies:
            identity = (stage, suite, case)
            require(identity not in result, "duplicate ignored disposition")
            result[identity] = row
    return result


def verify_inventory(policy, target, listings, *, native_only=False):
    kinds = ("native",) if native_only else ("native", "doc")
    stages = {f"{kind}-{mode}" for kind in kinds for mode in ("all", "ignored")}
    require(target in policy["targets"] and set(listings) == stages, "incorrect inventory target or stages")
    expected = policy["targets"][target]
    require(set(expected) == STAGES, "incorrect policy stages")
    for stage, suites in listings.items():
        require(suites and all(suite and cases == sorted(set(cases)) for suite, cases in suites.items()),
                f"{stage}: missing suites or duplicate/unsorted cases")
        measured = {
            "suites": len(suites), "cases": sum(map(len, suites.values())), "sha256": inventory_digest(suites),
        }
        require(measured == expected[stage], f"{stage}: inventory identity differs from policy")

    observed = set()
    for kind in kinds:
        all_cases, ignored_cases = listings[kind + "-all"], listings[kind + "-ignored"]
        require(all_cases.keys() == ignored_cases.keys(), f"{kind}: ignored listing lacks exact suites")
        for suite, cases in ignored_cases.items():
            require(set(cases) <= set(all_cases[suite]), f"{kind}: ignored case not in the full inventory")
            observed.update((kind + "-ignored", suite, case.replace("\\", "/") if kind == "doc" else case)
                            for case in cases)
    expected_ignored = {key for key in ignored_dispositions(policy, target) if key[0] in stages}
    require(observed == expected_ignored, "ignored cases and dispositions differ")
