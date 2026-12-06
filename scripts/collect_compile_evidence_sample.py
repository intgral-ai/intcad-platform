"""Collect compile observations for review, without running native regressions."""

import argparse
from hashlib import sha256
from io import BytesIO
import json
import os
from pathlib import Path
import platform
import re
from zipfile import ZipFile

from release_eligibility import (
    EVIDENCE_LIMIT, REPO_ID, SOURCE_NAME, SUPPLEMENTS, capture, check_build_environment, commands, observe_selection,
    parse_listing, path_proof, read_policy, require, validate_metadata_paths, validate_recording_paths,
    validate_tool_versions,
)
from release_eligibility_build import (
    compiled_test_units, flag, normalized_closure, option_indexes, pinned_compiler_argv, rustdoc_units,
)
from release_eligibility_policy import inventory_digest
from release_test_inventory import RUST, TARGETS, check_runtime, check_source, query, source_facts


OUTPUT_NAME = "platform-compile-sample"
WORKFLOW_REF = "intgral-ai/intcad-platform/.github/workflows/compile-evidence-sample.yml@refs/heads/main"
MEASURED = ("compile-native.log", "doc-all.log", "compile-supplement-boolean.log", "compile-supplement-bounds.log")
RUNNER_FIELDS = ("RUNNER_ENVIRONMENT", "RUNNER_OS", "RUNNER_ARCH", "INVENTORY_RUNNER_LABEL", "ImageOS", "ImageVersion")
# Sorted suite names, measured independently in all three verified native inventories.
NATIVE_SUITE_SET_SHA256 = "86772e29bb94bcb6491f933f3c7d6a5f9ba2347313d0b7dcfe76a066c352aff0"


def sample_commands(target):
    approved = commands(target)
    return {name: approved[name] for name in ("fetch.log", "metadata.json", *MEASURED)}


def member_names(target):
    return set(sample_commands(target)) | {"metadata.stderr.log"}


def check_controller(env, commit):
    fields = {
        "GITHUB_EVENT_NAME": "workflow_dispatch", "GITHUB_REPOSITORY_ID": str(REPO_ID),
        "GITHUB_REF": "refs/heads/main", "GITHUB_REF_PROTECTED": "true", "GITHUB_WORKFLOW_REF": WORKFLOW_REF,
        "GITHUB_SHA": commit, "GITHUB_WORKFLOW_SHA": commit, "GITHUB_RUN_ATTEMPT": "1",
    }
    require(re.fullmatch(r"[0-9a-f]{40}", commit) and all(env.get(k) == v for k, v in fields.items()),
            "expected first attempt of the protected Platform compile sampling controller")
    run = env.get("GITHUB_RUN_ID", "")
    require(re.fullmatch(r"[1-9][0-9]{0,19}", run), "missing or invalid run ID")
    return {"controlSha": commit, "runId": int(run), "runAttempt": 1}


def verify_stage_output(name, raw, target, paths, selection):
    docs = name == "doc-all.log"
    windows = target.endswith("-windows-msvc")

    def native_spelling(path):
        return path.replace("\\", "/").casefold() if windows else path

    executable = "build-script-build.exe" if windows else "build-script-build"
    build_scripts = {path for outputs, item in selection.items()
                     if item["event"]["target"]["kind"] == ["custom-build"]
                     for path in map(native_spelling, outputs) if path.rsplit("/", 1)[-1] == executable}
    if windows:
        # Cargo can print the build-script path without the .exe that the
        # artifact event names; Windows launches it with the same resolution.
        build_scripts |= {path.removesuffix(".exe") for path in build_scripts
                          if path.endswith("/build-script-build.exe")}
    for raw_line in raw.decode("utf-8").splitlines():
        line = raw_line.strip()
        structured = (line.startswith("{") and re.search(r'"type"\s*:\s*"(?:suite|test|bench)"', line)
                      and json.loads(line).get("type") in {"suite", "test", "bench"})
        require(not structured and not re.match(r"(?:running \d+ (?:tests?|benchmarks?)\b|test result:|"
                                                r"test .+ \.\.\.|(?:failures|successes):)", line),
                f"{name}: test output is not allowed in a compile sample")
        require(not line.endswith(": benchmark") and (docs or not (
            line.startswith("Doc-tests ") or line.endswith(": test") or re.fullmatch(r"\d+ tests?, \d+ benchmarks?", line)
        )), f"{name}: unexpected test listing")
        if not re.match(r"Running\b", line):
            continue
        command = re.fullmatch(r"\s*Running `(.+)`", raw_line)
        require(command is not None, f"{name}: executed binaries or malformed Cargo process invocation")
        argv = command[1]
        require(name in MEASURED, f"{name}: unexpected process invocation during setup")
        if pinned_compiler_argv(argv, "rustc", target, paths["rustc"]) is not None:
            continue  # Matched to a compiler artifact by observe_selection.
        if pinned_compiler_argv(argv, "rustdoc", target, paths["rustdoc"]) is not None:
            require(docs, f"{name}: unexpected rustdoc invocation outside doc-all.log")
            continue  # Checked against the exact suite and --list arguments by rustdoc_units.
        require(native_spelling(argv) in build_scripts,
                f"{name}: unexpected Cargo process invocation: {argv[:512]}")


