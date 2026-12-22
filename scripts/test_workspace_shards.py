#!/usr/bin/env python3
"""Tests for the sharded full-workspace gate's judge (scripts/workspace_shards.py).

The JUnit and test-list shapes are cargo-nextest 0.9.146's, taken from a real run of a probe
crate with a passing, a panicking, an aborting, a timed-out and an ignored test.
"""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import workspace_shards as gate

SCRIPT = Path(__file__).resolve().parent / "workspace_shards.py"
HEAD = "3" * 40
ARCHIVE = "a" * 64
PANIC = gate.PANIC_FAILURE


def listing(suites: dict[str, dict[str, bool]]) -> dict:
    """A test list: each suite's tests, `True` for an ignored one."""
    return {
        "test-count": sum(len(cases) for cases in suites.values()),
        "rust-suites": {
            binary: {
                "binary-id": binary,
                "status": "listed",
                "testcases": {name: {"kind": "test", "ignored": ignored, "filter-match": {"status": "matches"}} for name, ignored in cases.items()},
            }
            for binary, cases in suites.items()
        },
    }


def junit(cases: dict[str, str]) -> str:
    """A JUnit report of `<binary id>::<test>` outcomes: `passed` or a failure type."""
    suites: dict[str, list[str]] = {}
    for test, outcome in cases.items():
        binary, name = split(test)
        failure = "" if outcome == "passed" else f'<failure type="{outcome}">text</failure>'
        suites.setdefault(binary, []).append(f'<testcase name="{name}" classname="{binary}">{failure}</testcase>')
    body = "".join(f'<testsuite name="{binary}">{"".join(rows)}</testsuite>' for binary, rows in suites.items())
    return f'<?xml version="1.0" encoding="UTF-8"?><testsuites name="nextest-run">{body}</testsuites>'


def split(test: str) -> tuple[str, str]:
    """`engine::tests::a` is the engine library's `tests::a`; `engine::integ::a` is tests/integ.rs's `a`."""
    parts = test.split("::")
    return ("::".join(parts[:2]), "::".join(parts[2:])) if parts[1] == "integ" else (parts[0], "::".join(parts[1:]))


SUITES = {"engine": {"tests::passes": False, "tests::fails": False, "tests::ignored": True}, "engine::integ": {"works": False}}
EXPECTED = ["engine::integ::works", "engine::tests::fails", "engine::tests::passes"]
LEDGER = {"engine::tests::fails": "it fails upstream too"}
GOOD = [{"engine::tests::passes": "passed", "engine::tests::fails": PANIC}, {"engine::integ::works": "passed"}]


class LedgerTests(unittest.TestCase):
    def test_entries_and_comments_are_read(self) -> None:
        text = "# a comment\n\nsolidcraft-engine::tests::a_test it fails as on C++\nsolidcraft-engine::integration::b needs #12\n"
        self.assertEqual(
            gate.parse_ledger(text),
            {"solidcraft-engine::tests::a_test": "it fails as on C++", "solidcraft-engine::integration::b": "needs #12"},
        )

    def test_an_entry_can_name_the_targets_it_fails_on(self) -> None:
        linux, windows, mac = gate.TARGETS
        text = f"e::tests::all on every target\ne::tests::two [{windows},{mac}] not on Linux\ne::tests::one [{windows}] no symbols\n"
        every = {"e::tests::all": "on every target", "e::tests::two": "not on Linux", "e::tests::one": "no symbols"}
        self.assertEqual(gate.parse_ledger(text), every)
        self.assertEqual(gate.parse_ledger(text, windows), every)
        self.assertEqual(gate.parse_ledger(text, mac), {"e::tests::all": "on every target", "e::tests::two": "not on Linux"})
        self.assertEqual(gate.parse_ledger(text, linux), {"e::tests::all": "on every target"})

    def test_target_lists_that_are_not_exact_are_refused(self) -> None:
        linux, windows, mac = gate.TARGETS
        for targets in ("", "x86_64-apple-darwin", f"{windows},{windows}", f"{mac},{windows}", f"{linux},{windows},{mac}", f"{windows}, {mac}"):
            with self.assertRaises(gate.Refused, msg=targets):
                gate.parse_ledger(f"e::tests::a [{targets}] reason\n")
        # A test is listed once, whatever targets its lines name.
        with self.assertRaises(gate.Refused):
            gate.parse_ledger(f"e::tests::a [{windows}] one\ne::tests::a [{mac}] two\n")

    def test_inexact_lines_are_refused(self) -> None:
        for text in (
            "solidcraft-engine::tests::a\n",  # no reason
            "solidcraft-engine a reason\n",  # no test path
            "solidcraft-engine::tests::a  two spaces\n",
            "solidcraft-engine::tests::a reason \n",  # trailing space
            " solidcraft-engine::tests::a reason\n",
            "solidcraft-engine::tests::a one\nsolidcraft-engine::tests::a two\n",
            "﻿solidcraft-engine::tests::a reason\n",
            "solidcraft-engine::tests::a reason\r\n",
        ):
            with self.assertRaises(gate.Refused, msg=repr(text)):
                gate.parse_ledger(text)

    def test_the_repository_ledger_parses(self) -> None:
        ledger = gate.parse_ledger((SCRIPT.parent.parent / gate.LEDGER_PATH).read_text(encoding="utf-8"))
        self.assertTrue(all("::" in test for test in ledger))


