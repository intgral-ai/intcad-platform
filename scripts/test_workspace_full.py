"""Exercise inventory building, log parsing, reconciliation and binding."""

import json
import hashlib
import os
from pathlib import Path
import tempfile
import unittest
from types import SimpleNamespace
from unittest import mock

import workspace_full

HEAD = "0123456789abcdef0123456789abcdef01234567"
LINUX = "x86_64-unknown-linux-gnu"
WINDOWS = "x86_64-pc-windows-msvc"
MAC = "aarch64-apple-darwin"

ENGINE_SUITE = """\
     Running unittests src/lib.rs (/runner-target/runner-triple/ci/deps/solidcraft_engine-0123456789abcdef)
running 3 tests
test appearance::tests::appearance_only_changes_are_proved_on_the_whole_document ... ok
test body_transfer::tests::invalid_transfer_constructor_preserves_document_and_allocator ... ok
test config::tests::rows_switch_parameters ... ok

test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 12.34s
"""

SMALL_SUITE = """\
     Running tests/atomic_commands.rs (/runner-target/runner-triple/ci/deps/atomic_commands-fedcba9876543210)
running 2 tests
test atomic_one ... ok
test atomic_two ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.45s
"""

DOC_SUITE = """\
   Doc-tests solidcraft_geom
running 1 test
test src/lib.rs - example (line 3) ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
"""

DOC_TWO_GROUPS_OK = """\
   Doc-tests solidcraft_geom
running 1 test
test src/lib.rs - first (line 3) ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s

running 2 tests
test src/lib.rs - second (line 5) ... ok
test src/lib.rs - third (line 7) ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
"""

DOC_TWO_GROUPS_FAILED = """\
   Doc-tests solidcraft_geom
running 1 test
test src/lib.rs - first (line 3) ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s

running 2 tests
test src/lib.rs - second (line 5) ... FAILED
test src/lib.rs - third (line 7) ... ok

failures:
    src/lib.rs - second (line 5)

test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
"""

WINDOWS_NATIVE_SUITE = """\
     Running unittests src\\lib.rs (C:\\ci-target\\x86_64-pc-windows-msvc\\ci\\deps\\solidcraft_engine-0123456789abcdef.exe)
running 2 tests
test fake::one ... ok
test fake::two ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
"""

MAC_NATIVE_SUITE = """\
     Running unittests src/lib.rs (/private/var/folders/tmp/ci/deps/solidcraft_engine-0123456789abcdef)
running 2 tests
test fake::one ... ok
test fake::two ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
"""

FAILING_SUITE = """\
     Running unittests src/lib.rs (/runner-target/runner-triple/ci/deps/solidcraft_kernel-1111111111111111)
running 2 tests
test blend::corner_tests::corner_blends_hold_at_any_scale ... FAILED
test blend::corner_tests::a_round_ending_in_an_earlier_round_matches_both_together ... FAILED

failures:

---- blend::corner_tests::corner_blends_hold_at_any_scale stdout ----

thread 'blend::corner_tests::corner_blends_hold_at_any_scale' panicked at crates/kernel/src/curvecorner_tests.rs:288:69:
the operation failed

failures:
    blend::corner_tests::corner_blends_hold_at_any_scale
    blend::corner_tests::a_round_ending_in_an_earlier_round_matches_both_together

test result: FAILED. 0 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 20.00s
"""


def engine_path(target):
    root = "C:/ci-target" if "windows" in target else "/runner-target"
    return f"{root}/{target}/ci/deps/solidcraft_engine-0123456789abcdef"


def small_path(target):
    root = "C:/ci-target" if "windows" in target else "/runner-target"
    return f"{root}/{target}/ci/deps/atomic_commands-fedcba9876543210"


def inventory(target, executables=(("unittests src/lib.rs", engine_path),), doctests=("solidcraft_geom",)):
    entries = []
    for description, path_for in executables:
        entries.append(
            {
                "package": "solidcraft-engine",
                "target": "solidcraft_engine",
                "kind": ["lib"],
                "description": description,
                "path": path_for(target),
            }
        )
    return {
        "schemaVersion": 2,
        "headSha": HEAD,
        "target": target,
        "executables": entries,
        "doctests": list(doctests),
    }


def render(suites, *, target=LINUX, head=HEAD, command=None, marker=True):
    body = f"head_sha={head}\n"
    body += f"command={command or workspace_full.COMMAND.format(target=target)}\n"
    body += "".join(suites).replace("runner-triple", target)
    if marker:
        body += workspace_full.MARKER_OK + "\n"
    return body.encode()


def write_artifact(root, target, raw, inventory_data, *, cargo_exit="0", evidence=None):
    directory = root / target
    directory.mkdir(parents=True, exist_ok=True)
    (directory / "workspace-full.log").write_bytes(raw)
    (directory / "inventory.json").write_text(json.dumps(inventory_data), encoding="utf-8")
    (directory / "cargo.exit").write_text(cargo_exit + "\n", encoding="utf-8")
    if evidence is None:
        evidence = (
            f"bytes={len(raw)}\nsha256={workspace_full.sha256_bytes(raw)}\n"
            f"cargo_exit={cargo_exit}\ntee_exit=0\n"
        )
    (directory / "log.evidence").write_text(evidence, encoding="utf-8")


def validate(raw, inventory_data, target, *, cargo_exit="0"):
    evidence = (
        f"bytes={len(raw)}\nsha256={workspace_full.sha256_bytes(raw)}\n"
        f"cargo_exit={cargo_exit}\ntee_exit=0\n"
    ).encode()
    return workspace_full.validate_target_log(
        target, raw, evidence, cargo_exit, inventory_data
    )


def good_logs(root, *, varying_totals=False):
    for target in workspace_full.TARGETS:
        suites = [ENGINE_SUITE.replace("runner-triple", target), DOC_SUITE]
        executable_set = [("unittests src/lib.rs", engine_path)]
        if not (varying_totals and target == WINDOWS):
            suites.insert(1, SMALL_SUITE.replace("runner-triple", target))
            executable_set.append(("tests/atomic_commands.rs", small_path))
        write_artifact(root, target, render(suites, target=target), inventory(target, executable_set))


class ParseTests(unittest.TestCase):
    def test_realistic_multi_suite_log_is_reconciled(self):
        parsed = workspace_full.parse_log(
            render([ENGINE_SUITE, SMALL_SUITE, DOC_SUITE])
        )
        self.assertEqual(parsed["totals"]["results"], 3)
        self.assertEqual(parsed["totals"]["passed"], 6)
        self.assertEqual(parsed["totals"]["doctestTargets"], 1)
        self.assertEqual(parsed["issues"], [])

    def test_two_doctest_groups_are_counted(self):
        parsed = workspace_full.parse_log(render([DOC_TWO_GROUPS_OK]))
        self.assertEqual(parsed["totals"]["doctestGroups"], 2)
        self.assertEqual(parsed["totals"]["passed"], 3)
        self.assertEqual(parsed["issues"], [])
        failed = workspace_full.parse_log(render([DOC_TWO_GROUPS_FAILED]))
        self.assertEqual(failed["totals"]["doctestGroups"], 2)
        self.assertEqual(failed["totals"]["failed"], 1)

    def test_duplicate_start_and_trailing_junk_fail_closed(self):
        duplicate = workspace_full.parse_log(render([ENGINE_SUITE, ENGINE_SUITE]))
        self.assertTrue(any("duplicate suite start" in issue for issue in duplicate["issues"]))
        junk = """\
     Running unittests src/lib.rs (/runner-target/runner-triple/ci/deps/fake-9999999999999999)
running 1 test
test one ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s trailing junk
"""
        parsed = workspace_full.parse_log(render([junk]))
        self.assertEqual(parsed["totals"]["results"], 0)
        self.assertTrue(any("no test result" in issue for issue in parsed["issues"]))

    def test_matching_lookalike_before_real_result_fails(self):
        lookalike = """\
     Running unittests src/lib.rs (/runner-target/runner-triple/ci/deps/fake-8888888888888888)
running 2 tests
test a ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
test b ... FAILED

failures:
    b

test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s
"""
        parsed = workspace_full.parse_log(render([lookalike]))
        self.assertTrue(
            any("test result line has no open group" in issue for issue in parsed["issues"])
        )

    def test_lookalike_with_filtered_real_result_fails(self):
        magnitude = """\
     Running unittests src/lib.rs (/runner-target/runner-triple/ci/deps/fake-7777777777777777)
running 2 tests
test a ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
test b ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.10s
"""
        parsed = workspace_full.parse_log(render([magnitude]))
        self.assertTrue(
            any("test result line has no open group" in issue for issue in parsed["issues"])
        )

    def test_failures_block_inside_an_ok_suite_fails(self):
        odd = """\
     Running unittests src/lib.rs (/runner-target/runner-triple/ci/deps/fake-6666666666666666)
running 1 test
test a ... ok

failures:
    a

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s
"""
        parsed = workspace_full.parse_log(render([odd]))
        self.assertTrue(any("ok result after a failures block" in issue for issue in parsed["issues"]))

    def test_truncated_and_crashed_logs_are_unfinished(self):
        truncated = """\
     Running unittests src/lib.rs (/runner-target/runner-triple/ci/deps/fake-4444444444444444)
running 1 test
test slow ... ok
"""
        parsed = workspace_full.parse_log(render([truncated]))
        self.assertTrue(any("group has no test result" in issue for issue in parsed["issues"]))
        crashed = """\
     Running unittests src/lib.rs (/runner-target/runner-triple/ci/deps/fake-5555555555555555)
running 2 tests
test a ... ok
test b ... FAILED
error: test failed, to rerun pass `-p solidcraft-kernel --lib` (signal: 11)
"""
        self.assertTrue(any("group has no test result" in issue for issue in workspace_full.parse_log(render([crashed]))["issues"]))

    def test_malformed_and_contradictory_results_fail(self):
        failed_zero = """\
     Running unittests src/lib.rs (/runner-target/runner-triple/ci/deps/fake-1010101010101010)
running 2 tests
test a ... ok
test b ... ok

test result: FAILED. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s
"""
        self.assertTrue(any("FAILED result with zero failed" in issue for issue in workspace_full.parse_log(render([failed_zero]))["issues"]))
        ok_with_failure = """\
     Running unittests src/lib.rs (/runner-target/runner-triple/ci/deps/fake-2020202020202020)
running 2 tests
test a ... ok
test b ... FAILED

test result: ok. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s
"""
        self.assertTrue(any("ok result with failed tests" in issue for issue in workspace_full.parse_log(render([ok_with_failure]))["issues"]))
        bad_status = """\
     Running unittests src/lib.rs (/runner-target/runner-triple/ci/deps/fake-3030303030303030)
running 1 test
test a ... ok

test result: okX. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s
"""
        self.assertTrue(any("malformed test result" in issue for issue in workspace_full.parse_log(render([bad_status]))["issues"]))
        bad_duration = bad_status.replace("okX", "ok").replace("0.10s", "0.1s")
        self.assertTrue(any("malformed test result" in issue for issue in workspace_full.parse_log(render([bad_duration]))["issues"]))

    def test_cargo_failure_summaries_fail_even_after_ok_results(self):
        for summary in (
            "error: 1 target failed:",
            "error: 3 targets failed:",
            "error: could not compile `solidcraft-engine` (lib) due to 1 previous error",
            "error: process didn't exit successfully: `target/debug/deps/foo` (signal: 11)",
        ):
            raw = render([ENGINE_SUITE, DOC_SUITE], marker=False) + summary.encode() + b"\n" + workspace_full.MARKER_OK.encode() + b"\n"
            parsed = workspace_full.parse_log(raw)
            self.assertTrue(
                any("Cargo failure summary" in issue for issue in parsed["issues"]),
                summary,
            )


class PathIdentityTests(unittest.TestCase):
    def test_windows_native_separators_match_inventory_by_executable(self):
        raw = render([WINDOWS_NATIVE_SUITE, DOC_SUITE], target=WINDOWS)
        native_inventory = {
            "schemaVersion": 2,
            "headSha": HEAD,
            "target": WINDOWS,
            "executables": [
                {
                    "package": "solidcraft-engine",
                    "target": "solidcraft_engine",
                    "kind": ["lib"],
                    "description": "unittests src/lib.rs",
                    "path": r"C:\ci-target\x86_64-pc-windows-msvc\ci\deps\solidcraft_engine-0123456789abcdef.exe",
                }
            ],
            "doctests": ["solidcraft_geom"],
        }
        _, problems = validate(raw, native_inventory, WINDOWS)
        self.assertEqual(problems, [])

    def test_macos_private_var_prefix_matches_deps_tail(self):
        raw = render([MAC_NATIVE_SUITE, DOC_SUITE], target=MAC)
        inventory_data = {
            "schemaVersion": 2,
            "headSha": HEAD,
            "target": MAC,
            "executables": [
                {
                    "package": "solidcraft-engine",
                    "target": "solidcraft_engine",
                    "kind": ["lib"],
                    "description": "unittests src/lib.rs",
                    "path": "/var/folders/tmp/ci/deps/solidcraft_engine-0123456789abcdef",
                }
            ],
            "doctests": ["solidcraft_geom"],
        }
        _, problems = validate(raw, inventory_data, MAC)
        self.assertEqual(problems, [])


