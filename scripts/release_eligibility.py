"""Collect and reconcile release-eligibility evidence for the pinned Platform source."""

import argparse
from enum import Enum
from hashlib import sha256
from io import BytesIO
import json
import os
from pathlib import Path, PurePosixPath, PureWindowsPath
import platform
import re
import stat

from eligibility_bounded_io import OutputLimitError, run_bounded
from release_eligibility_build import (
    BuildEvidenceError, cargo_messages, normalized_closure, observe_compile_units, rustdoc_units, test_units,
    validate_compile_sources, verify_executed_binaries,
)
from release_eligibility_policy import (
    ignored_dispositions, inventory_digest, require_selection_manifests, selection_manifest_pins,
    verify_inventory,
)
from release_eligibility_results import reconcile_results, suite_header, verify_supplement
from release_test_inventory import (
    LOCK, RUST, RUST_COMMIT, SOURCE, TARGETS, TREE, check_runtime, check_source, query, source_facts, stages,
)


REPO_ID = 1472230006
EVIDENCE_LIMIT = 64 * 1024 * 1024
WORKFLOW_REF = "intgral-ai/intcad-platform/.github/workflows/release-eligibility.yml@refs/heads/main"
PATH_PROOF_PREFIX = "Platform compile paths: "
OUTPUT_NAME = "platform-regression"
SOURCE_NAME = "platform-source"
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


class CommandExitError(EligibilityError):
    """A captured command returned a nonzero exit status."""


class Stage(Enum):
    """Only these fixed labels may appear in progress and failure diagnostics."""

    INPUT_PREFLIGHT = "input-preflight"
    CONTROLLER_PREFLIGHT = "controller-preflight"
    SOURCE_PREFLIGHT = "source-preflight"
    TOOL_PREFLIGHT = "tool-preflight"
    FETCH = "command:fetch.log"
    METADATA = "command:metadata.json"
    COMPILE_NATIVE = "command:compile-native.log"
    NATIVE_ALL = "command:native-all.log"
    NATIVE_IGNORED = "command:native-ignored.log"
    NATIVE_RESULTS = "command:native-results.log"
    DOC_ALL = "command:doc-all.log"
    DOC_IGNORED = "command:doc-ignored.log"
    DOC_RESULTS = "command:doc-results.log"
    COMPILE_SUPPLEMENT_BOOLEAN = "command:compile-supplement-boolean.log"
    SUPPLEMENT_BOOLEAN = "command:supplement-boolean.log"
    COMPILE_SUPPLEMENT_BOUNDS = "command:compile-supplement-bounds.log"
    SUPPLEMENT_BOUNDS = "command:supplement-bounds.log"
    NATIVE_INVENTORY = "native-inventory"
    FULL_INVENTORY = "full-inventory"
    POST_SOURCE = "post-source"
    RECONCILE = "reconcile"
    RECONCILE_CLOSURE = "reconcile-closure"
    RECONCILE_COMPILE = "reconcile-compile"
    RECONCILE_EXECUTION = "reconcile-execution"
    RECONCILE_MANIFESTS = "reconcile-manifests"
    BUDGET = "budget"
    PUBLISH = "publish"


class FailureReason(Enum):
    COMMAND_EXIT = "command-exit"
    OUTPUT_LIMIT = "output-limit"


def ignore_stage(_stage: Stage) -> None:
    pass


def require(condition, reason):
    if not condition:
        raise EligibilityError(reason)


def commands(target):
    require(target in TARGETS, "unsupported qualification target")
    setup = stages(target)
    order = dict(setup[:2])
    base = ("cargo", "test", "--locked", "--offline", "--profile", "ci")
    native = ("--workspace", "--lib", "--tests", "--target", target)
    docs = ("--workspace", "--doc", "--target", target)
    messages = "--message-format=json-render-diagnostics"
    verbose = ("--verbose", messages)
    order["compile-native.log"] = (*base, *native, "--no-run", *verbose)
    for kind, selection in (("native", native), ("doc", docs)):
        options = verbose if kind == "doc" else (messages,)
        for file, command in setup[2:]:
            if file.startswith(kind + "-"):
                marker = command.index("--")
                order[file] = (*command[:marker], *options, *command[marker:])
        order[f"{kind}-results.log"] = (*base, *selection, "--no-fail-fast",
                                       *options, "--", "--format", "pretty")
    for file, (_, case, selection) in SUPPLEMENTS.items():
        order["compile-" + file] = (*base, *selection, "--target", target, "--no-run", *verbose)
        order[file] = (*base, *selection, "--target", target, messages, "--", case, "--ignored", "--exact")
    return order


