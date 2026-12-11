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
import math
import os
from pathlib import Path
import re
import subprocess
import sys
import time
import unicodedata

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
LEDGER_PATH = "tests/KNOWN_FAILING_TESTS"
COMPLEMENT_EXTRA = "-- --exact"
LIST_TIMEOUT_SECONDS = 300
FAILURE_TIMEOUT_SECONDS = 60 * 60 * 2
run_process = subprocess.run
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


def inventory_payload(
    build_jsonl: bytes,
    metadata: dict[str, object],
    *,
    target_dir: str = "",
    host: str = "",
    profile: str = "ci",
) -> dict[str, object]:
    packages = {package["id"]: package for package in metadata["packages"]}
    members = set(metadata["workspace_members"])
    executables: list[dict[str, object]] = []
    seen: set[str] = set()
    native_dirs: list[str] = []
    for line in build_jsonl.decode("utf-8", errors="replace").splitlines():
        if not line.strip():
            continue
        try:
            event = json.loads(line)
        except json.JSONDecodeError as exc:
            raise ValueError(f"non-JSON Cargo build line: {exc}") from exc
        if event.get("reason") == "build-script-executed":
            for linked in event.get("linked_paths") or []:
                if isinstance(linked, str) and linked:
                    native_dirs.append(linked)
            continue
        if event.get("reason") != "compiler-artifact":
            continue
        event_profile = event.get("profile") or {}
        if event_profile.get("test") is not True:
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
    normalized_target_dir = normalize_path(target_dir, "")
    host_root = normalize_path(f"{normalized_target_dir}/{profile}", "") if normalized_target_dir else ""
    target_root = (
        normalize_path(f"{normalized_target_dir}/{host or ''}/{profile}", "")
        if normalized_target_dir and host
        else ""
    )
    dynamic_paths = {
        "hostRootDir": host_root,
        "hostDepsDir": normalize_path(f"{host_root}/deps", "") if host_root else "",
        "targetRootDir": target_root,
        "targetDepsDir": normalize_path(f"{target_root}/deps", "") if target_root else "",
        "nativeDirsRaw": sorted(native_dirs),
    }
    for entry in executables:
        entry["compileKind"] = derive_compile_kind(
            str(entry.get("path") or ""), host_root, target_root, host
        )
    return {
        "schemaVersion": 2,
        "executables": sorted(executables, key=lambda entry: entry["path"]),
        "doctests": sorted(doctests),
        "dynamicPaths": dynamic_paths,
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


def structure_problems(
    parsed: dict[str, object], inventory: dict[str, object], target: str
) -> list[str]:
    """Reconcile suite structure and inventory without judging failure counts.

    Every rule here is the pushed gate's rule: one banner per inventoried
    executable, one group per executable, inventory and doctest reconciliation,
    and at least one executed test. Failure and filter totals are judged by the
    caller so the known-failing ledger can relax exactly those two totals.
    """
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
    return problems


def reconcile(
    parsed: dict[str, object], inventory: dict[str, object], target: str
) -> list[str]:
    problems = structure_problems(parsed, inventory, target)
    totals = parsed["totals"]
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


# --- known-failing ledger ---------------------------------------------------
#
# The ledger decision is derived from process exit codes and from ``--list``
# output, which runs no test code. Free-form libtest output is never parsed for
# test names. The only log check is a count/structure check on whole-line
# ``test result:`` lines, and it fails closed on any extra result-looking line.

LEDGER_LINE_RE = re.compile(
    r"^([A-Za-z0-9_-]+)::([A-Za-z0-9_]+(?:::[A-Za-z0-9_]+)*)[ \t]+(.+)$"
)
LIST_LINE_RE = re.compile(
    r"^([A-Za-z0-9_]+(?:::[A-Za-z0-9_]+)*): (test|benchmark)$"
)
RERUN_LIB_RE = re.compile(
    r"^error: test failed, to rerun pass `-p ([A-Za-z0-9_-]+) --lib`$"
)
FOOTER_RE = re.compile(r"^error: ([0-9]+) targets? failed:$")
FOOTER_LIB_TARGET_RE = re.compile(r"^    `-p ([A-Za-z0-9_-]+) --lib`$")
FOOTER_TARGET_RE = re.compile(r"^    `-p .+`$")
TARGET_SHAPED_RE = re.compile(r"^[ \t]+`-p .+`$")
ABNORMAL_CAUSE_RE = re.compile(
    r"(Caused by:|process didn't exit successfully|"
    r"\(signal: [0-9]+\)|\(exit code: [0-9]+\))"
)
DIGEST_RE = re.compile(r"^[0-9a-f]{64}$")


def sha256_file(path: str | Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def parse_ledger(raw: bytes) -> tuple[list[dict[str, str]], list[str]]:
    """Parse the known-failing ledger exactly; any ambiguity is a failure.

    The test path is an identifier path (``a`` or ``a::b::c``), never a doctest
    name: rustdoc names always contain `` - `` and ``(line N)``, and those
    characters cannot appear in the enforced identifier syntax. The command
    also lists only executables, so a ledger path is mapped to a package lib
    unit-test executable, not to a doctest.
    """
    entries: list[dict[str, str]] = []
    problems: list[str] = []
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError:
        return entries, ["ledger is not valid UTF-8"]
    if text.startswith("\ufeff"):
        return entries, ["ledger must not start with a UTF-8 BOM"]
    if "\r" in text:
        return entries, ["ledger must use LF line endings, not CR"]
    seen: set[tuple[str, str]] = set()
    for number, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        match = LEDGER_LINE_RE.match(line)
        if match is None:
            problems.append(f"ledger line {number}: malformed entry")
            continue
        package, test, reason = match.groups()
        if not reason.strip():
            problems.append(f"ledger line {number}: empty reason")
            continue
        key = (package, test)
        if key in seen:
            problems.append(f"ledger line {number}: duplicate entry {package}::{test}")
            continue
        seen.add(key)
        entries.append({"package": package, "test": test, "reason": reason.strip()})
    return entries, problems


def ledger_counts(entries: list[dict[str, str]]) -> dict[str, int]:
    counts: dict[str, int] = {}
    for entry in entries:
        counts[entry["package"]] = counts.get(entry["package"], 0) + 1
    return counts


def complement_argv(target: str, entries: list[dict[str, str]]) -> list[str]:
    argv = [
        "cargo",
        "test",
        "--locked",
        "--offline",
        "--profile",
        "ci",
        "--target",
        target,
        "--workspace",
        "--no-fail-fast",
        "--",
        "--exact",
    ]
    for entry in entries:
        argv.extend(["--skip", entry["test"]])
    return argv


def complement_command(target: str, entries: list[dict[str, str]]) -> str:
    return " ".join(complement_argv(target, entries))


def complement_argv_problems(
    directory: Path, target: str, entries: list[dict[str, str]]
) -> list[str]:
    try:
        payload = json.loads(
            (directory / "complement.argv.json").read_text(encoding="utf-8")
        )
    except (OSError, ValueError):
        return ["the recorded complement argv is missing or malformed"]
    if not isinstance(payload, list) or any(not isinstance(arg, str) for arg in payload):
        return ["the recorded complement argv is not an array of strings"]
    expected = complement_argv(target, entries)
    if payload != expected:
        return ["the recorded complement argv differs from the ledger-derived argv"]
    return []


def failure_slug(entry: dict[str, str]) -> str:
    """A stable, platform-safe file name for one ledger entry."""
    return sha256_bytes(f"{entry['package']}::{entry['test']}".encode())[:16]


def decode_list_output(raw: bytes | str) -> tuple[str, list[str]]:
    if isinstance(raw, bytes):
        try:
            return raw.decode("utf-8"), []
        except UnicodeDecodeError:
            return "", ["listing output is not valid UTF-8"]
    return raw, []


def parse_list_output(raw: bytes | str) -> tuple[list[str], list[str], list[str]]:
    """Parse ``--list --format terse`` output strictly.

    libtest prints one ``<identifier path>: test`` or ``: benchmark`` line per
    entry and nothing else on stdout. A test path is an identifier path, so it
    can never equal a doctest name, which always contains `` - `` and
    ``(line N)``. Any other line is unparseable and fails closed.
    """
    text, problems = decode_list_output(raw)
    tests: list[str] = []
    benchmarks: list[str] = []
    for number, line in enumerate(text.splitlines(), 1):
        if not line:
            continue
        match = LIST_LINE_RE.match(line)
        if match is None:
            problems.append(f"line {number}: unparseable list line {line!r}")
            continue
        name, kind = match.groups()
        if kind == "test":
            tests.append(name)
        else:
            benchmarks.append(name)
    return tests, benchmarks, problems


def target_platform(target: str) -> str:
    if "windows" in target:
        return "windows"
    if "apple-darwin" in target:
        return "macos"
    return "linux"


def msys_to_native(value: str) -> str:
    """Convert a common Git-Bash path form to a native Windows path form."""
    text = value
    if text.startswith("/cygdrive/") and len(text) > 12:
        drive = text[10]
        rest = text[12:]
        return f"{drive}:/{rest}"
    if len(text) >= 3 and text[0] == "/" and text[2] == "/" and text[1].isalpha():
        return f"{text[1].upper()}:/{text[3:]}"
    if text.startswith("//") and len(text) > 2:
        return "\\\\" + text[2:].replace("/", "\\")
    return text


RUST_VERSION_PIN = "1.99.1"
RUSTC_VERSION_RE = re.compile(
    r"^rustc (\d+\.\d+\.\d+) \(([0-9a-f]+) (\d{4}-\d{2}-\d{2})\)$"
)
CARGO_VERSION_RE = re.compile(
    r"^cargo (\d+\.\d+\.\d+) \(([0-9a-f]+) (\d{4}-\d{2}-\d{2})\)$"
)
NATIVE_PREFIX_RE = re.compile(
    r"^(?:native|framework|dependency|crate|all)="
)


def lexical_components(value: str, triple: str) -> tuple[str, ...] | None:
    """Pure lexical absolute-path components for the target OS.

    No filesystem access and no trimming: the exact recorded string is
    validated. Relative paths, leading/trailing whitespace, control
    characters, any ``..`` component and unsupported device namespaces are
    rejected. Windows rules are chosen from the recorded triple, not the bind
    host: drive letters are case-insensitive, mixed separators accepted, UNC
    roots preserved, and verbatim ``\\?\\C:``/``\\?\\UNC\\`` mapped to the
    ordinary forms.
    """
    if not isinstance(value, str) or not value:
        return None
    if value != value.strip():
        return None
    if any(unicodedata.category(character) == "Cc" for character in value):
        return None
    platform = target_platform(triple)
    text = value
    if platform == "windows":
        text = text.replace("\\", "/")
        if text.startswith("//?/"):
            rest = text[4:]
            if rest.lower().startswith("unc/") and len(rest) > 4:
                text = "//" + rest[4:]
            elif re.match(r"^[A-Za-z]:/", rest):
                text = rest
            else:
                return None
        if text.startswith("//./"):
            return None
        if text.startswith("//"):
            parts = [part for part in text[2:].split("/") if part not in ("", ".")]
            if len(parts) < 2 or any(part == ".." for part in parts):
                return None
            return ("unc", parts[0].lower(), parts[1].lower(), *[part.lower() for part in parts[2:]])
        match = re.match(r"^([A-Za-z]):/", text)
        if match is None:
            return None
        parts = [part for part in text[3:].split("/") if part not in ("", ".")]
        if any(part == ".." for part in parts):
            return None
        return ("drive", match.group(1).lower(), *[part.lower() for part in parts])
    if not text.startswith("/"):
        return None
    parts = [part for part in text.split("/") if part not in ("", ".")]
    if any(part == ".." for part in parts):
        return None
    return ("root", *parts)


def path_within(
    child: str, parent: str, triple: str, *, strict: bool = False
) -> bool:
    child_parts = lexical_components(child, triple)
    parent_parts = lexical_components(parent, triple)
    if child_parts is None or parent_parts is None:
        return False
    if len(child_parts) < len(parent_parts):
        return False
    if strict and len(child_parts) == len(parent_parts):
        return False
    return child_parts[: len(parent_parts)] == parent_parts


def filter_native_dirs(
    native_dirs: object, root_output: str, triple: str
) -> list[str]:
    """Cargo's filter_dynamic_search_path for one compile kind."""
    eligible: list[str] = []
    if not isinstance(native_dirs, list):
        return eligible
    for entry in native_dirs:
        if not isinstance(entry, str):
            continue
        path = NATIVE_PREFIX_RE.sub("", entry)
        if path and path_within(path, root_output, triple):
            eligible.append(path)
    return eligible


def derive_compile_kind(
    executable: str, host_root: str, target_root: str, triple: str
) -> str:
    if path_within(executable, target_root, triple):
        return "target"
    if path_within(executable, host_root, triple):
        return "host"
    return ""


def kind_search_paths(
    toolchain: dict[str, object],
    dynamic_paths: dict[str, object],
    target: str,
    compile_kind: str,
) -> list[str]:
    """Cargo 0.96.0 fill_env order for one executable's compile kind.

    native eligible dirs, profile root, deps, sysroot target-libdir.
    """
    if compile_kind == "host":
        root = str(dynamic_paths.get("hostRootDir") or "")
        deps = str(dynamic_paths.get("hostDepsDir") or "")
        libdir = str(toolchain.get("hostLibdir") or "")
    elif compile_kind == "target":
        root = str(dynamic_paths.get("targetRootDir") or "")
        deps = str(dynamic_paths.get("targetDepsDir") or "")
        libdir = str(toolchain.get("targetLibdir") or "")
    else:
        return []
    paths = filter_native_dirs(
        dynamic_paths.get("nativeDirsRaw"), root, target
    )
    paths.extend([root, deps, libdir])
    platform = target_platform(target)
    seen: set[str] = set()
    result: list[str] = []
    for path in paths:
        if not path:
            continue
        if platform == "windows":
            path = msys_to_native(path)
        if path not in seen:
            seen.add(path)
            result.append(path)
    return result


def environment_record(
    toolchain: dict[str, object],
    dynamic_paths: dict[str, object],
    target: str,
    package_dir: str,
    package_name: str,
    package_version: str,
    compile_kind: str,
) -> dict[str, object]:
    platform = target_platform(target)
    variable = {
        "linux": "LD_LIBRARY_PATH",
        "macos": "DYLD_FALLBACK_LIBRARY_PATH",
        "windows": "PATH",
    }[platform]
    separator = ";" if platform == "windows" else ":"
    cargo = str(toolchain.get("cargoPath") or "")
    if platform == "windows":
        cargo = msys_to_native(cargo)
    return {
        "platform": platform,
        "compileKind": compile_kind,
        "libraryVariable": variable,
        "separator": separator,
        "prepend": kind_search_paths(toolchain, dynamic_paths, target, compile_kind),
        "set": {
            "CARGO": cargo,
            "CARGO_MANIFEST_DIR": package_dir,
            "CARGO_PKG_NAME": package_name,
            "CARGO_PKG_VERSION": package_version,
        },
    }


def apply_environment(
    record: dict[str, object], base: dict[str, str]
) -> dict[str, str]:
    environment = dict(base)
    variable = str(record["libraryVariable"])
    separator = str(record["separator"])
    additions = [str(path) for path in (record.get("prepend") or [])]
    current = environment.get(variable, "")
    if str(record.get("platform")) == "macos" and not current:
        home = environment.get("HOME") or os.path.expanduser("~")
        current = f"{home}/lib:/usr/local/lib:/usr/lib"
    if str(record.get("platform")) == "windows":
        current = ";".join(
            msys_to_native(part) for part in current.split(";") if part
        )
    value = separator.join(additions + ([current] if current else []))
    if value:
        environment[variable] = value
    for key, item in (record.get("set") or {}).items():
        environment[str(key)] = str(item)
    return environment


def toolchain_payload(
    *,
    head_sha: str,
    target: str,
    host: str,
    profile: str,
    cargo_target_dir: str,
    sysroot: str,
    host_libdir: str,
    target_libdir: str,
    cargo_path: str,
    rustc_path: str,
    rustc_version: str,
    cargo_version: str,
) -> dict[str, object]:
    return {
        "schemaVersion": 1,
        "headSha": head_sha,
        "target": target,
        "host": host,
        "profile": profile,
        "cargoTargetDir": cargo_target_dir,
        "sysroot": sysroot,
        "hostLibdir": host_libdir,
        "targetLibdir": target_libdir,
        "cargoPath": cargo_path,
        "rustcPath": rustc_path,
        "rustcVersion": rustc_version,
        "cargoVersion": cargo_version,
    }


def toolchain_problems(
    toolchain: dict[str, object],
    inventory: dict[str, object],
    target: str,
    expected_head: str,
    context_text: bytes,
) -> list[str]:
    problems: list[str] = []
    if toolchain.get("schemaVersion") != 1:
        problems.append("toolchain schema differs")
    if toolchain.get("target") != target:
        problems.append("toolchain target differs")
    if expected_head and toolchain.get("headSha") != expected_head:
        problems.append("toolchain head SHA differs")
    host = str(toolchain.get("host") or "")
    profile = str(toolchain.get("profile") or "")
    sysroot = str(toolchain.get("sysroot") or "")
    host_libdir = str(toolchain.get("hostLibdir") or "")
    target_libdir = str(toolchain.get("targetLibdir") or "")
    cargo_path = str(toolchain.get("cargoPath") or "")
    rustc_path = str(toolchain.get("rustcPath") or "")
    rustc_version = str(toolchain.get("rustcVersion") or "").strip()
    cargo_version = str(toolchain.get("cargoVersion") or "").strip()
    if not host or not sysroot or not host_libdir or not target_libdir:
        problems.append("toolchain paths are incomplete")
    if host != target:
        problems.append("toolchain host does not equal the native target")
    if profile != "ci":
        problems.append("toolchain profile is not ci")
    if not cargo_path or not rustc_path:
        problems.append("toolchain executable paths are incomplete")
    if lexical_components(sysroot, target) is None:
        problems.append("toolchain sysroot is not an absolute normalized path")
    if lexical_components(str(toolchain.get("cargoTargetDir") or ""), target) is None:
        problems.append("toolchain target dir is not an absolute normalized path")
    if not path_within(host_libdir, sysroot, target, strict=True):
        problems.append("toolchain host libdir is not a strict descendant of the sysroot")
    if not path_within(target_libdir, sysroot, target, strict=True):
        problems.append("toolchain target libdir is not a strict descendant of the sysroot")
    if not path_within(cargo_path, sysroot, target, strict=True):
        problems.append("toolchain cargo path is not a strict descendant of the sysroot")
    if not path_within(rustc_path, sysroot, target, strict=True):
        problems.append("toolchain rustc path is not a strict descendant of the sysroot")
    rustc_match = RUSTC_VERSION_RE.match(rustc_version)
    cargo_match = CARGO_VERSION_RE.match(cargo_version)
    if rustc_match is None:
        problems.append("toolchain rustc version is malformed")
    elif rustc_match.group(1) != RUST_VERSION_PIN:
        problems.append(
            f"toolchain rustc version {rustc_match.group(1)} is not {RUST_VERSION_PIN}"
        )
    if cargo_match is None:
        problems.append("toolchain cargo version is malformed")
    elif cargo_match.group(1) != RUST_VERSION_PIN:
        problems.append(
            f"toolchain cargo version {cargo_match.group(1)} is not {RUST_VERSION_PIN}"
        )
    if RUST_VERSION_PIN not in sysroot:
        problems.append("toolchain sysroot does not contain the pinned rust version")
    context = context_text.decode("utf-8", errors="replace")
    context_rustc = next(
        (line.strip() for line in context.splitlines() if line.startswith("rustc ")),
        "",
    )
    context_cargo = next(
        (line.strip() for line in context.splitlines() if line.startswith("cargo ")),
        "",
    )
    if RUSTC_VERSION_RE.match(context_rustc) is None:
        problems.append("build context rustc version is malformed")
    if CARGO_VERSION_RE.match(context_cargo) is None:
        problems.append("build context cargo version is malformed")
    if context_rustc != rustc_version:
        problems.append("toolchain rustc version differs from the build context")
    if not context_cargo or context_cargo != cargo_version:
        problems.append("toolchain cargo version differs from the build context")
    dynamic_paths = inventory.get("dynamicPaths") or {}
    if not isinstance(dynamic_paths, dict):
        problems.append("inventory has no dynamic paths")
    else:
        expected_host_root = normalize_path(
            f"{toolchain.get('cargoTargetDir')}/{profile}", ""
        )
        expected_target_root = normalize_path(
            f"{toolchain.get('cargoTargetDir')}/{target}/{profile}", ""
        )
        if dynamic_paths.get("hostRootDir") != expected_host_root:
            problems.append("inventory host root differs from the toolchain record")
        if dynamic_paths.get("targetRootDir") != expected_target_root:
            problems.append("inventory target root differs from the toolchain record")
        if dynamic_paths.get("hostDepsDir") != expected_host_root + "/deps":
            problems.append("inventory host deps dir differs from the toolchain record")
        if dynamic_paths.get("targetDepsDir") != expected_target_root + "/deps":
            problems.append("inventory target deps dir differs from the toolchain record")
        if not isinstance(dynamic_paths.get("nativeDirsRaw"), list):
            problems.append("inventory native dirs are missing")
        else:
            for raw in dynamic_paths.get("nativeDirsRaw") or []:
                if not isinstance(raw, str):
                    problems.append("inventory native dir entry is not a string")
                    continue
                path = NATIVE_PREFIX_RE.sub("", raw)
                if lexical_components(path, target) is None:
                    problems.append(
                        "inventory native path is relative or contains traversal"
                    )
    return problems


def native_evidence_problems(
    inventory: dict[str, object],
    evidence: object,
) -> list[str]:
    problems: list[str] = []
    dynamic_paths = inventory.get("dynamicPaths") or {}
    recorded = (
        dynamic_paths.get("nativeDirsRaw")
        if isinstance(dynamic_paths, dict)
        else None
    )
    if not isinstance(evidence, list):
        return ["native evidence is not a list of build-script events"]
    raw: list[str] = []
    for event in evidence:
        if not isinstance(event, dict) or event.get("reason") != "build-script-executed":
            problems.append("native evidence contains a non-build-script event")
            continue
        for linked in event.get("linked_paths") or []:
            if isinstance(linked, str) and linked:
                raw.append(linked)
    if not isinstance(recorded, list):
        return problems + ["inventory has no raw native dirs"]
    if sorted(set(raw)) != sorted(set(str(item) for item in recorded)):
        problems.append("inventory native dirs differ from the build script evidence")
    return problems



def tests_list_payload(
    inventory: dict[str, object],
    executions: dict[str, dict[str, object]],
    target: str,
    head_sha: str,
    toolchain: dict[str, object] | None = None,
    metadata: dict[str, object] | None = None,
) -> tuple[dict[str, object], list[str]]:
    problems: list[str] = []
    packages = package_metadata(metadata)
    dynamic_paths = inventory.get("dynamicPaths") or {}
    if not isinstance(dynamic_paths, dict):
        problems.append("inventory has no dynamic paths")
        dynamic_paths = {}
    if inventory.get("target") != target:
        problems.append("inventory target differs from the tested target")
    if head_sha and inventory.get("headSha") != head_sha:
        problems.append("inventory head SHA differs from the expected candidate")
    executables, _, inventory_problems = validate_inventory(inventory, target, head_sha)
    problems.extend(inventory_problems)
    listed: list[dict[str, object]] = []
    for entry in executables:
        if not isinstance(entry, dict) or not isinstance(entry.get("path"), str):
            continue
        path = entry["path"]
        execution = executions.get(path) or {}
        error = str(execution.get("error") or "")
        returncode = execution.get("returncode")
        if error:
            problems.append(f"{entry.get('description')}: listing failed: {error}")
        elif returncode != 0:
            problems.append(
                f"{entry.get('description')}: --list exited {returncode!r}"
            )
        tests, benchmarks, list_problems = parse_list_output(
            execution.get("stdout") or ""
        )
        problems.extend(
            f"{entry.get('description')}: {problem}" for problem in list_problems
        )
        digest = str(execution.get("sha256") or "")
        if DIGEST_RE.match(digest) is None:
            problems.append(f"{entry.get('description')}: no executable sha256 was recorded")
        environment = execution.get("environment")
        compile_kind = str(entry.get("compileKind") or "")
        if compile_kind not in ("host", "target"):
            problems.append(f"{entry.get('description')}: compile kind is not host or target")
        if toolchain is not None:
            package = packages.get(str(entry.get("package"))) or {}
            expected = environment_record(
                toolchain,
                dynamic_paths,
                target,
                str(package.get("manifestDir") or ""),
                str(entry.get("package") or ""),
                str(package.get("version") or ""),
                compile_kind,
            )
            if environment != expected:
                problems.append(
                    f"{entry.get('description')}: recorded environment differs from the derived environment"
                )
        listed.append(
            {
                "package": entry.get("package"),
                "kind": entry.get("kind"),
                "compileKind": compile_kind,
                "description": entry.get("description"),
                "path": path,
                "listingExit": returncode,
                "sha256": digest,
                "environment": environment,
                "tests": tests,
                "benchmarks": benchmarks,
            }
        )
    payload = {
        "schemaVersion": 1,
        "target": target,
        "headSha": head_sha,
        "executables": listed,
        "lists": {entry["path"]: list(entry["tests"]) for entry in listed},
    }
    return payload, problems


def run_listing(
    inventory: dict[str, object],
    packages: dict[str, Path],
    target: str,
    head_sha: str,
    toolchain: dict[str, object] | None = None,
    metadata: dict[str, object] | None = None,
) -> tuple[dict[str, object], list[str], list[str]]:
    executions: dict[str, dict[str, object]] = {}
    log_lines: list[str] = []
    package_info = package_metadata(metadata)
    dynamic_paths = inventory.get("dynamicPaths") or {}
    if not isinstance(dynamic_paths, dict):
        dynamic_paths = {}
    for entry in inventory.get("executables") or []:
        if not isinstance(entry, dict) or not isinstance(entry.get("path"), str):
            continue
        path = entry["path"]
        package_dir = packages.get(str(entry.get("package")))
        info = package_info.get(str(entry.get("package"))) or {}
        record = environment_record(
            toolchain or {},
            dynamic_paths,
            target,
            str(info.get("manifestDir") or ""),
            str(entry.get("package") or ""),
            str(info.get("version") or ""),
            str(entry.get("compileKind") or ""),
        )
        command = [path, "--list", "--format", "terse"]
        try:
            completed = run_process(
                command,
                cwd=str(package_dir) if package_dir is not None else None,
                env=apply_environment(record, dict(os.environ)),
                capture_output=True,
                text=True,
                timeout=LIST_TIMEOUT_SECONDS,
                check=False,
            )
        except (OSError, subprocess.TimeoutExpired) as exc:
            executions[path] = {
                "returncode": None,
                "stdout": "",
                "stderr": "",
                "error": str(exc),
                "environment": record,
            }
            log_lines.append(f"command={' '.join(command)} error={exc}")
            continue
        executions[path] = {
            "returncode": completed.returncode,
            "stdout": completed.stdout or "",
            "stderr": completed.stderr or "",
            "error": "",
            "environment": record,
        }
        try:
            digest = sha256_file(path)
        except OSError as exc:
            digest = ""
            executions[path]["error"] = str(exc)
            problems_note = f"sha256: {exc}"
        else:
            problems_note = ""
        executions[path]["sha256"] = digest
        log_lines.append(
            f"command={' '.join(command)} exit={completed.returncode} sha256={digest}"
        )
        if problems_note:
            log_lines.append(problems_note)
        if completed.stderr:
            log_lines.append(completed.stderr.rstrip("\n"))
    payload, problems = tests_list_payload(
        inventory, executions, target, head_sha, toolchain, metadata
    )
    return payload, problems, log_lines


def ledger_requirements(
    entries: list[dict[str, str]],
    inventory: dict[str, object],
    tests_list: dict[str, object],
    target: str,
    expected_head: str = "",
    toolchain: dict[str, object] | None = None,
    metadata: dict[str, object] | None = None,
) -> dict[str, object]:
    """Map ledger entries to their package lib executable and prove uniqueness."""
    problems: list[str] = []
    counts = ledger_counts(entries)
    packages = package_metadata(metadata)
    dynamic_paths = inventory.get("dynamicPaths") or {}
    if not isinstance(dynamic_paths, dict):
        dynamic_paths = {}
    if tests_list.get("schemaVersion") != 1:
        problems.append("tests-list schema differs")
    if tests_list.get("target") != target:
        problems.append("tests-list target differs")
    if expected_head and tests_list.get("headSha") != expected_head:
        problems.append("tests-list head SHA differs from the expected candidate")
    executables, _, inventory_problems = validate_inventory(inventory, target, "")
    problems.extend(inventory_problems)
    inventory_by_path: dict[str, dict[str, object]] = {
        path_identity(str(entry["path"]), target): entry
        for entry in executables
        if isinstance(entry, dict) and isinstance(entry.get("path"), str)
    }
    host_root = str(dynamic_paths.get("hostRootDir") or "")
    target_root = str(dynamic_paths.get("targetRootDir") or "")
    for identity, built in inventory_by_path.items():
        derived = derive_compile_kind(
            str(built.get("path") or ""), host_root, target_root, target
        )
        if not derived:
            problems.append(f"inventory executable {built.get('path')} is under neither output root")
        elif built.get("compileKind") != derived:
            problems.append(
                f"inventory compile kind for {built.get('path')} differs from its path"
            )
    listed_by_path: dict[str, dict[str, object]] = {}
    listed_entries = tests_list.get("executables")
    if not isinstance(listed_entries, list):
        problems.append("tests-list has no executable listing")
        listed_entries = []
    for listed in listed_entries:
        if not isinstance(listed, dict) or not isinstance(listed.get("path"), str):
            problems.append("tests-list executable entry is malformed")
            continue
        identity = path_identity(listed["path"], target)
        if identity in listed_by_path:
            problems.append(f"tests-list repeats executable {listed['path']}")
            continue
        listed_by_path[identity] = listed
    if set(listed_by_path) != set(inventory_by_path):
        problems.append("tests-list executables differ from the built inventory")
    for identity, entry in listed_by_path.items():
        built = inventory_by_path.get(identity)
        if built is None:
            continue
        if entry.get("package") != built.get("package"):
            problems.append(f"tests-list package differs for {entry.get('path')}")
        if entry.get("kind") != built.get("kind"):
            problems.append(f"tests-list target kind differs for {entry.get('path')}")
        derived_kind = derive_compile_kind(
            str(entry.get("path") or ""), host_root, target_root, target
        )
        if entry.get("compileKind") != derived_kind:
            problems.append(f"tests-list compile kind differs from its path for {entry.get('path')}")
        if entry.get("compileKind") not in ("host", "target"):
            problems.append(f"tests-list compile kind is invalid for {entry.get('path')}")
        if entry.get("listingExit") != 0:
            problems.append(
                f"tests-list listing exit for {entry.get('path')} is "
                f"{entry.get('listingExit')!r}, not 0"
            )
        if not isinstance(entry.get("sha256"), str) or DIGEST_RE.match(
            entry["sha256"]
        ) is None:
            problems.append(f"tests-list sha256 for {entry.get('path')} is malformed")
        if toolchain is not None:
            info = packages.get(str(entry.get("package"))) or {}
            expected = environment_record(
                toolchain,
                dynamic_paths,
                target,
                str(info.get("manifestDir") or ""),
                str(entry.get("package") or ""),
                str(info.get("version") or ""),
                derive_compile_kind(
                    str(entry.get("path") or ""), host_root, target_root, target
                ),
            )
            if entry.get("environment") != expected:
                problems.append(
                    f"tests-list environment for {entry.get('path')} differs from the derived environment"
                )
        for field in ("tests", "benchmarks"):
            names = entry.get(field)
            if not isinstance(names, list) or any(
                not isinstance(name, str) or LIST_LINE_RE.match(f"{name}: test") is None
                for name in names
            ):
                problems.append(f"tests-list {field} for {entry.get('path')} is malformed")
    occurrences: dict[str, list[str]] = {}
    for identity, entry in listed_by_path.items():
        for field in ("tests", "benchmarks"):
            for name in entry.get(field) or []:
                if isinstance(name, str):
                    occurrences.setdefault(name, []).append(identity)
    lib_by_package: dict[str, list[tuple[str, dict[str, object]]]] = {}
    for identity, entry in inventory_by_path.items():
        kinds = set(entry.get("kind") or ())
        if kinds & {"lib", "proc-macro"}:
            lib_by_package.setdefault(str(entry.get("package")), []).append(
                (identity, entry)
            )
    resolved: list[dict[str, object]] = []
    for entry in entries:
        package = entry["package"]
        test = entry["test"]
        libs = lib_by_package.get(package, [])
        path = None
        description = None
        if len(libs) != 1:
            problems.append(
                f"ledger package {package} has {len(libs)} library test executables"
            )
        else:
            identity, built = libs[0]
            path = built.get("path")
            description = built.get("description")
            listed = listed_by_path.get(identity)
            if listed is None:
                problems.append(f"ledger package {package} library was not listed")
            else:
                names = listed.get("tests")
                if not isinstance(names, list) or test not in names:
                    problems.append(
                        f"ledger test {package}::{test} is not listed in the package library"
                    )
                if test in (listed.get("benchmarks") or []):
                    problems.append(
                        f"ledger test {package}::{test} is listed as a benchmark"
                    )
        found = occurrences.get(test, [])
        if len(found) != 1:
            problems.append(
                f"test path {test} appears in {len(found)} inventoried executables, not 1"
            )
        built_kind = ""
        if len(libs) == 1:
            built_kind = str(libs[0][1].get("compileKind") or "")
        resolved.append(
            {
                "package": package,
                "test": test,
                "path": path,
                "description": description,
                "compileKind": built_kind,
                "slug": failure_slug(entry),
            }
        )
    population = {
        identity: len(entry.get("tests") or [])
        for identity, entry in listed_by_path.items()
    }
    hashes = {
        identity: str(entry.get("sha256"))
        for identity, entry in listed_by_path.items()
    }
    return {
        "entries": resolved,
        "counts": counts,
        "population": population,
        "hashes": hashes,
        "dynamicPaths": dynamic_paths,
        "problems": problems,
    }


def parse_failure_tail(
    lines: list[str], result_index: int, lower_bound: int
) -> tuple[list[str], int | None, list[str]]:
    """Parse libtest's final failure list immediately before a result line.

    libtest 1.99.1 prints, for a failed group::

        failures:
            <name>
            <name>

        test result: FAILED. …

    The caller has already proved there is exactly one whole-line result in the
    section, so the list contiguous to it is libtest's own final list. Nothing
    above it is interpreted.
    """
    problems: list[str] = []
    names: list[str] = []
    if result_index - 1 < lower_bound or lines[result_index - 1].strip():
        return names, None, [
            "no blank line between the final failure list and the result"
        ]
    index = result_index - 2
    while index > lower_bound:
        line = lines[index]
        if line.startswith("    ") and not line.startswith("     ") and line[4:].strip():
            names.insert(0, line[4:].strip())
            index -= 1
            continue
        break
    if not names:
        return names, None, ["the final failure list is empty"]
    if index < lower_bound or lines[index] != "failures:":
        problems.append("the final failure list is not introduced by 'failures:'")
    return names, index, problems


def _banner_path(line: str) -> tuple[str, str] | None:
    match = BANNER_RE.match(line)
    if match is None:
        return None
    rest = match.group(1).rstrip()
    if line.lstrip().startswith("Doc-tests "):
        return ("doc", rest)
    executable = EXECUTABLE_RE.match(rest)
    if executable is None:
        return ("bad", rest)
    return ("exe", executable.group(2))


def ledger_sections(
    raw: bytes, target: str, requirements: dict[str, object]
) -> tuple[list[dict[str, object]], list[str]]:
    """Locate each ledger package's lib section and its genuine failure tail."""
    problems: list[str] = []
    sections: list[dict[str, object]] = []
    lines = raw.decode("utf-8", errors="replace").splitlines()

    def terminator(line: str) -> bool:
        return bool(
            BANNER_RE.match(line)
            or line.startswith("error:")
            or line.startswith("Caused by:")
            or line.startswith(MARKER_PREFIX)
        )

    ends = [index for index, line in enumerate(lines) if terminator(line)]
    by_package: dict[str, list[dict[str, object]]] = {}
    for entry in requirements.get("entries") or []:
        if isinstance(entry, dict) and isinstance(entry.get("package"), str):
            by_package.setdefault(entry["package"], []).append(entry)
    for package, package_entries in by_package.items():
        paths = {
            path_identity(str(entry["path"]), target)
            for entry in package_entries
            if isinstance(entry.get("path"), str)
        }
        if len(paths) != 1:
            problems.append(f"{package}: ledger entries do not share one lib executable")
            continue
        identity = next(iter(paths))
        starts = []
        for index, line in enumerate(lines):
            banner = _banner_path(line)
            if banner is not None and banner[0] == "exe" and path_identity(
                banner[1], target
            ) == identity:
                starts.append(index)
        if len(starts) != 1:
            problems.append(f"{package}: ledger executable banner appears {len(starts)} times")
            continue
        start = starts[0]
        end = next((index for index in ends if index > start), None)
        if end is None:
            problems.append(f"{package}: ledger executable section has no end")
            continue
        results = [
            index
            for index in range(start + 1, end)
            if lines[index].startswith("test result:")
        ]
        if len(results) != 1:
            problems.append(
                f"{package}: section has {len(results)} whole-line test result lines, not 1"
            )
            continue
        result_index = results[0]
        result = RESULT_RE.match(lines[result_index])
        if result is None:
            problems.append(f"{package}: the ledger section result is malformed")
            continue
        last_nonblank = max(
            index for index in range(start + 1, end) if lines[index].strip()
        )
        if last_nonblank != result_index:
            problems.append(
                f"{package}: non-blank line after the ledger section result"
            )
        names, final_failures, tail_problems = parse_failure_tail(
            lines, result_index, start
        )
        problems.extend(f"{package}: {problem}" for problem in tail_problems)
        first_failures = next(
            (index for index in range(start + 1, result_index) if lines[index] == "failures:"),
            None,
        )
        sections.append(
            {
                "package": package,
                "path": identity,
                "start": start,
                "end": end,
                "resultIndex": result_index,
                "result": result,
                "names": names,
                "firstFailures": first_failures,
                "finalFailures": final_failures,
            }
        )
    return sections, problems


def ledger_section_problems(
    sections: list[dict[str, object]], requirements: dict[str, object]
) -> list[str]:
    """Clause N: the genuine final list equals the package's ledger paths."""
    problems: list[str] = []
    counts = requirements["counts"]
    expected_by_package: dict[str, set[str]] = {}
    for entry in requirements.get("entries") or []:
        if isinstance(entry, dict) and isinstance(entry.get("package"), str):
            expected_by_package.setdefault(entry["package"], set()).add(
                str(entry.get("test"))
            )
    for section in sections:
        package = str(section["package"])
        label = f"{package} lib"
        result = section["result"]
        status, _, failed, _, _, filtered, _ = result.groups()
        count = int(counts.get(package, 0))
        if status != "FAILED":
            problems.append(f"{label}: the ledger section result is {status}, not FAILED")
        if int(failed) != count:
            problems.append(
                f"{label}: section failed count {failed} differs from ledger count {count}"
            )
        if int(filtered) != 0:
            problems.append(f"{label}: ledger section reports {filtered} filtered out, not 0")
        names = list(section["names"])
        if len(names) != len(set(names)):
            problems.append(f"{label}: the final failure list repeats a name")
        if len(names) != int(failed):
            problems.append(
                f"{label}: final failure list has {len(names)} names for {failed} failed"
            )
        expected = expected_by_package.get(package, set())
        actual = set(names)
        if actual != expected:
            missing = sorted(expected - actual)
            extra = sorted(actual - expected)
            if missing:
                problems.append(
                    f"{label}: ledger tests missing from the unfiltered failure list: "
                    + ", ".join(missing)
                )
            if extra:
                problems.append(
                    f"{label}: non-ledger tests in the unfiltered failure list: "
                    + ", ".join(extra)
                )
    return problems


def cargo_level_problems(
    raw: bytes,
    cargo_exit: int | None,
    failed_groups: int,
    requirements: dict[str, object],
    sections: list[dict[str, object]],
) -> list[str]:
    """Judge Cargo's own failure reports exactly, without test-name parsing."""
    problems: list[str] = []
    lines = raw.decode("utf-8", errors="replace").splitlines()
    packages = sorted(requirements["counts"])
    expected_reruns = [
        f"error: test failed, to rerun pass `-p {package} --lib`" for package in packages
    ]
    reruns: list[str] = []
    footers: list[str] = []
    errors: list[str] = []
    for line in lines:
        if not line.startswith("error:"):
            continue
        errors.append(line)
        if RERUN_LIB_RE.match(line):
            reruns.append(line)
        elif FOOTER_RE.match(line):
            footers.append(line)
        else:
            problems.append(f"Cargo failure line is not allowed: {line.strip()}")
    if cargo_exit != 101 and errors:
        problems.append(f"Cargo printed failure lines with exit {cargo_exit!r}, not 101")
    if sorted(reruns) != sorted(expected_reruns):
        problems.append(
            "Cargo rerun reports do not name exactly one lib target per ledger package"
        )
    if len(footers) != 1:
        problems.append(
            f"expected exactly one Cargo failed-target footer, found {len(footers)}"
        )
    inert = [
        (int(section["firstFailures"]), int(section["finalFailures"]))
        for section in sections
        if isinstance(section.get("firstFailures"), int)
        and isinstance(section.get("finalFailures"), int)
        and section["finalFailures"] > section["firstFailures"]
    ]
    footer_block: set[int] = set()
    if len(footers) == 1:
        footer_index = lines.index(footers[0])
        count = int(FOOTER_RE.match(footers[0]).group(1))
        if count != len(packages):
            problems.append(
                f"Cargo failed-target footer count is {count}, expected {len(packages)}"
            )
        targets: list[str] = []
        index = footer_index + 1
        while index < len(lines) and FOOTER_TARGET_RE.match(lines[index]):
            footer_block.add(index)
            target = FOOTER_LIB_TARGET_RE.match(lines[index])
            if target is None:
                problems.append(
                    f"Cargo failed-target footer lists a non-lib target: {lines[index].strip()}"
                )
            else:
                targets.append(target.group(1))
            index += 1
        if sorted(targets) != packages:
            problems.append(
                "Cargo failed-target footer does not list exactly the ledger packages' lib targets"
            )
        marker = next(
            (i for i, line in enumerate(lines) if line.startswith(MARKER_PREFIX)), None
        )
        if marker is not None and any(lines[i].strip() for i in range(index, marker)):
            problems.append("unexpected non-blank line after the Cargo failed-target footer")
    for index, line in enumerate(lines):
        if TARGET_SHAPED_RE.match(line) is None:
            continue
        if index in footer_block:
            continue
        if any(start <= index < end for start, end in inert):
            continue
        problems.append(f"orphaned Cargo footer-target line is not allowed: {line.strip()}")
    if failed_groups != len(packages):
        problems.append(
            f"the unfiltered run failed {failed_groups} groups, expected {len(packages)}"
        )
    for index, line in enumerate(lines):
        if ABNORMAL_CAUSE_RE.search(line) is None:
            continue
        if any(start <= index < end for start, end in inert):
            continue
        problems.append(f"abnormal Cargo cause line is not allowed: {line.strip()}")
    return problems


def ledger_unfiltered_problems(
    parsed: dict[str, object],
    raw: bytes,
    inventory: dict[str, object],
    entries: list[dict[str, str]],
    target: str,
    cargo_exit: int | None,
    requirements: dict[str, object],
) -> list[str]:
    problems = [
        problem
        for problem in structure_problems(parsed, inventory, target)
        if not problem.startswith("Cargo failure summary:")
    ]
    counts = requirements["counts"]
    population = {
        str(path): int(count)
        for path, count in (requirements.get("population") or {}).items()
    }
    by_path = {
        path_identity(str(entry["path"]), target): entry
        for entry in inventory.get("executables") or []
        if isinstance(entry, dict) and isinstance(entry.get("path"), str)
    }
    failed_groups = 0
    for suite in parsed["targets"]:
        if suite["kind"] == "executable":
            identity = path_identity(str(suite.get("path", "")), target)
            built = by_path.get(identity)
            package = str(built.get("package")) if built is not None else ""
            is_lib = bool(set(built.get("kind") or ()) & {"lib", "proc-macro"}) if built is not None else False
            population_count = population.get(identity)
            for group in suite["groups"]:
                result = group["result"]
                if result is None:
                    continue
                total = (
                    int(result["passed"])
                    + int(result["failed"])
                    + int(result["ignored"])
                    + int(result["measured"])
                    + int(result["filteredOut"])
                )
                if population_count is None:
                    problems.append(f"{suite['identity']}: no --list population was recorded")
                elif total != population_count:
                    problems.append(
                        f"{suite['identity']}: result population {total} differs from "
                        f"the {population_count} listed tests"
                    )
                if result["filteredOut"] != 0:
                    problems.append(f"{suite['identity']}: tests were filtered out")
                if result["status"] == "FAILED":
                    failed_groups += 1
                    if not (
                        is_lib
                        and package in counts
                        and result["failed"] == counts[package]
                    ):
                        problems.append(
                            f"{package or suite['identity']}: FAILED is not an allowed known-failing result"
                        )
                else:
                    if result["failed"] != 0:
                        problems.append(f"{suite['identity']}: ok result with failed tests")
                    if is_lib and package in counts:
                        problems.append(
                            f"{suite['identity']}: known-failing ledger tests did not fail"
                        )
        else:
            for group in suite["groups"]:
                result = group["result"]
                if result is None:
                    continue
                if result["status"] != "ok" or result["failed"] != 0:
                    problems.append(f"doctest {suite['crate']}: a doctest failed")
                if result["filteredOut"] != 0:
                    problems.append(f"doctest {suite['crate']}: doctests were filtered out")
    if failed_groups != len(counts):
        problems.append(
            f"the unfiltered run failed {failed_groups} executables, "
            f"expected the {len(counts)} ledger packages"
        )
    totals = parsed["totals"]
    if totals["failed"] != len(entries):
        problems.append(
            f"the unfiltered run failed {totals['failed']} tests, expected {len(entries)}"
        )
    if totals["filteredOut"] != 0:
        problems.append("the unfiltered run filtered out tests")
    sections, section_map_problems = ledger_sections(raw, target, requirements)
    problems.extend(section_map_problems)
    problems.extend(ledger_section_problems(sections, requirements))
    problems.extend(
        cargo_level_problems(raw, cargo_exit, failed_groups, requirements, sections)
    )
    return problems


def complement_problems(
    parsed: dict[str, object],
    raw: bytes,
    inventory: dict[str, object],
    entries: list[dict[str, str]],
    target: str,
    requirements: dict[str, object],
) -> list[str]:
    problems = structure_problems(parsed, inventory, target)
    counts = requirements["counts"]
    population = {
        str(path): int(count)
        for path, count in (requirements.get("population") or {}).items()
    }
    by_path = {
        path_identity(str(entry["path"]), target): entry
        for entry in inventory.get("executables") or []
        if isinstance(entry, dict) and isinstance(entry.get("path"), str)
    }
    total_filtered = 0
    for suite in parsed["targets"]:
        for group in suite["groups"]:
            result = group["result"]
            if result is None:
                continue
            total_filtered += int(result["filteredOut"])
            total = (
                int(result["passed"])
                + int(result["failed"])
                + int(result["ignored"])
                + int(result["measured"])
                + int(result["filteredOut"])
            )
            if suite["kind"] != "executable":
                expected = 0
                population_count = None
            else:
                identity = path_identity(str(suite.get("path", "")), target)
                built = by_path.get(identity)
                package = str(built.get("package")) if built is not None else ""
                is_lib = bool(set(built.get("kind") or ()) & {"lib", "proc-macro"}) if built is not None else False
                expected = counts.get(package, 0) if is_lib else 0
                population_count = population.get(identity)
            if result["status"] != "ok" or result["failed"] != 0:
                problems.append(
                    f"{suite['identity']}: the complement run is not all-ok"
                )
            if population_count is not None and total != population_count:
                problems.append(
                    f"{suite['identity']}: complement population {total} differs from "
                    f"the {population_count} listed tests"
                )
            if suite["kind"] == "executable" and population_count is None:
                problems.append(f"{suite['identity']}: no --list population was recorded")
            if int(result["filteredOut"]) != expected:
                problems.append(
                    f"{suite['identity']}: {result['filteredOut']} filtered out, "
                    f"expected {expected}"
                )
    if total_filtered != len(entries):
        problems.append(
            f"the complement run filtered out {total_filtered} tests, "
            f"expected exactly {len(entries)}"
        )
    if parsed["totals"]["failed"] != 0:
        problems.append("the complement run failed tests")
    lines = raw.decode("utf-8", errors="replace").splitlines()
    for line in lines:
        if line.startswith("error:") or ABNORMAL_CAUSE_RE.search(line):
            problems.append(f"the complement run printed a Cargo failure line: {line.strip()}")
    return problems


def envelope_problems(
    raw: bytes,
    evidence_text: bytes,
    exit_text: str,
    required_exit: int,
    expected_command: str,
    expected_head: str,
) -> list[str]:
    problems: list[str] = []
    evidence = parse_kv(evidence_text)
    try:
        cargo_exit = int(exit_text.strip())
    except ValueError:
        cargo_exit = None
    head_sha, command = log_header(raw)
    marker = f"{MARKER_PREFIX}cargo_exit={required_exit} tee_exit=0"
    lines = raw.decode("utf-8", errors="replace").splitlines()
    markers = [line for line in lines if line.startswith(MARKER_PREFIX)]
    nonempty = [line for line in lines if line.strip()]
    if cargo_exit != required_exit:
        problems.append(f"cargo exit is {cargo_exit!r}, not {required_exit}")
    if evidence.get("cargo_exit") != str(required_exit):
        problems.append("log evidence cargo_exit differs")
    if evidence.get("tee_exit") != "0":
        problems.append("log evidence tee_exit is not 0")
    if evidence.get("bytes") != str(len(raw)):
        problems.append("log evidence byte count differs from the uploaded log")
    if evidence.get("sha256") != sha256_bytes(raw):
        problems.append("log evidence sha256 differs from the uploaded log")
    if markers != [marker]:
        problems.append("exactly one successful completion marker is required")
    if not nonempty or nonempty[-1].strip() != marker:
        problems.append("the completion marker is not the last log line")
    if head_sha is None:
        problems.append("the log has no head_sha line")
    elif expected_head and head_sha != expected_head:
        problems.append("the log head SHA differs from the expected candidate")
    if command != expected_command:
        problems.append("the log command differs from the expected command")
    return problems


def validate_unfiltered_log(
    target: str,
    raw: bytes,
    evidence_text: bytes,
    exit_text: str,
    inventory: dict[str, object],
    entries: list[dict[str, str]],
    requirements: dict[str, object],
    expected_head: str,
) -> tuple[dict[str, object], list[str]]:
    parsed = parse_log(raw, target)
    required_exit = 0 if not entries else 101
    problems = envelope_problems(
        raw,
        evidence_text,
        exit_text,
        required_exit,
        COMMAND.format(target=target),
        expected_head,
    )
    if entries:
        problems.extend(
            ledger_unfiltered_problems(
                parsed, raw, inventory, entries, target, required_exit, requirements
            )
        )
    else:
        problems.extend(reconcile(parsed, inventory, target))
    return parsed, problems


def validate_complement_log(
    target: str,
    raw: bytes,
    evidence_text: bytes,
    exit_text: str,
    inventory: dict[str, object],
    entries: list[dict[str, str]],
    requirements: dict[str, object],
    expected_head: str,
) -> tuple[dict[str, object], list[str]]:
    parsed = parse_log(raw, target)
    problems = envelope_problems(
        raw,
        evidence_text,
        exit_text,
        0,
        complement_command(target, entries),
        expected_head,
    )
    problems.extend(
        complement_problems(parsed, raw, inventory, entries, target, requirements)
    )
    return parsed, problems


def manifest_directory(value: str) -> str:
    """Return the parent directory of a manifest path on any host OS."""
    normalized = value.replace("\\", "/").rstrip("/")
    return normalized.rsplit("/", 1)[0] if "/" in normalized else normalized


def package_metadata(metadata: dict[str, object] | None) -> dict[str, dict[str, str]]:
    packages: dict[str, dict[str, str]] = {}
    if not isinstance(metadata, dict):
        return packages
    for package in metadata.get("packages") or []:
        if (
            isinstance(package, dict)
            and isinstance(package.get("name"), str)
            and isinstance(package.get("manifest_path"), str)
        ):
            packages[package["name"]] = {
                "version": str(package.get("version") or ""),
                "manifestDir": manifest_directory(package["manifest_path"]),
            }
    return packages


def package_directories(metadata: dict[str, object] | None) -> dict[str, str]:
    packages: dict[str, str] = {}
    if not isinstance(metadata, dict):
        return packages
    for package in metadata.get("packages") or []:
        if (
            isinstance(package, dict)
            and isinstance(package.get("name"), str)
            and isinstance(package.get("manifest_path"), str)
        ):
            packages[package["name"]] = manifest_directory(package["manifest_path"])
    return packages


def failure_records(
    requirements: dict[str, object],
    directory: Path,
    target: str,
    metadata: dict[str, object] | None,
    toolchain: dict[str, object] | None = None,
) -> tuple[list[dict[str, object]], list[str]]:
    """Verify one structured direct-run record per ledger entry."""
    records: list[dict[str, object]] = []
    problems: list[str] = []
    population = {
        str(path): int(count)
        for path, count in (requirements.get("population") or {}).items()
    }
    hashes = {
        str(path): str(digest)
        for path, digest in (requirements.get("hashes") or {}).items()
    }
    directories = package_directories(metadata)
    package_info = package_metadata(metadata)
    dynamic_paths = requirements.get("dynamicPaths") or {}
    if not isinstance(dynamic_paths, dict):
        dynamic_paths = {}
    expected_entries = [
        entry
        for entry in (requirements.get("entries") or [])
        if isinstance(entry, dict)
    ]
    expected_slugs = {str(entry["slug"]) for entry in expected_entries}
    try:
        actual_slugs = {path.stem for path in directory.glob("*.json")}
    except OSError:
        actual_slugs = set()
    if actual_slugs != expected_slugs:
        problems.append(
            "direct-run records differ from the ledger entries: "
            f"{len(actual_slugs)} records for {len(expected_slugs)} entries"
        )
    for entry in expected_entries:
        slug = str(entry["slug"])
        package = str(entry["package"])
        test = str(entry["test"])
        path = str(entry.get("path"))
        label = f"{package}::{test}"
        try:
            data = json.loads((directory / f"{slug}.json").read_text(encoding="utf-8"))
            output = (directory / f"{slug}.log").read_bytes()
        except (OSError, ValueError):
            problems.append(f"{label}: the direct-run record or output is missing")
            records.append({"package": package, "test": test, "exit": None})
            continue
        record_problems: list[str] = []
        if data.get("schemaVersion") != 1:
            record_problems.append("schema differs")
        if data.get("package") != package or data.get("test") != test:
            record_problems.append("ledger entry differs")
        if data.get("executable") != path:
            record_problems.append("executable path differs")
        identity = path_identity(path, target)
        expected_digest = hashes.get(identity)
        digest = data.get("executableSha256")
        if not isinstance(digest, str) or DIGEST_RE.match(digest) is None:
            record_problems.append("executable sha256 is malformed")
        elif expected_digest is None or digest != expected_digest:
            record_problems.append("executable sha256 differs from the listing record")
        expected_argv = [path, "--exact", test]
        if data.get("argv") != expected_argv:
            record_problems.append("argv differs from the ledger entry")
        expected_cwd = directories.get(package)
        if expected_cwd is None or normalize_path(
            str(data.get("cwd")), target
        ) != normalize_path(expected_cwd, target):
            record_problems.append("cwd differs from the package directory")
        if toolchain is not None:
            info = package_info.get(package) or {}
            expected_environment = environment_record(
                toolchain,
                dynamic_paths,
                target,
                str(info.get("manifestDir") or ""),
                package,
                str(info.get("version") or ""),
                str(entry.get("compileKind") or ""),
            )
            if data.get("environment") != expected_environment:
                record_problems.append(
                    "environment differs from the derived environment"
                )
        exit_value = data.get("exit")
        if not isinstance(exit_value, int):
            record_problems.append("exit is not an integer")
        elif exit_value == 0:
            record_problems.append("listed test passes: remove it from the ledger")
        elif exit_value != 101:
            record_problems.append(f"abnormal exit {exit_value!r}, not 101")
        started = data.get("startedAt")
        ended = data.get("endedAt")
        seconds = data.get("seconds")
        if (
            isinstance(started, bool)
            or isinstance(ended, bool)
            or not isinstance(started, int)
            or not isinstance(ended, int)
            or ended < started
        ):
            record_problems.append("start/end times are malformed")
        if (
            isinstance(seconds, bool)
            or not isinstance(seconds, (int, float))
            or not math.isfinite(float(seconds))
            or float(seconds) < 0
        ):
            record_problems.append("duration is malformed")
        if data.get("outputFile") != f"{slug}.log":
            record_problems.append("output file name differs")
        output_digest = data.get("outputSha256")
        if (
            not isinstance(output_digest, str)
            or DIGEST_RE.match(output_digest) is None
            or output_digest != sha256_bytes(output)
        ):
            record_problems.append("output sha256 differs from the uploaded output")
        lines = output.decode("utf-8", errors="replace").splitlines()
        results = [
            index for index, line in enumerate(lines) if line.startswith("test result:")
        ]
        listed_count = population.get(identity)
        if len(results) != 1:
            record_problems.append(
                f"the direct-run output has {len(results)} whole-line result lines, not 1"
            )
        elif listed_count is None:
            record_problems.append("no listed population for the direct-run executable")
        else:
            result_index = results[0]
            match = RESULT_RE.match(lines[result_index])
            last_nonblank = max(
                index for index, line in enumerate(lines) if line.strip()
            )
            names, final_failures, tail_problems = parse_failure_tail(
                lines, result_index, 0
            )
            if match is None:
                record_problems.append("the direct-run result is malformed")
            else:
                status, passed, failed, ignored, measured, filtered, _ = match.groups()
                if (
                    status != "FAILED"
                    or int(passed) != 0
                    or int(failed) != 1
                    or int(ignored) != 0
                    or int(measured) != 0
                    or int(filtered) != listed_count - 1
                ):
                    record_problems.append(
                        "the direct run did not run and fail exactly one test"
                    )
            if last_nonblank != result_index:
                record_problems.append("non-blank line after the direct-run result")
            if tail_problems:
                record_problems.extend(tail_problems)
            if names != [test]:
                record_problems.append(
                    "the direct-run final failure list does not name exactly the ledger test"
                )
        problems.extend(f"{label}: {problem}" for problem in record_problems)
        records.append(
            {
                "package": package,
                "test": test,
                "executable": path,
                "executableSha256": digest,
                "argv": data.get("argv"),
                "cwd": data.get("cwd"),
                "exit": exit_value,
                "startedAt": started,
                "endedAt": ended,
                "seconds": seconds,
                "outputFile": data.get("outputFile"),
                "outputSha256": output_digest,
            }
        )
    return records, problems


def ledger_digest_problems(directory: Path, ledger_raw: bytes) -> list[str]:
    try:
        text = (directory / "ledger.sha256").read_text(encoding="utf-8")
    except OSError:
        return ["the recorded ledger digest is missing"]
    tokens = text.split()
    if not tokens or DIGEST_RE.match(tokens[0]) is None:
        return ["the recorded ledger digest is malformed"]
    if tokens[0] != sha256_bytes(ledger_raw):
        return ["the recorded ledger digest differs from the candidate ledger"]
    return []


def binary_identity_problems(
    directory: Path,
    requirements: dict[str, object],
    target: str,
    expected_head: str,
) -> list[str]:
    """Require the L-recorded executable hashes at every checkpoint."""
    problems: list[str] = []
    expected = {
        str(path): str(digest)
        for path, digest in (requirements.get("hashes") or {}).items()
    }
    checkpoints = (
        "binaries-before-k.json",
        "binaries-before-f.json",
        "binaries-after-f.json",
    )
    for name in checkpoints:
        try:
            payload = json.loads((directory / name).read_text(encoding="utf-8"))
        except (OSError, ValueError):
            problems.append(f"{name} is missing or malformed")
            continue
        if payload.get("schemaVersion") != 1:
            problems.append(f"{name}: schema differs")
        if payload.get("target") != target:
            problems.append(f"{name}: target differs")
        if payload.get("headSha") != expected_head:
            problems.append(f"{name}: head SHA differs")
        if payload.get("ok") is not True:
            problems.append(f"{name}: the binary check did not pass")
        if payload.get("problems"):
            problems.append(f"{name}: the binary check recorded problems")
        entries = payload.get("executables")
        if not isinstance(entries, list):
            problems.append(f"{name}: no executable records")
            continue
        actual: dict[str, str] = {}
        for entry in entries:
            if not isinstance(entry, dict) or not isinstance(entry.get("path"), str):
                problems.append(f"{name}: malformed executable record")
                continue
            identity = path_identity(entry["path"], target)
            digest = entry.get("sha256")
            if not isinstance(digest, str) or DIGEST_RE.match(digest) is None:
                problems.append(f"{name}: malformed executable sha256")
                continue
            actual[identity] = digest
        if set(actual) != set(expected):
            problems.append(f"{name}: executable set differs from the listing")
        for identity, digest in actual.items():
            if expected.get(identity) != digest:
                problems.append(
                    f"{name}: executable changed since the listing: {identity}"
                )
    return problems


def doctest_totals(parsed: dict[str, object]) -> dict[str, tuple[int, ...]]:
    totals: dict[str, tuple[int, ...]] = {}
    for suite in parsed["targets"]:
        if suite["kind"] != "doctest":
            continue
        counts = [0, 0, 0, 0, 0, 0]
        for group in suite["groups"]:
            result = group["result"]
            if result is None:
                continue
            counts[0] += 1
            counts[1] += int(result["passed"])
            counts[2] += int(result["failed"])
            counts[3] += int(result["ignored"])
            counts[4] += int(result["measured"])
            counts[5] += int(result["filteredOut"])
        totals[str(suite["crate"])] = tuple(counts)
    return totals


def evaluate_target_dir(
    directory: Path, target: str, expected_head: str, ledger_raw: bytes
) -> tuple[dict[str, object], list[str]]:
    """Re-derive the whole per-target verdict from uploaded artifacts."""
    entries, problems = parse_ledger(ledger_raw)
    result: dict[str, object] = {
        "target": target,
        "ledgerSha256": sha256_bytes(ledger_raw),
        "ledgerCount": len(entries),
        "ledger": entries,
        "unfilteredExit": None,
        "complementExit": None,
        "failureExits": [],
        "unfilteredTotals": None,
        "complementTotals": None,
        "passed": False,
    }
    try:
        inventory_raw = (directory / "inventory.json").read_text(encoding="utf-8")
        inventory = json.loads(inventory_raw)
    except (OSError, ValueError):
        problems.append("inventory.json is missing or malformed")
        return result, problems
    if inventory.get("target") != target:
        problems.append("inventory target differs")
    if inventory.get("headSha") != expected_head:
        problems.append("inventory head SHA differs from the expected candidate")
    if not entries:
        result["passed"] = True
        try:
            raw = (directory / "workspace-full.log").read_bytes()
            evidence = (directory / "log.evidence").read_bytes()
            exit_text = (directory / "cargo.exit").read_text(encoding="utf-8")
        except OSError:
            problems.append("the unfiltered log, evidence or exit is missing")
            return result, problems
        parsed, target_problems = validate_target_log(
            target, raw, evidence, exit_text, inventory
        )
        try:
            result["unfilteredExit"] = int(exit_text.strip())
        except ValueError:
            result["unfilteredExit"] = None
        result["unfilteredTotals"] = parsed["totals"]
        head, _ = log_header(raw)
        result["headSha"] = head
        if head != expected_head:
            target_problems.append("the log head SHA differs from the expected candidate")
        problems.extend(target_problems)
        result["passed"] = not problems
        return result, problems

    required = (
        "workspace-full.log",
        "log.evidence",
        "cargo.exit",
        "complement.log",
        "complement.evidence",
        "complement.exit",
        "complement.argv.json",
        "tests-list.json",
        "ledger.sha256",
        "metadata.json",
        "toolchain.json",
        "context.log",
        "native-evidence.json",
        "binaries-before-k.json",
        "binaries-before-f.json",
        "binaries-after-f.json",
    )
    for name in required:
        if not (directory / name).is_file():
            problems.append(f"{name} is missing")
    try:
        tests_list = json.loads((directory / "tests-list.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        problems.append("tests-list.json is missing or malformed")
        tests_list = {}
    try:
        metadata = json.loads((directory / "metadata.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        problems.append("metadata.json is missing or malformed")
        metadata = {}
    try:
        toolchain = json.loads((directory / "toolchain.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        problems.append("toolchain.json is missing or malformed")
        toolchain = {}
    try:
        context_text = (directory / "context.log").read_bytes()
    except OSError:
        problems.append("context.log is missing")
        context_text = b""
    problems.extend(
        toolchain_problems(toolchain, inventory, target, expected_head, context_text)
    )
    try:
        native_evidence = json.loads(
            (directory / "native-evidence.json").read_text(encoding="utf-8")
        )
    except (OSError, ValueError):
        problems.append("native-evidence.json is missing or malformed")
        native_evidence = []
    problems.extend(native_evidence_problems(inventory, native_evidence))
    requirements = ledger_requirements(
        entries, inventory, tests_list, target, expected_head, toolchain, metadata
    )
    problems.extend(requirements["problems"])
    problems.extend(ledger_digest_problems(directory, ledger_raw))
    problems.extend(complement_argv_problems(directory, target, entries))
    problems.extend(
        binary_identity_problems(directory, requirements, target, expected_head)
    )
    parsed_unfiltered = None
    parsed_complement = None
    try:
        unfiltered_raw = (directory / "workspace-full.log").read_bytes()
        unfiltered_evidence = (directory / "log.evidence").read_bytes()
        unfiltered_exit = (directory / "cargo.exit").read_text(encoding="utf-8")
        parsed_unfiltered, unfiltered_problems = validate_unfiltered_log(
            target,
            unfiltered_raw,
            unfiltered_evidence,
            unfiltered_exit,
            inventory,
            entries,
            requirements,
            expected_head,
        )
        result["unfilteredExit"] = int(unfiltered_exit.strip())
        result["unfilteredTotals"] = parsed_unfiltered["totals"]
        head, _ = log_header(unfiltered_raw)
        result["headSha"] = head
    except (OSError, ValueError):
        problems.append("the unfiltered run artifacts are missing or malformed")
        unfiltered_problems = []
    problems.extend(unfiltered_problems)
    try:
        complement_raw = (directory / "complement.log").read_bytes()
        complement_evidence = (directory / "complement.evidence").read_bytes()
        complement_exit = (directory / "complement.exit").read_text(encoding="utf-8")
        parsed_complement, complement_problems_list = validate_complement_log(
            target,
            complement_raw,
            complement_evidence,
            complement_exit,
            inventory,
            entries,
            requirements,
            expected_head,
        )
        result["complementExit"] = int(complement_exit.strip())
        result["complementTotals"] = parsed_complement["totals"]
    except (OSError, ValueError):
        problems.append("the complement run artifacts are missing or malformed")
        complement_problems_list = []
    problems.extend(complement_problems_list)
    if parsed_unfiltered is not None and parsed_complement is not None:
        unfiltered_docs = doctest_totals(parsed_unfiltered)
        complement_docs = doctest_totals(parsed_complement)
        if unfiltered_docs != complement_docs:
            problems.append("the U and K doctest group totals differ")
    records, failure_problems = failure_records(
        requirements, directory / "failures", target, metadata, toolchain
    )
    result["failureExits"] = records
    problems.extend(failure_problems)
    result["passed"] = not problems
    return result, problems


def list_tests(
    *,
    inventory_path: Path,
    metadata_path: Path,
    toolchain_path: Path,
    output: Path,
    log: Path,
) -> int:
    try:
        inventory = json.loads(inventory_path.read_text(encoding="utf-8"))
        metadata = json.loads(metadata_path.read_text(encoding="utf-8"))
        toolchain = json.loads(toolchain_path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        print(f"listing blocked: {exc}", file=sys.stderr)
        return 1
    packages: dict[str, Path] = {}
    for package in metadata.get("packages") or []:
        if isinstance(package, dict) and package.get("name") and package.get("manifest_path"):
            packages[package["name"]] = Path(package["manifest_path"]).parent
    target = str(inventory.get("target"))
    head_sha = str(inventory.get("headSha") or "")
    payload, problems, log_lines = run_listing(
        inventory, packages, target, head_sha, toolchain, metadata
    )
    payload["problems"] = problems
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(
        json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    log.parent.mkdir(parents=True, exist_ok=True)
    log.write_text("\n".join(log_lines) + ("\n" if log_lines else ""), encoding="utf-8")
    print(json.dumps({"executables": len(payload["executables"]), "problems": len(problems)}))
    for problem in problems:
        print(f"listing problem: {problem}", file=sys.stderr)
    return 1 if problems else 0


def run_failures(
    *,
    inventory_path: Path,
    tests_list_path: Path,
    metadata_path: Path,
    toolchain_path: Path,
    ledger_path: Path,
    output_dir: Path,
    summary: Path,
) -> int:
    try:
        ledger_raw = ledger_path.read_bytes()
        entries, problems = parse_ledger(ledger_raw)
        inventory = json.loads(inventory_path.read_text(encoding="utf-8"))
        tests_list = json.loads(tests_list_path.read_text(encoding="utf-8"))
        metadata = json.loads(metadata_path.read_text(encoding="utf-8"))
        toolchain = json.loads(toolchain_path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        print(f"failure runs blocked: {exc}", file=sys.stderr)
        return 1
    target = str(inventory.get("target"))
    requirements = ledger_requirements(
        entries,
        inventory,
        tests_list,
        target,
        str(inventory.get("headSha") or ""),
        toolchain,
        metadata,
    )
    problems.extend(requirements["problems"])
    packages: dict[str, Path] = {}
    for package in metadata.get("packages") or []:
        if isinstance(package, dict) and package.get("name") and package.get("manifest_path"):
            packages[package["name"]] = Path(package["manifest_path"]).parent
    package_info = package_metadata(metadata)
    dynamic_paths = requirements.get("dynamicPaths") or {}
    if not isinstance(dynamic_paths, dict):
        dynamic_paths = {}
    output_dir.mkdir(parents=True, exist_ok=True)
    records: list[dict[str, object]] = []
    if not problems:
        # The ledger tests read only compile-time env! values. The only runtime
        # CARGO_* readers in the workspace are #[ignore]d manual benchmarks, so
        # running the lib executable directly from the inventory matches cargo's
        # package-root cwd and dylib environment; no cargo test fallback is
        # needed.
        for entry in requirements["entries"]:
            package = str(entry["package"])
            test = str(entry["test"])
            slug = str(entry["slug"])
            path = str(entry["path"])
            package_dir = packages.get(package)
            info = package_info.get(package) or {}
            environment_record_value = environment_record(
                toolchain,
                dynamic_paths,
                target,
                str(info.get("manifestDir") or ""),
                package,
                str(info.get("version") or ""),
                str(entry.get("compileKind") or ""),
            )
            environment = apply_environment(
                environment_record_value, dict(os.environ)
            )
            try:
                executable_sha = sha256_file(path)
            except OSError as exc:
                executable_sha = ""
                problems.append(f"{package}::{test}: could not hash the executable: {exc}")
            started_at = int(time.time())
            start = time.monotonic()
            try:
                completed = run_process(
                    [path, "--exact", test],
                    cwd=str(package_dir) if package_dir is not None else None,
                    env=environment,
                    capture_output=True,
                    text=True,
                    timeout=FAILURE_TIMEOUT_SECONDS,
                    check=False,
                )
                exit_value: int | None = completed.returncode
                body = (completed.stdout or "") + (completed.stderr or "")
            except (OSError, subprocess.TimeoutExpired) as exc:
                exit_value = None
                body = f"could not run the test executable: {exc}\n"
                problems.append(f"{package}::{test}: could not run the test executable")
            seconds = time.monotonic() - start
            ended_at = int(time.time())
            exit_text = "none" if exit_value is None else str(exit_value)
            (output_dir / f"{slug}.log").write_text(
                body, encoding="utf-8", newline="\n"
            )
            output_sha = sha256_bytes(body.encode("utf-8"))
            (output_dir / f"{slug}.exit").write_text(exit_text + "\n", encoding="utf-8")
            (output_dir / f"{slug}.seconds").write_text(f"{seconds:.3f}\n", encoding="utf-8")
            record = {
                "schemaVersion": 1,
                "package": package,
                "test": test,
                "executable": path,
                "executableSha256": executable_sha,
                "argv": [path, "--exact", test],
                "cwd": str(package_dir) if package_dir is not None else "",
                "exit": exit_value,
                "startedAt": started_at,
                "endedAt": ended_at,
                "seconds": round(seconds, 3),
                "outputFile": f"{slug}.log",
                "outputSha256": output_sha,
                "environment": environment_record_value,
            }
            (output_dir / f"{slug}.json").write_text(
                json.dumps(record, indent=2, sort_keys=True) + "\n", encoding="utf-8"
            )
            records.append(record)
    summary.parent.mkdir(parents=True, exist_ok=True)
    summary.write_text(
        json.dumps(
            {"target": target, "ledgerSha256": sha256_bytes(ledger_raw), "runs": records},
            indent=2,
            sort_keys=True,
        )
        + "\n",
        encoding="utf-8",
    )
    print(json.dumps({"runs": len(records), "problems": len(problems)}))
    for problem in problems:
        print(f"failure run problem: {problem}", file=sys.stderr)
    return 1 if problems else 0


def verify_binaries(
    *, inventory_path: Path, tests_list_path: Path, output: Path
) -> int:
    """Re-hash every inventoried executable and compare with the L record."""
    try:
        inventory = json.loads(inventory_path.read_text(encoding="utf-8"))
        tests_list = json.loads(tests_list_path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        print(f"binary check blocked: {exc}", file=sys.stderr)
        return 1
    target = str(inventory.get("target") or "")
    head_sha = str(inventory.get("headSha") or "")
    listed = {
        path_identity(str(entry["path"]), target): entry
        for entry in (tests_list.get("executables") or [])
        if isinstance(entry, dict) and isinstance(entry.get("path"), str)
    }
    records: list[dict[str, object]] = []
    problems: list[str] = []
    for entry in inventory.get("executables") or []:
        if not isinstance(entry, dict) or not isinstance(entry.get("path"), str):
            continue
        path = entry["path"]
        identity = path_identity(path, target)
        expected = str((listed.get(identity) or {}).get("sha256") or "")
        try:
            actual = sha256_file(path)
        except OSError as exc:
            actual = ""
            problems.append(f"{entry.get('description')}: could not hash: {exc}")
        if expected != actual:
            problems.append(f"{entry.get('description')}: executable changed since the listing")
        records.append(
            {
                "package": entry.get("package"),
                "path": path,
                "sha256": actual,
                "expected": expected,
                "ok": expected == actual,
            }
        )
    payload = {
        "schemaVersion": 1,
        "target": target,
        "headSha": head_sha,
        "ok": not problems,
        "executables": records,
        "problems": problems,
    }
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(
        json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    print(json.dumps({"executables": len(records), "ok": not problems}))
    for problem in problems:
        print(f"binary check problem: {problem}", file=sys.stderr)
    return 1 if problems else 0


def timings_payload(timings_raw: bytes, failures: dict[str, object] | None) -> dict[str, object]:
    phases: list[dict[str, object]] = []
    for line in timings_raw.decode("utf-8", errors="replace").splitlines():
        parts = dict(token.split("=", 1) for token in line.split() if "=" in token)
        if not parts.get("phase"):
            continue
        try:
            start = int(parts["start"])
            end = int(parts["end"])
        except (KeyError, ValueError):
            continue
        phases.append(
            {
                "phase": parts["phase"],
                "start": start,
                "end": end,
                "seconds": end - start,
                "exit": int(parts.get("exit", "0")) if str(parts.get("exit", "0")).isdigit() else None,
            }
        )
    runs = []
    if failures is not None:
        for run in failures.get("runs") or []:
            if isinstance(run, dict):
                runs.append(
                    {
                        "package": run.get("package"),
                        "test": run.get("test"),
                        "start": run.get("startedAt"),
                        "end": run.get("endedAt"),
                        "seconds": run.get("seconds"),
                    }
                )
    return {"schemaVersion": 1, "phases": phases, "failures": runs}


def timings(
    *,
    timings_path: Path,
    failures_path: Path,
    output: Path,
    step_summary: Path | None,
) -> int:
    try:
        timings_raw = timings_path.read_bytes()
    except OSError:
        timings_raw = b""
    try:
        failures = json.loads(failures_path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        failures = None
    payload = timings_payload(timings_raw, failures)
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(
        json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    print(json.dumps({"phases": len(payload["phases"]), "failures": len(payload["failures"])}))
    if step_summary is not None:
        with step_summary.open("a", encoding="utf-8") as stream:
            stream.write("\n### Workspace gate timings\n\n")
            stream.write("| phase | start (epoch s) | end (epoch s) | seconds | exit |\n")
            stream.write("|---|---|---|---|---|\n")
            for phase in payload["phases"]:
                stream.write(
                    f"| {phase['phase']} | {phase['start']} | {phase['end']} | "
                    f"{phase['seconds']} | {phase['exit']} |\n"
                )
            for run in payload["failures"]:
                stream.write(
                    f"| F: {run['package']}::{run['test']} | {run['start']} | "
                    f"{run['end']} | {run['seconds']} | 101 |\n"
                )
    return 0


def ledger_paths_bytes(entries: list[dict[str, str]]) -> bytes:
    """LF bytes only: an explicit newline survives Windows text redirection."""
    return b"".join(entry["test"].encode("utf-8") + b"\n" for entry in entries)


def evaluate(
    *, work_dir: Path, ledger_path: Path, target: str, head_sha: str, output: Path
) -> int:
    try:
        ledger_raw = ledger_path.read_bytes()
    except OSError:
        print("the known-failing ledger is missing from the candidate checkout", file=sys.stderr)
        return 1
    result, problems = evaluate_target_dir(work_dir, target, head_sha, ledger_raw)
    result["passed"] = not problems
    result["problems"] = problems
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(
        json.dumps(result, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    print(
        json.dumps(
            {
                "target": target,
                "ledgerCount": len(result.get("ledger") or []),
                "unfilteredExit": result.get("unfilteredExit"),
                "complementExit": result.get("complementExit"),
                "passed": result["passed"],
                "problems": len(problems),
            },
            sort_keys=True,
        )
    )
    for problem in problems:
        print(f"ledger problem: {problem}", file=sys.stderr)
    return 0 if not problems else 1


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


def bind_pushed(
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
    ledger: Path | None = None,
) -> int:
    """Bind the three target results, with or without the known-failing ledger.

    An empty ledger (or no ledger path) is exactly the pushed gate. A non-empty
    ledger re-derives every per-target verdict from the uploaded exit files,
    ``--list`` output, logs and sidecars, and compares the ledger digest read
    from this job's own candidate checkout with every target's recorded digest.
    """
    common = dict(
        input_dir=input_dir,
        expected_head=expected_head,
        workspace_result=workspace_result,
        run_id=run_id,
        run_attempt=run_attempt,
        event=event,
        download_status=download_status,
        output=output,
    )
    if ledger is None:
        return bind_pushed(**common)
    ledger_raw = b""
    read_problem = ""
    try:
        ledger_raw = ledger.read_bytes()
    except OSError:
        read_problem = "the known-failing ledger is missing from the candidate checkout"
    entries, parse_problems = parse_ledger(ledger_raw)
    if not read_problem and not entries and not parse_problems:
        return bind_pushed(**common)
    return bind_ledger(
        **common,
        ledger_raw=ledger_raw,
        entries=entries,
        ledger_problems=(parse_problems + ([read_problem] if read_problem else [])),
    )


def bind_ledger(
    *,
    input_dir: Path,
    expected_head: str,
    workspace_result: str,
    run_id: str,
    run_attempt: str,
    event: str,
    download_status: int,
    output: Path,
    ledger_raw: bytes,
    entries: list[dict[str, str]],
    ledger_problems: list[str],
) -> int:
    problems: list[str] = list(ledger_problems)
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
    digest = sha256_bytes(ledger_raw)
    target_records: list[dict[str, object]] = []
    heads: list[str | None] = []
    for target in TARGETS:
        directory = input_dir / target
        result, target_problems = evaluate_target_dir(
            directory, target, expected_head, ledger_raw
        )
        problems.extend(f"{target}: {problem}" for problem in target_problems)
        if result.get("ledgerSha256") != digest:
            problems.append(f"{target}: recorded ledger digest differs from the candidate")
        head = result.get("headSha")
        heads.append(head if isinstance(head, str) else None)
        try:
            timings_record = json.loads(
                (directory / "timings.json").read_text(encoding="utf-8")
            )
        except (OSError, ValueError):
            timings_record = None
        target_records.append(
            {
                "target": target,
                "headSha": head,
                "unfilteredExit": result.get("unfilteredExit"),
                "complementExit": result.get("complementExit"),
                "failureExits": result.get("failureExits"),
                "unfilteredTotals": result.get("unfilteredTotals"),
                "complementTotals": result.get("complementTotals"),
                "ledgerSha256": result.get("ledgerSha256"),
                "timings": timings_record,
                "passed": result.get("passed"),
            }
        )
    if None in heads or len(set(heads)) != 1 or not heads:
        problems.append("the three logs do not share one head SHA")
    elif heads[0] != expected_head:
        problems.append("the logs do not match the expected candidate SHA")
    if {record["ledgerSha256"] for record in target_records} != {digest}:
        problems.append("the three targets did not record one ledger digest")
    conclusion = "success" if not problems else "failed"
    record = {
        "schemaVersion": 3,
        "workflow": WORKFLOW,
        "workflowRef": os.environ.get("GITHUB_WORKFLOW_REF", ""),
        "repository": os.environ.get("GITHUB_REPOSITORY", ""),
        "runId": int(run_id),
        "runAttempt": int(run_attempt),
        "event": event,
        "workspaceResult": workspace_result,
        "headSha": expected_head,
        "command": COMMAND.format(target="<triple>"),
        "complementCommand": complement_command("<triple>", entries),
        "ledgerSha256": digest,
        "ledger": entries,
        "targets": target_records,
        "totals": {
            "passed": sum(
                int(record["unfilteredTotals"]["passed"])
                for record in target_records
                if isinstance(record["unfilteredTotals"], dict)
            ),
            "failed": sum(
                int(record["unfilteredTotals"]["failed"])
                for record in target_records
                if isinstance(record["unfilteredTotals"], dict)
            ),
            "ignored": sum(
                int(record["unfilteredTotals"]["ignored"])
                for record in target_records
                if isinstance(record["unfilteredTotals"], dict)
            ),
        },
        "conclusion": conclusion,
        "problems": problems,
        "recordedAt": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    }
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(
        json.dumps(record, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    print(json.dumps({"conclusion": conclusion, "problems": problems}, sort_keys=True))
    return 0 if conclusion == "success" else 1


def record_toolchain(
    *,
    head_sha: str,
    target: str,
    host: str,
    profile: str,
    target_dir: str,
    sysroot: str,
    host_libdir: str,
    target_libdir: str,
    cargo_path: str,
    rustc_path: str,
    rustc_version: str,
    cargo_version: str,
    output: Path,
) -> int:
    payload = toolchain_payload(
        head_sha=head_sha,
        target=target,
        host=host,
        profile=profile,
        cargo_target_dir=target_dir,
        sysroot=sysroot,
        host_libdir=host_libdir,
        target_libdir=target_libdir,
        cargo_path=cargo_path,
        rustc_path=rustc_path,
        rustc_version=rustc_version,
        cargo_version=cargo_version,
    )
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(
        json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    print(json.dumps({"target": target, "host": host}))
    return 0


def record_native_evidence(*, build_jsonl: Path, output: Path) -> int:
    try:
        raw = build_jsonl.read_bytes()
    except OSError as exc:
        print(f"native evidence blocked: {exc}", file=sys.stderr)
        return 1
    events: list[dict[str, object]] = []
    for line in raw.decode("utf-8", errors="replace").splitlines():
        if not line.strip():
            continue
        try:
            event = json.loads(line)
        except json.JSONDecodeError as exc:
            print(f"native evidence blocked: {exc}", file=sys.stderr)
            return 1
        if event.get("reason") == "build-script-executed":
            events.append(
                {
                    "reason": "build-script-executed",
                    "package_id": event.get("package_id"),
                    "linked_paths": event.get("linked_paths") or [],
                    "out_dir": event.get("out_dir"),
                }
            )
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(
        json.dumps(events, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    print(json.dumps({"build_script_events": len(events)}))
    return 0


def build_inventory(
    *,
    build_jsonl: Path,
    metadata_path: Path,
    head_sha: str,
    target: str,
    output: Path,
    target_dir: str = "",
    host: str = "",
    profile: str = "ci",
) -> int:
    try:
        build = build_jsonl.read_bytes()
        metadata = json.loads(metadata_path.read_text(encoding="utf-8"))
        inventory = inventory_payload(
            build,
            metadata,
            target_dir=target_dir,
            host=host,
            profile=profile,
        )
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
    binder.add_argument("--ledger", type=optional_path, default=None)

    invent = commands.add_parser("inventory")
    invent.add_argument("--build-jsonl", type=Path, required=True)
    invent.add_argument("--metadata", type=Path, required=True)
    invent.add_argument("--head-sha", required=True)
    invent.add_argument("--target", required=True)
    invent.add_argument("--output", type=Path, required=True)
    invent.add_argument("--target-dir", default="")
    invent.add_argument("--host", default="")
    invent.add_argument("--profile", default="ci")

    evidence = commands.add_parser("native-evidence")
    evidence.add_argument("--build-jsonl", type=Path, required=True)
    evidence.add_argument("--output", type=Path, required=True)

    tool = commands.add_parser("toolchain")
    tool.add_argument("--head-sha", required=True)
    tool.add_argument("--target", required=True)
    tool.add_argument("--host", required=True)
    tool.add_argument("--profile", default="ci")
    tool.add_argument("--target-dir", required=True)
    tool.add_argument("--sysroot", required=True)
    tool.add_argument("--host-libdir", required=True)
    tool.add_argument("--target-libdir", required=True)
    tool.add_argument("--cargo-path", required=True)
    tool.add_argument("--rustc-path", required=True)
    tool.add_argument("--rustc-version", required=True)
    tool.add_argument("--cargo-version", required=True)
    tool.add_argument("--output", type=Path, required=True)

    listing = commands.add_parser("list-tests")
    listing.add_argument("--inventory", type=Path, required=True)
    listing.add_argument("--metadata", type=Path, required=True)
    listing.add_argument("--toolchain", type=Path, required=True)
    listing.add_argument("--output", type=Path, required=True)
    listing.add_argument("--log", type=Path, required=True)

    failures = commands.add_parser("run-failures")
    failures.add_argument("--inventory", type=Path, required=True)
    failures.add_argument("--tests-list", type=Path, required=True)
    failures.add_argument("--metadata", type=Path, required=True)
    failures.add_argument("--toolchain", type=Path, required=True)
    failures.add_argument("--ledger", type=Path, required=True)
    failures.add_argument("--output-dir", type=Path, required=True)
    failures.add_argument("--summary", type=Path, required=True)

    verdict = commands.add_parser("evaluate")
    verdict.add_argument("--work-dir", type=Path, required=True)
    verdict.add_argument("--ledger", type=Path, required=True)
    verdict.add_argument("--target", required=True)
    verdict.add_argument("--head-sha", required=True)
    verdict.add_argument("--output", type=Path, required=True)

    count = commands.add_parser("ledger-count")
    count.add_argument("--ledger", type=Path, required=True)

    paths = commands.add_parser("ledger-paths")
    paths.add_argument("--ledger", type=Path, required=True)

    binaries = commands.add_parser("verify-binaries")
    binaries.add_argument("--inventory", type=Path, required=True)
    binaries.add_argument("--tests-list", type=Path, required=True)
    binaries.add_argument("--output", type=Path, required=True)

    timing = commands.add_parser("timings")
    timing.add_argument("--timings", type=Path, required=True)
    timing.add_argument("--failures", type=Path, required=True)
    timing.add_argument("--output", type=Path, required=True)
    timing.add_argument("--step-summary", type=optional_path, default=None)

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
            target_dir=args.target_dir,
            host=args.host,
            profile=args.profile,
        )
    if args.command == "native-evidence":
        return record_native_evidence(
            build_jsonl=args.build_jsonl,
            output=args.output,
        )
    if args.command == "toolchain":
        return record_toolchain(
            head_sha=args.head_sha,
            target=args.target,
            host=args.host,
            profile=args.profile,
            target_dir=args.target_dir,
            sysroot=args.sysroot,
            host_libdir=args.host_libdir,
            target_libdir=args.target_libdir,
            cargo_path=args.cargo_path,
            rustc_path=args.rustc_path,
            rustc_version=args.rustc_version,
            cargo_version=args.cargo_version,
            output=args.output,
        )
    if args.command == "list-tests":
        return list_tests(
            inventory_path=args.inventory,
            metadata_path=args.metadata,
            toolchain_path=args.toolchain,
            output=args.output,
            log=args.log,
        )
    if args.command == "run-failures":
        return run_failures(
            inventory_path=args.inventory,
            tests_list_path=args.tests_list,
            metadata_path=args.metadata,
            toolchain_path=args.toolchain,
            ledger_path=args.ledger,
            output_dir=args.output_dir,
            summary=args.summary,
        )
    if args.command == "evaluate":
        return evaluate(
            work_dir=args.work_dir,
            ledger_path=args.ledger,
            target=args.target,
            head_sha=args.head_sha,
            output=args.output,
        )
    if args.command == "verify-binaries":
        return verify_binaries(
            inventory_path=args.inventory,
            tests_list_path=args.tests_list,
            output=args.output,
        )
    if args.command == "timings":
        return timings(
            timings_path=args.timings,
            failures_path=args.failures,
            output=args.output,
            step_summary=args.step_summary,
        )
    if args.command in ("ledger-count", "ledger-paths"):
        try:
            raw = args.ledger.read_bytes()
        except OSError:
            print("the known-failing ledger is missing", file=sys.stderr)
            return 1
        entries, problems = parse_ledger(raw)
        for problem in problems:
            print(f"ledger problem: {problem}", file=sys.stderr)
        if problems:
            return 1
        if args.command == "ledger-count":
            print(len(entries))
        else:
            sys.stdout.buffer.write(ledger_paths_bytes(entries))
            sys.stdout.buffer.flush()
        return 0
    return bind(
        input_dir=args.input_dir,
        expected_head=args.expected_head,
        workspace_result=args.workspace_result,
        run_id=args.run_id,
        run_attempt=args.run_attempt,
        event=args.event,
        download_status=args.download_status,
        output=args.output,
        ledger=args.ledger,
    )


if __name__ == "__main__":
    raise SystemExit(main())
