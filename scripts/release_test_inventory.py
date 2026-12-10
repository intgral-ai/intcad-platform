"""Collect test identities for one pinned Platform tree. This only lists tests."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import subprocess


SOURCE = "e8c576e144d40e69d2875eac7c4b4da5d28adede"
TREE = "2efa85c766d2f8210b43e6c76f1912c423da881c"
LOCK = "194a99fa3929a15b8bad1bd14f38192df0d9954fdaeba5d174c720e88263e0e1"
RUST = "1.99.1"
RUST_COMMIT = "58cf8f9c35b355199727627d07ae34a4e2846d67"
WORKFLOW_REF = "intgral-ai/intcad-platform/.github/workflows/release-test-inventory.yml@refs/heads/main"
TARGETS = {
    "x86_64-unknown-linux-gnu": ("Linux", "X64", "ubuntu-22.04", {"ubuntu22"}),
    "x86_64-pc-windows-msvc": ("Windows", "X64", "windows-2025", {"win25", "win25-vs2026"}),
    "aarch64-apple-darwin": ("macOS", "ARM64", "macos-15", {"macos15"}),
}


class InventoryError(ValueError):
    """A scope or collection prerequisite failed."""


def require(condition, reason):
    if not condition:
        raise InventoryError(reason)


def check_scope(env, control):
    required = {
        "GITHUB_EVENT_NAME": "workflow_dispatch",
        "GITHUB_REPOSITORY_ID": "1472230006",
        "GITHUB_REF": "refs/heads/main",
        "GITHUB_REF_PROTECTED": "true",
        "GITHUB_WORKFLOW_REF": WORKFLOW_REF,
        "GITHUB_WORKFLOW_SHA": control,
        "GITHUB_SHA": control,
        "GITHUB_RUN_ATTEMPT": "1",
    }
    require(re.fullmatch(r"[0-9a-f]{40}", control)
            and all(env.get(name) == value for name, value in required.items()),
            "expected the first manual attempt on protected Platform main")
    run = env.get("GITHUB_RUN_ID", "")
    require(re.fullmatch(r"[1-9][0-9]{0,19}", run), "missing or invalid Actions run ID")
    return {"controlSha": control, "runId": int(run), "runAttempt": 1}


def check_source(revision, tree, lock, status):
    require((revision, tree, lock) == (SOURCE, TREE, LOCK), "pinned source identity mismatch")
    require(status == "", "pinned source checkout is not clean")


def check_runtime(env, target, rustc, cargo, rustdoc, distro=None, version=None):
    require(target in TARGETS, "unsupported inventory target")
    os_, arch, label, images = TARGETS[target]
    require(env.get("RUNNER_ENVIRONMENT") == "github-hosted"
            and (env.get("RUNNER_OS"), env.get("RUNNER_ARCH")) == (os_, arch),
            "expected a native GitHub-hosted runner")
    require(env.get("INVENTORY_RUNNER_LABEL") == label, "runner label does not match the target")
    require(env.get("ImageOS") in images and re.fullmatch(r"[0-9]+(?:\.[0-9]+)+", env.get("ImageVersion", "")),
            "runner image identity missing or mismatched")
    fields = dict(line.split(": ", 1) for line in rustc.splitlines() if ": " in line)
    require(fields.get("host") == target and fields.get("release") == RUST
            and fields.get("commit-hash") == RUST_COMMIT
            and cargo.split()[:2] == ["cargo", RUST] and rustdoc.split()[:2] == ["rustdoc", RUST],
            "toolchain or native target mismatch")
    if target == "x86_64-unknown-linux-gnu":
        require((distro, version) == ("ubuntu", "22.04"), "expected Ubuntu 22.04")


def stages(target):
    commands = [
        ("fetch.log", ("cargo", "fetch", "--locked", "--target", target)),
        ("metadata.json", ("cargo", "metadata", "--locked", "--offline", "--format-version", "1",
                           "--filter-platform", target)),
    ]
    for name, kind in (("native", ("--lib", "--tests")), ("doc", ("--doc",))):
        list_only = ("cargo", "test", "--locked", "--offline", "--profile", "ci", "--workspace",
                     *kind, "--target", target, "--", "--list")
        commands.extend(((f"{name}-all.log", list_only), (f"{name}-ignored.log", (*list_only, "--ignored"))))
    return commands


def capture(command, cwd, env, path, *, merge_stderr):
    with path.open("xb") as raw:
        if merge_stderr:
            status = subprocess.run(command, cwd=cwd, env=env, stdout=raw, stderr=subprocess.STDOUT)
        else:
            with path.with_suffix(".stderr.log").open("xb") as stderr:
                status = subprocess.run(command, cwd=cwd, env=env, stdout=raw, stderr=stderr)
    require(status.returncode == 0, f"{path.name} failed with exit {status.returncode}")


def query(cwd, *command):
    result = subprocess.run(command, cwd=cwd, capture_output=True, text=True)
    require(result.returncode == 0, f"{command[0]} identity check failed")
    return result.stdout.strip()


def source_facts(source):
    require(Path(query(source, "git", "rev-parse", "--show-toplevel")).resolve() == source,
            "source must be a separate checkout root")
    return (
        query(source, "git", "rev-parse", "HEAD"),
        query(source, "git", "rev-parse", "HEAD^{tree}"),
        hashlib.sha256((source / "Cargo.lock").read_bytes()).hexdigest(),
        query(source, "git", "status", "--porcelain", "--untracked-files=all"),
    )


def collect(source, output, target, env):
    control = Path(__file__).resolve().parent.parent
    scope = check_scope(env, query(control, "git", "rev-parse", "HEAD"))
    check_source(*source_facts(source))
    rustc = query(source, "rustc", "-vV")
    cargo = query(source, "cargo", "--version")
    rustdoc = query(source, "rustdoc", "--version")
    os_info = platform.freedesktop_os_release() if platform.system() == "Linux" else {}
    check_runtime(env, target, rustc, cargo, rustdoc, os_info.get("ID"), os_info.get("VERSION_ID"))
    # Refuse implicit compiler or profile changes from the current environment.
    require(not any(value for key, value in env.items()
                    if key.startswith(("CARGO_PROFILE_", "CARGO_TARGET_"))
                    or key in {"RUSTC", "RUSTDOC", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS",
                               "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER"}),
            "unexpected compiler or Cargo profile environment override")
    output.mkdir()
    cargo_home = output.with_name(output.name + "-cargo")
    target_dir = output.with_name(output.name + "-target")
    cargo_home.mkdir()
    target_dir.mkdir()
    child = dict(env, CARGO_HOME=str(cargo_home), CARGO_TARGET_DIR=str(target_dir),
                 CARGO_TERM_COLOR="never", LC_ALL="C", LANG="C")
    commands = []
    for name, command in stages(target):
        # Compiler/test-list stdout stays in a raw artifact file, never evaluated.
        offline = name != "fetch.log"
        capture(command, source, child | {"CARGO_NET_OFFLINE": str(offline).lower()},
                output / name, merge_stderr=name != "metadata.json")
        commands.append({"file": name, "argv": command, "offline": offline})
    check_source(*source_facts(source))
    record = {
        "schemaVersion": 1,
        "kind": "platform-test-inventory",
        "scope": "list-only",
        "repositoryId": 1472230006,
        "workflowRef": WORKFLOW_REF,
        **scope,
        "sourceRevision": SOURCE,
        "sourceTree": TREE,
        "lockSha256": LOCK,
        "target": target,
        "profile": "ci",
        "runner": {
            "environment": env["RUNNER_ENVIRONMENT"], "os": env["RUNNER_OS"], "arch": env["RUNNER_ARCH"],
            "requestedLabel": env["INVENTORY_RUNNER_LABEL"], "osVersion": platform.version(),
            "imageOS": env["ImageOS"], "imageVersion": env["ImageVersion"],
        },
        "tools": {"rustc": rustc, "cargo": cargo, "rustdoc": rustdoc},
        "commands": commands,
        "files": {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(output.iterdir())},
    }
    (output / "inventory.json").write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--target", choices=TARGETS, required=True)
    args = parser.parse_args()
    try:
        collect(args.source.resolve(), args.output.resolve(), args.target, os.environ)
    except (InventoryError, OSError) as exc:
        parser.exit(1, f"Platform inventory blocked: {exc}\n")
    print("Test inventory collected. No tests were executed and no eligibility was emitted.")


if __name__ == "__main__":
    main()