class ExpectedTests(unittest.TestCase):
    def test_ignored_and_filtered_tests_are_not_expected(self) -> None:
        tests = listing(SUITES)
        tests["rust-suites"]["engine"]["testcases"]["tests::passes"]["filter-match"] = {"status": "mismatch", "reason": "partition"}
        self.assertEqual(gate.expected_tests(tests), (["engine::integ::works", "engine::tests::fails"], ["engine::tests::ignored", "engine::tests::passes"]))

    def test_a_list_that_is_empty_unlisted_or_malformed_is_refused(self) -> None:
        unlisted = listing(SUITES)
        unlisted["rust-suites"]["engine"]["status"] = "skipped"
        renamed = listing(SUITES)
        renamed["rust-suites"]["engine"]["binary-id"] = "other"
        no_flag = listing(SUITES)
        del no_flag["rust-suites"]["engine"]["testcases"]["tests::passes"]["ignored"]
        for tests in ({}, {"rust-suites": {}}, unlisted, renamed, no_flag):
            with self.assertRaises(gate.Refused):
                gate.expected_tests(tests)


class JunitTests(unittest.TestCase):
    def read(self, text: str) -> dict[str, str]:
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "junit.xml"
            path.write_text(text, encoding="utf-8")
            return gate.junit_results(path)

    def test_outcomes_are_passed_or_the_failure_type(self) -> None:
        cases = {"engine::tests::passes": "passed", "engine::tests::fails": PANIC, "engine::tests::aborts": "test abort", "engine::integ::slow": "test timeout"}
        self.assertEqual(self.read(junit(cases)), cases)

    def test_reports_that_hide_or_blur_an_outcome_are_refused(self) -> None:
        case = '<testcase name="tests::a" classname="engine">{}</testcase>'
        wrap = '<testsuites><testsuite name="engine">{}</testsuite></testsuites>'
        for text in (
            "<testsuite/>",
            "not xml",
            wrap.format(case.format("") + case.format("")),  # twice
            wrap.format(case.format("<skipped/>")),
            wrap.format(case.format('<flakyFailure type="x"/>')),
            wrap.format(case.format('<rerunFailure type="x"/><failure type="x"/>')),
            wrap.format(case.format('<failure type="x"/><failure type="y"/>')),
            wrap.format('<testcase name="tests::a" classname="other"/>'),
            wrap.format('<testcase classname="engine"/>'),
        ):
            with self.assertRaises(gate.Refused, msg=text):
                self.read(text)


