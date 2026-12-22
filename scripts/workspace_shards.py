#!/usr/bin/env python3
"""Judge one sharded run of the whole workspace's tests.

The full-workspace gate builds one cargo-nextest archive per target, runs it in shards and
uploads each shard's JUnit report. This script decides what those reports prove:

- ``expected``  the tests a target must run, from ``cargo nextest list --message-format json``;
- ``target``    one target's verdict, from its expected tests, its shards' JUnit reports and the
                known-failing ledger;
- ``bind``      the record of a run, from the verdicts of every target.

A target passes only when every expected test ran exactly once, every test in the ledger failed
as a test fails (a panic: exit code 101), and no other test failed. A listed test that passes,
is missing or dies by a signal or a timeout fails the target, as does an unlisted failure.

A ledger line is ``<test> <reason>`` for a test that fails on every target, or
``<test> [<target>,<target>] <reason>`` for one that fails on the targets it names and must pass
on the others.

A test is named ``<binary id>::<test name>``, as nextest's JUnit report names it:
``solidcraft-engine::tests::a_test`` for a library's unit test and
``solidcraft-engine::integration::a_test`` for a test in ``tests/integration.rs``.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import xml.etree.ElementTree as ElementTree
from pathlib import Path

TARGETS = (
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
    "aarch64-apple-darwin",
)
WORKFLOW = ".github/workflows/workspace-full.yml"
ARCHIVE_COMMAND = "cargo nextest archive --workspace --lib --bins --tests --cargo-profile ci --locked --archive-file {archive}"
RUN_COMMAND = "cargo nextest run --archive-file {archive} --workspace-remap {workspace} --profile ci --no-fail-fast --partition count:{shard}/{shards}"
LEDGER_PATH = "tests/KNOWN_FAILING_TESTS"
# What a failing test's JUnit `failure` element says when the test panicked.
PANIC_FAILURE = "test failure with exit code 101"
LEDGER_LINE = re.compile(r"^([a-z0-9][a-z0-9-]*(?:::[A-Za-z_][A-Za-z0-9_]*)+) (?:\[([^\] ]*)\] )?(\S.*)$")
SHA256 = re.compile(r"^[0-9a-f]{64}$")
COMMIT = re.compile(r"^[0-9a-f]{40}$")


class Refused(Exception):
    """An input that cannot be judged: malformed, incomplete or inconsistent."""


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as file:
        for block in iter(lambda: file.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def read_json(path: Path) -> dict:
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as error:
        raise Refused(f"{path}: {error}") from error
    if not isinstance(value, dict):
        raise Refused(f"{path}: not a JSON object")
    return value


def parse_ledger(text: str, target: str | None = None) -> dict[str, str]:
    """The ledger's tests and reasons: all of them, or those that hold on `target`.

    An entry holds on every target unless it names its targets, in brackets before the reason
    and in the order of TARGETS. Any line that is not exact is refused.
    """
    if text.startswith("\ufeff") or "\r" in text:
        raise Refused("ledger must be UTF-8 without a BOM and with LF line endings")
    seen: set[str] = set()
    entries: dict[str, str] = {}
    for number, line in enumerate(text.split("\n"), 1):
        if not line.strip() or line.startswith("#"):
            continue
        match = LEDGER_LINE.match(line)
        if match is None or line != line.rstrip():
            raise Refused(f"ledger line {number}: expected `<binary id>::<test name> [<targets>] <reason>`")
        test, only, reason = match.groups()
        if test in seen:
            raise Refused(f"ledger line {number}: {test} is listed twice")
        seen.add(test)
        if only is None and reason.startswith("["):
            raise Refused(f"ledger line {number}: a target list has no spaces, and a reason does not start with `[`")
        if only is not None:
            named = only.split(",")
            if named != [known for known in TARGETS if known in named] or not named:
                raise Refused(f"ledger line {number}: targets must be known ones, once each, in the order of {', '.join(TARGETS)}")
            if len(named) == len(TARGETS):
                raise Refused(f"ledger line {number}: every target is named: leave the brackets out")
            if target is not None and target not in named:
                continue
        entries[test] = reason
    return entries


def expected_tests(listing: dict) -> tuple[list[str], list[str]]:
    """The tests a run must report and the tests it must not: ignored or filtered out."""
    suites = listing.get("rust-suites")
    if not isinstance(suites, dict) or not suites:
        raise Refused("test list has no suites")
    run: list[str] = []
    skipped: list[str] = []
    for binary_id, suite in suites.items():
        cases = suite.get("testcases") if isinstance(suite, dict) else None
        if suite.get("binary-id") != binary_id or not isinstance(cases, dict):
            raise Refused(f"test list suite {binary_id} is malformed")
        if suite.get("status") != "listed":
            raise Refused(f"test list suite {binary_id} was not listed: {suite.get('status')}")
        for name, case in cases.items():
            status = case.get("filter-match", {}).get("status") if isinstance(case, dict) else None
            if status not in ("matches", "mismatch") or not isinstance(case.get("ignored"), bool):
                raise Refused(f"test list case {binary_id}::{name} is malformed")
            (skipped if case["ignored"] or status != "matches" else run).append(f"{binary_id}::{name}")
    if len(set(run)) != len(run):
        raise Refused("test list names a test twice")
    return sorted(run), sorted(skipped)


def junit_results(path: Path) -> dict[str, str]:
    """Each reported test's outcome: ``passed`` or its failure's type."""
    try:
        root = ElementTree.parse(path).getroot()
    except (OSError, ElementTree.ParseError) as error:
        raise Refused(f"{path}: {error}") from error
    if root.tag != "testsuites":
        raise Refused(f"{path}: not a JUnit report")
    results: dict[str, str] = {}
    for suite in root.iter("testsuite"):
        for case in suite.iter("testcase"):
            binary_id, name = case.get("classname"), case.get("name")
            if not binary_id or not name or binary_id != suite.get("name"):
                raise Refused(f"{path}: a test case is not named by its suite")
            test = f"{binary_id}::{name}"
            if test in results:
                raise Refused(f"{path}: {test} is reported twice")
            if case.find("skipped") is not None:
                raise Refused(f"{path}: {test} is reported as skipped")
            # A test that passed on a retry would hide a failure: this gate runs without retries.
            if any(case.find(tag) is not None for tag in ("flakyFailure", "flakyError", "rerunFailure", "rerunError")):
                raise Refused(f"{path}: {test} was retried")
            failures = case.findall("failure") + case.findall("error")
            if len(failures) > 1:
                raise Refused(f"{path}: {test} has more than one failure")
            results[test] = (failures[0].get("type") or "unknown failure") if failures else "passed"
    return results


def judge(expected: list[str], shards: list[dict[str, str]], ledger: dict[str, str], elsewhere: frozenset[str] = frozenset()) -> dict:
    """One target's verdict: its totals and every way it falls short.

    `ledger` holds the entries of this target, and `elsewhere` the tests the ledger lists for
    other targets only, which must pass here.
    """
    problems: list[str] = []
    results: dict[str, str] = {}
    for index, shard in enumerate(shards, 1):
        for test in sorted(set(shard) & set(results)):
            problems.append(f"{test}: reported by more than one shard (again by shard {index})")
        results.update(shard)
    wanted = set(expected)
    for test in sorted(wanted - set(results)):
        problems.append(f"{test}: expected and not run")
    for test in sorted(set(results) - wanted):
        problems.append(f"{test}: run and not expected")
    for test in sorted(set(ledger) - wanted):
        problems.append(f"{test}: in the ledger and not a test of this build")
    failed = {test: outcome for test, outcome in results.items() if outcome != "passed"}
    for test, outcome in sorted(failed.items()):
        if test in elsewhere:
            problems.append(f"{test}: failed, and the ledger lists it for other targets only ({outcome})")
        elif test not in ledger:
            problems.append(f"{test}: failed and is not in the ledger ({outcome})")
        elif outcome != PANIC_FAILURE:
            problems.append(f"{test}: in the ledger, and did not fail as a test fails ({outcome})")
    for test in sorted(set(ledger) & set(results)):
        if results[test] == "passed":
            problems.append(f"{test}: in the ledger and passes: remove its line")
    return {
        "totals": {"expected": len(expected), "run": len(results), "passed": len(results) - len(failed), "failed": len(failed)},
        "knownFailures": sorted(test for test in failed if test in ledger and failed[test] == PANIC_FAILURE),
        "problems": problems,
        "conclusion": "passed" if not problems else "failed",
    }


def target_verdict(args: argparse.Namespace) -> dict:
    if args.target not in TARGETS:
        raise Refused(f"unknown target {args.target}")
    if not COMMIT.match(args.head_sha):
        raise Refused("head sha is not a full commit id")
    expected, skipped = expected_tests(read_json(args.tests_list))
    ledger_raw = args.ledger.read_bytes()
    ledger = parse_ledger(ledger_raw.decode("utf-8"), args.target)
    elsewhere = frozenset(parse_ledger(ledger_raw.decode("utf-8"))) - frozenset(ledger)
    reports = sorted(args.junit_dir.glob("**/junit.xml"))
    if len(reports) != args.shards:
        raise Refused(f"{len(reports)} JUnit reports for {args.shards} shards")
    verdict = judge(expected, [junit_results(report) for report in reports], ledger, elsewhere)
    verdict.update(
        {
            "schemaVersion": 1,
            "workflow": WORKFLOW,
            "target": args.target,
            "headSha": args.head_sha,
            "shards": args.shards,
            "archiveSha256": args.archive_sha256,
            "testsListSha256": sha256_file(args.tests_list),
            "ledgerSha256": hashlib.sha256(ledger_raw).hexdigest(),
            "notRun": skipped,
        }
    )
    if not SHA256.match(args.archive_sha256):
        verdict["problems"].append("the archive digest is not a SHA-256")
        verdict["conclusion"] = "failed"
    return verdict


def bind(verdicts: list[dict], head_sha: str, ledger_sha256: str) -> dict:
    """The record of a run: it passes only when every target passed on the same commit and ledger."""
    problems: list[str] = []
    by_target = {verdict.get("target"): verdict for verdict in verdicts}
    if len(by_target) != len(verdicts):
        problems.append("a target has more than one verdict")
    for target in TARGETS:
        verdict = by_target.get(target)
        if verdict is None:
            problems.append(f"{target}: no verdict")
            continue
        if verdict.get("schemaVersion") != 1 or verdict.get("workflow") != WORKFLOW:
            problems.append(f"{target}: not a verdict of this workflow")
        if verdict.get("headSha") != head_sha:
            problems.append(f"{target}: judged {verdict.get('headSha')}, not {head_sha}")
        if verdict.get("ledgerSha256") != ledger_sha256:
            problems.append(f"{target}: judged against another ledger")
        if verdict.get("conclusion") != "passed" or verdict.get("problems"):
            problems.append(f"{target}: {len(verdict.get('problems') or [])} problems")
    for target in sorted(set(by_target) - set(TARGETS), key=str):
        problems.append(f"{target}: not a target of this gate")
    return {
        "schemaVersion": 1,
        "workflow": WORKFLOW,
        "headSha": head_sha,
        "ledgerSha256": ledger_sha256,
        "targets": {target: by_target[target].get("totals") for target in TARGETS if target in by_target},
        "problems": problems,
        "conclusion": "passed" if not problems else "failed",
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    commands = parser.add_subparsers(dest="command", required=True)
    expect = commands.add_parser("expected", help="count the tests a target must run")
    expect.add_argument("--tests-list", type=Path, required=True)
    one = commands.add_parser("target", help="judge one target")
    one.add_argument("--target", required=True)
    one.add_argument("--head-sha", required=True)
    one.add_argument("--shards", type=int, required=True)
    one.add_argument("--tests-list", type=Path, required=True)
    one.add_argument("--junit-dir", type=Path, required=True)
    one.add_argument("--archive-sha256", required=True)
    one.add_argument("--ledger", type=Path, default=Path(LEDGER_PATH))
    one.add_argument("--output", type=Path, required=True)
    binder = commands.add_parser("bind", help="write the record of a run")
    binder.add_argument("--head-sha", required=True)
    binder.add_argument("--verdict", type=Path, action="append", required=True)
    binder.add_argument("--ledger", type=Path, default=Path(LEDGER_PATH))
    binder.add_argument("--output", type=Path, required=True)
    args = parser.parse_args(argv)
    try:
        if args.command == "expected":
            run, skipped = expected_tests(read_json(args.tests_list))
            print(json.dumps({"run": len(run), "notRun": len(skipped)}))
            return 0
        if args.command == "target":
            result = target_verdict(args)
        else:
            ledger_raw = args.ledger.read_bytes()
            parse_ledger(ledger_raw.decode("utf-8"))
            result = bind([read_json(path) for path in args.verdict], args.head_sha, hashlib.sha256(ledger_raw).hexdigest())
    except (Refused, OSError, UnicodeDecodeError) as error:
        print(f"workspace-shards: {error}", file=sys.stderr)
        return 2
    args.output.write_text(json.dumps(result, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    for problem in result["problems"][:200]:
        print(f"workspace-shards: {problem}", file=sys.stderr)
    print(json.dumps({"conclusion": result["conclusion"], "problems": len(result["problems"])}))
    return 0 if result["conclusion"] == "passed" else 1


if __name__ == "__main__":
    sys.exit(main())