class InventoryTests(unittest.TestCase):
    def test_inventory_excludes_non_tests_and_reads_doctest_names(self):
        events = [
            {
                "reason": "compiler-artifact",
                "package_id": "pkg",
                "target": {"name": "solidcraft-engine", "kind": ["lib"], "src_path": "/ws/crates/engine/src/lib.rs"},
                "profile": {"test": True},
                "executable": "/ws/target/debug/deps/solidcraft_engine-0123",
            },
            {
                "reason": "compiler-artifact",
                "package_id": "pkg",
                "target": {"name": "atomic_commands", "kind": ["test"], "src_path": "/ws/crates/engine/tests/atomic_commands.rs"},
                "profile": {"test": True},
                "executable": "/ws/target/debug/deps/atomic_commands-4567",
            },
            {
                "reason": "compiler-artifact",
                "package_id": "pkg",
                "target": {"name": "example", "kind": ["example"], "src_path": "/ws/crates/engine/examples/example.rs"},
                "profile": {"test": True},
                "executable": "/ws/target/debug/examples/example-89ab",
            },
            {
                "reason": "compiler-artifact",
                "package_id": "pkg",
                "target": {"name": "solidcraft-engine", "kind": ["lib"], "src_path": "/ws/crates/engine/src/lib.rs"},
                "profile": {"test": False},
                "executable": None,
            },
        ]
        build = "\n".join(json.dumps(event) for event in events).encode()
        metadata = {
            "workspace_root": "/ws",
            "workspace_members": ["pkg"],
            "packages": [
                {
                    "id": "pkg",
                    "name": "solidcraft-engine",
                    "manifest_path": "/ws/crates/engine/Cargo.toml",
                    "targets": [{"name": "solidcraft-engine", "kind": ["lib"]}],
                }
            ],
        }
        inventory = workspace_full.inventory_payload(build, metadata)
        self.assertEqual(len(inventory["executables"]), 2)
        self.assertEqual(
            sorted(entry["description"] for entry in inventory["executables"]),
            ["tests/atomic_commands.rs", "unittests src/lib.rs"],
        )
        self.assertEqual(inventory["doctests"], ["solidcraft_engine"])