def verify_test_selection(name, raw, packages, target, selection):
    for item in selection.values():
        event, argv = item["event"], item["argv"]
        is_test = event["profile"]["test"]
        require((flag(argv, "--test") and event["executable"] is not None) if is_test
                else not option_indexes(argv, "--test"),
                f"{name}: inconsistent measured test executable")
    units = compiled_test_units(raw, packages, target, observations=selection)
    require(all(unit["package"][0] == "workspace" for unit in units.values()),
            f"{name}: compiled test suites must be workspace targets")
    if name == "compile-native.log":
        require(len(units) == 31 and inventory_digest(sorted(units)) == NATIVE_SUITE_SET_SHA256,
                f"{name}: compiled test suites differ from the reviewed native suite set")
    elif name == "doc-all.log":
        require(not units, f"{name}: unexpected compiled native test suites")
    else:
        suite, _, command = SUPPLEMENTS[name.removeprefix("compile-")]
        require(units.keys() == {suite}, f"{name}: compiled test suites differ from the reviewed supplement")
        require(units[suite]["package"][:2] == ["workspace", command[1]],
                f"{name}: compiled test suite differs from the reviewed supplement package")


def reconcile_sample(policy, target, paths, files):
    packages, closure = normalized_closure(files["metadata.json"])
    require(closure == policy["dependencyContexts"][target], "locked Cargo closure differs from policy")
    validate_metadata_paths(files["metadata.json"], packages, target, paths, output_name=OUTPUT_NAME)

    for name in ("fetch.log", "metadata.stderr.log"):
        verify_stage_output(name, files[name], target, paths, {})
    registry, summaries = {}, []
    for name in MEASURED:
        raw = files[name]
        selection, summary = observe_selection(name, raw, packages, target, paths, registry)
        verify_stage_output(name, raw, target, paths, selection)
        verify_test_selection(name, raw, packages, target, selection)
        registry.update(selection)
        summaries.append(summary)

    raw = files["doc-all.log"]
    listing = parse_listing(raw)
    identity = {"suites": len(listing), "cases": sum(map(len, listing.values())), "sha256": inventory_digest(listing)}
    require(identity == policy["targets"][target]["doc-all"], "doc-all: inventory identity differs from policy")
    inputs = rustdoc_units(raw, target, listing.keys(), packages, test_args=("--list",),
                           rustdoc_path=paths["rustdoc"], workspace_root=paths["source"])
    return {"lockedClosureSha256": closure, "compileSelections": summaries, "docListing": identity,
            "rustdocInputs": {suite: inventory_digest(argv) for suite, argv in inputs.items()}}


def sample_record(context, policy, pin, target, runner, tools, paths, files):
    require(files.keys() == member_names(target), "sample archive membership is invalid")
    require(set(runner) == set(RUNNER_FIELDS) and tools.keys() == {"rustc", "rustdoc", "cargo"},
            "sample runner or tool identity is incomplete")
    validate_tool_versions(tools, target)
    # On readback the distribution must be corroborated by the provider image/job log.
    distro = ("ubuntu", "22.04") if target == "x86_64-unknown-linux-gnu" else (None, None)
    check_runtime(runner, target, tools["rustc"], tools["cargo"], tools["rustdoc"], *distro)
    return {
        "schemaVersion": 1, "kind": OUTPUT_NAME, "repositoryId": REPO_ID, "workflowRef": WORKFLOW_REF,
        **context, "target": target, "policySha256": pin, "source": policy["source"], "profile": "ci",
        "runner": runner, "tools": tools, "paths": paths,
        "commands": {name: list(argv) for name, argv in sample_commands(target).items()},
        "files": {name: sha256(raw).hexdigest() for name, raw in files.items()},
        "measured": reconcile_sample(policy, target, paths, files),
    }


