import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import cache_publish_driver as driver
from test_cache_publish import DIGEST, K, OBJ, REV, SUFFIX, WORKFLOW, Reader, Writer


class DriverTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.shared = {}
        self.events = []
        self.receipt = {"schema": 1, "repository_id": 1472230006, "run_id": 41, "attempt": 1,
                        "workflow_sha": WORKFLOW, "platform_revision": REV,
                        "rust": "1.99.1", "sccache": "0.18.0", "lock_sha256": "2" * 64,
                        "compile": {"package_id": f"git+https://github.com/intgral-ai/intcad-platform?rev={REV}#solidcraft-geom@0.1.3",
                                    "features": [], "profile": "release", "target": "x86_64-unknown-linux-gnu",
                                    "invocation_sha256": "3" * 64},
                        "objects": [{"suffix": SUFFIX, "sha256": DIGEST, "bytes": len(OBJ)}]}

    def build(self, work):
        self.events.append("build")
        cache = work / "cache"
        file = cache / "a/b" / K
        file.parent.mkdir(parents=True)
        file.write_bytes(OBJ)
        (work / "prewarm.json").write_text(json.dumps(self.receipt))

    def sessions(self, prefix, key):
        self.events.append("sessions")
        self.assertEqual(self.events, ["build", "sessions"])
        self.assertTrue(prefix.startswith("shared/d2/sccache/int1501/"))
        self.assertEqual(key, prefix + SUFFIX)
        self.writer = Writer(self.shared)
        return self.writer, Reader(self.shared)

    def test_build_then_scope_sessions_and_publish_original_bytes(self):
        result = driver.run_publish(self.root, WORKFLOW, 41, self.build, self.sessions)
        put, = self.writer.calls
        self.assertEqual(hashlib.sha256(put["Body"]).hexdigest(), DIGEST)
        self.assertEqual(result["object"], self.receipt["objects"][0])

    def test_build_only_returns_admitted_raw_bytes_without_provider(self):
        result = driver.build_candidate(self.root, WORKFLOW, 41, self.build)
        self.assertEqual(result.object, self.receipt["objects"][0])
        self.assertEqual(result.data, OBJ)
        self.assertEqual(json.loads(result.receipt), self.receipt)
        self.assertEqual(self.events, ["build"])

    def test_damaged_or_linked_build_output_never_requests_sessions(self):
        for linked in (False, True):
            self.events = []

            def build_bad(work):
                self.build(work)
                file = work / "cache/a/b" / K
                file.unlink()
                if linked:
                    target = work / "outside"
                    target.write_bytes(OBJ)
                    file.symlink_to(target)
                else:
                    file.write_bytes(b"!" * len(OBJ))

            with self.subTest(linked=linked), tempfile.TemporaryDirectory() as directory:
                with self.assertRaises(ValueError):
                    driver.run_publish(Path(directory), WORKFLOW, 41, build_bad, self.sessions)
            self.assertEqual(self.events, ["build"])

    def test_failed_offline_build_never_requests_sessions(self):
        def failed(_work):
            raise RuntimeError("isolated build failed")

        with self.assertRaises(RuntimeError):
            driver.run_publish(self.root, WORKFLOW, 41, failed, self.sessions)
        self.assertEqual(self.events, [])

    def test_preexisting_same_run_outputs_rejected_before_build(self):
        self.build(self.root)
        self.events.clear()
        with self.assertRaisesRegex(ValueError, "fresh"):
            driver.run_publish(self.root, WORKFLOW, 41, lambda _: None, self.sessions)
        self.assertEqual(self.events, [])

    def test_extra_cache_entry_never_requests_sessions(self):
        def build_extra(work):
            self.build(work)
            (work / "cache" / "unexpected").touch()

        with self.assertRaisesRegex(ValueError, "single"):
            driver.run_publish(self.root, WORKFLOW, 41, build_extra, self.sessions)
        self.assertEqual(self.events, ["build"])

    def test_unsafe_output_tree_never_requests_sessions(self):
        for mode in ("directory-link", "receipt-link", "oversized", "fifo"):
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as directory:
                self.events = []

                def build_bad(work):
                    import os

                    self.build(work)
                    file = work / "cache/a/b" / K
                    if mode == "directory-link":
                        original = work / "cache"
                        original.rename(work / "other")
                        original.symlink_to(work / "other")
                    elif mode == "receipt-link":
                        original = work / "prewarm.json"
                        original.rename(work / "other")
                        original.symlink_to(work / "other")
                    elif mode == "fifo":
                        file.unlink()
                        os.mkfifo(file)
                    else:
                        with file.open("wb") as stream:
                            stream.truncate(8 * 1024 * 1024 + 1)

                with self.assertRaises(ValueError):
                    driver.run_publish(Path(directory), WORKFLOW, 41, build_bad, self.sessions)
                self.assertEqual(self.events, ["build"])

    def test_sandbox_mounts_only_dedicated_inputs_and_outputs(self):
        command = driver.isolated_command(self.root)
        for flag in ("--unshare-all", "--die-with-parent", "--new-session", "--clearenv"):
            self.assertIn(flag, command)
        self.assertNotIn("--share-net", command)
        self.assertNotIn("--ro-bind-try", command)
        self.assertNotIn("--bind-try", command)
        self.assertNotIn(str(self.root), command)
        for mount in (("fixture", "/src/desktop"), ("cargo", "/cargo"),
                      ("target", "/target"), ("cache", "/cache"), ("output", "/out")):
            source, dest = mount
            self.assertIn(("--bind" if source in {"cache", "target", "output"} else "--ro-bind",
                           str(self.root / source), dest), list(zip(command, command[1:], command[2:])))
        for host_path in ("/", "/home", "/run", "/tmp", "/var", "/etc"):
            self.assertNotIn(host_path, command[:-1] if host_path == "/" else
                             [src for flag, src in zip(command, command[1:]) if flag in {"--bind", "--ro-bind"}])
        self.assertIn(("--setenv", "CARGO_NET_OFFLINE", "true"), list(zip(command, command[1:], command[2:])))
        self.assertIn(("--setenv", "SCCACHE_SERVER_UDS", "/tmp/sccache.sock"),
                      list(zip(command, command[1:], command[2:])))

    def test_failed_namespace_has_no_unsandboxed_fallback_or_receipt(self):
        import subprocess

        with patch.object(subprocess, "run", side_effect=subprocess.CalledProcessError(1, "bwrap")) as run:
            with self.assertRaises(subprocess.CalledProcessError):
                driver.run_isolated_build(self.root, WORKFLOW, 41)
        self.assertEqual(run.call_count, 1)
        self.assertEqual(run.call_args.args[0][0], "bwrap")
        self.assertFalse((self.root / "prewarm.json").exists())