class BindTests(unittest.TestCase):
    def bind(self, root, **overrides):
        arguments = dict(
            input_dir=root,
            expected_head=HEAD,
            workspace_result="success",
            run_id="9001",
            run_attempt="1",
            event="pull_request",
            download_status=0,
            output=root / "record.json",
        )
        arguments.update(overrides)
        return workspace_full.bind(**arguments)

    def load_record(self, root):
        return json.loads((root / "record.json").read_text(encoding="utf-8"))

    def test_bind_accepts_three_logs_and_records_per_target_totals(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            good_logs(root, varying_totals=True)
            (root / MAC / "summary.json").write_text('{"conclusion": "BOGUS"}', encoding="utf-8")
            self.assertEqual(self.bind(root), 0)
            record = self.load_record(root)
            self.assertEqual(record["conclusion"], "success")
            totals = {row["target"]: row["totals"]["passed"] for row in record["targets"]}
            self.assertNotEqual(totals[LINUX], totals[WINDOWS])

    def test_bind_requires_a_successful_matrix_result(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            good_logs(root)
            self.assertEqual(self.bind(root, workspace_result="failure"), 1)
            self.assertIn("workspace job result is 'failure', not 'success'", self.load_record(root)["problems"])

    def test_bind_rejects_a_wrong_command_independently(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            good_logs(root)
            raw = render([ENGINE_SUITE, DOC_SUITE], target=WINDOWS, command="cargo test --workspace")
            write_artifact(root, WINDOWS, raw, inventory(WINDOWS))
            self.assertEqual(self.bind(root), 1)
            problems = self.load_record(root)["problems"]
            self.assertTrue(any("command mismatch" in problem for problem in problems))
            self.assertFalse(any("head SHA" in problem or "missing" in problem for problem in problems))

    def test_bind_rejects_compile_error_with_real_exit_and_exit_zero(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            good_logs(root)
            base = render([], target=WINDOWS, marker=False)
            raw = base + b"error[E0308]: mismatched types\n"
            raw += b"workspace-full-complete cargo_exit=101 tee_exit=0\n"
            write_artifact(
                root,
                WINDOWS,
                raw,
                inventory(WINDOWS),
                cargo_exit="101",
                evidence=(
                    f"bytes={len(raw)}\nsha256={workspace_full.sha256_bytes(raw)}\n"
                    "cargo_exit=101\ntee_exit=0\n"
                ),
            )
            self.assertEqual(self.bind(root), 1)
            problems = self.load_record(root)["problems"]
            self.assertTrue(any("cargo.exit is 101" in problem for problem in problems))
            self.assertTrue(any("no test result lines" in problem for problem in problems))
            raw_zero = render([], target=WINDOWS, marker=True)
            write_artifact(root, WINDOWS, raw_zero, inventory(WINDOWS))
            self.assertEqual(self.bind(root), 1)
            problems = self.load_record(root)["problems"]
            self.assertTrue(any("no test result lines" in problem for problem in problems))

    def test_bind_rejects_cargo_failure_summary_with_ok_results(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            good_logs(root)
            raw = render([ENGINE_SUITE, DOC_SUITE], target=WINDOWS, marker=False)
            raw += b"error: 1 target failed:\n" + workspace_full.MARKER_OK.encode() + b"\n"
            write_artifact(root, WINDOWS, raw, inventory(WINDOWS))
            self.assertEqual(self.bind(root), 1)
            problems = self.load_record(root)["problems"]
            self.assertTrue(any("Cargo failure summary" in problem for problem in problems))

    def test_bind_rejects_filtered_out(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            good_logs(root)
            filtered = """\
     Running unittests src/lib.rs (/runner-target/x86_64-pc-windows-msvc/ci/deps/solidcraft_engine-0123456789abcdef)
running 1 test
test one ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out; finished in 0.10s
"""
            write_artifact(root, WINDOWS, render([filtered], target=WINDOWS), inventory(WINDOWS))
            self.assertEqual(self.bind(root), 1)
            self.assertTrue(any("filtered out" in problem for problem in self.load_record(root)["problems"]))

    def test_bind_rejects_duplicate_extra_and_missing_inventory_suites(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            good_logs(root)
            write_artifact(root, WINDOWS, render([ENGINE_SUITE, ENGINE_SUITE], target=WINDOWS), inventory(WINDOWS))
            self.assertEqual(self.bind(root), 1)
            self.assertIn("duplicate suite start", " ".join(self.load_record(root)["problems"]))
            write_artifact(
                root,
                WINDOWS,
                render([ENGINE_SUITE, SMALL_SUITE], target=WINDOWS),
                inventory(WINDOWS),
            )
            self.assertEqual(self.bind(root), 1)
            self.assertTrue(any("extra executable suite" in problem for problem in self.load_record(root)["problems"]))
            write_artifact(root, WINDOWS, render([SMALL_SUITE], target=WINDOWS),
                           inventory(WINDOWS, executables=(("unittests src/lib.rs", engine_path), ("tests/atomic_commands.rs", small_path))))
            self.assertEqual(self.bind(root), 1)
            self.assertTrue(any("missing inventory executable" in problem for problem in self.load_record(root)["problems"]))

    def test_bind_rejects_reduced_doctest_log_even_with_new_sidecar(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            good_logs(root)
            raw = render([DOC_SUITE], target=WINDOWS)
            write_artifact(root, WINDOWS, raw, inventory(WINDOWS))
            self.assertEqual(self.bind(root), 1)
            self.assertTrue(any("missing inventory executable" in problem for problem in self.load_record(root)["problems"]))

    def test_bind_accepts_two_ok_doctest_groups_and_rejects_one_failed(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            good_logs(root)
            write_artifact(root, WINDOWS, render([ENGINE_SUITE, DOC_TWO_GROUPS_OK], target=WINDOWS), inventory(WINDOWS))
            self.assertEqual(self.bind(root), 0)
            totals = self.load_record(root)["targets"][1]["totals"]
            self.assertEqual(totals["doctestGroups"], 2)
            write_artifact(root, WINDOWS, render([ENGINE_SUITE, DOC_TWO_GROUPS_FAILED], target=WINDOWS), inventory(WINDOWS))
            self.assertEqual(self.bind(root), 1)
            self.assertTrue(any("failed" in problem for problem in self.load_record(root)["problems"]))

    def test_bind_rejects_sidecar_hash_and_missing_marker(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            good_logs(root)
            raw = (root / MAC / "workspace-full.log").read_bytes()
            write_artifact(
                root,
                MAC,
                raw,
                inventory(MAC),
                evidence=(f"bytes={len(raw) + 1}\nsha256={'0' * 64}\ncargo_exit=0\ntee_exit=0\n"),
            )
            self.assertEqual(self.bind(root), 1)
            self.assertTrue(any("sha256 differs" in problem for problem in self.load_record(root)["problems"]))
            write_artifact(root, MAC, render([ENGINE_SUITE, DOC_SUITE], target=MAC, marker=False), inventory(MAC))
            self.assertEqual(self.bind(root), 1)
            self.assertTrue(any("completion marker" in problem for problem in self.load_record(root)["problems"]))

    def test_bind_rejects_mismatched_head_and_missing_target(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            good_logs(root)
            write_artifact(root, WINDOWS, render([ENGINE_SUITE, DOC_SUITE], target=WINDOWS, head="f" * 40), inventory(WINDOWS))
            for name in ("workspace-full.log", "log.evidence", "cargo.exit", "inventory.json"):
                (root / MAC / name).unlink()
            (root / MAC).rmdir()
            self.assertEqual(self.bind(root), 1)
            problems = self.load_record(root)["problems"]
            self.assertTrue(any("share one head SHA" in problem for problem in problems))
            self.assertTrue(any("expected three" in problem for problem in problems))


class ReferenceTallyTests(unittest.TestCase):
    def test_synthetic_inventory_reconciles_the_reference_log(self):
        path = Path.home() / ".cache/intcad-platform-ci/workspace-c8e43bb.log"
        if not path.is_file():
            self.skipTest("reference log is unavailable")
        parsed = workspace_full.parse_log(path.read_bytes(), LINUX)
        self.assertEqual(parsed["totals"]["results"], 43)
        self.assertEqual(parsed["totals"]["doctestGroups"], 12)
        self.assertEqual(
            (parsed["totals"]["passed"], parsed["totals"]["failed"], parsed["totals"]["ignored"], parsed["totals"]["filteredOut"]),
            (6717, 20, 30, 0),
        )
        self.assertEqual(len(parsed["failedTests"]), 20)
        executables = [
            {
                "description": suite["description"],
                "path": suite["path"],
            }
            for suite in parsed["targets"]
            if suite["kind"] == "executable"
        ]
        doctests = [suite["crate"] for suite in parsed["targets"] if suite["kind"] == "doctest"]
        synthetic = {
            "schemaVersion": 2,
            "target": LINUX,
            "executables": executables,
            "doctests": sorted(set(doctests)),
        }
        problems = workspace_full.reconcile(parsed, synthetic, LINUX)
        self.assertTrue(any("one or more tests failed" in problem for problem in problems))
        self.assertTrue(any("Cargo failure summary" in problem for problem in problems))


LEDGER_ENGINE = "tests::fillet_fit_taper_closes_to_a_point"
LEDGER_KERNEL = (
    "blend::corner_tests::a_round_ending_in_an_earlier_round_matches_both_together",
    "corner_g2::tests::a_long_setback_keeps_the_g2_patch_inside_the_box",
    "corner_g2::tests::the_box_corner_g2_patch_is_a_closed_solid_curvature_continuous_to_its_neighbours",
    "corner_g2::tests::curvature_rounds_meet_at_a_g2_corner",
)
LEDGER_FILE = Path(__file__).resolve().parent.parent / "tests" / "KNOWN_FAILING_TESTS"
LEDGER_SHA256 = "8f2a5e189520a903aa5d43027e95dc03a65fe25561b68eac893cb86589e06714"


def kernel_path(target):
    root = "C:/ci-target" if "windows" in target else "/runner-target"
    return f"{root}/{target}/ci/deps/solidcraft_kernel-1111111111111111"


def ledger_entries():
    entries, problems = workspace_full.parse_ledger(LEDGER_FILE.read_bytes())
    assert not problems, problems
    return entries


def test_cargo_target(target):
    return "C:/ci-target" if "windows" in target else "/runner-target"


def test_dynamic_paths(target):
    target_dir = test_cargo_target(target)
    return {
        "hostRootDir": f"{target_dir}/ci",
        "hostDepsDir": f"{target_dir}/ci/deps",
        "targetRootDir": f"{target_dir}/{target}/ci",
        "targetDepsDir": f"{target_dir}/{target}/ci/deps",
        "nativeDirsRaw": [],
    }


def test_toolchain(target):
    rust = "C:/rust" if "windows" in target else "/rust"
    return {
        "schemaVersion": 1,
        "headSha": HEAD,
        "target": target,
        "host": target,
        "profile": "ci",
        "cargoTargetDir": test_cargo_target(target),
        "sysroot": f"{rust}/sysroot-1.99.1",
        "hostLibdir": f"{rust}/sysroot-1.99.1/lib/rustlib/{target}/lib",
        "targetLibdir": f"{rust}/sysroot-1.99.1/lib/rustlib/{target}/lib",
        "cargoPath": f"{rust}/sysroot-1.99.1/bin/cargo",
        "rustcPath": f"{rust}/sysroot-1.99.1/bin/rustc",
        "rustcVersion": "rustc 1.99.1 (58cf8f9c3 2026-01-01)",
        "cargoVersion": "cargo 1.99.1 (5f94df478 2026-08-27)",
    }


def test_package_versions():
    return {"solidcraft-engine": "0.1.0", "solidcraft-kernel": "0.1.0"}


def ledger_inventory(target):
    return {
        "schemaVersion": 2,
        "headSha": HEAD,
        "target": target,
        "dynamicPaths": test_dynamic_paths(target),
        "executables": [
            {
                "package": "solidcraft-engine",
                "target": "solidcraft_engine",
                "kind": ["lib"],
                "compileKind": "target",
                "description": "unittests src/lib.rs",
                "path": engine_path(target),
            },
            {
                "package": "solidcraft-kernel",
                "target": "solidcraft_kernel",
                "kind": ["lib"],
                "compileKind": "target",
                "description": "unittests src/lib.rs",
                "path": kernel_path(target),
            },
            {
                "package": "solidcraft-engine",
                "target": "atomic_commands",
                "kind": ["test"],
                "compileKind": "target",
                "description": "tests/atomic_commands.rs",
                "path": small_path(target),
            },
        ],
        "doctests": ["solidcraft_geom"],
    }


def ledger_tests_list(target):
    versions = test_package_versions()
    package_dirs = {"solidcraft-engine": "/ws/crates/engine", "solidcraft-kernel": "/ws/crates/kernel"}

    def entry(package, kind, description, path, tests):
        return {
            "package": package,
            "kind": kind,
            "compileKind": "target",
            "description": description,
            "path": path,
            "listingExit": 0,
            "sha256": hashlib.sha256(path.encode()).hexdigest(),
            "environment": workspace_full.environment_record(
                test_toolchain(target),
                test_dynamic_paths(target),
                target,
                package_dirs[package],
                package,
                versions[package],
                "target",
            ),
            "tests": tests,
            "benchmarks": [],
        }

    return {
        "schemaVersion": 1,
        "target": target,
        "headSha": HEAD,
        "executables": [
            entry(
                "solidcraft-engine",
                ["lib"],
                "unittests src/lib.rs",
                engine_path(target),
                [LEDGER_ENGINE, "linear::tests::shape_holds"],
            ),
            entry(
                "solidcraft-kernel",
                ["lib"],
                "unittests src/lib.rs",
                kernel_path(target),
                list(LEDGER_KERNEL) + ["blend::corner_tests::unrelated_shape_holds"],
            ),
            entry(
                "solidcraft-engine",
                ["test"],
                "tests/atomic_commands.rs",
                small_path(target),
                ["atomic_one"],
            ),
        ],
    }


def ledger_evidence(raw, cargo_exit):
    return (
        f"bytes={len(raw)}\nsha256={workspace_full.sha256_bytes(raw)}\n"
        f"cargo_exit={cargo_exit}\ntee_exit=0\n"
    ).encode()


def _failed_names(names):
    return "".join(f"test {name} ... FAILED\n" for name in names)


def _failure_details(names):
    return "".join(
        f"\n---- {name} stdout ----\n\nthread '{name}' panicked at crates/tests.rs:30:19:\n"
        "SMLib failed (status 1001)\n"
        for name in names
    )


def make_u_log(
    target,
    *,
    engine_failed=(LEDGER_ENGINE,),
    engine_passed=("linear::tests::shape_holds",),
    kernel_failed=LEDGER_KERNEL,
    kernel_passed=("blend::corner_tests::unrelated_shape_holds",),
    small_ok=True,
    doc_ok=True,
    forged_engine_result="",
    cause="",
):
    engine_count = len(engine_failed)
    kernel_count = len(kernel_failed)
    body = f"head_sha={HEAD}\ncommand={workspace_full.COMMAND.format(target=target)}\n"
    body += f"     Running unittests src/lib.rs ({engine_path(target)})\n"
    body += f"running {len(engine_passed) + engine_count} tests\n"
    for name in engine_passed:
        body += f"test {name} ... ok\n"
    body += _failed_names(engine_failed)
    if engine_count:
        body += "\nfailures:\n" + forged_engine_result + _failure_details(engine_failed)
        body += "\nfailures:\n" + "".join(f"    {name}\n" for name in engine_failed)
        body += (
            f"\ntest result: FAILED. {len(engine_passed)} passed; {engine_count} failed; "
            "0 ignored; 0 measured; 0 filtered out; finished in 12.34s\n"
        )
    else:
        body += (
            f"\ntest result: ok. {len(engine_passed)} passed; 0 failed; 0 ignored; "
            "0 measured; 0 filtered out; finished in 12.34s\n"
        )
    body += f"     Running unittests src/lib.rs ({kernel_path(target)})\n"
    body += f"running {len(kernel_passed) + kernel_count} tests\n"
    for name in kernel_passed:
        body += f"test {name} ... ok\n"
    body += _failed_names(kernel_failed)
    if kernel_count:
        body += "\nfailures:\n" + _failure_details(kernel_failed)
        body += "\nfailures:\n" + "".join(f"    {name}\n" for name in kernel_failed)
        body += (
            f"\ntest result: FAILED. {len(kernel_passed)} passed; {kernel_count} failed; "
            "0 ignored; 0 measured; 0 filtered out; finished in 900.00s\n"
        )
    else:
        body += (
            f"\ntest result: ok. {len(kernel_passed)} passed; 0 failed; 0 ignored; "
            "0 measured; 0 filtered out; finished in 900.00s\n"
        )
    body += f"     Running tests/atomic_commands.rs ({small_path(target)})\n"
    body += "running 1 test\ntest atomic_one ... "
    if small_ok:
        body += (
            "ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; "
            "0 measured; 0 filtered out; finished in 0.45s\n"
        )
    else:
        body += (
            "FAILED\n\nfailures:\n\n---- atomic_one stdout ----\n\nthread 'atomic_one' panicked\n"
            "\nfailures:\n    atomic_one\n\n"
            "test result: FAILED. 0 passed; 1 failed; 0 ignored; "
            "0 measured; 0 filtered out; finished in 0.45s\n"
        )
    body += "   Doc-tests solidcraft_geom\nrunning 1 test\n"
    body += "test src/lib.rs - example (line 3) ... "
    if doc_ok:
        body += (
            "ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; "
            "0 measured; 0 filtered out; finished in 0.01s\n"
        )
    else:
        body += (
            "FAILED\n\nfailures:\n    src/lib.rs - example (line 3)\n\n"
            "test result: FAILED. 0 passed; 1 failed; 0 ignored; "
            "0 measured; 0 filtered out; finished in 0.01s\n"
        )
    failed = []
    if engine_count:
        failed.append("`-p solidcraft-engine --lib`")
    if kernel_count:
        failed.append("`-p solidcraft-kernel --lib`")
    if not small_ok:
        failed.append("`-p solidcraft-engine --test atomic_commands`")
    if not doc_ok:
        failed.append("`-p solidcraft_geom`")
    for line in failed:
        body += f"error: test failed, to rerun pass {line}\n"
    body += cause
    body += f"error: {len(failed)} target{'s' if len(failed) != 1 else ''} failed:\n"
    for line in failed:
        body += f"    {line}\n"
    body += "workspace-full-complete cargo_exit=101 tee_exit=0\n"
    return body.encode()


def make_k_log(
    target,
    entries,
    *,
    engine_passed=("linear::tests::shape_holds",),
    kernel_passed=("blend::corner_tests::unrelated_shape_holds",),
    engine_filtered=1,
    kernel_filtered=4,
    small_filtered=0,
    doc_filtered=0,
    engine_ignored=0,
    kernel_ignored=0,
):
    body = (
        f"head_sha={HEAD}\n"
        f"command={workspace_full.complement_command(target, entries)}\n"
    )
    body += f"     Running unittests src/lib.rs ({engine_path(target)})\n"
    body += f"running {len(engine_passed) + engine_ignored} test{'s' if engine_ignored or len(engine_passed) != 1 else ''}\n"
    for name in engine_passed:
        body += f"test {name} ... ok\n"
    body += (
        f"\ntest result: ok. {len(engine_passed)} passed; 0 failed; "
        f"{engine_ignored} ignored; 0 measured; "
        f"{engine_filtered} filtered out; finished in 12.34s\n"
    )
    body += f"     Running unittests src/lib.rs ({kernel_path(target)})\n"
    body += f"running {len(kernel_passed) + kernel_ignored} test{'s' if kernel_ignored or len(kernel_passed) != 1 else ''}\n"
    for name in kernel_passed:
        body += f"test {name} ... ok\n"
    body += (
        f"\ntest result: ok. {len(kernel_passed)} passed; 0 failed; "
        f"{kernel_ignored} ignored; 0 measured; "
        f"{kernel_filtered} filtered out; finished in 900.00s\n"
    )
    body += f"     Running tests/atomic_commands.rs ({small_path(target)})\n"
    body += "running 1 test\ntest atomic_one ... ok\n\n"
    body += (
        "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; "
        f"{small_filtered} filtered out; finished in 0.45s\n"
    )
    body += "   Doc-tests solidcraft_geom\nrunning 1 test\n"
    body += "test src/lib.rs - example (line 3) ... ok\n\n"
    body += (
        "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; "
        f"{doc_filtered} filtered out; finished in 0.01s\n"
    )
    body += "workspace-full-complete cargo_exit=0 tee_exit=0\n"
    return body.encode()


def make_f_log(test, listed_count):
    return (
        "running 1 test\n"
        f"test {test} ... FAILED\n\nfailures:\n\n---- {test} stdout ----\n\n"
        f"thread '{test}' panicked at crates/tests.rs:30:19:\nSMLib failed (status 1001)\n\n"
        f"failures:\n    {test}\n\n"
        "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; "
        f"{max(listed_count - 1, 0)} filtered out; finished in 0.50s\n"
    ).encode()


def ledger_files(
    target,
    entries,
    *,
    u_exit=101,
    u_log=None,
    k_exit=0,
    k_log=None,
    tests_list=None,
    ledger_sha=LEDGER_SHA256,
    failure_exits=(101,) * 5,
):
    tests_list = ledger_tests_list(target) if tests_list is None else tests_list
    u_log = u_log if u_log is not None else make_u_log(target)
    k_log = k_log if k_log is not None else make_k_log(target, entries)
    files = {
        "workspace-full.log": u_log,
        "log.evidence": ledger_evidence(u_log, u_exit),
        "cargo.exit": f"{u_exit}\n",
        "inventory.json": json.dumps(ledger_inventory(target)).encode(),
        "tests-list.json": json.dumps(tests_list).encode(),
        "complement.log": k_log,
        "complement.evidence": ledger_evidence(k_log, k_exit),
        "complement.exit": f"{k_exit}\n",
        "complement.argv.json": json.dumps(
            workspace_full.complement_argv(target, entries)
        ).encode(),
        "ledger.sha256": f"{ledger_sha}\n",
        "toolchain.json": json.dumps(test_toolchain(target)).encode(),
        "native-evidence.json": b"[]\n",
        "context.log": b"rustc 1.99.1 (58cf8f9c3 2026-01-01)\ncargo 1.99.1 (5f94df478 2026-08-27)\n",
        "metadata.json": json.dumps(
            {
                "packages": [
                    {
                        "name": "solidcraft-engine",
                        "version": "0.1.0",
                        "manifest_path": "/ws/crates/engine/Cargo.toml",
                    },
                    {
                        "name": "solidcraft-kernel",
                        "version": "0.1.0",
                        "manifest_path": "/ws/crates/kernel/Cargo.toml",
                    },
                ]
            }
        ).encode(),
        "timings.json": json.dumps(
            {"schemaVersion": 1, "phases": [], "failures": []}
        ).encode(),
    }
    checkpoint = {
        "schemaVersion": 1,
        "target": target,
        "headSha": HEAD,
        "ok": True,
        "executables": [
            {"path": entry["path"], "sha256": entry["sha256"]}
            for entry in tests_list["executables"]
        ],
        "problems": [],
    }
    for name in (
        "binaries-before-k.json",
        "binaries-before-f.json",
        "binaries-after-f.json",
    ):
        files[name] = json.dumps(checkpoint).encode()
    populations = {
        workspace_full.path_identity(entry["path"], target): len(entry["tests"])
        for entry in tests_list["executables"]
    }
    lib_paths = {
        entry["package"]: entry["path"]
        for entry in tests_list["executables"]
        if set(entry.get("kind") or ()) & {"lib", "proc-macro"}
    }
    lib_hashes = {
        entry["package"]: entry["sha256"]
        for entry in tests_list["executables"]
        if set(entry.get("kind") or ()) & {"lib", "proc-macro"}
    }
    package_dirs = {
        "solidcraft-engine": "/ws/crates/engine",
        "solidcraft-kernel": "/ws/crates/kernel",
    }
    failure_files = {}
    for entry, exit_value in zip(entries, failure_exits):
        slug = workspace_full.failure_slug(entry)
        package = entry["package"]
        lib_path = lib_paths.get(package)
        listed_count = populations.get(
            workspace_full.path_identity(str(lib_path), target), 0
        )
        output = make_f_log(str(entry["test"]), listed_count)
        record = {
            "schemaVersion": 1,
            "package": package,
            "test": entry["test"],
            "executable": lib_path,
            "executableSha256": lib_hashes.get(package),
            "argv": [lib_path, "--exact", entry["test"]],
            "cwd": package_dirs[package],
            "exit": exit_value,
            "startedAt": 100,
            "endedAt": 200,
            "seconds": 1.5,
            "outputFile": f"{slug}.log",
            "outputSha256": workspace_full.sha256_bytes(output),
            "environment": workspace_full.environment_record(
                test_toolchain(target),
                test_dynamic_paths(target),
                target,
                package_dirs[package],
                package,
                test_package_versions()[package],
                "target",
            ),
        }
        failure_files[f"failures/{slug}.json"] = (
            json.dumps(record, indent=2, sort_keys=True) + "\n"
        ).encode()
        failure_files[f"failures/{slug}.log"] = output
    return files, failure_files


def write_ledger_target(root, target, entries, **overrides):
    directory = root / target
    files, failure_files = ledger_files(target, entries, **overrides)
    for name, content in files.items():
        path = directory / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content if isinstance(content, bytes) else content.encode())
    for name, content in failure_files.items():
        path = directory / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content if isinstance(content, bytes) else content.encode())


def evaluate_ledger_target(directory, target, ledger_raw=None):
    return workspace_full.evaluate_target_dir(
        directory,
        target,
        HEAD,
        LEDGER_FILE.read_bytes() if ledger_raw is None else ledger_raw,
    )


class PinnedLedgerTests(unittest.TestCase):
    def test_the_committed_ledger_is_exactly_the_five_pinned_tests(self):
        raw = LEDGER_FILE.read_bytes()
        self.assertEqual(workspace_full.sha256_bytes(raw), LEDGER_SHA256)
        entries, problems = workspace_full.parse_ledger(raw)
        self.assertEqual(problems, [])
        self.assertEqual(len(entries), 5)
        self.assertEqual([entry["test"] for entry in entries if entry["package"] == "solidcraft-engine"], [LEDGER_ENGINE])
        self.assertEqual([entry["test"] for entry in entries if entry["package"] == "solidcraft-kernel"], list(LEDGER_KERNEL))
        self.assertEqual(workspace_full.ledger_counts(entries), {"solidcraft-engine": 1, "solidcraft-kernel": 4})

    def test_ledger_parser_rejects_ambiguous_input(self):
        good = LEDGER_FILE.read_bytes()
        entries, problems = workspace_full.parse_ledger(b"\xef\xbb\xbf" + good)
        self.assertTrue(any("BOM" in problem for problem in problems))
        entries, problems = workspace_full.parse_ledger(good.replace(b"\n", b"\r\n"))
        self.assertTrue(any("CR" in problem for problem in problems))
        entries, problems = workspace_full.parse_ledger(b"\xff\xfe")
        self.assertTrue(any("UTF-8" in problem for problem in problems))
        malformed = b"solidcraft-engine::tests:foo reason\n"
        entries, problems = workspace_full.parse_ledger(malformed)
        self.assertTrue(any("malformed" in problem for problem in problems))
        empty_reason = b"solidcraft-engine::tests::foo   \n"
        entries, problems = workspace_full.parse_ledger(empty_reason)
        self.assertTrue(any("empty reason" in problem for problem in problems))
        last = good.splitlines()[-1]
        entries, problems = workspace_full.parse_ledger(good + last + b"\n")
        self.assertTrue(any("duplicate" in problem for problem in problems))

    def test_doctest_names_cannot_equal_a_ledger_path(self):
        entries, _ = workspace_full.parse_ledger(LEDGER_FILE.read_bytes())
        for entry in entries:
            self.assertIsNotNone(workspace_full.LEDGER_LINE_RE.match(f"{entry['package']}::{entry['test']} reason"))
            self.assertNotIn(" - ", entry["test"])
            self.assertNotIn("(line ", entry["test"])
        for doctest_name in ("src/lib.rs - example (line 3)", "crates/kernel/src/lib.rs - a::b(line 42)"):
            self.assertIn(" - ", doctest_name)
            self.assertIn("(line ", doctest_name)


class ListingTests(unittest.TestCase):
    def test_list_output_is_strict(self):
        tests, benchmarks, problems = workspace_full.parse_list_output(
            "tests::a: test\nblend::b: benchmark\n"
        )
        self.assertEqual((tests, benchmarks, problems), (["tests::a"], ["blend::b"], []))
        for line in ("not a list line", "tests::a: ignored", "tests::a: test extra"):
            tests, benchmarks, problems = workspace_full.parse_list_output(line + "\n")
            self.assertTrue(problems, line)

    def test_ledger_name_must_be_listed_once_in_the_package_library(self):
        entries = ledger_entries()
        requirements = workspace_full.ledger_requirements(
            entries, ledger_inventory(LINUX), ledger_tests_list(LINUX), LINUX
        )
        self.assertEqual(requirements["problems"], [])
        missing = ledger_tests_list(LINUX)
        missing["executables"][0]["tests"] = ["linear::tests::shape_holds"]
        problems = workspace_full.ledger_requirements(
            entries, ledger_inventory(LINUX), missing, LINUX
        )["problems"]
        self.assertTrue(any("not listed in the package library" in problem for problem in problems))

        duplicate = ledger_tests_list(LINUX)
        duplicate["executables"][2]["tests"].append(LEDGER_ENGINE)
        problems = workspace_full.ledger_requirements(
            entries, ledger_inventory(LINUX), duplicate, LINUX
        )["problems"]
        self.assertTrue(any("appears in 2 inventoried executables" in problem for problem in problems))

        as_benchmark = ledger_tests_list(LINUX)
        as_benchmark["executables"][0]["tests"].remove(LEDGER_ENGINE)
        as_benchmark["executables"][0]["benchmarks"].append(LEDGER_ENGINE)
        problems = workspace_full.ledger_requirements(
            entries, ledger_inventory(LINUX), as_benchmark, LINUX
        )["problems"]
        self.assertTrue(any("listed as a benchmark" in problem for problem in problems))

        shrunk = ledger_tests_list(LINUX)
        shrunk["executables"].pop()
        problems = workspace_full.ledger_requirements(
            entries, ledger_inventory(LINUX), shrunk, LINUX
        )["problems"]
        self.assertTrue(any("differ from the built inventory" in problem for problem in problems))

    def test_listing_command_fails_on_a_bad_exit_or_an_unparseable_line(self):
        inventory = ledger_inventory(LINUX)
        packages = {"solidcraft-engine": Path("/ws/crates/engine"), "solidcraft-kernel": Path("/ws/crates/kernel")}

        def runner(command, **kwargs):
            if command[0] == engine_path(LINUX):
                return SimpleNamespace(returncode=1, stdout="", stderr="boom")
            if command[0] == kernel_path(LINUX):
                return SimpleNamespace(returncode=0, stdout="junk line\n", stderr="")
            return SimpleNamespace(returncode=0, stdout="atomic_one: test\n", stderr="")

        with mock.patch.object(workspace_full, "run_process", runner), mock.patch.object(
            workspace_full, "sha256_file", lambda path: "a" * 64
        ):
            payload, problems, _ = workspace_full.run_listing(inventory, packages, LINUX, HEAD)
        self.assertTrue(any("--list exited 1" in problem for problem in problems))
        self.assertTrue(any("unparseable list line" in problem for problem in problems))

    def test_failure_runner_records_exit_duration_and_package_cwd(self):
        entries = ledger_entries()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "inventory.json").write_text(json.dumps(ledger_inventory(LINUX)), encoding="utf-8")
            (root / "tests-list.json").write_text(json.dumps(ledger_tests_list(LINUX)), encoding="utf-8")
            metadata = {
                "packages": [
                    {"name": "solidcraft-engine", "version": "0.1.0", "manifest_path": "/ws/crates/engine/Cargo.toml"},
                    {"name": "solidcraft-kernel", "version": "0.1.0", "manifest_path": "/ws/crates/kernel/Cargo.toml"},
                ]
            }
            (root / "metadata.json").write_text(json.dumps(metadata), encoding="utf-8")
            (root / "toolchain.json").write_text(
                json.dumps(test_toolchain(LINUX)), encoding="utf-8"
            )
            calls = []

            def runner(command, **kwargs):
                calls.append((command, kwargs))
                return SimpleNamespace(
                    returncode=0 if "solidcraft_engine-" in command[0] else 101,
                    stdout="test result: FAILED. 0 passed; 1 failed\n",
                    stderr="",
                )

            with mock.patch.object(
                workspace_full, "run_process", runner
            ), mock.patch.object(
                workspace_full, "sha256_file", lambda path: "a" * 64
            ):
                rc = workspace_full.run_failures(
                    inventory_path=root / "inventory.json",
                    tests_list_path=root / "tests-list.json",
                    metadata_path=root / "metadata.json",
                    toolchain_path=root / "toolchain.json",
                    ledger_path=LEDGER_FILE,
                    output_dir=root / "failures",
                    summary=root / "summary.json",
                )
            self.assertEqual(rc, 0)
            summary = json.loads((root / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(len(summary["runs"]), 5)
            self.assertEqual(len(calls), 5)
            for command, kwargs in calls:
                self.assertEqual(len(command), 3)
                self.assertEqual(command[1], "--exact")
                self.assertIn(command[2], [entry["test"] for entry in entries])
                self.assertEqual(kwargs["env"]["CARGO_MANIFEST_DIR"], kwargs["cwd"])
                self.assertIn(
                    kwargs["cwd"],
                    ["/ws/crates/engine", "/ws/crates/kernel"],
                )
            engine_slug = workspace_full.failure_slug(entries[0])
            record = json.loads(
                (root / "failures" / f"{engine_slug}.json").read_text(encoding="utf-8")
            )
            self.assertEqual(record["exit"], 0)
            self.assertEqual(record["argv"][1], "--exact")
            self.assertTrue((root / "failures" / f"{engine_slug}.log").is_file())


class LedgerEvaluationTests(unittest.TestCase):
    def test_a_healthy_ledger_target_passes_every_clause(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            entries = ledger_entries()
            write_ledger_target(root, LINUX, entries)
            result, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertEqual(problems, [])
            self.assertTrue(result["passed"])
            self.assertEqual(result["unfilteredExit"], 101)
            self.assertEqual(result["complementExit"], 0)
            self.assertEqual([row["exit"] for row in result["failureExits"]], [101] * 5)
            self.assertEqual(result["unfilteredTotals"]["failed"], 5)
            self.assertEqual(result["complementTotals"]["filteredOut"], 5)

    def test_unfiltered_exit_must_be_101_only_for_a_non_empty_ledger(self):
        entries = ledger_entries()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_ledger_target(root, LINUX, entries, u_exit=0)
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("cargo exit is 0, not 101" in problem for problem in problems))

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            good_logs(root, varying_totals=False)
            (root / WINDOWS / "cargo.exit").write_text("101\n", encoding="utf-8")
            (root / WINDOWS / "log.evidence").write_text(
                ledger_evidence((root / WINDOWS / "workspace-full.log").read_bytes(), 101).decode(),
                encoding="utf-8",
            )
            result, problems = workspace_full.evaluate_target_dir(
                root / WINDOWS, WINDOWS, HEAD, b""
            )
            self.assertFalse(result["passed"])
            self.assertTrue(any("cargo.exit is 101, not 0" in problem for problem in problems))

    def test_empty_ledger_uses_the_pushed_decisions(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            good_logs(root)
            result, problems = workspace_full.evaluate_target_dir(
                root / WINDOWS, WINDOWS, HEAD, b""
            )
            self.assertEqual(problems, [])
            self.assertTrue(result["passed"])
            self.assertEqual(result["ledgerCount"], 0)
            good = (root / WINDOWS / "workspace-full.log").read_bytes()
            pushed = workspace_full.validate_target_log(
                WINDOWS,
                good,
                ledger_evidence(good, 0),
                "0",
                json.loads((root / WINDOWS / "inventory.json").read_text(encoding="utf-8")),
            )
            self.assertEqual(pushed[1], [])

    def test_complement_must_exit_zero(self):
        entries = ledger_entries()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_ledger_target(root, LINUX, entries, k_exit=101)
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("cargo exit is 101, not 0" in problem for problem in problems))

    def test_complement_must_report_exactly_the_skipped_tests(self):
        entries = ledger_entries()
        cases = {
            "engine_not_filtered": dict(engine_filtered=0),
            "kernel_not_filtered": dict(kernel_filtered=0),
            "doctest_filtered": dict(doc_filtered=1),
        }
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name, overrides in cases.items():
                write_ledger_target(
                    root,
                    LINUX,
                    entries,
                    k_log=make_k_log(LINUX, entries, **overrides),
                )
                _, problems = evaluate_ledger_target(root / LINUX, LINUX)
                self.assertTrue(
                    any("filtered out" in problem for problem in problems), name
                )

    def test_complement_counts_skips_separately_from_ignored_tests(self):
        entries = ledger_entries()
        inventory = ledger_inventory(LINUX)
        tests_list = ledger_tests_list(LINUX)
        tests_list["executables"][0]["tests"] += ["ignored::one", "ignored::two"]
        tests_list["executables"][1]["tests"] += ["ignored::one"]
        requirements = workspace_full.ledger_requirements(
            entries, inventory, tests_list, LINUX, HEAD
        )
        k_log = make_k_log(LINUX, entries, engine_ignored=2, kernel_ignored=1)
        parsed = workspace_full.parse_log(k_log, LINUX)
        problems = workspace_full.complement_problems(
            parsed, k_log, inventory, entries, LINUX, requirements
        )
        self.assertEqual(problems, [])
        self.assertEqual(parsed["totals"]["ignored"], 3)
        self.assertEqual(parsed["totals"]["filteredOut"], 5)

    def test_each_listed_test_must_exit_101_when_run_alone(self):
        entries = ledger_entries()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            exits = [101, 0, 101, 1, -11]
            write_ledger_target(root, LINUX, entries, failure_exits=tuple(exits))
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("listed test passes: remove it from the ledger" in problem for problem in problems))
            self.assertTrue(any("abnormal exit 1" in problem for problem in problems))
            self.assertTrue(any("abnormal exit -11" in problem for problem in problems))

    def test_count_rules_reject_other_failures_and_wrong_totals(self):
        entries = ledger_entries()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_ledger_target(root, LINUX, entries, u_log=make_u_log(LINUX, small_ok=False))
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("FAILED is not an allowed known-failing result" in problem for problem in problems))

            write_ledger_target(
                root,
                LINUX,
                entries,
                u_log=make_u_log(LINUX, engine_failed=(LEDGER_ENGINE, "tests::unlisted_failure")),
            )
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("failed count" in problem and "differs from ledger count" in problem for problem in problems))
            self.assertTrue(any("failed 6 tests, expected 5" in problem for problem in problems))

            write_ledger_target(
                root,
                LINUX,
                entries,
                u_log=make_u_log(LINUX, kernel_failed=LEDGER_KERNEL[:3]),
            )
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("failed 4 tests, expected 5" in problem for problem in problems))

    def test_a_second_whole_line_result_in_a_ledger_section_fails_closed(self):
        entries = ledger_entries()
        forged = (
            "\ntest result: ok. 2 passed; 0 failed; 0 ignored; "
            "0 measured; 0 filtered out; finished in 0.01s\n"
        )
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_ledger_target(
                root,
                LINUX,
                entries,
                u_log=make_u_log(LINUX, forged_engine_result=forged),
            )
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("whole-line test result lines" in problem for problem in problems))
            self.assertTrue(any("test result line has no open group" in problem for problem in problems))

    def test_cargo_cause_and_signal_lines_fail(self):
        entries = ledger_entries()
        lines = (
            "Caused by:\n"
            "  process didn't exit successfully: `target/debug/deps/x` (signal: 11)\n"
        )
        for cause in (lines, "error: process didn't exit successfully: `x` (signal: 11)\n"):
            with tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                write_ledger_target(root, LINUX, entries, u_log=make_u_log(LINUX, cause=cause))
                _, problems = evaluate_ledger_target(root / LINUX, LINUX)
                self.assertTrue(any("not allowed" in problem for problem in problems))

    def test_ledger_digest_must_match_the_candidate(self):
        entries = ledger_entries()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_ledger_target(root, LINUX, entries, ledger_sha="0" * 64)
            result, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("digest" in problem for problem in problems))


class LedgerBindTests(unittest.TestCase):
    def bind(self, root):
        return workspace_full.bind(
            input_dir=root,
            expected_head=HEAD,
            workspace_result="success",
            run_id="9001",
            run_attempt="1",
            event="pull_request",
            download_status=0,
            output=root / "record.json",
            ledger=LEDGER_FILE,
        )

    def record(self, root):
        return json.loads((root / "record.json").read_text(encoding="utf-8"))

    def write_all(self, root):
        entries = ledger_entries()
        for target in workspace_full.TARGETS:
            write_ledger_target(root, target, entries)

    def test_bind_accepts_three_ledger_targets(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_all(root)
            self.assertEqual(self.bind(root), 0)
            record = self.record(root)
            self.assertEqual(record["conclusion"], "success")
            self.assertEqual(record["ledgerSha256"], LEDGER_SHA256)
            for row in record["targets"]:
                self.assertEqual(row["unfilteredExit"], 101)
                self.assertEqual(row["complementExit"], 0)
                self.assertEqual([entry["exit"] for entry in row["failureExits"]], [101] * 5)
                self.assertEqual(row["unfilteredTotals"]["failed"], 5)
                self.assertEqual(row["complementTotals"]["filteredOut"], 5)

    def test_bind_rejects_a_listed_test_that_passes_on_one_target(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_all(root)
            entries = ledger_entries()
            slug = workspace_full.failure_slug(entries[0])
            record = json.loads(
                (root / MAC / "failures" / f"{slug}.json").read_text(encoding="utf-8")
            )
            record["exit"] = 0
            (root / MAC / "failures" / f"{slug}.json").write_text(
                json.dumps(record), encoding="utf-8"
            )
            self.assertEqual(self.bind(root), 1)
            problems = self.record(root)["problems"]
            self.assertTrue(any("listed test passes: remove it from the ledger" in problem for problem in problems))

    def test_bind_rejects_a_diverging_complement_or_digest(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_all(root)
            (root / WINDOWS / "complement.exit").write_text("101\n", encoding="utf-8")
            self.assertEqual(self.bind(root), 1)
            self.assertTrue(any("cargo exit is 101, not 0" in problem for problem in self.record(root)["problems"]))

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_all(root)
            (root / LINUX / "ledger.sha256").write_text("f" * 64 + "\n", encoding="utf-8")
            self.assertEqual(self.bind(root), 1)
            self.assertTrue(any("digest" in problem for problem in self.record(root)["problems"]))

    def test_bind_rejects_a_different_head_on_one_target(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_all(root)
            raw = (root / MAC / "workspace-full.log").read_bytes()
            raw = raw.replace(f"head_sha={HEAD}".encode(), b"head_sha=" + b"f" * 40)
            (root / MAC / "workspace-full.log").write_bytes(raw)
            (root / MAC / "log.evidence").write_bytes(ledger_evidence(raw, 101))
            self.assertEqual(self.bind(root), 1)
            self.assertTrue(any("head SHA" in problem for problem in self.record(root)["problems"]))


# An anonymised excerpt of the Linux reference log at
# ~/.cache/intcad-platform-ci/workspace-c8e43bb.log (6717 passed, 20 failed):
# the four failing suites, their real counts, the Cargo rerun lines and footer.
REFERENCE_LEDGER_EXCERPT = f"""\
     Running unittests src/lib.rs (/ci-target/{LINUX}/ci/deps/solidcraft_engine-c8e43bb)
running 3572 tests
test tests::fillet_fit_taper_closes_to_a_point ... FAILED

failures:

---- tests::fillet_fit_taper_closes_to_a_point stdout ----

thread 'tests::fillet_fit_taper_closes_to_a_point' panicked at crates/engine/src/tests.rs:30:19:
solid.fillet: SMLib failed (status 1001)

failures:
    cmd::edit::tests::inserting_variable_fillet_control_preserves_parameters_at_existing_positions
    extent_tests::cut_to_the_far_side_of_a_curved_wall
    measure_centre_tests::a_fillet_round_a_boss_reports_its_radius
    tests::chord_and_variable_fillets
    tests::fillet_fit_taper_closes_to_a_point
    tests::shell_tangent_chain_that_opens_every_face_explains_how_to_keep_walls

test result: FAILED. 3555 passed; 6 failed; 11 ignored; 0 measured; 0 filtered out; finished in 627.21s

error: test failed, to rerun pass `-p solidcraft-engine --lib`
     Running unittests src/lib.rs (/ci-target/{LINUX}/ci/deps/solidcraft_kernel-1111111111111111)
running 829 tests
test blend::corner_tests::a_round_ending_in_an_earlier_round_matches_both_together ... FAILED

failures:

failures:
    blend::corner_tests::a_round_ending_in_an_earlier_round_matches_both_together
    blend::corner_tests::corner_blends_hold_at_any_scale
    blend_corner::tests::three_rounds_at_a_corner
    blend_variable::tests::variable_radius_on_a_box_edge
    blend_variable::tests::variable_radius_with_a_corner_through_a_middle_point
    corner_g2::tests::a_long_setback_keeps_the_g2_patch_inside_the_box
    corner_g2::tests::curvature_rounds_meet_at_a_g2_corner
    corner_g2::tests::the_box_corner_g2_patch_is_a_closed_solid_curvature_continuous_to_its_neighbours
    fillet_setback_tests::a_setback_not_past_the_radius_is_refused_naming_the_least
    modify_history_tests::fillet_variable_and_chord

test result: FAILED. 815 passed; 10 failed; 4 ignored; 0 measured; 0 filtered out; finished in 1069.00s

error: test failed, to rerun pass `-p solidcraft-kernel --lib`
     Running tests/boolean_props.rs (/ci-target/{LINUX}/ci/deps/boolean_props-c8e43bb)
running 17 tests
test identity_on_grid ... FAILED

failures:
    identity_on_grid
    scale_invariant
    translation_invariant

test result: FAILED. 13 passed; 3 failed; 1 ignored; 0 measured; 0 filtered out; finished in 96.08s

error: test failed, to rerun pass `-p solidcraft-kernel --test boolean_props`
     Running unittests src/lib.rs (/ci-target/{LINUX}/ci/deps/solidcraft_smlib-2222222222222222)
running 355 tests
test ops::tests::a_variable_round_with_a_corner_in_its_law_is_its_balls_union ... FAILED

failures:
    ops::tests::a_variable_round_with_a_corner_in_its_law_is_its_balls_union

test result: FAILED. 353 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 19.12s

error: test failed, to rerun pass `-p solidcraft-smlib --lib`
   Doc-tests solidcraft_step
running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

error: 4 targets failed:
    `-p solidcraft-engine --lib`
    `-p solidcraft-kernel --lib`
    `-p solidcraft-kernel --test boolean_props`
    `-p solidcraft-smlib --lib`
"""


def reference_inventory():
    return {
        "schemaVersion": 2,
        "headSha": "c8e43bb6456660199f7604bf14c17dba07eb12af",
        "target": LINUX,
        "executables": [
            {"package": "solidcraft-engine", "kind": ["lib"], "description": "unittests src/lib.rs", "path": f"/ci-target/{LINUX}/ci/deps/solidcraft_engine-c8e43bb"},
            {"package": "solidcraft-kernel", "kind": ["lib"], "description": "unittests src/lib.rs", "path": f"/ci-target/{LINUX}/ci/deps/solidcraft_kernel-1111111111111111"},
            {"package": "solidcraft-kernel", "kind": ["test"], "description": "tests/boolean_props.rs", "path": f"/ci-target/{LINUX}/ci/deps/boolean_props-c8e43bb"},
            {"package": "solidcraft-smlib", "kind": ["lib"], "description": "unittests src/lib.rs", "path": f"/ci-target/{LINUX}/ci/deps/solidcraft_smlib-2222222222222222"},
        ],
        "doctests": ["solidcraft_step"],
    }


def reference_requirements(entries):
    engine = f"/ci-target/{LINUX}/ci/deps/solidcraft_engine-c8e43bb"
    kernel = kernel_path(LINUX)
    population = {
        workspace_full.path_identity(engine, LINUX): 3572,
        workspace_full.path_identity(kernel, LINUX): 829,
        workspace_full.path_identity(
            f"/ci-target/{LINUX}/ci/deps/boolean_props-c8e43bb", LINUX
        ): 17,
        workspace_full.path_identity(
            f"/ci-target/{LINUX}/ci/deps/solidcraft_smlib-2222222222222222", LINUX
        ): 355,
    }
    return {
        "counts": workspace_full.ledger_counts(entries),
        "population": population,
        "entries": [
            {"package": entry["package"], "test": entry["test"], "path": engine if entry["package"] == "solidcraft-engine" else kernel}
            for entry in entries
        ],
    }


class ReferenceLedgerFixtureTests(unittest.TestCase):
    def test_the_reference_excerpt_fails_the_count_check(self):
        entries = ledger_entries()
        parsed = workspace_full.parse_log(REFERENCE_LEDGER_EXCERPT.encode(), LINUX)
        problems = workspace_full.ledger_unfiltered_problems(
            parsed,
            REFERENCE_LEDGER_EXCERPT.encode(),
            reference_inventory(),
            entries,
            LINUX,
            101,
            reference_requirements(entries),
        )
        self.assertTrue(any("failed 20 tests, expected 5" in problem for problem in problems))
        self.assertTrue(any("failed 6 executables" in problem or "failed 4 executables" in problem for problem in problems))
        self.assertTrue(any("FAILED is not an allowed known-failing result" in problem for problem in problems))
        self.assertTrue(any("section failed count 6 differs from ledger count 1" in problem for problem in problems))

    def test_the_real_reference_log_fails_the_count_check(self):
        path = Path.home() / ".cache/intcad-platform-ci/workspace-c8e43bb.log"
        if not path.is_file():
            self.skipTest("reference log is unavailable")
        entries = ledger_entries()
        raw = path.read_bytes()
        parsed = workspace_full.parse_log(raw, LINUX)
        inventory = {
            "schemaVersion": 2,
            "target": LINUX,
            "executables": [
                {"package": "solidcraft-engine" if "solidcraft_engine" in suite["path"] else "solidcraft-other",
                 "kind": ["lib"], "description": suite["description"], "path": suite["path"]}
                for suite in parsed["targets"] if suite["kind"] == "executable"
            ],
            "doctests": sorted({suite["crate"] for suite in parsed["targets"] if suite["kind"] == "doctest"}),
        }
        requirements = {
            "counts": workspace_full.ledger_counts(entries),
            "population": {
                workspace_full.path_identity(suite["path"], LINUX): sum(
                    int(group["result"]["passed"])
                    + int(group["result"]["failed"])
                    + int(group["result"]["ignored"])
                    + int(group["result"]["measured"])
                    + int(group["result"]["filteredOut"])
                    for group in suite["groups"]
                    if group["result"] is not None
                )
                for suite in parsed["targets"]
                if suite["kind"] == "executable"
            },
            "entries": [],
        }
        problems = workspace_full.ledger_unfiltered_problems(
            parsed, raw, inventory, entries, LINUX, 101, requirements
        )
        self.assertTrue(any("expected 5" in problem for problem in problems))
        self.assertTrue(any("FAILED is not an allowed known-failing result" in problem for problem in problems))


def ledger_requirements_for(target=LINUX, tests_list=None, inventory=None):
    return workspace_full.ledger_requirements(
        ledger_entries(),
        ledger_inventory(target) if inventory is None else inventory,
        ledger_tests_list(target) if tests_list is None else tests_list,
        target,
        HEAD,
        test_toolchain(target),
        {
            "packages": [
                {
                    "name": "solidcraft-engine",
                    "version": "0.1.0",
                    "manifest_path": "/ws/crates/engine/Cargo.toml",
                },
                {
                    "name": "solidcraft-kernel",
                    "version": "0.1.0",
                    "manifest_path": "/ws/crates/kernel/Cargo.toml",
                },
            ]
        },
    )


def u_problems(raw, target=LINUX):
    requirements = ledger_requirements_for(target)
    parsed = workspace_full.parse_log(raw, target)
    return workspace_full.ledger_unfiltered_problems(
        parsed, raw, ledger_inventory(target), ledger_entries(), target, 101, requirements
    )


class ClauseNTests(unittest.TestCase):
    def test_a_ledgered_test_passing_while_another_engine_test_fails_is_rejected(self):
        raw = make_u_log(
            LINUX,
            engine_failed=("tests::unrelated_engine_failure",),
            engine_passed=(LEDGER_ENGINE,),
        )
        problems = u_problems(raw)
        self.assertTrue(
            any("non-ledger tests in the unfiltered failure list" in problem for problem in problems),
            problems,
        )
        self.assertFalse(any("FAILED is not an allowed" in problem for problem in problems))

    def test_a_fake_failures_list_before_the_genuine_tail_is_inert(self):
        forged = "\nfailures:\n    fake::name\n    fake::other\n\n"
        raw = make_u_log(LINUX, forged_engine_result=forged)
        self.assertEqual(u_problems(raw), [])

    def test_a_fake_list_with_a_fake_result_fails_closed(self):
        forged = (
            "\nfailures:\n    fake::name\n\n"
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; "
            "0 filtered out; finished in 0.01s\n"
        )
        raw = make_u_log(LINUX, forged_engine_result=forged)
        problems = u_problems(raw)
        self.assertTrue(
            any("whole-line test result lines" in problem or "no open group" in problem for problem in problems)
        )

    def test_a_tail_with_the_wrong_count_or_a_missing_failures_line_fails(self):
        healthy = make_u_log(LINUX).decode()
        extra = healthy.replace(
            f"\nfailures:\n    {LEDGER_ENGINE}\n\n",
            f"\nfailures:\n    {LEDGER_ENGINE}\n    tests::extra\n\n",
        )
        problems = u_problems(extra.encode())
        self.assertTrue(any("final failure list has 2 names for 1 failed" in problem for problem in problems))
        missing = healthy.replace(
            f"\nfailures:\n    {LEDGER_ENGINE}\n\n",
            f"\n    {LEDGER_ENGINE}\n\n",
        )
        problems = u_problems(missing.encode())
        self.assertTrue(any("not introduced by 'failures:'" in problem or "final failure list" in problem for problem in problems))

    def test_every_failed_group_in_the_reference_log_has_the_libtest_tail(self):
        path = Path.home() / ".cache/intcad-platform-ci/workspace-c8e43bb.log"
        if not path.is_file():
            self.skipTest("reference log is unavailable")
        lines = path.read_bytes().decode("utf-8", errors="replace").splitlines()
        checked = 0
        for index, line in enumerate(lines):
            if not line.startswith("test result:"):
                continue
            match = workspace_full.RESULT_RE.match(line)
            if match is None or match.group(1) != "FAILED":
                continue
            lower = max(
                (i for i in range(index) if workspace_full.BANNER_RE.match(lines[i])),
                default=0,
            )
            names, final, problems = workspace_full.parse_failure_tail(lines, index, lower)
            self.assertEqual(problems, [], (index, line))
            self.assertEqual(len(names), int(match.group(3)), index)
            self.assertEqual(len(names), len(set(names)), index)
            self.assertIsNotNone(final)
            checked += 1
        self.assertEqual(checked, 4)


class CargoExactnessTests(unittest.TestCase):
    def test_duplicate_and_missing_rerun_lines_fail(self):
        healthy = make_u_log(LINUX).decode()
        duplicate = healthy.replace(
            "error: 2 targets failed:",
            "error: test failed, to rerun pass `-p solidcraft-engine --lib`\n"
            "error: 2 targets failed:",
        )
        self.assertTrue(any("rerun" in problem for problem in u_problems(duplicate.encode())))
        missing = healthy.replace(
            "error: test failed, to rerun pass `-p solidcraft-kernel --lib`\n", ""
        )
        self.assertTrue(any("rerun" in problem for problem in u_problems(missing.encode())))

    def test_footer_count_targets_and_extra_lines_fail(self):
        healthy = make_u_log(LINUX).decode()
        wrong_count = healthy.replace("error: 2 targets failed:", "error: 3 targets failed:")
        self.assertTrue(any("footer count" in problem for problem in u_problems(wrong_count.encode())))
        wrong_target = healthy.replace(
            "    `-p solidcraft-kernel --lib`", "    `-p solidcraft-kernel --test boolean_props`"
        )
        self.assertTrue(any("footer" in problem for problem in u_problems(wrong_target.encode())))
        extra_target = healthy.replace(
            "workspace-full-complete cargo_exit=101",
            "    `-p solidcraft-extra --lib`\nworkspace-full-complete cargo_exit=101",
        )
        self.assertTrue(any("footer" in problem for problem in u_problems(extra_target.encode())))

    def test_abnormal_causes_are_fatal_outside_the_captured_region(self):
        for cause in (
            "  process didn't exit successfully: `x` (signal: 11)\n",
            "Caused by:\n  (exit code: 2)\n",
            "  error: process didn't exit successfully: `x`\n",
        ):
            problems = u_problems(make_u_log(LINUX, cause=cause))
            self.assertTrue(any("abnormal" in problem or "not allowed" in problem for problem in problems), cause)
        inside = make_u_log(LINUX, forged_engine_result="  Caused by:\n  (signal: 11)\n")
        self.assertEqual(u_problems(inside), [])

    def test_signal_suffixed_rerun_and_non_lib_rerun_fail(self):
        healthy = make_u_log(LINUX).decode()
        signal = healthy.replace(
            "error: test failed, to rerun pass `-p solidcraft-engine --lib`",
            "error: test failed, to rerun pass `-p solidcraft-engine --lib` (signal: 11)",
        )
        self.assertTrue(any("not allowed" in problem for problem in u_problems(signal.encode())))
        non_lib = healthy.replace(
            "error: test failed, to rerun pass `-p solidcraft-kernel --lib`",
            "error: test failed, to rerun pass `-p solidcraft-kernel --test boolean_props`",
        )
        self.assertTrue(any("not allowed" in problem for problem in u_problems(non_lib.encode())))


class PopulationAndBindRecheckTests(unittest.TestCase):
    def test_listing_schema_target_head_and_per_executable_records_are_checked(self):
        entries = ledger_entries()
        for mutation, expected in (
            (lambda data: data.update(schemaVersion=2), "schema"),
            (lambda data: data.update(target=WINDOWS), "target"),
            (lambda data: data.update(headSha="f" * 40), "head SHA"),
            (lambda data: data["executables"][0].update(listingExit=1), "listing exit"),
            (lambda data: data["executables"][0].update(sha256="nope"), "sha256"),
        ):
            data = ledger_tests_list(LINUX)
            mutation(data)
            problems = workspace_full.ledger_requirements(
                entries, ledger_inventory(LINUX), data, LINUX, HEAD
            )["problems"]
            self.assertTrue(any(expected in problem for problem in problems), expected)

    def test_u_and_k_populations_reconcile_with_the_listing(self):
        short_u = (
            make_u_log(LINUX)
            .decode()
            .replace("running 2 tests\n", "running 1 test\n")
            .replace("test linear::tests::shape_holds ... ok\n", "")
            .replace("test result: FAILED. 1 passed; 1 failed;", "test result: FAILED. 0 passed; 1 failed;")
            .encode()
        )
        self.assertTrue(any("result population" in problem for problem in u_problems(short_u)))

        k_log = make_k_log(LINUX, ledger_entries()).decode()
        k_log = k_log.replace("running 1 test\ntest linear::tests::shape_holds ... ok\n\n", "running 0 tests\n")
        k_log = k_log.replace(
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out;",
            "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out;",
        )
        parsed = workspace_full.parse_log(k_log.encode(), LINUX)
        problems = workspace_full.complement_problems(
            parsed, k_log.encode(), ledger_inventory(LINUX), ledger_entries(), LINUX,
            ledger_requirements_for(),
        )
        self.assertTrue(any("complement population" in problem for problem in problems))

    def test_u_and_k_doctest_totals_must_match(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            k_log = make_k_log(LINUX, ledger_entries()).decode().replace(
                "test src/lib.rs - example (line 3) ... ok\n\ntest result: ok. 1 passed;",
                "test src/lib.rs - example (line 3) ... ignored\n\ntest result: ok. 0 passed;",
            )
            k_log = k_log.replace(
                "0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s",
                "0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s",
            )
            write_ledger_target(root, LINUX, ledger_entries(), k_log=k_log.encode())
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("doctest group totals differ" in problem for problem in problems))

    def test_bind_rejects_a_contradictory_listing(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            entries = ledger_entries()
            for target in workspace_full.TARGETS:
                write_ledger_target(root, target, entries)
            data = ledger_tests_list(LINUX)
            data["headSha"] = "f" * 40
            write_ledger_target(root, LINUX, entries, tests_list=data)
            result, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertFalse(result["passed"])
            self.assertTrue(any("tests-list head SHA" in problem for problem in problems))


class FailureResultTests(unittest.TestCase):
    def test_direct_run_must_show_exactly_one_requested_failure(self):
        entries = ledger_entries()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_ledger_target(root, LINUX, entries)
            slug = workspace_full.failure_slug(entries[0])
            (root / LINUX / "failures" / f"{slug}.log").write_text(
                "running 1 test\ntest something ... ok\n\n"
                "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; "
                "0 filtered out; finished in 0.10s\n",
                encoding="utf-8",
            )
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("did not run and fail exactly one test" in problem for problem in problems))

            (root / LINUX / "failures" / f"{slug}.log").write_text(
                "running 0 tests\n\n"
                "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; "
                "1 filtered out; finished in 0.10s\n",
                encoding="utf-8",
            )
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("did not run and fail exactly one test" in problem for problem in problems))

            (root / LINUX / "failures" / f"{slug}.log").write_text(
                "running 1 test\ntest something ... FAILED\n\nfailures:\n    something\n\n"
                "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; "
                "1 filtered out; finished in 0.10s\n"
                "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; "
                "1 filtered out; finished in 0.10s\n",
                encoding="utf-8",
            )
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("whole-line result lines" in problem for problem in problems))


class BinaryIdentityTests(unittest.TestCase):
    def test_verify_binaries_catches_a_changed_executable(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            exe = root / "solidcraft_engine-test"
            exe.write_bytes(b"first binary")
            digest = workspace_full.sha256_file(exe)
            inventory = {
                "schemaVersion": 2,
                "target": LINUX,
                "headSha": HEAD,
                "executables": [
                    {"package": "solidcraft-engine", "kind": ["lib"],
                     "description": "unittests src/lib.rs", "path": str(exe)}
                ],
                "doctests": ["solidcraft_geom"],
            }
            tests_list = {
                "schemaVersion": 1,
                "target": LINUX,
                "headSha": HEAD,
                "executables": [
                    {"package": "solidcraft-engine", "kind": ["lib"],
                     "description": "unittests src/lib.rs", "path": str(exe),
                     "listingExit": 0, "sha256": digest, "tests": [], "benchmarks": []}
                ],
            }
            (root / "inventory.json").write_text(json.dumps(inventory), encoding="utf-8")
            (root / "tests-list.json").write_text(json.dumps(tests_list), encoding="utf-8")
            self.assertEqual(
                workspace_full.verify_binaries(
                    inventory_path=root / "inventory.json",
                    tests_list_path=root / "tests-list.json",
                    output=root / "check.json",
                ),
                0,
            )
            exe.write_bytes(b"second binary")
            self.assertEqual(
                workspace_full.verify_binaries(
                    inventory_path=root / "inventory.json",
                    tests_list_path=root / "tests-list.json",
                    output=root / "check2.json",
                ),
                1,
            )

    def test_evaluate_rejects_changed_or_failed_binary_checkpoints(self):
        entries = ledger_entries()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_ledger_target(root, LINUX, entries)
            checkpoint = json.loads(
                (root / LINUX / "binaries-before-k.json").read_text(encoding="utf-8")
            )
            checkpoint["executables"][0]["sha256"] = "0" * 64
            (root / LINUX / "binaries-before-k.json").write_text(
                json.dumps(checkpoint), encoding="utf-8"
            )
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("executable changed since the listing" in problem for problem in problems))

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_ledger_target(root, LINUX, entries)
            checkpoint = json.loads(
                (root / LINUX / "binaries-after-f.json").read_text(encoding="utf-8")
            )
            checkpoint["ok"] = False
            (root / LINUX / "binaries-after-f.json").write_text(
                json.dumps(checkpoint), encoding="utf-8"
            )
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("binary check did not pass" in problem for problem in problems))


class TimingTests(unittest.TestCase):
    def test_timings_payload_and_lf_paths(self):
        raw = (
            b"phase=build start=100 end=130 exit=0\n"
            b"phase=U start=130 end=200 exit=0\n"
        )
        failures = {
            "runs": [
                {"package": "solidcraft-engine", "test": "x", "startedAt": 201,
                 "endedAt": 211, "seconds": 10.0}
            ]
        }
        payload = workspace_full.timings_payload(raw, failures)
        self.assertEqual(payload["phases"][0]["seconds"], 30)
        self.assertEqual(payload["phases"][1]["seconds"], 70)
        self.assertEqual(payload["failures"][0]["seconds"], 10.0)
        entries = ledger_entries()
        data = workspace_full.ledger_paths_bytes(entries)
        self.assertNotIn(b"\r", data)
        self.assertEqual(data.count(b"\n"), 5)
        for entry in entries:
            self.assertIn(entry["test"].encode() + b"\n", data)


def ledger_bytes(entries):
    return b"".join(
        f"{entry['package']}::{entry['test']} {entry['reason']}\n".encode()
        for entry in entries
    )


class ArgvIdentityTests(unittest.TestCase):
    def test_complement_argv_is_required_and_exact(self):
        entries = ledger_entries()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_ledger_target(root, LINUX, entries)
            path = root / LINUX / "complement.argv.json"
            expected = workspace_full.complement_argv(LINUX, entries)
            cases = {
                "missing --exact": [arg for arg in expected if arg != "--exact"],
                "trailing CR": [
                    (arg + "\r") if arg == entries[0]["test"] else arg
                    for arg in expected
                ],
                "reordered": (
                    expected[:12]
                    + ["--skip", entries[1]["test"], "--skip", entries[0]["test"]]
                    + expected[16:]
                ),
                "extra skip": expected + ["--skip", "tests::extra"],
                "missing skip": expected[:-2],
                "wrong target": [
                    arg.replace(LINUX, WINDOWS) if arg == LINUX else arg
                    for arg in expected
                ],
            }
            for name, payload in cases.items():
                path.write_text(json.dumps(payload), encoding="utf-8")
                _, problems = evaluate_ledger_target(root / LINUX, LINUX)
                self.assertTrue(
                    any("recorded complement argv" in problem for problem in problems),
                    name,
                )
            path.unlink()
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("complement argv is missing" in problem for problem in problems))


class StructuredFailureRecordTests(unittest.TestCase):
    def test_swapped_records_are_rejected(self):
        entries = ledger_entries()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_ledger_target(root, LINUX, entries)
            first = workspace_full.failure_slug(entries[1])
            second = workspace_full.failure_slug(entries[2])
            first_path = root / LINUX / "failures" / f"{first}.json"
            second_path = root / LINUX / "failures" / f"{second}.json"
            first_data = first_path.read_bytes()
            second_data = second_path.read_bytes()
            first_path.write_bytes(second_data)
            second_path.write_bytes(first_data)
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("ledger entry differs" in problem for problem in problems))

    def test_output_name_digest_argv_and_extra_records_are_rejected(self):
        entries = ledger_entries()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_ledger_target(root, LINUX, entries)
            slug = workspace_full.failure_slug(entries[1])
            record_path = root / LINUX / "failures" / f"{slug}.json"
            record = json.loads(record_path.read_text(encoding="utf-8"))
            other = entries[2]["test"]
            changed_output = make_f_log(other, len(ledger_tests_list(LINUX)["executables"][1]["tests"]))
            (root / LINUX / "failures" / record["outputFile"]).write_bytes(changed_output)
            record["outputSha256"] = workspace_full.sha256_bytes(changed_output)
            record_path.write_text(json.dumps(record), encoding="utf-8")
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(
                any("does not name exactly the ledger test" in problem for problem in problems)
            )

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_ledger_target(root, LINUX, entries)
            slug = workspace_full.failure_slug(entries[0])
            record_path = root / LINUX / "failures" / f"{slug}.json"
            record = json.loads(record_path.read_text(encoding="utf-8"))
            record["executableSha256"] = "0" * 64
            record_path.write_text(json.dumps(record), encoding="utf-8")
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("executable sha256 differs" in problem for problem in problems))

            record = json.loads(
                (root / LINUX / "failures" / f"{workspace_full.failure_slug(entries[1])}.json")
                .read_text(encoding="utf-8")
            )
            record["argv"] = [record["executable"], "--exact", "tests::wrong"]
            (root / LINUX / "failures" / f"{workspace_full.failure_slug(entries[1])}.json").write_text(
                json.dumps(record), encoding="utf-8"
            )
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("argv differs" in problem for problem in problems))

            extra = root / LINUX / "failures" / "extra.json"
            extra.write_text("{}", encoding="utf-8")
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("records differ from the ledger entries" in problem for problem in problems))

    def test_non_finite_and_boolean_timings_are_rejected(self):
        entries = ledger_entries()
        slug = workspace_full.failure_slug(entries[0])
        cases = [
            ("seconds", float("nan"), "duration is malformed"),
            ("seconds", float("inf"), "duration is malformed"),
            ("seconds", True, "duration is malformed"),
            ("startedAt", True, "start/end times are malformed"),
            ("endedAt", False, "start/end times are malformed"),
        ]
        for field, value, expected in cases:
            with self.subTest(field=field, value=value):
                with tempfile.TemporaryDirectory() as directory:
                    root = Path(directory)
                    write_ledger_target(root, LINUX, entries)
                    record_path = root / LINUX / "failures" / f"{slug}.json"
                    record = json.loads(record_path.read_text(encoding="utf-8"))
                    record[field] = value
                    record_path.write_text(json.dumps(record), encoding="utf-8")
                    _, problems = evaluate_ledger_target(root / LINUX, LINUX)
                    self.assertTrue(any(expected in problem for problem in problems), problems)

    def test_record_sha_and_cwd_are_bound(self):
        entries = ledger_entries()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_ledger_target(root, LINUX, entries)
            slug = workspace_full.failure_slug(entries[0])
            record_path = root / LINUX / "failures" / f"{slug}.json"
            record = json.loads(record_path.read_text(encoding="utf-8"))
            record["outputSha256"] = "0" * 64
            record_path.write_text(json.dumps(record), encoding="utf-8")
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("output sha256 differs" in problem for problem in problems))

            record = json.loads(
                (root / LINUX / "failures" / f"{workspace_full.failure_slug(entries[1])}.json")
                .read_text(encoding="utf-8")
            )
            record["cwd"] = "/tmp/elsewhere"
            (root / LINUX / "failures" / f"{workspace_full.failure_slug(entries[1])}.json").write_text(
                json.dumps(record), encoding="utf-8"
            )
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("cwd differs" in problem for problem in problems))
            self.assertEqual(
                workspace_full.manifest_directory("C:\\a\\b\\Cargo.toml"),
                "C:/a/b",
            )
            self.assertEqual(
                workspace_full.manifest_directory("/Users/r/crates/engine/Cargo.toml"),
                "/Users/r/crates/engine",
            )


