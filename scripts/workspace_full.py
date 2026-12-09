"""Summarize and bind one unfiltered Platform workspace test run.

The build step writes ``inventory.json`` from Cargo's JSON compiler-artifact
events and workspace metadata. Binding then reconciles that inventory with the
uploaded suite log, so a sidecar can prove log integrity but cannot prove that
the log contains the suites the build actually produced.
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

TARGETS = (
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
    "aarch64-apple-darwin",
)
WORKFLOW = ".github/workflows/workspace-full.yml"
COMMAND = (
    "cargo test --locked --offline --profile ci --target {target} "
    "--workspace --no-fail-fast"
)
MARKER_PREFIX = "workspace-full-complete "
MARKER_OK = "workspace-full-complete cargo_exit=0 tee_exit=0"
BANNER_RE = re.compile(r"^(?:\s{2,}Running\s+|\s{2,}Doc-tests\s+)(.+)$")
RUNNING_RE = re.compile(r"^running ([0-9]+) tests?$")
RESULT_RE = re.compile(
    r"^test result: (ok|FAILED)\. ([0-9]+) passed; ([0-9]+) failed; "
    r"([0-9]+) ignored; ([0-9]+) measured; ([0-9]+) filtered out; "
    r"finished in ([0-9]+\.[0-9]{2})s$"
)
FAILED_RE = re.compile(r"^test (.+) \.\.\. FAILED$")
DETAIL_RE = re.compile(r"^---- (.+) stdout ----$")
CARGO_FAILURE_RE = re.compile(
    r"^error: (?:test failed, to rerun pass|[0-9]+ target(?:s)? failed|"
    r"could not compile|process didn't exit successfully)"
)
EXECUTABLE_RE = re.compile(r"^(.+) \(([^()]+)\)$")


def optional_path(value: str) -> Path | None:
    return Path(value) if value else None


def tool_version(*command: str) -> str:
    try:
        result = subprocess.run(command, capture_output=True, check=False, text=True)
    except OSError:
        return ""
    return result.stdout.strip().splitlines()[0] if result.stdout.strip() else ""


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def normalize_path(value: str, target: str) -> str:
    path = value.replace("\\", "/")
    return path.lower() if target.endswith("-windows-msvc") else path


def path_identity(value: str, target: str) -> str:
    """Compare executables by their target/profile/deps trailing components.

    This tolerates drive-letter case, Windows separators and symlinked temp
    prefixes such as /private/var on macOS.
    """
    normalized = normalize_path(value, target)
    marker = "/deps/"
    index = normalized.rfind(marker)
    return normalized[index + len(marker) :] if index >= 0 else normalized


def parse_log(raw: bytes, target: str = "") -> dict[str, object]:
    """Parse Cargo banners and libtest groups from one suite log.

    A ``Running`` banner owns exactly one ``running N tests`` group. A
    ``Doc-tests`` banner may own several groups (Rust 1.99.1 can emit a merged
    and a standalone group). Every whole-line result line is attributed to the
    open group; malformed results, contradictory statuses, Cargo failure
    summaries, stray results and duplicate starts fail closed.
    """
    lines = raw.decode("utf-8", errors="replace").splitlines()
    targets: list[dict[str, object]] = []
    issues: list[str] = []
    unattributed: list[str] = []
    failed: dict[tuple[str, str], dict[str, str]] = {}
    seen: set[tuple[str, str]] = set()
    current: dict[str, object] | None = None
    group: dict[str, object] | None = None
    failure_list = False
    failure_suite: dict[str, object] | None = None

    def record_failure(suite: dict[str, object] | None, name: str) -> None:
        if suite is None or not name:
            return
        identity = str(suite["identity"])
        failed[(identity, name)] = {"suite": identity, "name": name}

    def finish_target() -> None:
        nonlocal current
        if current is None:
            return
        groups = current["groups"]
        if current["kind"] == "executable":
            if len(groups) != 1:
                issues.append(
                    f"executable {current['identity']} has {len(groups)} test groups"
                )
        elif not groups:
            issues.append(f"doctest banner {current['identity']} has no test group")
        for open_group in groups:
            if open_group["result"] is None:
                issues.append(f"{current['identity']}: group has no test result")
        targets.append(current)
        current = None

    for line in lines:
        banner = BANNER_RE.match(line)
        if banner is not None:
            if group is not None:
                issues.append("banner appeared before the open group's test result")
                group = None
            finish_target()
            rest = banner.group(1).rstrip()
            if line.lstrip().startswith("Doc-tests "):
                crate = rest
                identity = f"Doc-tests {crate}"
                key = ("doc", crate)
                current = {
                    "kind": "doctest",
                    "identity": identity,
                    "crate": crate,
                    "groups": [],
                    "line": line,
                }
            else:
                executable = EXECUTABLE_RE.match(rest)
                if executable is None:
                    issues.append("executable banner has no parenthesised path")
                    description, path = rest, ""
                else:
                    description, path = executable.groups()
                key = ("executable", path_identity(path, target))
                current = {
                    "kind": "executable",
                    "identity": description,
                    "description": description,
                    "path": path,
                    "groups": [],
                    "line": line,
                }
            if key in seen:
                issues.append(f"duplicate suite start: {current['identity']}")
            seen.add(key)
            failure_list = False
            continue
        running = RUNNING_RE.match(line)
        if running is not None:
            if current is None:
                issues.append("test group started outside a Cargo banner")
                continue
            if group is not None:
                issues.append(f"{current['identity']}: second running line before result")
                continue
            if current["kind"] == "executable" and current["groups"]:
                issues.append(f"executable {current['identity']} has multiple test groups")
            group = {
                "declared": int(running.group(1)),
                "result": None,
                "failureBlock": False,
            }
            current["groups"].append(group)
            failure_list = False
            continue
        if line.startswith("test result:"):
            result = RESULT_RE.match(line)
            if result is None:
                identity = current["identity"] if current is not None else "unknown suite"
                issues.append(f"{identity}: malformed test result line")
                continue
            if group is None:
                unattributed.append(line)
                issues.append("test result line has no open group")
                continue
            status, passed, failed_count, ignored, measured, filtered, seconds = result.groups()
            counts = int(passed) + int(failed_count) + int(ignored)
            if counts != group["declared"]:
                issues.append(
                    f"{current['identity']}: result counts {counts} differ from "
                    f"running {group['declared']}"
                )
            if status == "ok" and int(failed_count) != 0:
                issues.append(f"{current['identity']}: ok result with failed tests")
            if status == "FAILED" and int(failed_count) == 0:
                issues.append(f"{current['identity']}: FAILED result with zero failed tests")
            if status == "ok" and group["failureBlock"]:
                issues.append(f"{current['identity']}: ok result after a failures block")
            group["result"] = {
                "status": status,
                "passed": int(passed),
                "failed": int(failed_count),
                "ignored": int(ignored),
                "measured": int(measured),
                "filteredOut": int(filtered),
                "seconds": float(seconds),
                "line": line,
            }
            group = None
            failure_list = False
            failure_suite = None
            continue
        if line == "failures:":
            if group is None:
                issues.append("failures block outside an open test group")
            else:
                group["failureBlock"] = True
                failure_list = True
                failure_suite = current
            continue
        if failure_list:
            name = line.strip()
            if line.startswith("    ") and name:
                record_failure(failure_suite, name)
                continue
            failure_list = False
            failure_suite = None
        if group is not None:
            test = FAILED_RE.match(line)
            if test is not None:
                record_failure(current, test.group(1).strip())
                continue
            detail = DETAIL_RE.match(line)
            if detail is not None:
                record_failure(current, detail.group(1).strip())
                continue
        if group is None and CARGO_FAILURE_RE.match(line):
            issues.append(f"Cargo failure summary: {line.strip()}")
    if group is not None:
        issues.append("log ended before the open group's test result")
    finish_target()

    results = [
        open_group["result"]
        for target_entry in targets
        for open_group in target_entry["groups"]
        if open_group["result"] is not None
    ]
    totals = {
        "passed": sum(int(result["passed"]) for result in results),
        "failed": sum(int(result["failed"]) for result in results),
        "ignored": sum(int(result["ignored"]) for result in results),
        "filteredOut": sum(int(result["filteredOut"]) for result in results),
        "results": len(results),
        "doctestGroups": sum(
            len(target_entry["groups"])
            for target_entry in targets
            if target_entry["kind"] == "doctest"
        ),
        "doctestTargets": sum(1 for target_entry in targets if target_entry["kind"] == "doctest"),
    }
    return {
        "targets": targets,
        "unattributedResults": unattributed,
        "issues": issues,
        "failedTests": list(failed.values()),
        "totals": totals,
        "executed": totals["passed"] + totals["failed"],
    }


def parse_kv(raw: bytes) -> dict[str, str]:
    values: dict[str, str] = {}
    for line in raw.decode("utf-8", errors="replace").splitlines():
        key, sep, value = line.partition("=")
        if sep:
            values[key.strip()] = value.strip()
    return values


def log_header(raw: bytes) -> tuple[str | None, str | None]:
    head_sha = command = None
    for line in raw.decode("utf-8", errors="replace").splitlines():
        if head_sha is None and line.startswith("head_sha="):
            head_sha = line.partition("=")[2]
        elif command is None and line.startswith("command="):
            command = line.partition("=")[2]
    return head_sha, command


def inventory_payload(build_jsonl: bytes, metadata: dict[str, object]) -> dict[str, object]:
    packages = {package["id"]: package for package in metadata["packages"]}
    members = set(metadata["workspace_members"])
    executables: list[dict[str, object]] = []
    seen: set[str] = set()
    for line in build_jsonl.decode("utf-8", errors="replace").splitlines():
        if not line.strip():
            continue
        try:
            event = json.loads(line)
        except json.JSONDecodeError as exc:
            raise ValueError(f"non-JSON Cargo build line: {exc}") from exc
        if event.get("reason") != "compiler-artifact":
            continue
        profile = event.get("profile") or {}
        if profile.get("test") is not True:
            continue
        executable = event.get("executable")
        if not executable:
            continue
        target = event.get("target") or {}
        kinds = set(target.get("kind") or ())
        if kinds & {"example", "bench"}:
            continue
        package = packages.get(event.get("package_id"))
        if package is None:
            raise ValueError("test executable is outside the workspace package map")
        manifest_dir = Path(package["manifest_path"]).parent
        relative = os.path.relpath(Path(target["src_path"]), manifest_dir).replace("\\", "/")
        description = relative if "test" in kinds else f"unittests {relative}"
        path = normalize_path(executable, "")
        if path in seen:
            raise ValueError(f"duplicate test executable: {path}")
        seen.add(path)
        executables.append(
            {
                "package": package["name"],
                "target": target["name"],
                "kind": sorted(kinds),
                "description": description,
                "path": executable,
            }
        )
    if not executables:
        raise ValueError("Cargo emitted no test executables")
    doctests: set[str] = set()
    for member in members:
        package = packages[member]
        for target in package["targets"]:
            kinds = set(target["kind"])
            if kinds & {"lib", "proc-macro"} and target.get("doctest", True) is not False:
                doctests.add(target["name"].replace("-", "_"))
    if not doctests:
        raise ValueError("cargo metadata listed no library doctest targets")
    return {
        "schemaVersion": 2,
        "executables": sorted(executables, key=lambda entry: entry["path"]),
        "doctests": sorted(doctests),
    }


def validate_inventory(
    inventory: dict[str, object], target: str, expected_head: str
) -> tuple[list[dict[str, object]], list[str], list[str]]:
    problems: list[str] = []
    if inventory.get("schemaVersion") != 2:
        problems.append("inventory schema differs")
    if inventory.get("target") != target:
        problems.append("inventory target differs")
    if expected_head and inventory.get("headSha") != expected_head:
        problems.append("inventory head SHA differs from the expected candidate")
    executables = inventory.get("executables")
    doctests = inventory.get("doctests")
    if not isinstance(executables, list) or not executables:
        problems.append("inventory has no test executables")
        executables = []
    if not isinstance(doctests, list) or not doctests:
        problems.append("inventory has no doctest targets")
        doctests = []
    paths: list[str] = []
    for entry in executables:
        if not isinstance(entry, dict) or not isinstance(entry.get("path"), str):
            problems.append("inventory executable entry is malformed")
            continue
        if not isinstance(entry.get("description"), str):
            problems.append("inventory executable has no description")
        path = path_identity(entry["path"], target)
        if path in paths:
            problems.append(f"inventory repeats executable {entry['path']}")
        paths.append(path)
    if doctests != sorted(set(doctests)):
        problems.append("inventory doctest list is not unique and sorted")
    return executables, doctests, problems


def reconcile(
    parsed: dict[str, object], inventory: dict[str, object], target: str
) -> list[str]:
    problems = list(parsed["issues"])
    executables, doctests, inventory_problems = validate_inventory(
        inventory, target, ""
    )
    problems.extend(inventory_problems)
    expected_paths = {
        path_identity(entry["path"], target): entry
        for entry in executables
        if isinstance(entry, dict) and isinstance(entry.get("path"), str)
    }
    actual_paths: dict[str, list[dict[str, object]]] = {}
    actual_docs: dict[str, list[dict[str, object]]] = {}
    for suite in parsed["targets"]:
        if suite["kind"] == "executable":
            path = path_identity(str(suite.get("path", "")), target)
            actual_paths.setdefault(path, []).append(suite)
            expected = expected_paths.get(path)
            if expected is None:
                problems.append(f"extra executable suite not in inventory: {suite['identity']}")
        else:
            actual_docs.setdefault(str(suite["crate"]), []).append(suite)
    for path, suites in actual_paths.items():
        if len(suites) != 1:
            problems.append(f"inventory executable appears {len(suites)} times: {path}")
    for path, expected in expected_paths.items():
        if path not in actual_paths:
            problems.append(f"missing inventory executable: {expected['description']}")
    for crate in doctests:
        suites = actual_docs.get(crate, [])
        if len(suites) != 1:
            problems.append(f"doctest banner for {crate} appears {len(suites)} times")
        for suite in suites:
            if len(suite["groups"]) < 1:
                problems.append(f"doctest banner {crate} has no group")
    for crate in actual_docs:
        if crate not in doctests:
            problems.append(f"extra doctest banner not in inventory: {crate}")
    totals = parsed["totals"]
    if totals["results"] < 1:
        problems.append("no test result lines were parsed")
    if totals["doctestGroups"] < 1:
        problems.append("no doctest group was parsed")
    if parsed["executed"] < 1:
        problems.append("no tests executed")
    if totals["failed"] != 0:
        problems.append("one or more tests failed")
    if totals["filteredOut"] != 0:
        problems.append("one or more tests were filtered out")
    return problems


def validate_target_log(
    target: str,
    raw: bytes,
    evidence_text: bytes,
    cargo_exit_text: str,
    inventory: dict[str, object],
) -> tuple[dict[str, object], list[str]]:
    problems: list[str] = []
    parsed = parse_log(raw, target)
    evidence = parse_kv(evidence_text)
    try:
        cargo_exit = int(cargo_exit_text.strip())
    except ValueError:
        cargo_exit = None
    head_sha, command = log_header(raw)
    expected_command = COMMAND.format(target=target)
    lines = raw.decode("utf-8", errors="replace").splitlines()
    markers = [line for line in lines if line.startswith(MARKER_PREFIX)]
    nonempty = [line for line in lines if line.strip()]

    if cargo_exit != 0:
        problems.append(f"cargo.exit is {cargo_exit!r}, not 0")
    if evidence.get("cargo_exit") != "0":
        problems.append("log evidence cargo_exit is not 0")
    if evidence.get("tee_exit") != "0":
        problems.append("log evidence tee_exit is not 0")
    if evidence.get("bytes") != str(len(raw)):
        problems.append("log evidence byte count differs from the uploaded log")
    if evidence.get("sha256") != sha256_bytes(raw):
        problems.append("log evidence sha256 differs from the uploaded log")
    if markers != [MARKER_OK]:
        problems.append("exactly one successful completion marker is required")
    if not nonempty or nonempty[-1].strip() != MARKER_OK:
        problems.append("the completion marker is not the last log line")
    if head_sha is None:
        problems.append("the log has no head_sha line")
    if command != expected_command:
        problems.append("the log command differs from the expected unfiltered command")
    problems.extend(reconcile(parsed, inventory, target))
    return parsed, problems


def summarize(
    *,
    log: Path,
    cargo_exit_file: Path,
    output: Path,
    head_sha: str,
    target: str,
    runner_label: str,
    step_summary: Path | None,
) -> int:
    try:
        raw = log.read_bytes()
    except OSError:
        raw = b""
    try:
        cargo_exit = int(cargo_exit_file.read_text(encoding="utf-8").strip())
    except (OSError, ValueError):
        cargo_exit = None
    parsed = parse_log(raw, target)
    log_head, command = log_header(raw)
    summary = {
        "schemaVersion": 2,
        "workflow": WORKFLOW,
        "headSha": log_head,
        "expectedHeadSha": head_sha,
        "target": target,
        "command": command,
        "expectedCommand": COMMAND.format(target=target),
        "cargoExit": cargo_exit,
        "runner": {
            "label": runner_label,
            "os": os.environ.get("RUNNER_OS", ""),
            "arch": os.environ.get("RUNNER_ARCH", ""),
            "imageOs": os.environ.get("ImageOS", ""),
            "imageVersion": os.environ.get("ImageVersion", ""),
        },
        "rustc": tool_version("rustc", "-Vv"),
        "cargo": tool_version("cargo", "-V"),
        "results": [
            open_group["result"]
            for target_entry in parsed["targets"]
            for open_group in target_entry["groups"]
            if open_group["result"] is not None
        ],
        "totals": parsed["totals"],
        "failedTests": parsed["failedTests"],
        "issues": parsed["issues"],
    }
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(
        json.dumps(summary, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    print(json.dumps(summary["totals"], sort_keys=True))

    if step_summary is not None:
        totals = parsed["totals"]
        with step_summary.open("a", encoding="utf-8") as stream:
            stream.write(f"\n### Workspace suite: {target}\n\n")
            stream.write(f"- head SHA: `{log_head}`\n")
            stream.write(f"- cargo exit: {cargo_exit!r}\n")
            stream.write(
                f"- results: {totals['results']}; doctest groups: "
                f"{totals['doctestGroups']}\n"
            )
            stream.write(
                f"- passed: {totals['passed']}; failed: {totals['failed']}; "
                f"ignored: {totals['ignored']}; filtered out: {totals['filteredOut']}\n"
            )
            stream.write(f"- parser issues: {len(parsed['issues'])}\n")
    return 0


def bind(
    *,
    input_dir: Path,
    expected_head: str,
    workspace_result: str,
    run_id: str,
    run_attempt: str,
    event: str,
    download_status: int,
    output: Path,
) -> int:
    problems: list[str] = []
    if workspace_result != "success":
        problems.append(f"workspace job result is {workspace_result!r}, not 'success'")
    if download_status != 0:
        problems.append("one or more artifacts could not be downloaded")
    try:
        present = {path.name for path in input_dir.iterdir()}
    except OSError:
        present = set()
    if present != set(TARGETS):
        problems.append(
            "artifact targets differ from the expected three: "
            + ", ".join(sorted(present))
        )

    target_records: list[dict[str, object]] = []
    heads: list[str] = []
    for target in TARGETS:
        directory = input_dir / target
        try:
            raw = (directory / "workspace-full.log").read_bytes()
            evidence = (directory / "log.evidence").read_bytes()
            cargo_exit_text = (directory / "cargo.exit").read_text(encoding="utf-8")
            inventory = json.loads((directory / "inventory.json").read_text(encoding="utf-8"))
        except (OSError, ValueError):
            problems.append(f"{target}: log, evidence, cargo.exit or inventory is missing")
            target_records.append(
                {
                    "target": target,
                    "headSha": None,
                    "cargoExit": None,
                    "totals": None,
                    "bytes": None,
                    "sha256": None,
                }
            )
            continue
        parsed, target_problems = validate_target_log(
            target, raw, evidence, cargo_exit_text, inventory
        )
        problems.extend(f"{target}: {problem}" for problem in target_problems)
        if inventory.get("target") != target:
            problems.append(f"{target}: inventory target differs")
        if inventory.get("headSha") != expected_head:
            problems.append(f"{target}: inventory head SHA differs from the expected candidate")
        head, command = log_header(raw)
        if head is None:
            problems.append(f"{target}: no head SHA in the log")
        else:
            heads.append(head)
        if command != COMMAND.format(target=target):
            problems.append(f"{target}: command mismatch")
        try:
            exit_value: int | None = int(cargo_exit_text.strip())
        except ValueError:
            exit_value = None
        target_records.append(
            {
                "target": target,
                "headSha": head,
                "cargoExit": exit_value,
                "totals": parsed["totals"],
                "failedTests": parsed["failedTests"],
                "bytes": len(raw),
                "sha256": sha256_bytes(raw),
            }
        )

    if len(set(heads)) != 1 or not heads:
        problems.append("the three logs do not share one head SHA")
    elif heads[0] != expected_head:
        problems.append("the logs do not match the expected candidate SHA")

    conclusion = "success" if not problems else "failed"
    record = {
        "schemaVersion": 2,
        "workflow": WORKFLOW,
        "workflowRef": os.environ.get("GITHUB_WORKFLOW_REF", ""),
        "repository": os.environ.get("GITHUB_REPOSITORY", ""),
        "runId": int(run_id),
        "runAttempt": int(run_attempt),
        "event": event,
        "workspaceResult": workspace_result,
        "headSha": expected_head,
        "command": COMMAND.format(target="<triple>"),
        "targets": target_records,
        "totals": {
            "passed": sum(
                int(record["totals"]["passed"])
                for record in target_records
                if isinstance(record["totals"], dict)
            ),
            "failed": sum(
                int(record["totals"]["failed"])
                for record in target_records
                if isinstance(record["totals"], dict)
            ),
            "ignored": sum(
                int(record["totals"]["ignored"])
                for record in target_records
                if isinstance(record["totals"], dict)
            ),
        },
        "conclusion": conclusion,
        "problems": problems,
        "recordedAt": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    }
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(record, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(json.dumps({"conclusion": conclusion, "problems": problems}, sort_keys=True))
    return 0 if conclusion == "success" else 1


def build_inventory(
    *,
    build_jsonl: Path,
    metadata_path: Path,
    head_sha: str,
    target: str,
    output: Path,
) -> int:
    try:
        build = build_jsonl.read_bytes()
        metadata = json.loads(metadata_path.read_text(encoding="utf-8"))
        inventory = inventory_payload(build, metadata)
    except (OSError, ValueError, KeyError, TypeError) as exc:
        print(f"inventory blocked: {exc}", file=sys.stderr)
        return 1
    inventory.update({"headSha": head_sha, "target": target})
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(
        json.dumps(inventory, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    print(
        json.dumps(
            {
                "executables": len(inventory["executables"]),
                "doctests": len(inventory["doctests"]),
            },
            sort_keys=True,
        )
    )
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)

    summary = commands.add_parser("summary")
    summary.add_argument("--log", type=Path, required=True)
    summary.add_argument("--cargo-exit-file", type=Path, required=True)
    summary.add_argument("--output", type=Path, required=True)
    summary.add_argument("--head-sha", required=True)
    summary.add_argument("--target", required=True)
    summary.add_argument("--runner-label", required=True)
    summary.add_argument("--step-summary", type=optional_path, default=None)

    binder = commands.add_parser("bind")
    binder.add_argument("--input-dir", type=Path, required=True)
    binder.add_argument("--expected-head", required=True)
    binder.add_argument("--workspace-result", required=True)
    binder.add_argument("--run-id", required=True)
    binder.add_argument("--run-attempt", required=True)
    binder.add_argument("--event", required=True)
    binder.add_argument("--download-status", type=int, required=True)
    binder.add_argument("--output", type=Path, required=True)

    invent = commands.add_parser("inventory")
    invent.add_argument("--build-jsonl", type=Path, required=True)
    invent.add_argument("--metadata", type=Path, required=True)
    invent.add_argument("--head-sha", required=True)
    invent.add_argument("--target", required=True)
    invent.add_argument("--output", type=Path, required=True)

    args = parser.parse_args(argv)
    if args.command == "summary":
        return summarize(
            log=args.log,
            cargo_exit_file=args.cargo_exit_file,
            output=args.output,
            head_sha=args.head_sha,
            target=args.target,
            runner_label=args.runner_label,
            step_summary=args.step_summary,
        )
    if args.command == "inventory":
        return build_inventory(
            build_jsonl=args.build_jsonl,
            metadata_path=args.metadata,
            head_sha=args.head_sha,
            target=args.target,
            output=args.output,
        )
    return bind(
        input_dir=args.input_dir,
        expected_head=args.expected_head,
        workspace_result=args.workspace_result,
        run_id=args.run_id,
        run_attempt=args.run_attempt,
        event=args.event,
        download_status=args.download_status,
        output=args.output,
    )


if __name__ == "__main__":
    raise SystemExit(main())
