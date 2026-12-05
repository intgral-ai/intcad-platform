import tempfile
from pathlib import Path
import unittest

import cache_prewarm as prewarm


class InventoryTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.key = "abc" + "1" * 61
        self.file = self.root / "a/b" / self.key
        self.file.parent.mkdir(parents=True)
        self.file.write_bytes(b"abc")

    def test_digest_and_original_suffix(self):
        self.assertEqual(prewarm.inventory(self.root), {
            "suffix": f"a/b/c/{self.key}",
            "bytes": 3,
            "sha256": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        })

    def test_symlinks_are_rejected(self):
        (self.root / "extra").symlink_to(self.file)
        with self.assertRaises(ValueError):
            prewarm.inventory(self.root)

    def test_multiple_objects_are_rejected(self):
        (self.file.parent / "extra").write_bytes(b"extra")
        with self.assertRaises(ValueError):
            prewarm.inventory(self.root)

    def test_empty_or_missing_objects_are_rejected(self):
        self.file.write_bytes(b"")
        with self.assertRaises(ValueError):
            prewarm.inventory(self.root)
        self.file.unlink()
        with self.assertRaises(ValueError):
            prewarm.inventory(self.root)

    def test_malformed_key_or_path_is_rejected(self):
        self.file.rename(self.file.with_name("f" * 64))
        with self.assertRaises(ValueError):
            prewarm.inventory(self.root)

    def test_oversize_entry_is_rejected(self):
        with self.file.open("wb") as stream:
            stream.truncate(8 * 1024 * 1024 + 1)
        with self.assertRaises(ValueError):
            prewarm.inventory(self.root)


class ContextTests(unittest.TestCase):
    def setUp(self):
        rev = "bf8988db47105666e33d29a5fad32d4d95d857db"
        git = f"git+https://github.com/intgral-ai/intcad-platform?rev={rev}"
        self.package = {"id": git + "#solidcraft-geom@0.1.3", "name": "solidcraft-geom",
                        "source": git + "#" + rev, "version": "0.1.3",
                        "manifest_path": "/cargo/git/checkouts/platform/bf8988d/crates/geom/Cargo.toml"}
        self.artifact = {"package_id": self.package["id"], "fresh": False,
                         "reason": "compiler-artifact", "target": {"name": "solidcraft_geom", "kind": ["lib"]},
                         "profile": {"opt_level": "3"}, "features": []}
        self.cwd = str(Path(self.package["manifest_path"]).parent)
        self.request = {"cwd": self.cwd, "argv": [
            "/tools/bin/rustc", "--crate-name", "solidcraft_geom", self.cwd + "/src/lib.rs",
            "--target", "x86_64-unknown-linux-gnu", "--crate-type", "lib", "-C", "opt-level=3"],
            "cargo_net_offline": "true", "primary_package": False}

    def context(self):
        return prewarm.compile_context({"packages": [self.package]}, [self.artifact], self.request)

    def test_context_binds_git_id_and_invocation_without_raw_arguments(self):
        result = self.context()
        self.assertEqual(result["package_id"], self.package["id"])
        self.assertEqual(result["features"], [])
        self.assertRegex(result["invocation_sha256"], r"^[0-9a-f]{64}$")
        self.assertNotIn("argv", result)

    def test_wrong_source_or_invocation_is_rejected(self):
        self.request["primary_package"] = True
        with self.assertRaises(ValueError):
            self.context()
        self.request["primary_package"] = False
        self.package["source"] = "registry+https://github.com/rust-lang/crates.io-index"
        with self.assertRaises(ValueError):
            self.context()