def evidence_members(target):
    return set(commands(target)) | {"metadata.stderr.log"}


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


def read_listings(read, *, native_only=False):
    return {f"{kind}-{mode}": parse_listing(read(f"{kind}-{mode}.log"))
            for kind in (("native",) if native_only else ("native", "doc")) for mode in ("all", "ignored")}


def runner_path(text, target):
    windows = target.endswith("-windows-msvc")
    require(isinstance(text, str) and not re.search(r"[\x00-\x1f\x7f`]", text), "invalid native runner path")
    path = PureWindowsPath(text) if windows else PurePosixPath(text)
    require(path.is_absolute() and text in (str(path), path.as_posix()) and ".." not in path.parts
            and (bool(re.fullmatch(r"[A-Za-z]:", path.drive)) if windows
                 else path.anchor == "/" and "\\" not in text)
            and (not windows or all(not re.search(r'[<>:"|?*]|[. ]$', part) for part in path.parts[1:])),
            "expected canonical absolute native runner path")
    return path


def validate_recording_paths(paths, target, *, output_name=OUTPUT_NAME):
    fields = {"workspace", "runnerTemp", "source", "target", "cargoHome", "rustc", "rustdoc"}
    require(isinstance(paths, dict) and paths.keys() == fields, "missing native recording paths")
    p = {name: runner_path(text, target) for name, text in paths.items()}
    require(not p["workspace"].is_relative_to(p["runnerTemp"]) and not p["runnerTemp"].is_relative_to(p["workspace"])
            and p["source"] == p["workspace"] / SOURCE_NAME
            and p["target"] == p["runnerTemp"] / (output_name + "-target")
            and p["cargoHome"] == p["runnerTemp"] / (output_name + "-cargo"),
            "native recording paths do not match the fixed controller layout")
    ext = ".exe" if target.endswith("-windows-msvc") else ""
    bin_dir = p["rustc"].parent
    require(p["rustc"] == bin_dir / ("rustc" + ext) and p["rustdoc"] == bin_dir / ("rustdoc" + ext)
            and bin_dir.name == "bin" and bin_dir.parent.name == f"{RUST}-{target}"
            and bin_dir.parent.parent.name == "toolchains"
            and not any(bin_dir.is_relative_to(p[name]) for name in ("workspace", "runnerTemp")),
            "compiler paths are not from the same pinned rustup toolchain")
    return p


def path_proof(paths):
    return PATH_PROOF_PREFIX + json.dumps(paths, sort_keys=True, separators=(",", ":"))


def validate_tool_versions(tools, target):
    require(tools["cargo"].split()[:2] == ["cargo", RUST], "native cargo toolchain differs")
    for name in ("rustc", "rustdoc"):
        lines = tools[name].splitlines()
        fields = [line for line in lines if line.startswith(("host:", "release:", "commit-hash:"))]
        require(bool(lines) and lines[0].split()[:2] == [name, RUST]
                and sorted(fields) == sorted((f"host: {target}", f"release: {RUST}", f"commit-hash: {RUST_COMMIT}")),
                f"native {name} toolchain differs")


def validate_metadata_paths(raw, packages, target, paths, *, output_name=OUTPUT_NAME):
    roots = validate_recording_paths(paths, target, output_name=output_name)
    meta = json.loads(raw)
    require(all(runner_path(meta.get(key), target) == roots[root] for key, root in (
        ("workspace_root", "source"), ("target_directory", "target"), ("build_directory", "target"),
    )), "Cargo metadata roots differ from the recorded controller paths")
    for package in packages.values():
        manifest = runner_path(package["manifest"], target)
        root = roots["source" if package["package"][0] == "workspace" else "cargoHome"]
        require(manifest.name == "Cargo.toml" and manifest != root and manifest.is_relative_to(root),
                "Cargo package manifest is outside the recorded checkout or Cargo home")


def observe_selection(file, raw, packages, target, paths, registry):
    try:
        selection = observe_compile_units(raw, packages, target, earlier=registry,
                                          workspace_root=paths["source"], target_root=paths["target"],
                                          rustc_path=paths["rustc"])
        validate_compile_sources(selection, packages, target, workspace_root=paths["source"],
                                 cargo_home=paths["cargoHome"])
        events, _ = cargo_messages(raw)
        reused = sum(event["fresh"] for event in events if event["reason"] == "compiler-artifact")
    except BuildEvidenceError as exc:
        raise BuildEvidenceError(f"{file}: {exc}") from exc
    return selection, {"stage": file, "units": len(selection), "reused": reused,
                       "sha256": inventory_digest(sorted(selection.items()))}


