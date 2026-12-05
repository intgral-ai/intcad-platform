"""Check the resolved Cargo graph and emitted native compile units."""

import json
from pathlib import PurePosixPath
import re

from release_eligibility_policy import inventory_digest
from release_eligibility_results import suite_header


CI_TEST_PROFILE = {
    "test": True, "opt_level": "1", "debuginfo": "line-tables-only",
    "debug_assertions": False, "overflow_checks": True,
}


class BuildEvidenceError(ValueError):
    """Cargo did not supply the build evidence required for the selection."""


def require(condition, reason):
    if not condition:
        raise BuildEvidenceError(reason)


def normalized_closure(raw):
    meta = json.loads(raw)
    require(meta.get("version") == 1 and isinstance(meta.get("resolve"), dict), "missing locked Cargo resolution")
    rows = meta["packages"]
    packages = {p["id"]: p for p in rows}
    members = set(meta["workspace_members"])
    require(len(packages) == len(rows) and members and members <= packages.keys(), "invalid workspace package map")
    keys = {p: (pkg["source"] or "workspace", pkg["name"], pkg["version"]) for p, pkg in packages.items()}
    require(len(set(keys.values())) == len(keys)
            and {p for p, pkg in packages.items() if pkg["source"] is None} == members,
            "ambiguous package identity or non-workspace path dependency")

    nodes = meta["resolve"]["nodes"]
    resolved = {n["id"]: n for n in nodes}
    require(len(resolved) == len(nodes) and members <= resolved.keys() <= packages.keys(),
            "missing or ambiguous resolved package")
    result = {}
    graph = []
    for pid, node in resolved.items():
        features = sorted(set(node["features"]))
        require(len(features) == len(node["features"]), "duplicate resolved feature")
        dependencies = []
        for edge in node["deps"]:
            require(edge["pkg"] in resolved, "unresolved dependency in Cargo graph")
            dependencies.append({
                "name": edge["name"], "package": keys[edge["pkg"]],
                "kinds": sorted(edge["dep_kinds"], key=lambda k: (k["kind"] or "", k["target"] or "")),
            })
        dependencies.sort(key=lambda edge: (edge["name"], edge["package"]))
        result[pid] = {"package": keys[pid], "features": features, "manifest": packages[pid]["manifest_path"]}
        graph.append({"package": keys[pid], "features": features, "dependencies": dependencies})
    graph.sort(key=lambda node: node["package"])
    return result, inventory_digest({"members": sorted(keys[p] for p in members), "graph": graph})


def cargo_messages(raw):
    events, invocations = [], []
    for line in raw.decode("utf-8").splitlines():
        if line.startswith('{"reason":'):
            events.append(json.loads(line))
        elif (command := re.fullmatch(r"\s*Running `(.+)`", line)):
            invocations.append(command[1])
    require([event.get("success") for event in events if event["reason"] == "build-finished"] == [True],
            "missing successful Cargo build event")
    return events, invocations


def flag(command, name, value=None):
    argument = rf"\s+[\"']?{re.escape(value)}[\"']?" if value else ""
    return re.search(rf"(?:^|\s){re.escape(name)}{argument}(?:\s|$)", command) is not None


def compiler(command, tool):
    return re.search(rf"\b{tool}(?:\.exe)?[\"']?\s", command) is not None


def test_units(raw, packages, target, expected_suites, *, previously=None):
    events, invoked = cargo_messages(raw)
    units = {}
    for artifact in (a for a in events if a["reason"] == "compiler-artifact"):
        package = packages.get(artifact["package_id"])
        require(package is not None and set(artifact["features"]) <= set(package["features"]),
                "compiled dependency or feature is outside the locked resolution")
        if not artifact["profile"]["test"] or artifact.get("executable") is None:
            continue
        require(artifact["profile"] == CI_TEST_PROFILE, "test unit differs from the reviewed ci profile")
        item = artifact["target"]
        path = PurePosixPath(item["src_path"].replace("\\", "/"))
        root = PurePosixPath(package["manifest"].replace("\\", "/")).parent
        executable = artifact["executable"].replace("\\", "/")
        stem, n = re.subn(r"-[0-9a-f]{16}(?:\.exe)?$", "", PurePosixPath(executable).name)
        suite = f"{stem} [{path.relative_to(root)}]"
        require(n == 1 and suite not in units, "duplicate or malformed test executable")
        unit = {
            "package": list(package["package"]), "features": sorted(artifact["features"]),
            "profile": artifact["profile"], "executable": executable,
        }
        if artifact["fresh"]:
            require(previously is not None and previously.get(suite) == unit,
                    "cached test executable has no matching measured build context")
        else:
            require(any(compiler(c, "rustc") and flag(c, "--crate-name", item["name"].replace("-", "_"))
                        and flag(c, "--test") and (flag(c, "--target", target)
                        or ("proc-macro" in item["kind"] and not flag(c, "--target")))
                        for c in invoked), "test executable has no matching native rustc invocation")
        units[suite] = unit
    require(units.keys() == expected_suites, "missing or unexpected compiled test suites")
    return units


def rustdoc_units(raw, target, expected_suites, packages=None):
    events, _ = cargo_messages(raw)
    if packages is not None:
        for artifact in (a for a in events if a["reason"] == "compiler-artifact"):
            package = packages.get(artifact["package_id"])
            require(package is not None and set(artifact["features"]) <= set(package["features"]),
                    "doctest dependency or feature is outside the locked resolution")
    units = {}
    suite = None
    for line in raw.decode("utf-8").splitlines():
        if line.lstrip().startswith("Doc-tests "):
            suite = suite_header(line)
        elif (match := re.fullmatch(r"\s*Running `(.+)`", line)) and compiler(match[1], "rustdoc"):
            require(suite is not None and suite not in units and flag(match[1], "--crate-name", suite)
                    and flag(match[1], "--test") and flag(match[1], "--target", target),
                    "rustdoc invocation does not belong to the exact native doc suite")
            units[suite] = inventory_digest(match[1])
    require(units.keys() == expected_suites, "missing or unexpected rustdoc invocations")
    return units


def verify_executed_binaries(raw, units):
    observed = {}
    for line in raw.decode("utf-8").splitlines():
        if (header := re.fullmatch(r"\s*Running (?:unittests )?.+ \((.+)\)", line)):
            suite = suite_header(line)
            require(suite not in observed, "test executable ran more than once")
            observed[suite] = header[1].replace("\\", "/")
    require(observed == {suite: unit["executable"] for suite, unit in units.items()},
            "executed binaries differ from measured builds")
