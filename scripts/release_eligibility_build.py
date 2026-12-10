"""Check the resolved Cargo graph and emitted native compile units."""

from collections import defaultdict
import json
import ntpath
from pathlib import PurePosixPath, PureWindowsPath
import posixpath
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
        result[pid] = {"package": keys[pid], "features": features, "manifest": packages[pid]["manifest_path"],
                       "targets": packages[pid].get("targets")}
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


def compiler_argv(command, tool, target, *, program=None):
    # Cargo escapes each argument, but prints the executable path verbatim.
    windows = target.endswith("-windows-msvc")
    if program is not None:
        executable = re.escape(program)
    else:
        # Legacy suite checks do not yet supply a pinned executable path.
        directory = r"[A-Za-z]:[\\/](?:[^:`\"\t]*?[\\/])?" if windows else r"/(?:[^\s`]*?/)?"
        executable = rf"(?:{directory})?{re.escape(tool)}(?:\.exe)?"
    match = re.fullmatch(rf"{executable}(?: (.*))?", command)
    if match is None:
        return None
    text = match[1] or ""
    if windows:
        return windows_args(text)
    try:
        return shlex.split(text)
    except ValueError as exc:
        raise BuildEvidenceError("malformed POSIX compiler arguments") from exc


def pinned_compiler_argv(command, tool, target, program):
    args = compiler_argv(command, tool, target, program=program)
    if args is None:
        # Cargo prints program paths verbatim, including relative paths and spaces.
        # This broad recognizer never supplies evidence.
        require(re.search(rf"""(?:^|[/\\\s'"]){tool}(?:\.exe)?(?=$|[\s'"])""", command, re.IGNORECASE)
                is None, f"unexpected unpinned {tool} invocation")
    return args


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


def _codegen_options(args):
    for index, arg in enumerate(args):
        if arg in {"-C", "--codegen"}:
            value = args[index + 1] if index + 1 < len(args) else ""
        elif arg.startswith("-C"):
            value = arg[2:]
        elif arg.startswith("--codegen="):
            value = arg.removeprefix("--codegen=")
        else:
            continue
        yield value


def _compile_path(text, windows, *, root=None):
    # These are paths on the recording runner, not on the machine replaying the log.
    text = str(text)
    require(text and "\0" not in text, "empty or invalid Cargo compiler path")
    if windows:
        path_type, normalize = PureWindowsPath, ntpath.normpath
        path = path_type(text)
        require(not path.anchor or re.fullmatch(r"[A-Za-z]:", path.drive),
                f"unsupported Windows drive path: {text}")
        # Refuse Win32 names that can alias other files after trimming or ADS lookup.
        components = path.parts[1:] if path.anchor else path.parts
        require(all(part == ".." or not (part.endswith((".", " ")) or re.search(r'[<>:"|?*]', part))
                    for part in components),
                f"ambiguous Windows path component: {text}")
    else:
        path_type, normalize = PurePosixPath, posixpath.normpath
        require("\\" not in text, f"unsupported POSIX compiler path: {text}")
        # Linux and macOS resolve repeated leading slashes as a single root.
        path = path_type("/" + text.lstrip("/") if text.startswith("/") else text)
    if root is not None and not path.anchor:
        path = root / path
    require(path.is_absolute(), f"expected absolute Cargo compiler path: {text}")
    return path_type(normalize(str(path)))


def _compile_invocation(args, windows, workspace):
    # Cargo's verbose compile lines start with these three arguments in order.
    # Do not look for a source by scanning arbitrary option operands for ".rs".
    require(len(args) >= 4 and args[0] == "--crate-name" and flag(args, "--crate-name", args[1])
            and args[2].startswith("--edition=") and args[3].endswith(".rs") and not args[3].startswith(("-", "@")),
            "unsupported Cargo rustc command prefix")
    require(not any(arg.startswith("@") for arg in args), "unsupported rustc response-file argument")
    directories = option_values(args, "--out-dir")
    suffixes = [value.removeprefix("extra-filename=") for value in _codegen_options(args)
                if value.startswith("extra-filename=")]
    require(len(directories) == 1 and len(suffixes) == 1 and re.fullmatch(r"-[0-9a-f]{16}", suffixes[0]),
            "rustc invocation needs one output directory and extra-filename suffix")
    key = (args[1], _compile_path(args[3], windows, root=workspace),
           _compile_path(directories[0], windows), tuple(option_values(args, "--target")))
    return key, suffixes[0]