def verify_sample(raw, context, policy, pin, target):
    """Reparse original ZIP bytes after independent provider transport verification."""
    require(len(raw) <= EVIDENCE_LIMIT, "sample archive exceeds the evidence budget")
    with ZipFile(BytesIO(raw)) as archive:
        names = member_names(target)
        require(len(archive.namelist()) == len(names) + 1 and set(archive.namelist()) == names | {"sample.json"}
                and sum(entry.file_size for entry in archive.infolist()) <= EVIDENCE_LIMIT,
                "sample archive membership or expanded size is invalid")
        record = json.loads(archive.read("sample.json"))
        files = {name: archive.read(name) for name in names}
    require(record.get("files") == {name: sha256(raw).hexdigest() for name, raw in files.items()},
            "sample member digest differs")
    expected = sample_record(context, policy, pin, target, record["runner"], record["tools"], record["paths"], files)
    require(json.dumps(record, sort_keys=True) == json.dumps(expected, sort_keys=True),
            "sample record does not match the reviewed scope or replay")
    return record


def collect(source, output, target, env):
    control = Path(__file__).resolve().parent.parent
    context = check_controller(env, query(control, "git", "rev-parse", "HEAD"))
    policy, pin = read_policy(control)
    check_build_environment(env)
    workspace, runner_temp = (Path(env.get(name, "")) for name in ("GITHUB_WORKSPACE", "RUNNER_TEMP"))
    require(workspace.is_absolute() and runner_temp.is_absolute() and workspace.resolve() == control
            and env.get("RUSTUP_TOOLCHAIN") == RUST, "expected the fixed native runner roots and rustup toolchain")
    runner_temp = runner_temp.resolve()
    require(source == control / SOURCE_NAME and output == runner_temp / OUTPUT_NAME,
            "source or output differs from the fixed sampling paths")
    check_source(*source_facts(source))

    home, build = (output.with_name(output.name + suffix) for suffix in ("-cargo", "-target"))
    programs = {name: query(source, "rustup", "which", "--toolchain", RUST, name) for name in ("rustc", "rustdoc")}
    paths = {"workspace": str(control), "runnerTemp": str(runner_temp), "source": str(source),
             "cargoHome": str(home), "target": str(build), **programs}
    validate_recording_paths(paths, target, output_name=OUTPUT_NAME)
    tools = {name: query(source, program, "-vV") for name, program in programs.items()}
    tools["cargo"] = query(source, "cargo", "--version")
    validate_tool_versions(tools, target)
    distro = platform.freedesktop_os_release() if platform.system() == "Linux" else {}
    check_runtime(env, target, tools["rustc"], tools["cargo"], tools["rustdoc"], distro.get("ID"), distro.get("VERSION_ID"))

    for path in (output, home, build):
        path.mkdir()
    child = dict(env, CARGO_HOME=str(home), CARGO_TARGET_DIR=str(build), CARGO_TERM_COLOR="never",
                 RUSTC=programs["rustc"], RUSTDOC=programs["rustdoc"], LC_ALL="C", LANG="C")
    if target.endswith("-windows-msvc"):
        child.pop("MSYSTEM", None)  # Ask Cargo to display native Windows quoting.
    for name, command in sample_commands(target).items():
        remaining = EVIDENCE_LIMIT - sum(p.stat().st_size for p in output.iterdir())
        capture(command, source, child | {"CARGO_NET_OFFLINE": "false" if name == "fetch.log" else "true"},
                output / name, merge_stderr=name != "metadata.json", limit=remaining)
    check_source(*source_facts(source))

    files = {p.name: p.read_bytes() for p in output.iterdir()}
    runner = {key: env[key] for key in RUNNER_FIELDS}
    record = sample_record(context, policy, pin, target, runner, tools, paths, files)
    raw = (json.dumps(record, sort_keys=True, indent=2) + "\n").encode()
    require(sum(map(len, files.values())) + len(raw) <= EVIDENCE_LIMIT, "sample evidence budget exceeded")
    (output / "sample.json").write_bytes(raw)
    print(path_proof(paths))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--target", choices=TARGETS, required=True)
    args = parser.parse_args()
    try:
        collect(args.source.resolve(), args.output.resolve(), args.target, os.environ)
    except (ValueError, OSError) as exc:
        parser.exit(1, f"Platform compile sample blocked: {exc}\n")


if __name__ == "__main__":
    main()