class OrphanFooterTests(unittest.TestCase):
    def test_orphaned_footer_target_lines_are_rejected(self):
        healthy = make_u_log(LINUX).decode()
        orphan = healthy.replace(
            "error: 2 targets failed:",
            "  `-p solidcraft-engine --lib`\nerror: 2 targets failed:",
        )
        self.assertTrue(
            any("orphaned Cargo footer-target line" in problem for problem in u_problems(orphan.encode()))
        )
        inside = make_u_log(
            LINUX, forged_engine_result="  `-p solidcraft-engine --lib`\n"
        )
        self.assertEqual(u_problems(inside), [])


def hosted_requirements(log, target, inventory):
    entries = ledger_entries()
    parsed = workspace_full.parse_log(log, target)
    counts = {
        workspace_full.path_identity(suite["path"], target): sum(
            int(group["result"]["passed"])
            + int(group["result"]["failed"])
            + int(group["result"]["ignored"])
            + int(group["result"]["measured"])
            + int(group["result"]["filteredOut"])
            for group in suite["groups"]
            if group["result"] is not None
        )
        for suite in parsed["targets"]
        if suite["kind"] == "executable"
    }
    ledger_counts = workspace_full.ledger_counts(entries)
    tests_list = {
        "schemaVersion": 1,
        "target": inventory.get("target"),
        "headSha": inventory.get("headSha"),
        "executables": [],
    }
    if not isinstance(inventory.get("dynamicPaths"), dict):
        target_dir = ""
        for built in inventory.get("executables") or []:
            normalized = workspace_full.normalize_path(built.get("path", ""), target)
            marker = f"/{target.lower()}/ci/deps"
            if marker in normalized.lower():
                target_dir = normalized[: normalized.lower().index(marker)]
                break
        if target_dir:
            inventory["dynamicPaths"] = {
                "hostRootDir": f"{target_dir}/ci",
                "hostDepsDir": f"{target_dir}/ci/deps",
                "targetRootDir": f"{target_dir}/{target}/ci",
                "targetDepsDir": f"{target_dir}/{target}/ci/deps",
                "nativeDirsRaw": [],
            }
    host_root = str((inventory.get("dynamicPaths") or {}).get("hostRootDir") or "")
    target_root = str((inventory.get("dynamicPaths") or {}).get("targetRootDir") or "")
    index = 0
    for built in inventory.get("executables") or []:
        built["compileKind"] = workspace_full.derive_compile_kind(
            built["path"], host_root, target_root, target
        )
        identity = workspace_full.path_identity(built["path"], target)
        total = counts.get(identity, 0)
        tests = [f"pad::{index}::{number}" for number in range(total)]
        if set(built.get("kind") or ()) & {"lib", "proc-macro"}:
            package = built.get("package")
            wanted = [
                entry["test"]
                for entry in entries
                if entry["package"] == package
            ]
            if len(wanted) <= len(tests):
                tests[: len(wanted)] = wanted
        tests_list["executables"].append(
            {
                "package": built.get("package"),
                "kind": built.get("kind"),
                "description": built.get("description"),
                "path": built["path"],
                "compileKind": built["compileKind"],
                "listingExit": 0,
                "sha256": hashlib.sha256(built["path"].encode()).hexdigest(),
                "tests": tests,
                "benchmarks": [],
            }
        )
        index += 1
    return tests_list, parsed, entries