def _validate_artifact_fields(record, section, **fields):
    require(isinstance(record, dict) and record.keys() == fields.keys(),
            f"unexpected fields in Cargo compiler artifact {section}")
    for key, expected in fields.items():
        allowed = expected if isinstance(expected, tuple) else (expected,)
        # In JSON a boolean is not a number, even though bool subclasses int.
        require(type(record[key]) in allowed, f"invalid Cargo compiler artifact {section}.{key} type")


def _validate_compile_artifact(event):
    # This is the observed Cargo artifact shape. Nullable fields still appear
    # in the event; unmeasured provider fields are not part of the registry.
    _validate_artifact_fields(
        event, "event", reason=str, package_id=str, manifest_path=str, target=dict, profile=dict,
        features=list, filenames=list, executable=(str, type(None)), fresh=bool,
    )
    item, profile = event["target"], event["profile"]
    _validate_artifact_fields(
        item, "target", kind=list, crate_types=list, name=str, src_path=str, edition=str,
        doc=bool, doctest=bool, test=bool,
    )
    _validate_artifact_fields(
        profile, "profile", opt_level=str, debuginfo=(int, str),
        debug_assertions=bool, overflow_checks=bool, test=bool,
    )
    require(re.fullmatch(r"[\w-]+", item["name"], re.ASCII) and item["src_path"]
            and len(item["kind"]) == 1 and item["kind"][0] in ("lib", "test", "proc-macro", "custom-build")
            and item["crate_types"] and all(isinstance(crate, str) and crate for crate in item["crate_types"]),
            "invalid Cargo compiler artifact target")
    require((item["kind"] != ["test"] or profile["test"])
            and (item["kind"] != ["custom-build"] or not profile["test"]),
            "invalid Cargo compiler artifact test profile")
    require(event["package_id"] and event["manifest_path"]
            and all(isinstance(feature, str) for feature in event["features"]),
            "invalid Cargo compiler artifact package, manifest, or features")
    require(event["filenames"] and all(isinstance(name, str) and name for name in event["filenames"]),
            "compiler artifact has no output filenames or invalid filenames")


def _compile_output_names(crate, suffix, kind, test, runner):
    if kind == "custom-build":
        if runner == "windows-msvc":
            return {"build-script-build.exe", "build_script_build.pdb"}
        return {"build-script-build"}
    if test:
        endings = {"linux-gnu": ("",), "apple-darwin": ("", ".dSYM"), "windows-msvc": (".exe", ".pdb")}
        return {crate + suffix + ending for ending in endings[runner]}
    if kind == "proc-macro":
        if runner == "windows-msvc":
            return {crate + suffix + ending for ending in (".dll", ".dll.lib", ".dll.exp", ".pdb")}
        endings = (".dylib", ".dylib.dSYM") if runner == "apple-darwin" else (".so",)
        return {"lib" + crate + suffix + ending for ending in endings}
    return {"lib" + crate + suffix + ending for ending in (".rlib", ".rmeta")}


