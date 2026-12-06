"""Exercise qualification collection and the exact-three admission boundary."""

from contextlib import redirect_stderr, redirect_stdout
from copy import deepcopy
from hashlib import sha256
from io import StringIO
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from eligibility_bounded_io import OutputLimitError
import release_eligibility as eligibility


class EligibilityTests(unittest.TestCase):
    def setUp(self):
        self.context = {"controlSha": "a" * 40, "runId": 3301, "runAttempt": 1}
        self.policy = "b" * 64
        self.lanes = {target: {
            **self.context, "target": target, "policySha256": self.policy, "conclusion": "success",
            "jobId": i, "artifactId": i + 10, "artifactSha256": "sha256:" + "c" * 64,
            "recordSha256": "d" * 64,
        } for i, target in enumerate(eligibility.TARGETS, 1)}

    def test_only_exact_three_successful_same_attempt_lanes_emit_eligibility(self):
        record = eligibility.aggregate(self.context, self.policy, list(self.lanes.values()))
        self.assertEqual(record["kind"], "platform-release-eligibility")
        self.assertEqual(record["runAttempt"], 1)
        self.assertEqual(set(record["lanes"]), set(self.lanes))
        for bad in (
            list(self.lanes.values())[:-1],
            [*self.lanes.values(), next(iter(self.lanes.values()))],
        ):
            with self.assertRaises(eligibility.EligibilityError):
                eligibility.aggregate(self.context, self.policy, bad)

    def test_failed_mixed_or_duplicate_lane_receipts_are_rejected(self):
        for change in (
            {"runAttempt": 2}, {"runId": 3300}, {"controlSha": "e" * 40},
            {"conclusion": "failure"}, {"policySha256": "e" * 64},
            {"jobId": 2}, {"artifactId": 12}, {"artifactSha256": "c" * 64},
        ):
            lanes = deepcopy(list(self.lanes.values()))
            lanes[0].update(change)
            with self.subTest(change=change), self.assertRaises(eligibility.EligibilityError):
                eligibility.aggregate(self.context, self.policy, lanes)

    def test_commands_fetch_once_then_list_execute_and_select_exact_supplements(self):
        target = "x86_64-unknown-linux-gnu"
        commands = eligibility.commands(target)
        self.assertEqual(commands["fetch.log"], ("cargo", "fetch", "--locked", "--target", target))
        self.assertEqual(list(commands)[2:9], [
            "compile-native.log", "native-all.log", "native-ignored.log", "native-results.log",
            "doc-all.log", "doc-ignored.log", "doc-results.log",
        ])
        self.assertTrue(all("--offline" in cmd for file, cmd in commands.items() if file != "fetch.log"))
        self.assertIn("--verbose", commands["compile-native.log"])
        self.assertIn("--no-run", commands["compile-native.log"])
        for kind in ("native", "doc"):
            self.assertIn("--list", commands[f"{kind}-all.log"])
            self.assertNotIn("--list", commands[f"{kind}-results.log"])
            self.assertIn("--no-fail-fast", commands[f"{kind}-results.log"])
        self.assertEqual(commands["supplement-boolean.log"][-3:],
                         ("crossing_cylinders_union_moved_far", "--ignored", "--exact"))
        self.assertEqual(commands["supplement-bounds.log"][-3:],
                         ("measure_surface_tests::a_cylinders_bounding_box_is_its_exact_one", "--ignored", "--exact"))

    def test_doc_first_build_and_executions_emit_artifact_events(self):
        commands = eligibility.commands("x86_64-unknown-linux-gnu")
        for stage in ("doc-all.log", "doc-ignored.log", "doc-results.log"):
            with self.subTest(stage=stage):
                self.assertIn("--verbose", commands[stage])
                self.assertIn("--message-format=json-render-diagnostics", commands[stage])
        for stage in ("native-all.log", "native-ignored.log", "native-results.log",
                      "supplement-boolean.log", "supplement-bounds.log"):
            with self.subTest(stage=stage):
                self.assertIn("--message-format=json-render-diagnostics", commands[stage])
                self.assertNotIn("--verbose", commands[stage])

    def test_collector_uses_explicit_toolchain_programs_and_records_runner_roots(self):
        self.collect_fixture()

    def test_collector_rejects_extra_file_before_publishing(self):
        def inject(output, root):
            output.mkdir(exist_ok=True)
            (output / "unexpected.log").write_bytes(b"not evidence")

        self.collect_fixture(inject)

    def test_collector_rejects_symlink_before_publishing(self):
        def inject(output, root):
            output.mkdir(exist_ok=True)
            outside = root / "outside.log"
            outside.write_bytes(b"not evidence")
            member = output / "supplement-bounds.log"
            member.unlink(missing_ok=True)
            try:
                member.symlink_to(outside)
            except (NotImplementedError, OSError) as exc:
                self.skipTest(f"symlink unavailable: {exc}")

        self.collect_fixture(inject)

    def test_cli_reports_failed_command_without_private_output(self):
        for failure, reason in (
            (23, "command-exit"),
            (OutputLimitError("private output limit detail"), "output-limit"),
            (PermissionError("private path and process detail"), None),
        ):
            with self.subTest(reason=reason):
                self.collect_fixture(command_failure=(failure, reason))

    def collect_fixture(self, inject=None, *, command_failure=None):
        target = "x86_64-unknown-linux-gnu"
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            controller, runner_temp = root / "checkout", root / "temp"
            source, output = controller / "platform-source", runner_temp / "platform-regression"
            source.mkdir(parents=True)
            runner_temp.mkdir()
            tools = root / ".rustup" / "toolchains" / f"1.99.1-{target}" / "bin"
            rustc, rustdoc = str(tools / "rustc"), str(tools / "rustdoc")
            env = {
                "GITHUB_WORKSPACE": str(controller), "RUNNER_TEMP": str(runner_temp),
                "RUSTUP_TOOLCHAIN": "1.99.1", "RUNNER_ENVIRONMENT": "github-hosted",
                "RUNNER_OS": "Linux", "RUNNER_ARCH": "X64", "INVENTORY_RUNNER_LABEL": "ubuntu-22.04",
                "ImageOS": "ubuntu22", "ImageVersion": "2026.1",
            }
            responses = {
                ("git", "rev-parse", "HEAD"): "a" * 40,
                ("rustup", "which", "--toolchain", "1.99.1", "rustc"): rustc,
                ("rustup", "which", "--toolchain", "1.99.1", "rustdoc"): rustdoc,
                ("cargo", "--version"): "cargo 1.99.1",
            }
            for program, name in ((rustc, "rustc"), (rustdoc, "rustdoc")):
                responses[program, "-vV"] = (
                    f"{name} 1.99.1\nhost: {target}\nrelease: 1.99.1\n"
                    "commit-hash: 58cf8f9c35b355199727627d07ae34a4e2846d67"
                )

            listing_gates = []

            def verify_listing_gate(policy, target, listings, **kwargs):
                listing_gates.append(set(listings))

            stages = {argv: name for name, argv in eligibility.commands(target).items()}
            stdout_log, stderr_log = StringIO(), StringIO()
            progress_at_failure = []

            def capture_fixture(command, *, stdout, stderr, limit, cwd, env):
                name = stages[command]
                child = env
                self.assertFalse(output.exists())
                self.assertEqual((cwd, child.get("RUSTC"), child.get("RUSTDOC")), (source, rustc, rustdoc))
                self.assertEqual(child["CARGO_TARGET_DIR"], str(output.with_name("platform-regression-target")))
                if name == "metadata.json" and command_failure:
                    progress_at_failure.extend((stdout_log.getvalue().splitlines(), flushed.call_count))
                    stdout.write(b"private command stdout")
                    stderr.write(b"private command stderr")
                    failure, _ = command_failure
                    if isinstance(failure, Exception):
                        raise failure
                    return failure
                if name == "native-results.log":
                    self.assertEqual(listing_gates, [{"native-all", "native-ignored"}])
                if name == "doc-results.log":
                    self.assertEqual(listing_gates[-1], {"native-all", "native-ignored", "doc-all", "doc-ignored"})
                if name.endswith(("-all.log", "-ignored.log")):
                    stdout.write(b"Doc-tests suite\n0 tests, 0 benchmarks\n")
                else:
                    stdout.write(b"fixture")
                if name == "metadata.json":
                    stderr.write(b"metadata diagnostics")
                return 0

            def reconcile_fixture(*_, **__):
                if inject:
                    inject(output, root)
                return {}

            def invoke_cli():
                argv = ["release_eligibility.py", "--source", str(source), "--output", str(output), "--target", target]
                with patch("sys.argv", argv), patch.object(eligibility.os, "environ", env):
                    eligibility.main()

            def progress_lines(*stages):
                return [f"Platform native qualification started: stage={stage}" for stage in stages]

            with (
                patch.object(eligibility, "__file__", str(controller / "scripts/release_eligibility.py")),
                patch.object(eligibility, "query", side_effect=lambda cwd, *args: responses[args]) as query,
                patch.object(eligibility, "check_controller", return_value=self.context),
                patch.object(eligibility, "read_policy", return_value=({"source": {}}, self.policy)),
                patch.object(eligibility, "source_facts", return_value=(eligibility.SOURCE, eligibility.TREE,
                                                                        eligibility.LOCK, "")),
                patch.object(eligibility.platform, "system", return_value="Linux"),
                patch.object(eligibility.platform, "freedesktop_os_release",
                             return_value={"ID": "ubuntu", "VERSION_ID": "22.04"}),
                patch.object(eligibility, "run_bounded", side_effect=capture_fixture),
                patch.object(eligibility, "verify_inventory", side_effect=verify_listing_gate),
                patch.object(eligibility, "reconcile", side_effect=reconcile_fixture),
                redirect_stdout(stdout_log),
                redirect_stderr(stderr_log),
                patch.object(stdout_log, "flush", wraps=stdout_log.flush) as flushed,
            ):
                with self.assertRaisesRegex(eligibility.EligibilityError, "unexpected compiler"):
                    eligibility.collect(source, output, target, env | {"RUSTDOC": "/alternate/rustdoc"})
                self.assertFalse(any(call.args[1] == "rustup" for call in query.call_args_list))
                with self.assertRaisesRegex(eligibility.EligibilityError, "fixed native runner roots"):
                    eligibility.collect(source, output, target, env | {"RUNNER_TEMP": "relative"})
                self.assertFalse(output.exists())
                if command_failure:
                    with self.assertRaises(SystemExit) as exit_info:
                        invoke_cli()
                    self.assertEqual(exit_info.exception.code, 1)
                    expected_progress = progress_lines(
                        "input-preflight", "controller-preflight", "source-preflight", "tool-preflight",
                        "command:fetch.log", "command:metadata.json",
                    )
                    self.assertEqual(progress_at_failure, [expected_progress, len(expected_progress)])
                    self.assertEqual(stdout_log.getvalue().splitlines(), expected_progress)
                    reason = command_failure[1]
                    suffix = f" reason={reason}" if reason else ""
                    self.assertEqual(stderr_log.getvalue(), (
                        "::error::Platform native qualification failed; no diagnostic artifact was published."
                        f" stage=command:metadata.json{suffix}\n"
                    ))
                    self.assertFalse(output.exists())
                    return
                if inject:
                    with self.assertRaises((eligibility.EligibilityError, FileExistsError)):
                        eligibility.collect(source, output, target, env)
                    self.assertFalse((output / "lane.json").exists())
                    self.assertEqual(stdout_log.getvalue(), "")
                    return
                invoke_cli()
            *progress, proof = stdout_log.getvalue().splitlines()
            self.assertEqual(progress, progress_lines(
                "input-preflight", "controller-preflight", "source-preflight", "tool-preflight",
                "command:fetch.log", "command:metadata.json", "command:compile-native.log",
                "command:native-all.log", "command:native-ignored.log", "native-inventory",
                "command:native-results.log", "command:doc-all.log", "command:doc-ignored.log",
                "full-inventory", "command:doc-results.log", "command:compile-supplement-boolean.log",
                "command:supplement-boolean.log", "command:compile-supplement-bounds.log",
                "command:supplement-bounds.log", "post-source", "reconcile", "budget", "publish",
            ))
            self.assertEqual(stderr_log.getvalue(), "")
            lane = json.loads((output / "lane.json").read_bytes())
            self.assertEqual(set(p.name for p in output.iterdir()), {
                "fetch.log", "metadata.json", "metadata.stderr.log", "compile-native.log",
                "native-all.log", "native-ignored.log", "native-results.log",
                "doc-all.log", "doc-ignored.log", "doc-results.log", "compile-supplement-boolean.log",
                "supplement-boolean.log", "compile-supplement-bounds.log", "supplement-bounds.log", "lane.json",
            })
            self.assertEqual((output / "metadata.stderr.log").read_bytes(), b"metadata diagnostics")
            self.assertEqual(lane["files"], {
                path.name: sha256(path.read_bytes()).hexdigest()
                for path in output.iterdir() if path.name != "lane.json"
            })
            self.assertEqual(lane["paths"]["source"], str(source))
            self.assertEqual(lane["paths"]["rustdoc"], rustdoc)
            self.assertIn(json.dumps(lane["paths"], sort_keys=True, separators=(",", ":")), proof)