class HostedCalibrationTests(unittest.TestCase):
    ROOT = os.environ.get("INTCAD_HOSTED_CALIBRATION_ROOT", "")

    def test_three_real_hosted_logs_have_the_expected_structure_and_fail_ledger_checks(self):
        if not self.ROOT:
            self.skipTest("INTCAD_HOSTED_CALIBRATION_ROOT is not set")
        root = Path(self.ROOT)
        targets = (LINUX, WINDOWS, MAC)
        directories = {}
        for target in targets:
            matches = sorted(root.glob(f"workspace-full-*-1-{target}"))
            if not matches:
                self.skipTest("hosted calibration logs are unavailable")
            directories[target] = matches[-1]
        if not all((directory / "workspace-full.log").is_file() for directory in directories.values()):
            self.skipTest("hosted calibration logs are unavailable")
        for target, directory in directories.items():
            raw = (directory / "workspace-full.log").read_bytes()
            inventory = json.loads((directory / "inventory.json").read_text(encoding="utf-8"))
            tests_list, parsed, entries = hosted_requirements(raw, target, inventory)
            requirements = workspace_full.ledger_requirements(
                entries, inventory, tests_list, target, str(inventory.get("headSha") or "")
            )
            self.assertEqual(requirements["problems"], [], target)
            executable_sections = sum(1 for suite in parsed["targets"] if suite["kind"] == "executable")
            doctest_sections = sum(1 for suite in parsed["targets"] if suite["kind"] == "doctest")
            self.assertEqual((executable_sections, doctest_sections), (31, 12), target)
            failed = [
                suite for suite in parsed["targets"]
                for group in suite["groups"]
                if group["result"] is not None and group["result"]["status"] == "FAILED"
            ]
            self.assertEqual(len(failed), 4, target)
            formatting = [
                issue for issue in parsed["issues"]
                if not issue.startswith("Cargo failure summary:")
            ]
            self.assertEqual(formatting, [], target)
            problems = workspace_full.ledger_unfiltered_problems(
                parsed, raw, inventory, entries, target, 101, requirements
            )
            self.assertTrue(problems, target)
            names = []
            lines = raw.decode("utf-8", errors="replace").splitlines()
            for suite in parsed["targets"]:
                if suite["kind"] != "executable":
                    continue
                for group in suite["groups"]:
                    result = group["result"]
                    if result is None or result["status"] != "FAILED":
                        continue
                    result_index = next(
                        index for index, line in enumerate(lines)
                        if line == result["line"]
                    )
                    lower = max(
                        (i for i in range(result_index) if workspace_full.BANNER_RE.match(lines[i])),
                        default=0,
                    )
                    tail_names, _, tail_problems = workspace_full.parse_failure_tail(
                        lines, result_index, lower
                    )
                    self.assertEqual(tail_problems, [], (target, suite["identity"]))
                    names.extend(tail_names)
            ledger_names = {entry["test"] for entry in entries}
            non_ledger = [name for name in names if name not in ledger_names]
            self.assertTrue(non_ledger, (target, names))
            self.assertTrue(any(name not in ledger_names for name in names), target)