def observe_compile_units(raw, packages, target, *, earlier=None, workspace_root, target_root, rustc_path):
    """Map sorted tuples of slash-normalized output paths to ``event`` and ``argv``.

    Pass the runner's isolated Cargo target root and exact displayed rustc path.
    ``earlier`` is a registry from previous observations on the same runner.
    Its entries may supply argv for identical fresh events, not selection members.
    """
    events, commands = cargo_messages(raw)
    for event in events:
        if event["reason"] == "compiler-artifact":
            _validate_compile_artifact(event)
    artifacts, paths = compiler_artifacts(events, packages)
    match = re.fullmatch(r"[a-z0-9_-]+-(linux-gnu|apple-darwin|windows-msvc)", target)
    require(match is not None, f"unsupported Cargo compile target: {target}")
    runner = match[1]
    windows = runner == "windows-msvc"
    workspace = _compile_path(workspace_root, windows)
    root = _compile_path(target_root, windows)
    program = str(rustc_path)
    require(_compile_path(program, windows).name == ("rustc.exe" if windows else "rustc"),
            "expected an absolute pinned rustc path")

    invoked = defaultdict(list)
    for index, command in enumerate(commands):
        args = pinned_compiler_argv(command, "rustc", target, program)
        if args is None:
            continue
        key, suffix = _compile_invocation(args, windows, workspace)
        invoked[key].append((index, args, suffix))

    output_sets = {}
    claimed_paths = set()
    for event in artifacts:
        require(event["manifest_path"] == packages[event["package_id"]]["manifest"],
                "compiler artifact manifest differs from locked Cargo metadata")
        outputs = {_compile_path(path, windows) for path in event["filenames"]}
        require(event["executable"] is None or event["executable"] in event["filenames"],
                "compiler artifact executable is not among its measured outputs")
        require(len(outputs) == len(event["filenames"]) and claimed_paths.isdisjoint(outputs),
                f"duplicate or overlapping compiler artifact outputs: {event['filenames']}")
        claimed_paths.update(outputs)
        filenames = tuple(sorted(path.as_posix() for path in outputs))
        output_sets[filenames] = (event, outputs)

    observations = {}
    consumed = set()
    for filenames, (event, outputs) in output_sets.items():
        item = event["target"]
        crate = item["name"].replace("-", "_")
        source = _compile_path(item["src_path"], windows)
        directories = {path.parent for path in outputs}
        require(len(directories) == 1, f"compiler artifact outputs span multiple directories: {filenames}")
        directory, = directories
        kind, = item["kind"]
        if kind == "custom-build":
            require(item["name"] == "build-script-build" and directory.parent == root / "ci" / "build",
                    f"unsupported Cargo build-script output: {filenames}")
            native = False
        else:
            native = directory == root / target / "ci" / "deps"
            require((native and kind != "proc-macro") or directory == root / "ci" / "deps",
                    f"unsupported Cargo compile output placement: {filenames}")
        key = (crate, source, directory, (target,) if native else ())
        names = {path.name for path in outputs}
        if kind == "custom-build":
            primary = "build-script-build.exe" if windows else "build-script-build"
            require(primary in names, f"Cargo build-script output is missing its executable: {filenames}")
        test = event["profile"]["test"]

        measured = {name: value for name, value in event.items() if name != "fresh"}
        if event["fresh"]:
            prior = earlier.get(filenames) if earlier is not None else None
            # Python compares True == 1; Cargo's JSON event distinguishes them.
            require(prior is not None and json.dumps(prior["event"], sort_keys=True)
                    == json.dumps(measured, sort_keys=True),
                    f"cached artifact has no identical earlier measurement: {filenames}")
            args = prior["argv"]
            prior_key, suffix = _compile_invocation(args, windows, workspace)
            require(prior_key == key and names <= _compile_output_names(crate, suffix, kind, test, runner),
                    f"cached artifact differs from the earlier rustc invocation: {filenames}")
        else:
            matches = [(index, args) for index, args, suffix in invoked[key]
                       if names <= _compile_output_names(crate, suffix, kind, test, runner)]
            require(matches, f"no matching rustc invocation for compiler artifact: {filenames}")
            require(len(matches) == 1, f"multiple matching rustc invocations for compiler artifact: {filenames}")
            (index, args), = matches
            require(index not in consumed, f"rustc invocation matched multiple compiler artifacts: {filenames}")
            consumed.add(index)
        verify_extern_paths(args, paths)
        observations[filenames] = {"event": measured, "argv": args}

    for candidates in invoked.values():
        for index, args, _ in candidates:
            require(index in consumed, f"orphan rustc invocation: {args[1]} {args[3]}")
    require(observations, "no compiler artifacts in Cargo selection")
    return observations


def validate_compile_sources(observations, packages, target, *, workspace_root, cargo_home):
    """Bind observed unit sources to their package and Cargo's resolved target metadata."""
    windows = target.endswith("-windows-msvc")
    workspace = _compile_path(workspace_root, windows)
    home = _compile_path(cargo_home, windows)
    for observation in observations.values():
        event = observation["event"]
        package = packages[event["package_id"]]
        origin = package["package"][0]
        if origin == "workspace":
            allowed = workspace
        elif origin.startswith(("registry+", "sparse+")):
            allowed = home / "registry" / "src"
        elif origin.startswith("git+"):
            allowed = home / "git" / "checkouts"
        else:
            raise BuildEvidenceError(f"unsupported source origin for Cargo package: {event['package_id']}")
        item = event["target"]
        source = _compile_path(item["src_path"], windows)
        package_root = _compile_path(package["manifest"], windows).parent
        require(package_root.is_relative_to(allowed) and source != package_root and source.is_relative_to(package_root),
                f"compile unit is outside its package source subtree: {event['package_id']} {source}")
        targets = package["targets"]
        require(isinstance(targets, list) and sum(
            isinstance(entry, dict) and entry.get("name") == item["name"] and entry.get("kind") == item["kind"]
            and isinstance(entry.get("src_path"), str) and _compile_path(entry["src_path"], windows) == source
            for entry in targets
        ) == 1, f"compile unit does not match a unique locked Cargo target: {event['package_id']} {item['name']}")


