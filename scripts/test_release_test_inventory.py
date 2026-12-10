"""Unit coverage for the Platform test-inventory boundary."""

from pathlib import Path
import tempfile
import unittest

import release_test_inventory as inventory


class ReleaseTestInventoryTests(unittest.TestCase):
    def setUp(self):
        self.control = "a" * 40
        self.target = "x86_64-unknown-linux-gnu"
        self.env = {
            "GITHUB_EVENT_NAME": "workflow_dispatch",
            "GITHUB_REPOSITORY_ID": "1472230006",
            "GITHUB_REF": "refs/heads/main",
            "GITHUB_REF_PROTECTED": "true",
            "GITHUB_WORKFLOW_REF": "intgral-ai/intcad-platform/.github/workflows/release-test-inventory.yml@refs/heads/main",
            "GITHUB_WORKFLOW_SHA": self.control,
            "GITHUB_SHA": self.control,
            "GITHUB_RUN_ID": "90123",
            "GITHUB_RUN_ATTEMPT": "1",
            "RUNNER_ENVIRONMENT": "github-hosted",
            "RUNNER_OS": "Linux",
            "RUNNER_ARCH": "X64",
            "INVENTORY_RUNNER_LABEL": "ubuntu-22.04",
            "ImageOS": "ubuntu22",
            "ImageVersion": "20261125.1.0",
        }
        self.rustc = (
            "rustc 1.99.1 (58cf8f9c3 2026-10-13)\n"
            "commit-hash: 58cf8f9c35b355199727627d07ae34a4e2846d67\n"
            f"host: {self.target}\nrelease: 1.99.1\n"
        )

    def test_scope_requires_first_attempt_of_the_protected_main_workflow(self):
        result = inventory.check_scope(self.env, self.control)
        self.assertEqual(result, {"controlSha": self.control, "runId": 90123, "runAttempt": 1})
        for key, value in (
            ("GITHUB_EVENT_NAME", "pull_request"),
            ("GITHUB_REPOSITORY_ID", "1"),
            ("GITHUB_REF", "refs/heads/unreviewed"),
            ("GITHUB_REF_PROTECTED", "false"),
            ("GITHUB_WORKFLOW_REF", "other"),
            ("GITHUB_WORKFLOW_SHA", "b" * 40),
            ("GITHUB_SHA", "b" * 40),
            ("GITHUB_RUN_ATTEMPT", "2"),
            ("GITHUB_RUN_ID", "not-a-run"),
        ):
            with self.subTest(key=key):
                with self.assertRaises(inventory.InventoryError):
                    inventory.check_scope(self.env | {key: value}, self.control)

    def test_source_exact_pin_is_required(self):
        pin = ("e8c576e144d40e69d2875eac7c4b4da5d28adede",
               "2efa85c766d2f8210b43e6c76f1912c423da881c",
               "194a99fa3929a15b8bad1bd14f38192df0d9954fdaeba5d174c720e88263e0e1")
        inventory.check_source(*pin, "")
        for i, value in enumerate(pin):
            with self.subTest(field=i):
                wrong = list(pin)
                wrong[i] = "0" * len(value)
                with self.assertRaises(inventory.InventoryError):
                    inventory.check_source(*wrong, "")
        with self.assertRaises(inventory.InventoryError):
            inventory.check_source(*pin, "?? unexpected")

    def test_runner_and_toolchain_must_be_native_and_exact(self):
        inventory.check_runtime(self.env, self.target, self.rustc, "cargo 1.99.1 (test)",
                                "rustdoc 1.99.1 (test)", "ubuntu", "22.04")
        for env, rustc, distro, version in (
            (self.env | {"RUNNER_ENVIRONMENT": "self-hosted"}, self.rustc, "ubuntu", "22.04"),
            (self.env | {"RUNNER_ARCH": "ARM64"}, self.rustc, "ubuntu", "22.04"),
            (self.env, self.rustc.replace(self.target, "aarch64-unknown-linux-gnu"), "ubuntu", "22.04"),
            (self.env, self.rustc.replace("release: 1.99.1", "release: 1.99.0"), "ubuntu", "22.04"),
            (self.env, self.rustc, "ubuntu", "24.04"),
        ):
            with self.subTest(env=env, rustc=rustc, version=version):
                with self.assertRaises(inventory.InventoryError):
                    inventory.check_runtime(env, self.target, rustc, "cargo 1.99.1 (test)",
                                            "rustdoc 1.99.1 (test)", distro, version)

    def test_windows_and_macos_are_not_aliases_for_linux(self):
        for os_, arch, target, label, image in (
            ("Windows", "X64", "x86_64-pc-windows-msvc", "windows-2025", "win25-vs2026"),
            ("macOS", "ARM64", "aarch64-apple-darwin", "macos-15", "macos15"),
        ):
            with self.subTest(target=target):
                env = self.env | {"RUNNER_OS": os_, "RUNNER_ARCH": arch,
                                  "INVENTORY_RUNNER_LABEL": label, "ImageOS": image}
                rustc = self.rustc.replace(self.target, target)
                inventory.check_runtime(env, target, rustc, "cargo 1.99.1 (test)",
                                        "rustdoc 1.99.1 (test)")
                with self.assertRaises(inventory.InventoryError):
                    inventory.check_runtime(env, target, self.rustc, "cargo 1.99.1 (test)",
                                            "rustdoc 1.99.1 (test)")

    def test_runner_label_and_image_identity_must_match(self):
        for changes in (
            {"INVENTORY_RUNNER_LABEL": "ubuntu-latest"},
            {"ImageOS": "ubuntu24"},
            {"ImageOS": ""},
            {"ImageVersion": ""},
        ):
            with self.subTest(changes=changes):
                with self.assertRaisesRegex(inventory.InventoryError, "runner (label|image)"):
                    inventory.check_runtime(self.env | changes, self.target, self.rustc,
                                            "cargo 1.99.1 (test)", "rustdoc 1.99.1 (test)",
                                            "ubuntu", "22.04")

    def test_only_one_online_fetch_and_all_four_list_only_commands(self):
        stages = inventory.stages(self.target)
        self.assertEqual(stages[0], ("fetch.log", ("cargo", "fetch", "--locked", "--target", self.target)))
        self.assertEqual(stages[1], ("metadata.json", (
            "cargo", "metadata", "--locked", "--offline", "--format-version", "1", "--filter-platform", self.target,
        )))
        commands = {name: cmd for name, cmd in stages[2:]}
        for prefix, selection in (("native", ("--lib", "--tests")), ("doc", ("--doc",))):
            base = ("cargo", "test", "--locked", "--offline", "--profile", "ci", "--workspace",
                    *selection, "--target", self.target, "--", "--list")
            self.assertEqual(commands.pop(prefix + "-all.log"), base)
            self.assertEqual(commands.pop(prefix + "-ignored.log"), (*base, "--ignored"))
        self.assertEqual(commands, {})

    def test_capture_stores_opaque_output_and_refuses_failed_commands(self):
        import sys
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "output.log"
            cmd = (sys.executable, "-c", "print('scope sample')")
            inventory.capture(cmd, Path(temp), {}, path, merge_stderr=True)
            self.assertEqual(path.read_text().strip(), "scope sample")
            failure = Path(temp) / "failure.log"
            cmd = (sys.executable, "-c", "print('retained diagnostic'); raise SystemExit(7)")
            with self.assertRaisesRegex(inventory.InventoryError, "failure.log.*7"):
                inventory.capture(cmd, Path(temp), {}, failure, merge_stderr=True)
            self.assertEqual(failure.read_text().strip(), "retained diagnostic")