def replay_compile_selections(target, read, packages, paths):
    """Replay in the controller's Cargo order, retaining argv only within this lane."""
    registry, observed, summaries = {}, {}, []
    measured = {"compile-native.log", "doc-all.log", *("compile-" + file for file in SUPPLEMENTS)}
    reuse_of = {
        **{file: "compile-native.log" for file in ("native-all.log", "native-ignored.log", "native-results.log")},
        "doc-ignored.log": "doc-all.log", "doc-results.log": "doc-all.log",
        **{file: "compile-" + file for file in SUPPLEMENTS},
    }
    for file in commands(target):
        if file in ("fetch.log", "metadata.json"):
            continue
        if file not in measured and reuse_of.get(file) not in observed:
            raise BuildEvidenceError(f"{file}: missing preceding measured Cargo selection")
        selection, summary = observe_selection(file, read(file), packages, target, paths, registry)
        if file in reuse_of and (selection != observed[reuse_of[file]] or summary["reused"] != len(selection)):
            raise BuildEvidenceError(f"{file}: Cargo selection rebuilt or changed measured compile units")
        if file in measured:
            observed[file] = selection
            registry.update(selection)
        summaries.append(summary)
    return observed, summaries


def reconcile(policy, target, read, paths, tools, *, enter_stage=ignore_stage):
    listings = read_listings(read)
    verify_inventory(policy, target, listings)
    rows = ignored_dispositions(policy, target)
    mandatory = {(suite, case) for (_, suite, case), row in rows.items() if row["disposition"] == "required-supplement"}
    require(mandatory == {(suite, case) for suite, case, _ in SUPPLEMENTS.values()},
            "required supplements do not match the reviewed scope")
    outcomes = {kind: reconcile_results(listings[kind + "-all"], listings[kind + "-ignored"],
                                        read(kind + "-results.log")) for kind in ("native", "doc")}
    enter_stage(Stage.RECONCILE_CLOSURE)
    metadata = read("metadata.json")
    packages, graph = normalized_closure(metadata)
    require(graph == policy["dependencyContexts"][target], "locked Cargo closure differs from policy")
    validate_metadata_paths(metadata, packages, target, paths)
    enter_stage(Stage.RECONCILE_COMPILE)
    observations, summaries = replay_compile_selections(target, read, packages, paths)
    enter_stage(Stage.RECONCILE_EXECUTION)
    native = test_units(read("compile-native.log"), packages, target, listings["native-all"].keys(),
                        observations=observations["compile-native.log"])
    for file in ("native-all.log", "native-ignored.log", "native-results.log"):
        verify_executed_binaries(read(file), native)
    doc_inputs = None
    for kind, args in (("all", ("--list",)), ("ignored", ("--list", "--ignored")),
                       ("results", ("--format", "pretty"))):
        file = f"doc-{kind}.log"
        inputs = rustdoc_units(read(file), target, listings["doc-all"].keys(), packages,
                               test_args=args, rustdoc_path=paths["rustdoc"], workspace_root=paths["source"])
        if doc_inputs is None:
            doc_inputs = inputs
        elif inputs != doc_inputs:
            changed = ", ".join(sorted(suite for suite in inputs if inputs[suite] != doc_inputs[suite]))
            raise BuildEvidenceError(f"{file}: rustdoc inputs differ from doc-all.log: {changed}")
    docs = {suite: inventory_digest(argv) for suite, argv in doc_inputs.items()}
    recovery = outcomes["native"].get(RECOVERY_SUITE, {})
    require(all(recovery.get(case) == "passed" for case in RECOVERY_PARENTS),
            "recovery subprocess evidence is missing")
    contexts = {}
    for file, (suite, case, selection) in SUPPLEMENTS.items():
        compiled = test_units(read("compile-" + file), packages, target, {suite},
                              observations=observations["compile-" + file])
        require(compiled[suite]["package"][:2] == ["workspace", selection[1]],
                "supplement executable is not from the reviewed package")
        verify_executed_binaries(read(file), compiled)
        verify_supplement(suite, case, read(file))
        contexts[file] = compiled
    enter_stage(Stage.RECONCILE_MANIFESTS)
    # Imported here because the manifest module imports this module's selection
    # replay helpers; the policy pin must use the same independent normalization.
    from release_eligibility_manifest import (
        LANE_KIND, LANE_OUTPUT_NAME, SELECTION_MEMBERS, canonical_manifests, manifest_summary,
    )
    manifests = canonical_manifests(
        {"schemaVersion": 1, "kind": LANE_KIND, "target": target, "profile": "ci",
         "source": policy["source"], "paths": paths, "tools": tools,
         "measured": {"buildContext": {"lockedClosureSha256": graph}}},
        {name: read(name) for name in SELECTION_MEMBERS},
        kind=LANE_KIND, output_name=LANE_OUTPUT_NAME,
    )
    selection_manifests = manifest_summary(target, manifests)["selectionManifests"]
    require_selection_manifests(policy, target, selection_manifests)
    return {
        "outcomes": outcomes,
        "buildContext": {"lockedClosureSha256": graph, "native": native, "docs": docs, "supplements": contexts,
                         "compileSelections": summaries},
        "selectionManifests": selection_manifests,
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
    require(policy.get("schemaVersion") == 1 and policy.get("policyVersion") == "platform-native-regression-v2"
            and policy.get("source") == {"revision": SOURCE, "tree": TREE, "lockSha256": LOCK},
            "policy schema or source pin mismatch")
    require(isinstance(policy.get("targets"), dict) and set(policy["targets"]) == set(TARGETS),
            "policy target set differs from the reviewed native targets")
    selection_manifest_pins(policy)
    return policy, sha256(raw).hexdigest()


def capture(command, source, env, name, *, limit):
    # Keep evidence in controller memory. In particular, do not reopen paths
    # after Cargo/build scripts/tests have run.
    stdout = BytesIO()
    stderr = BytesIO() if name == "metadata.json" else stdout
    code = run_bounded(command, stdout=stdout, stderr=stderr, limit=limit, cwd=source, env=env)
    if code != 0:
        raise CommandExitError(f"{name} failed with exit {code}")
    files = {name: stdout.getvalue()}
    if stderr is not stdout:
        files["metadata.stderr.log"] = stderr.getvalue()
    return files


def is_reparse(info):
    return bool(getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT)


def publish(output, files):
    # Refuse ANY prior occupant, including an empty directory or reparse point.
    # Exclusive writes do not follow an existing link at a member path.
    output.mkdir(mode=0o700)
    for name, raw in sorted(files.items()):
        with (output / name).open("xb") as stream:
            stream.write(raw)
    directory = output.lstat()
    require(stat.S_ISDIR(directory.st_mode) and not is_reparse(directory),
            "native publish path is not a plain directory")
    entries = {path.name: path.lstat() for path in output.iterdir()}
    require(entries.keys() == files.keys() and all(
        stat.S_ISREG(entry.st_mode) and entry.st_nlink == 1 and not is_reparse(entry)
        and entry.st_size == len(files[name]) for name, entry in entries.items()
    ), "native publish members are not the exact regular file set")


def check_build_environment(env):
    for key in env:
        name = key.upper()
        if name == "CARGO_HOME":
            continue  # Always replaced with a newly created directory.
        require(not (name.startswith(("CARGO_", "RUSTC_", "RUSTDOC_"))
                     or name in {"CARGO", "RUSTC", "RUSTDOC", "RUSTFLAGS", "RUSTDOCFLAGS"}),
                f"unexpected compiler or Cargo override: {name}")


def collect(source, output, target, env, *, enter_stage=ignore_stage):
    enter_stage(Stage.CONTROLLER_PREFLIGHT)
    control = Path(__file__).resolve().parent.parent
    context = check_controller(env, query(control, "git", "rev-parse", "HEAD"))
    policy, pin = read_policy(control)
    enter_stage(Stage.SOURCE_PREFLIGHT)
    check_source(*source_facts(source))
    enter_stage(Stage.TOOL_PREFLIGHT)
    check_build_environment(env)
    workspace, runner_temp = (Path(env.get(name, "")) for name in ("GITHUB_WORKSPACE", "RUNNER_TEMP"))
    require(workspace.is_absolute() and runner_temp.is_absolute() and workspace.resolve() == control
            and env.get("RUSTUP_TOOLCHAIN") == RUST, "expected the fixed native runner roots and rustup toolchain")
    runner_temp = runner_temp.resolve()
    require(source == control / SOURCE_NAME and output == runner_temp / OUTPUT_NAME,
            "source or output differs from the fixed controller paths")
    home, build = (output.with_name(output.name + "-cargo"), output.with_name(output.name + "-target"))
    programs = {name: query(source, "rustup", "which", "--toolchain", RUST, name) for name in ("rustc", "rustdoc")}
    paths = {"workspace": str(control), "runnerTemp": str(runner_temp), "source": str(source),
             "cargoHome": str(home), "target": str(build), **programs}
    validate_recording_paths(paths, target)
    rustc, cargo, rustdoc = (query(source, programs["rustc"], "-vV"), query(source, "cargo", "--version"),
                            query(source, programs["rustdoc"], "-vV"))
    tools = {"rustc": rustc, "cargo": cargo, "rustdoc": rustdoc}
    validate_tool_versions(tools, target)
    distro = platform.freedesktop_os_release() if platform.system() == "Linux" else {}
    check_runtime(env, target, rustc, cargo, rustdoc, distro.get("ID"), distro.get("VERSION_ID"))
    home.mkdir()
    build.mkdir()
    child = dict(env, CARGO_HOME=str(home), CARGO_TARGET_DIR=str(build), CARGO_TERM_COLOR="never",
                 RUSTC=programs["rustc"], RUSTDOC=programs["rustdoc"], LC_ALL="C", LANG="C")
    # Cargo's display uses its POSIX argument quoting on Windows if MSYSTEM exists.
    # Use the native Windows display format for independent readback.
    if target.endswith("-windows-msvc"):
        child.pop("MSYSTEM", None)
    files = {}
    read = files.__getitem__
    plan = commands(target)
    for file, command in plan.items():
        if file == "native-results.log":
            enter_stage(Stage.NATIVE_INVENTORY)
            verify_inventory(policy, target, read_listings(read, native_only=True), native_only=True)
        elif file == "doc-results.log":
            enter_stage(Stage.FULL_INVENTORY)
            verify_inventory(policy, target, read_listings(read))
        enter_stage(Stage(f"command:{file}"))
        remaining = EVIDENCE_LIMIT - sum(map(len, files.values()))
        files.update(capture(
            command, source, child | {"CARGO_NET_OFFLINE": "false" if file == "fetch.log" else "true"},
            file, limit=remaining,
        ))
    enter_stage(Stage.POST_SOURCE)
    require(files.keys() == evidence_members(target), "native capture membership differs")
    check_source(*source_facts(source))
    enter_stage(Stage.RECONCILE)
    measured = reconcile(policy, target, read, paths, tools, enter_stage=enter_stage)
    enter_stage(Stage.BUDGET)
    record = {
        "schemaVersion": 1, "kind": "platform-native-regression", "repositoryId": REPO_ID,
        "workflowRef": WORKFLOW_REF, **context, "target": target, "policySha256": pin,
        "source": policy["source"], "profile": "ci", "conclusion": "success",
        "runner": {k: env[k] for k in ("RUNNER_ENVIRONMENT", "RUNNER_OS", "RUNNER_ARCH",
                                        "INVENTORY_RUNNER_LABEL", "ImageOS", "ImageVersion")},
        "tools": tools, "paths": paths,
        "commands": plan,
        "measured": measured,
        "files": {name: sha256(data).hexdigest() for name, data in files.items()},
    }
    raw = (json.dumps(record, sort_keys=True, indent=2) + "\n").encode()
    require(sum(map(len, files.values())) + len(raw) <= EVIDENCE_LIMIT,
            "native evidence budget exceeded")
    enter_stage(Stage.PUBLISH)
    publish(output, files | {"lane.json": raw})
    # Only the fixed controller prints this line; candidate subprocess output is captured in archive members.
    print(path_proof(paths))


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

    stage = Stage.INPUT_PREFLIGHT

    def enter_stage(next_stage: Stage) -> None:
        nonlocal stage
        stage = next_stage
        print(f"Platform native qualification started: stage={stage.value}", flush=True)

    try:
        enter_stage(Stage.INPUT_PREFLIGHT)
        collect(args.source.resolve(), args.output.parent.resolve() / args.output.name, args.target, os.environ,
                enter_stage=enter_stage)
    except Exception as exc:
        # Never use exception text or captured data in diagnostics.
        reason = None
        if isinstance(exc, CommandExitError):
            reason = FailureReason.COMMAND_EXIT
        elif isinstance(exc, OutputLimitError):
            reason = FailureReason.OUTPUT_LIMIT
        suffix = f" reason={reason.value}" if reason else ""
        parser.exit(1, "::error::Platform native qualification failed; no diagnostic artifact was published."
                    f" stage={stage.value}{suffix}\n")


if __name__ == "__main__":
    main()