class JudgeTests(unittest.TestCase):
    def problems(self, shards: list[dict[str, str]], ledger: dict[str, str] = LEDGER, expected: list[str] = EXPECTED) -> list[str]:
        return gate.judge(expected, shards, ledger)["problems"]

    def test_every_test_run_once_with_only_the_ledger_failing_passes(self) -> None:
        verdict = gate.judge(EXPECTED, GOOD, LEDGER)
        self.assertEqual(verdict["conclusion"], "passed")
        self.assertEqual(verdict["totals"], {"expected": 3, "run": 3, "passed": 2, "failed": 1})
        self.assertEqual(verdict["knownFailures"], ["engine::tests::fails"])

    def test_a_missing_extra_or_repeated_test_fails(self) -> None:
        self.assertEqual(self.problems(GOOD[:1]), ["engine::integ::works: expected and not run"])
        self.assertEqual(self.problems(GOOD + [{"engine::tests::new": "passed"}]), ["engine::tests::new: run and not expected"])
        self.assertEqual(self.problems(GOOD + [GOOD[1]]), ["engine::integ::works: reported by more than one shard (again by shard 3)"])

    def test_an_unlisted_failure_fails(self) -> None:
        shards = [GOOD[0], {"engine::integ::works": PANIC}]
        self.assertEqual(self.problems(shards), [f"engine::integ::works: failed and is not in the ledger ({PANIC})"])
        self.assertEqual(self.problems(GOOD, ledger={}), [f"engine::tests::fails: failed and is not in the ledger ({PANIC})"])

    def test_a_test_listed_for_other_targets_must_pass_here(self) -> None:
        elsewhere = frozenset({"engine::tests::fails"})
        problems = gate.judge(EXPECTED, GOOD, {}, elsewhere)["problems"]
        self.assertEqual(problems, [f"engine::tests::fails: failed, and the ledger lists it for other targets only ({PANIC})"])
        passes = [{"engine::tests::passes": "passed", "engine::tests::fails": "passed"}, GOOD[1]]
        self.assertEqual(gate.judge(EXPECTED, passes, {}, elsewhere)["problems"], [])

    def test_a_listed_test_that_passes_is_absent_or_crashes_fails(self) -> None:
        passes = [{"engine::tests::passes": "passed", "engine::tests::fails": "passed"}, GOOD[1]]
        self.assertEqual(self.problems(passes), ["engine::tests::fails: in the ledger and passes: remove its line"])
        gone = {"engine::tests::gone": "removed"}
        self.assertEqual(self.problems(GOOD, ledger=LEDGER | gone), ["engine::tests::gone: in the ledger and not a test of this build"])
        for outcome in ("test abort", "test timeout", "test failure with exit code 1", "unknown failure"):
            crashes = [{"engine::tests::passes": "passed", "engine::tests::fails": outcome}, GOOD[1]]
            self.assertEqual(self.problems(crashes), [f"engine::tests::fails: in the ledger, and did not fail as a test fails ({outcome})"])


