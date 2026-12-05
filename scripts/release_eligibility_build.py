"""Check the resolved Cargo graph and emitted native compile units."""

import json
from pathlib import PurePosixPath
import re
import shlex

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


def windows_args(text):
    """Decode the quoted or bare arguments printed by Cargo on native Windows."""
    token = re.compile(r'(?:"((?:[^"\\]|\\.)*)"|([^" \t]+))(?:[ \t]+|$)')
    args = []
    offset = 0
    while offset < len(text):
        match = token.match(text, offset)
        require(match is not None, "malformed Windows compiler arguments")
        quoted, bare = match.groups()
        args.append(bare if quoted is None else re.sub(r'\\+(?="|$)', lambda m: "\\" * (len(m[0]) // 2), quoted))
        offset = match.end()
    return args


def compiler_argv(command, tool, target):
    # Cargo escapes each argument, but prints the executable path verbatim.
    program = rf"(?:(?:[A-Za-z]:[\\/]|/)(?:[^`]*?[\\/])?)?{re.escape(tool)}(?:\.exe)?"
    match = re.fullmatch(rf"{program} ([-].*)", command)
    if match is None:
        return None
    if target.endswith("-windows-msvc"):
        return windows_args(match[1])
    try:
        return shlex.split(match[1])
    except ValueError as exc:
        raise BuildEvidenceError("malformed POSIX compiler arguments") from exc


def option_indexes(args, name):
    return [i for i, arg in enumerate(args) if arg == name or arg.startswith(name + "=")]


def option_values(args, name):
    values = []
    for index in option_indexes(args, name):
        token = args[index]
        if token == name:
            require(index + 1 < len(args), f"missing argument for {name}")
            values.append(args[index + 1])
        else:
            values.append(token.split("=", 1)[1])
    return values


def flag(args, name, value=None):
    indices = option_indexes(args, name)
    if len(indices) != 1:
        return False
    i, = indices
    if value is None:
        return args[i] == name
    return args[i] == f"{name}={value}" or args[i:i + 2] == [name, value]


def compiler_artifacts(events, packages):
    artifacts = [event for event in events if event["reason"] == "compiler-artifact"]
    for artifact in artifacts:
        package = packages.get(artifact["package_id"])
        require(package is not None and set(artifact["features"]) <= set(package["features"]),
                "compiled dependency or feature is outside the locked resolution")
    paths = {path.replace("\\", "/") for artifact in artifacts for path in artifact["filenames"]}
    return artifacts, paths


def verify_extern_paths(args, paths):
    for operand in option_values(args, "--extern"):
        if operand == "proc_macro":  # Provided by the pinned compiler's sysroot.
            continue
        name, sep, path = operand.partition("=")
        require(name and sep and path.replace("\\", "/") in paths,
                "compiler extern is missing its artifact in this Cargo selection")


def matches_test_codegen(args):
    expected = {"opt-level": ["1"], "debuginfo": ["line-tables-only"],
                "overflow-checks": ["on"], "debug-assertions": []}
    observed = {name: [] for name in expected}
    for index, arg in enumerate(args):
        if arg in {"-C", "--codegen"}:
            value = args[index + 1] if index + 1 < len(args) else ""
        elif arg.startswith("-C"):
            value = arg[2:]
        elif arg.startswith("--codegen="):
            value = arg.removeprefix("--codegen=")
        else:
            continue
        name, _, option = value.partition("=")
        if name in observed:
            observed[name].append(option)
    return observed == expected


def test_units(raw, packages, target, expected_suites, *, previously=None):
    events, invoked = cargo_messages(raw)
    compilers = [args for command in invoked if (args := compiler_argv(command, "rustc", target)) is not None]
    artifacts, paths = compiler_artifacts(events, packages)
    for args in compilers:
        verify_extern_paths(args, paths)
    units = {}
    for artifact in artifacts:
        package = packages[artifact["package_id"]]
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
            require(any(flag(args, "--crate-name", item["name"].replace("-", "_"))
                        and flag(args, "--test") and matches_test_codegen(args) and (flag(args, "--target", target)
                        or ("proc-macro" in item["kind"] and not option_indexes(args, "--target")))
                        for args in compilers), "test executable has no matching native rustc invocation")
        units[suite] = unit
    require(units.keys() == expected_suites, "missing or unexpected compiled test suites")
    return units


def rustdoc_units(raw, target, expected_suites, packages=None, *, test_args=("--format", "pretty")):
    events, _ = cargo_messages(raw)
    artifacts, paths = compiler_artifacts(events, packages if packages is not None else {})
    units = {}
    suite = None
    for line in raw.decode("utf-8").splitlines():
        if line.lstrip().startswith("Doc-tests "):
            suite = suite_header(line)
        elif (match := re.fullmatch(r"\s*Running `(.+)`", line)) and (
                args := compiler_argv(match[1], "rustdoc", target)) is not None:
            host_proc_macro = suite == "solidcraft_derive"
            kind = "proc-macro" if host_proc_macro else "lib"
            target_matches = not option_indexes(args, "--target") if host_proc_macro else flag(args, "--target", target)
            require(suite is not None and suite not in units and flag(args, "--crate-name", suite)
                    and flag(args, "--test") and flag(args, "--crate-type", kind) and target_matches,
                    "rustdoc invocation does not belong to the exact native doc suite")
            features = []
            if packages is not None:
                compiled = [unit for unit in artifacts if unit["target"]["name"] == suite
                            and unit["target"]["kind"] == [kind] and not unit["profile"]["test"]
                            and packages[unit["package_id"]]["package"][0] == "workspace"]
                require(len(compiled) == 1, "doctest has no unique workspace library artifact")
                features = compiled[0]["features"]
            require(sorted(option_values(args, "--cfg")) == sorted(f'feature="{x}"' for x in features)
                    and tuple(option_values(args, "--test-args")) == test_args,
                    "rustdoc cfg or test selection differs from the reviewed command")
            verify_extern_paths(args, paths)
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
