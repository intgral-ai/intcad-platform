"""Exercise inventory building, log parsing, reconciliation and binding."""

import json
from pathlib import Path
import tempfile
import unittest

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
    return f"/runner-target/{target}/ci/deps/solidcraft_engine-0123456789abcdef"


def small_path(target):
    return f"/runner-target/{target}/ci/deps/atomic_commands-fedcba9876543210"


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


if __name__ == "__main__":
    unittest.main()