def matches_test_codegen(args):
    expected = {"opt-level": ["1"], "debuginfo": ["line-tables-only"],
                "overflow-checks": ["on"], "debug-assertions": []}
    observed = {name: [] for name in expected}
    for value in _codegen_options(args):
        name, _, option = value.partition("=")
        if name in observed:
            observed[name].append(option)
    return observed == expected


def test_units(raw, packages, target, expected_suites, *, previously=None, observations=None):
    units = compiled_test_units(raw, packages, target, previously=previously, observations=observations)
    require(units.keys() == expected_suites, "missing or unexpected compiled test suites")
    return units


def compiled_test_units(raw, packages, target, *, previously=None, observations=None):
    events, invoked = cargo_messages(raw)
    compilers = ([args for command in invoked if (args := compiler_argv(command, "rustc", target)) is not None]
                 if observations is None else [])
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
        if observations is not None:
            key = tuple(sorted(_compile_path(name, target.endswith("-windows-msvc")).as_posix()
                               for name in artifact["filenames"]))
            measured_compilers = [observations[key]["argv"]]
        elif artifact["fresh"]:
            require(previously is not None and previously.get(suite) == unit,
                     "cached test executable has no matching measured build context")
            measured_compilers = None
        else:
            measured_compilers = compilers
        if measured_compilers is not None:
            require(any(flag(args, "--crate-name", item["name"].replace("-", "_"))
                         and flag(args, "--test") and matches_test_codegen(args) and (flag(args, "--target", target)
                         or ("proc-macro" in item["kind"] and not option_indexes(args, "--target")))
                         for args in measured_compilers), "test executable has no matching native rustc invocation")
        units[suite] = unit
    return units


def rustdoc_units(raw, target, expected_suites, packages=None, *, test_args=("--format", "pretty"),
                  rustdoc_path=None, workspace_root=None):
    """Return each suite's decoded argv split around the approved libtest argument block."""
    events, _ = cargo_messages(raw)
    artifacts, paths = compiler_artifacts(events, packages if packages is not None else {})
    units = {}
    suite = None
    for line in raw.decode("utf-8").splitlines():
        if line.lstrip().startswith("Doc-tests "):
            suite = suite_header(line)
        elif match := re.fullmatch(r"\s*Running `(.+)`", line):
            args = (compiler_argv(match[1], "rustdoc", target) if rustdoc_path is None
                    else pinned_compiler_argv(match[1], "rustdoc", target, rustdoc_path))
            if args is None:
                continue
            if rustdoc_path is not None:
                require(not any(arg.startswith("@") for arg in args), "unsupported rustdoc response-file argument")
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
                if workspace_root is not None:
                    windows = target.endswith("-windows-msvc")
                    workspace = _compile_path(workspace_root, windows)
                    test_file = args[args.index("--test") + 1:][:1]
                    run_dirs = option_values(args, "--test-run-directory")
                    require(len(test_file) == 1 and not test_file[0].startswith("-")
                            and _compile_path(test_file[0], windows, root=workspace)
                            == _compile_path(compiled[0]["target"]["src_path"], windows)
                            and len(run_dirs) == 1 and _compile_path(run_dirs[0], windows)
                            == _compile_path(compiled[0]["manifest_path"], windows).parent,
                            "rustdoc source or test directory differs from the workspace library artifact")
            require(sorted(option_values(args, "--cfg")) == sorted(f'feature="{x}"' for x in features)
                    and tuple(option_values(args, "--test-args")) == test_args,
                    "rustdoc cfg or test selection differs from the reviewed command")
            verify_extern_paths(args, paths)
            indexes = option_indexes(args, "--test-args")
            if indexes:
                ends = [i + (2 if args[i] == "--test-args" else 1) for i in indexes]
                require(ends[:-1] == indexes[1:], "rustdoc test arguments do not form one contiguous block")
                units[suite] = (args[:indexes[0]], args[ends[-1]:])
            else:
                units[suite] = (args, [])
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