class CommandTests(unittest.TestCase):
    def setUp(self) -> None:
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.root = Path(self.folder.name)
        (self.root / "tests-list.json").write_text(json.dumps(listing(SUITES)), encoding="utf-8")
        (self.root / "ledger").write_text("# known\nengine::tests::fails it fails upstream too\n", encoding="utf-8")
        for index, shard in enumerate(GOOD, 1):
            (self.root / f"junit/shard-{index}").mkdir(parents=True)
            (self.root / f"junit/shard-{index}/junit.xml").write_text(junit(shard), encoding="utf-8")

    def run_gate(self, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run([sys.executable, "-B", str(SCRIPT), *args], capture_output=True, text=True, check=False)

    def judge_target(self, target: str, *extra: str, shards: int = 2) -> tuple[subprocess.CompletedProcess, Path]:
        output = self.root / f"{target}.json"
        common = ["--head-sha", HEAD, "--shards", str(shards), "--tests-list", str(self.root / "tests-list.json")]
        common += ["--junit-dir", str(self.root / "junit"), "--archive-sha256", ARCHIVE, "--ledger", str(self.root / "ledger")]
        return self.run_gate("target", "--target", target, *common, "--output", str(output), *extra), output

    def test_expected_counts_the_tests(self) -> None:
        done = self.run_gate("expected", "--tests-list", str(self.root / "tests-list.json"))
        self.assertEqual((done.returncode, json.loads(done.stdout)), (0, {"run": 3, "notRun": 1}))

    def test_three_passing_targets_bind_to_a_passing_record(self) -> None:
        verdicts = []
        for target in gate.TARGETS:
            done, output = self.judge_target(target)
            self.assertEqual(done.returncode, 0, done.stderr)
            verdict = json.loads(output.read_text())
            self.assertEqual((verdict["conclusion"], verdict["notRun"], verdict["shards"]), ("passed", ["engine::tests::ignored"], 2))
            verdicts += ["--verdict", str(output)]
        record = self.root / "record.json"
        done = self.run_gate("bind", "--head-sha", HEAD, *verdicts, "--ledger", str(self.root / "ledger"), "--output", str(record))
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(json.loads(record.read_text())["conclusion"], "passed")

    def test_a_missing_report_or_bad_input_is_refused_with_exit_2(self) -> None:
        done, output = self.judge_target(gate.TARGETS[0], shards=3)
        self.assertEqual((done.returncode, output.exists()), (2, False), done.stderr)
        self.assertIn("2 JUnit reports for 3 shards", done.stderr)
        done, _ = self.judge_target("riscv64-unknown-none")
        self.assertEqual(done.returncode, 2)

    def test_an_entry_for_one_target_is_judged_on_that_target_only(self) -> None:
        linux, windows, _ = gate.TARGETS
        (self.root / "ledger").write_text(f"engine::tests::fails [{windows}] it fails there\n", encoding="utf-8")
        done, output = self.judge_target(windows)
        self.assertEqual((done.returncode, json.loads(output.read_text())["knownFailures"]), (0, ["engine::tests::fails"]), done.stderr)
        done, _ = self.judge_target(linux)
        self.assertEqual(done.returncode, 1)
        self.assertIn("engine::tests::fails: failed, and the ledger lists it for other targets only", done.stderr)

    def test_a_failing_target_exits_1_and_names_the_problem(self) -> None:
        (self.root / "junit/shard-2/junit.xml").write_text(junit({"engine::integ::works": "test abort"}), encoding="utf-8")
        done, output = self.judge_target(gate.TARGETS[0])
        self.assertEqual(done.returncode, 1)
        self.assertIn("engine::integ::works: failed and is not in the ledger (test abort)", done.stderr)
        self.assertEqual(json.loads(output.read_text())["conclusion"], "failed")

    def test_bind_fails_on_a_missing_failed_or_mismatched_target(self) -> None:
        paths = {}
        for target in gate.TARGETS:
            _, paths[target] = self.judge_target(target)
        ledger = gate.hashlib.sha256((self.root / "ledger").read_bytes()).hexdigest()
        verdicts = {target: json.loads(path.read_text()) for target, path in paths.items()}
        self.assertEqual(gate.bind(list(verdicts.values()), HEAD, ledger)["conclusion"], "passed")
        two = [verdicts[target] for target in gate.TARGETS[:2]]
        self.assertIn(f"{gate.TARGETS[2]}: no verdict", gate.bind(two, HEAD, ledger)["problems"])
        self.assertEqual(len(gate.bind(list(verdicts.values()), "4" * 40, ledger)["problems"]), 3)
        self.assertEqual(len(gate.bind(list(verdicts.values()), HEAD, "0" * 64)["problems"]), 3)
        failed = dict(verdicts[gate.TARGETS[0]], conclusion="failed", problems=["x: expected and not run"])
        self.assertIn(f"{gate.TARGETS[0]}: 1 problems", gate.bind([failed, *two[1:], verdicts[gate.TARGETS[2]]], HEAD, ledger)["problems"])
        self.assertIn("a target has more than one verdict", gate.bind(list(verdicts.values()) + two[:1], HEAD, ledger)["problems"])


if __name__ == "__main__":
    unittest.main()