class DynamicEnvironmentTests(unittest.TestCase):
    def test_linux_per_kind_search_path_and_native_filtering(self):
        toolchain = test_toolchain(LINUX)
        dynamic = test_dynamic_paths(LINUX)
        dynamic["nativeDirsRaw"] = [
            "native=/runner-target/ci/build/out",
            "framework=/runner-target/ci/build/fw",
            "native=/outside",
            f"crate=/runner-target/{LINUX}/ci/build/crate",
            f"dependency=/runner-target/{LINUX}/ci/build/dep",
        ]
        host = workspace_full.environment_record(
            toolchain, dynamic, LINUX, "/ws/crates/engine",
            "solidcraft-engine", "0.1.0", "host",
        )
        target = workspace_full.environment_record(
            toolchain, dynamic, LINUX, "/ws/crates/engine",
            "solidcraft-engine", "0.1.0", "target",
        )
        self.assertEqual(host["prepend"][:4], [
            "/runner-target/ci/build/out",
            "/runner-target/ci/build/fw",
            "/runner-target/ci",
            "/runner-target/ci/deps",
        ])
        self.assertEqual(host["prepend"][4], toolchain["hostLibdir"])
        self.assertEqual(target["prepend"][:4], [
            f"/runner-target/{LINUX}/ci/build/crate",
            f"/runner-target/{LINUX}/ci/build/dep",
            f"/runner-target/{LINUX}/ci",
            f"/runner-target/{LINUX}/ci/deps",
        ])
        self.assertEqual(target["prepend"][4], toolchain["targetLibdir"])
        for record in (host, target):
            self.assertNotIn("native=/runner-target", record["prepend"])
            self.assertNotIn("/outside", record["prepend"])
            self.assertNotIn("/runner-target/ci/build/out", target["prepend"])
        environment = workspace_full.apply_environment(
            host, {"LD_LIBRARY_PATH": "/opt/lib"}
        )
        parts = environment["LD_LIBRARY_PATH"].split(":")
        self.assertEqual(parts[0], "/runner-target/ci/build/out")
        self.assertEqual(parts[-1], "/opt/lib")
        self.assertEqual(environment["CARGO_PKG_NAME"], "solidcraft-engine")
        self.assertEqual(environment["CARGO"], toolchain["cargoPath"])

    def test_macos_fallback_var_is_used_when_unset_and_kept_when_set(self):
        toolchain = test_toolchain(MAC)
        record = workspace_full.environment_record(
            toolchain, test_dynamic_paths(MAC), MAC, "/ws/crates/engine",
            "solidcraft-engine", "0.1.0", "target",
        )
        self.assertEqual(record["libraryVariable"], "DYLD_FALLBACK_LIBRARY_PATH")
        unset = workspace_full.apply_environment(
            record, {"HOME": "/Users/runner"}
        )
        self.assertTrue(
            unset["DYLD_FALLBACK_LIBRARY_PATH"].endswith(
                ":/Users/runner/lib:/usr/local/lib:/usr/lib"
            )
        )
        set_value = workspace_full.apply_environment(
            record, {"DYLD_FALLBACK_LIBRARY_PATH": "/custom/lib", "HOME": "/Users/r"}
        )
        self.assertTrue(
            set_value["DYLD_FALLBACK_LIBRARY_PATH"].endswith(":/custom/lib")
        )

    def test_windows_path_uses_semicolons_drive_letters_and_msys_conversion(self):
        toolchain = test_toolchain(WINDOWS)
        record = workspace_full.environment_record(
            toolchain, test_dynamic_paths(WINDOWS), WINDOWS,
            "C:/ws/crates/engine", "solidcraft-engine", "0.1.0", "target",
        )
        self.assertEqual(record["libraryVariable"], "PATH")
        self.assertEqual(record["separator"], ";")
        self.assertEqual(record["prepend"][:3], [
            f"C:/ci-target/{WINDOWS}/ci",
            f"C:/ci-target/{WINDOWS}/ci/deps",
            toolchain["targetLibdir"],
        ])
        self.assertNotIn("C:/rust/sysroot-1.99.1/bin", record["prepend"])
        environment = workspace_full.apply_environment(
            record, {"PATH": "C:\\Windows\\System32;/c/tools"}
        )
        entries = environment["PATH"].split(";")
        self.assertEqual(entries[0], f"C:/ci-target/{WINDOWS}/ci")
        self.assertIn("C:\\Windows\\System32", entries)
        self.assertIn("C:/tools", entries)
        self.assertNotIn("/c/tools", entries)
        self.assertEqual(workspace_full.msys_to_native("/c/Users/x"), "C:/Users/x")
        self.assertEqual(workspace_full.msys_to_native("/cygdrive/d/x"), "d:/x")
        self.assertEqual(workspace_full.msys_to_native("C:\\x"), "C:\\x")

    def test_toolchain_consistency_and_negative_evidence(self):
        toolchain = test_toolchain(LINUX)
        inventory = ledger_inventory(LINUX)
        context = b"rustc 1.99.1 (58cf8f9c3 2026-01-01)\ncargo 1.99.1 (5f94df478 2026-08-27)\n"
        self.assertEqual(
            workspace_full.toolchain_problems(toolchain, inventory, LINUX, HEAD, context),
            [],
        )
        self.assertEqual(
            workspace_full.native_evidence_problems(inventory, []),
            [],
        )
        broken = dict(toolchain)
        broken["sysroot"] = "/rust/sysroot"
        problems = workspace_full.toolchain_problems(
            broken, inventory, LINUX, HEAD, context
        )
        self.assertTrue(any("sysroot does not contain" in problem for problem in problems))
        wrong_version = dict(toolchain)
        wrong_version["rustcVersion"] = "rustc 1.98.0 (aaaaaaaaa 2026-01-01)"
        problems = workspace_full.toolchain_problems(
            wrong_version, inventory, LINUX, HEAD, context
        )
        self.assertTrue(any("is not 1.99.1" in problem for problem in problems))
        wrong_cargo = dict(toolchain)
        wrong_cargo["cargoVersion"] = "cargo 1.98.0 (aaaaaaaaa 2026-01-01)"
        problems = workspace_full.toolchain_problems(
            wrong_cargo, inventory, LINUX, HEAD, context
        )
        self.assertTrue(any("cargo version differs" in problem for problem in problems))
        outside = dict(toolchain)
        outside["hostLibdir"] = "/other/lib"
        problems = workspace_full.toolchain_problems(
            outside, inventory, LINUX, HEAD, context
        )
        self.assertTrue(any("host libdir is not a strict descendant" in problem for problem in problems))
        equal = dict(toolchain)
        equal["hostLibdir"] = toolchain["sysroot"]
        problems = workspace_full.toolchain_problems(
            equal, inventory, LINUX, HEAD, context
        )
        self.assertTrue(any("not a strict descendant" in problem for problem in problems))
        traversal = dict(toolchain)
        traversal["hostLibdir"] = toolchain["sysroot"] + "/../outside"
        problems = workspace_full.toolchain_problems(
            traversal, inventory, LINUX, HEAD, context
        )
        self.assertTrue(any("not a strict descendant" in problem for problem in problems))
        relative = dict(toolchain)
        relative["hostLibdir"] = "lib/rustlib/lib"
        problems = workspace_full.toolchain_problems(
            relative, inventory, LINUX, HEAD, context
        )
        self.assertTrue(any("not a strict descendant" in problem for problem in problems))
        shim = dict(toolchain)
        shim["cargoPath"] = "/home/runner/.cargo/bin/cargo"
        problems = workspace_full.toolchain_problems(
            shim, inventory, LINUX, HEAD, context
        )
        self.assertTrue(any("cargo path is not a strict descendant" in problem for problem in problems))
        garbage = dict(toolchain)
        garbage["cargoVersion"] = "cargo garbage"
        problems = workspace_full.toolchain_problems(
            garbage, inventory, LINUX, HEAD, context
        )
        self.assertTrue(any("cargo version is malformed" in problem for problem in problems))
        garbage_context = b"rustc 1.99.1 (58cf8f9c3 2026-01-01)\ncargo garbage\n"
        problems = workspace_full.toolchain_problems(
            toolchain, inventory, LINUX, HEAD, garbage_context
        )
        self.assertTrue(any("build context cargo version is malformed" in problem for problem in problems))
        windows_toolchain = test_toolchain(WINDOWS)
        windows_toolchain["hostLibdir"] = windows_toolchain["hostLibdir"].replace(
            "C:/rust", "c:/RUST"
        )
        windows_toolchain["targetLibdir"] = windows_toolchain["targetLibdir"].replace(
            "C:/rust", "c:/RUST"
        )
        windows_toolchain["cargoPath"] = windows_toolchain["cargoPath"].replace(
            "C:/rust", "c:/RUST"
        )
        windows_toolchain["rustcPath"] = windows_toolchain["rustcPath"].replace(
            "C:/rust", "c:/RUST"
        )
        self.assertEqual(
            workspace_full.toolchain_problems(
                windows_toolchain,
                ledger_inventory(WINDOWS),
                WINDOWS,
                HEAD,
                b"rustc 1.99.1 (58cf8f9c3 2026-01-01)\ncargo 1.99.1 (5f94df478 2026-08-27)\n",
            ),
            [],
        )
        self.assertTrue(
            workspace_full.path_within(
                "c:/RUST/sysroot/lib", "C:/rust/sysroot", WINDOWS, strict=True
            )
        )
        self.assertFalse(
            workspace_full.path_within(
                "C:/rust/sysroot", "C:/rust/sysroot", WINDOWS, strict=True
            )
        )
        self.assertTrue(
            workspace_full.path_within(
                "\\\\SERVER\\Share\\rust\\lib",
                "\\\\server\\share\\rust",
                WINDOWS,
                strict=True,
            )
        )
        self.assertFalse(
            workspace_full.path_within(
                "/target/ci/../outside", "/target/ci", LINUX, strict=True
            )
        )
        self.assertFalse(
            workspace_full.path_within(
                "lib/rustlib/lib", "/rust/sysroot", LINUX, strict=True
            )
        )
        self.assertEqual(
            workspace_full.filter_native_dirs(
                ["native=/target/ci/../outside"],
                "/target/ci",
                LINUX,
            ),
            [],
        )
        self.assertFalse(
            workspace_full.path_within(
                " /x/sysroot/lib", "/x/sysroot", LINUX, strict=True
            )
        )
        self.assertFalse(
            workspace_full.path_within(
                "/x/sysroot/lib", "/x/sysroot ", LINUX, strict=True
            )
        )
        self.assertEqual(
            workspace_full.filter_native_dirs(
                ["native= /x/ci/lib"], "/x/ci", LINUX
            ),
            [],
        )
        self.assertFalse(
            workspace_full.path_within(
                "/x/sysroot/lib\x01", "/x/sysroot", LINUX, strict=True
            )
        )
        self.assertFalse(
            workspace_full.path_within(
                "/x/sysroot/lib\x85", "/x/sysroot", LINUX, strict=True
            )
        )
        self.assertTrue(
            workspace_full.path_within(
                r"\\?\C:\a\lib", r"C:\a", WINDOWS, strict=True
            )
        )
        self.assertTrue(
            workspace_full.path_within(
                r"\\?\UNC\server\share\lib",
                r"\\server\share",
                WINDOWS,
                strict=True,
            )
        )
        self.assertFalse(
            workspace_full.path_within(
                r"\\.\C:\a", r"C:\a", WINDOWS, strict=True
            )
        )
        self.assertFalse(
            workspace_full.path_within(
                r"\\?\GLOBALROOT\Device\x",
                r"\\?\GLOBALROOT",
                WINDOWS,
                strict=True,
            )
        )
        self.assertFalse(
            workspace_full.path_within(
                r"\\?\Volume{00000000-0000-0000-0000-000000000000}\x",
                r"C:\a",
                WINDOWS,
                strict=True,
            )
        )
        combined_inventory = ledger_inventory(LINUX)
        combined_list = ledger_tests_list(LINUX)
        combined_inventory["executables"][0]["compileKind"] = "host"
        combined_list["executables"][0]["compileKind"] = "host"
        problems = workspace_full.ledger_requirements(
            ledger_entries(), combined_inventory, combined_list, LINUX, HEAD,
            toolchain,
            {
                "packages": [
                    {"name": "solidcraft-engine", "version": "0.1.0",
                     "manifest_path": "/ws/crates/engine/Cargo.toml"},
                    {"name": "solidcraft-kernel", "version": "0.1.0",
                     "manifest_path": "/ws/crates/kernel/Cargo.toml"},
                ]
            },
        )["problems"]
        self.assertTrue(any("inventory compile kind" in problem for problem in problems))
        self.assertTrue(any("tests-list compile kind" in problem for problem in problems))
        bogus = json.loads(json.dumps(inventory))
        bogus["dynamicPaths"]["nativeDirsRaw"] = ["native=/outside"]
        problems = workspace_full.native_evidence_problems(bogus, [])
        self.assertTrue(any("differ from the build script evidence" in problem for problem in problems))

        data = ledger_tests_list(LINUX)
        data["executables"][0]["environment"]["set"]["CARGO_PKG_NAME"] = "wrong"
        problems = workspace_full.ledger_requirements(
            ledger_entries(), inventory, data, LINUX, HEAD, toolchain,
            {
                "packages": [
                    {"name": "solidcraft-engine", "version": "0.1.0",
                     "manifest_path": "/ws/crates/engine/Cargo.toml"},
                    {"name": "solidcraft-kernel", "version": "0.1.0",
                     "manifest_path": "/ws/crates/kernel/Cargo.toml"},
                ]
            },
        )["problems"]
        self.assertTrue(any("environment" in problem for problem in problems))

    def test_inventory_records_native_build_script_dirs_and_dynamic_paths(self):
        events = [
            {"reason": "build-script-executed", "linked_paths": ["native=/target/ci/build/out"],
             "out_dir": "/target/ci/build/some-out"},
            {"reason": "compiler-artifact", "package_id": "pkg",
             "target": {"name": "solidcraft-engine", "kind": ["lib"], "src_path": "/ws/crates/engine/src/lib.rs"},
             "profile": {"test": True}, "executable": "/target/ci/deps/solidcraft_engine-0123"},
        ]
        metadata = {
            "workspace_members": ["pkg"],
            "packages": [{"id": "pkg", "name": "solidcraft-engine",
                          "manifest_path": "/ws/crates/engine/Cargo.toml",
                          "targets": [{"name": "solidcraft-engine", "kind": ["lib"]}]}],
        }
        build = b"\n".join(json.dumps(event).encode() for event in events)
        inventory = workspace_full.inventory_payload(
            build, metadata, target_dir="/target", host=LINUX, profile="ci"
        )
        self.assertEqual(inventory["dynamicPaths"]["hostRootDir"], "/target/ci")
        self.assertEqual(inventory["dynamicPaths"]["targetRootDir"], f"/target/{LINUX}/ci")
        self.assertEqual(inventory["dynamicPaths"]["hostDepsDir"], "/target/ci/deps")
        self.assertEqual(inventory["dynamicPaths"]["targetDepsDir"], f"/target/{LINUX}/ci/deps")
        self.assertEqual(inventory["dynamicPaths"]["nativeDirsRaw"], ["native=/target/ci/build/out"])
        self.assertEqual(inventory["executables"][0]["compileKind"], "host")

    def test_records_carry_environment_and_evaluate_rejects_missing_or_bad_toolchain(self):
        entries = ledger_entries()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_ledger_target(root, LINUX, entries)
            listing = json.loads(
                (root / LINUX / "tests-list.json").read_text(encoding="utf-8")
            )
            self.assertEqual(
                set(listing["executables"][0]["environment"]["set"]),
                {"CARGO", "CARGO_MANIFEST_DIR", "CARGO_PKG_NAME", "CARGO_PKG_VERSION"},
            )
            slug = workspace_full.failure_slug(entries[0])
            record = json.loads(
                (root / LINUX / "failures" / f"{slug}.json").read_text(encoding="utf-8")
            )
            self.assertIn("environment", record)
            self.assertEqual(record["environment"]["libraryVariable"], "LD_LIBRARY_PATH")

            record["environment"]["prepend"].append("/wrong")
            (root / LINUX / "failures" / f"{slug}.json").write_text(
                json.dumps(record), encoding="utf-8"
            )
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("environment differs" in problem for problem in problems))

            write_ledger_target(root, LINUX, entries)
            (root / LINUX / "toolchain.json").unlink()
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("toolchain.json is missing" in problem for problem in problems))

            toolchain = test_toolchain(LINUX)
            toolchain["sysroot"] = "/rust/no-version"
            toolchain["hostLibdir"] = "/rust/no-version/lib"
            toolchain["targetLibdir"] = "/rust/no-version/lib"
            (root / LINUX / "toolchain.json").write_text(
                json.dumps(toolchain), encoding="utf-8"
            )
            _, problems = evaluate_ledger_target(root / LINUX, LINUX)
            self.assertTrue(any("sysroot does not contain" in problem for problem in problems))




    def test_native_evidence_cli_filters_build_script_events(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            build = root / "build.jsonl"
            build.write_text(
                "\n".join(
                    json.dumps(event)
                    for event in (
                        {"reason": "build-script-executed", "package_id": "p",
                         "linked_paths": ["native=/target/ci/build/out"],
                         "out_dir": "/runner-target/ci/build/out"},
                        {"reason": "compiler-artifact", "package_id": "p"},
                    )
                )
                + "\n",
                encoding="utf-8",
            )
            output = root / "native-evidence.json"
            self.assertEqual(
                workspace_full.record_native_evidence(
                    build_jsonl=build, output=output
                ),
                0,
            )
            events = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(len(events), 1)
            self.assertEqual(events[0]["linked_paths"], ["native=/target/ci/build/out"])

    def test_a_four_entry_ledger_passes(self):
        entries = ledger_entries()
        selected = [entries[0], entries[1], entries[2], entries[3]]
        raw = ledger_bytes(selected)
        u_log = make_u_log(
            LINUX,
            kernel_failed=LEDGER_KERNEL[:3],
            kernel_passed=("blend::corner_tests::unrelated_shape_holds", LEDGER_KERNEL[3]),
        )
        k_log = make_k_log(
            LINUX,
            selected,
            kernel_filtered=3,
            kernel_passed=("blend::corner_tests::unrelated_shape_holds", LEDGER_KERNEL[3]),
        )
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_ledger_target(
                root,
                LINUX,
                selected,
                u_log=u_log,
                k_log=k_log,
                ledger_sha=workspace_full.sha256_bytes(raw),
                failure_exits=(101,) * 4,
            )
            result, problems = evaluate_ledger_target(root / LINUX, LINUX, raw)
            self.assertEqual(problems, [])
            self.assertTrue(result["passed"])

    def test_a_single_package_ledger_passes(self):
        entries = ledger_entries()
        selected = [entries[1], entries[2]]
        raw = ledger_bytes(selected)
        u_log = make_u_log(
            LINUX,
            engine_failed=(),
            engine_passed=(LEDGER_ENGINE, "linear::tests::shape_holds"),
            kernel_failed=LEDGER_KERNEL[:2],
            kernel_passed=(
                "blend::corner_tests::unrelated_shape_holds",
                LEDGER_KERNEL[2],
                LEDGER_KERNEL[3],
            ),
        )
        k_log = make_k_log(
            LINUX,
            selected,
            engine_filtered=0,
            engine_passed=(LEDGER_ENGINE, "linear::tests::shape_holds"),
            kernel_filtered=2,
            kernel_passed=(
                "blend::corner_tests::unrelated_shape_holds",
                LEDGER_KERNEL[2],
                LEDGER_KERNEL[3],
            ),
        )
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_ledger_target(
                root,
                LINUX,
                selected,
                u_log=u_log,
                k_log=k_log,
                ledger_sha=workspace_full.sha256_bytes(raw),
                failure_exits=(101,) * 2,
            )
            result, problems = evaluate_ledger_target(root / LINUX, LINUX, raw)
            self.assertEqual(problems, [])
            self.assertTrue(result["passed"])


if __name__ == "__main__":
    unittest.main()
