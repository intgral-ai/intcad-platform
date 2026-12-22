#!/usr/bin/env python3
"""Focused red/green tests for the Platform closure guard (local evidence tooling)."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CHECKER = ROOT / "scripts" / "check-platform-closure.py"
SDD = ROOT.parent.parent
FROZEN_METADATA = SDD / "2026-11-30-int-1501-d2-baseline" / "metadata.json"
FROZEN_ROOT = SDD / "2026-11-30-int-1501-d2-baseline" / "frozen-baseline"
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"


def cargo_metadata() -> dict:
    cargo = os.environ.get("CARGO", "cargo")
    out = subprocess.run(
        [cargo, "metadata", "--locked", "--format-version", "1"],
        cwd=ROOT,
        text=True,
        capture_output=True,
        check=True,
    )
    return json.loads(out.stdout)


def run_check(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run([sys.executable, str(CHECKER), *args], cwd=ROOT, text=True, capture_output=True)


class ClosureGuardTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.metadata = cargo_metadata()

    def test_candidate_locked_metadata_is_green(self) -> None:
        result = run_check()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_frozen_metadata_is_red(self) -> None:
        if not FROZEN_METADATA.is_file() or not FROZEN_ROOT.is_dir():
            self.skipTest("frozen baseline evidence is not present")
        result = run_check("--metadata", str(FROZEN_METADATA), "--root", str(FROZEN_ROOT))
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("solidcraft-dfm-rules", result.stderr)

    def test_indented_transitive_tree_is_red(self) -> None:
        with tempfile.NamedTemporaryFile("w", suffix=".txt", delete=False) as file:
            file.write("solidcraft-engine v0.1.3 (/candidate)\n    ├── solidcraft-dfm-rules v0.1.3 (/old)\n")
            tree = file.name
        try:
            result = run_check("--metadata", str(self.metadata_path()), "--root", str(ROOT), "--tree", tree)
        finally:
            Path(tree).unlink()
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("private package in Engine tree", result.stderr)

    def test_missing_package_id_is_red(self) -> None:
        meta = json.loads(json.dumps(self.metadata))
        meta["packages"][0].pop("id", None)
        result = run_check("--metadata", str(self.write_meta(meta)))
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("missing a non-null id", result.stderr)

    def test_null_workspace_member_is_red(self) -> None:
        meta = json.loads(json.dumps(self.metadata))
        meta["workspace_members"][0] = None
        result = run_check("--metadata", str(self.write_meta(meta)))
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("null or not an id", result.stderr)

    def test_unapproved_git_identity_is_red(self) -> None:
        meta = json.loads(json.dumps(self.metadata))
        for package in meta["packages"]:
            if package.get("name") == "solidcore":
                package["source"] = "git+https://evil.example/repo?rev=deadbeef#evil"
                break
        else:
            self.fail("solidcore package not found")
        result = run_check("--metadata", str(self.write_meta(meta)))
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("not a canonical local path", result.stderr)

    def test_unknown_solidcraft_package_is_red(self) -> None:
        meta = json.loads(json.dumps(self.metadata))
        meta["packages"].append(
            {
                "name": "solidcraft-evil",
                "version": "0.1.0",
                "id": "registry+https://github.com/rust-lang/crates.io-index#solidcraft-evil@0.1.0",
                "source": "registry+https://github.com/rust-lang/crates.io-index",
                "manifest_path": "/tmp/Cargo.toml",
            }
        )
        result = run_check("--metadata", str(self.write_meta(meta)))
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("unknown solidcraft, solidcore or craft packages", result.stderr)


    def test_any_git_package_is_red(self) -> None:
        meta = json.loads(json.dumps(self.metadata))
        source = "git+https://github.com/tangency-labs/solidcore?rev=f5e8e9a29e0c9b7cf6c4040a5bc8878382b3c62f"
        package = next(p for p in meta["packages"] if p["name"] == "serde")
        package["source"] = source + "#f5e8e9a29e0c9b7cf6c4040a5bc8878382b3c62f"
        result = run_check("--metadata", str(self.write_meta(meta)))
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("unapproved git identities", result.stderr)

    def test_vendored_kernel_package_as_workspace_member_is_red(self) -> None:
        meta = json.loads(json.dumps(self.metadata))
        package = next(p for p in meta["packages"] if p["name"] == "solidcore-record")
        meta["workspace_members"].append(package["id"])
        result = run_check("--metadata", str(self.write_meta(meta)))
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("vendored kernel packages are workspace members", result.stderr)

    def test_unknown_vendored_looking_package_is_red(self) -> None:
        meta = json.loads(json.dumps(self.metadata))
        package = next(p for p in meta["packages"] if p["name"] == "solidcore-record")
        package["name"] = "solidcore-evil"
        result = run_check("--metadata", str(self.write_meta(meta)))
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("solidcore-evil", result.stderr)

    def test_vendored_kernel_relabeled_registry_is_red(self) -> None:
        meta = json.loads(json.dumps(self.metadata))
        package = next(p for p in meta["packages"] if p["name"] == "solidcore")
        package["source"] = "registry+https://github.com/rust-lang/crates.io-index"
        result = run_check("--metadata", str(self.write_meta(meta)))
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("registry", result.stderr.lower())

    def test_workspace_member_relabeled_registry_is_red(self) -> None:
        meta = json.loads(json.dumps(self.metadata))
        package = next(p for p in meta["packages"] if p["name"] == "solidcraft-derive")
        package["source"] = "registry+https://github.com/rust-lang/crates.io-index"
        result = run_check("--metadata", str(self.write_meta(meta)))
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("registry", result.stderr.lower())

    def test_vendored_solidcore_rewritten_as_registry_is_red(self) -> None:
        meta = json.loads(json.dumps(self.metadata))
        package = next(p for p in meta["packages"] if p["name"] == "solidcore")
        new_id = f"{REGISTRY}#solidcore@{package['version']}"
        result = run_check("--metadata", str(self.substitute_identity(meta, "solidcore", REGISTRY, new_id)))
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("solidcore", result.stderr)

    def test_vendored_solidcore_record_rewritten_as_registry_is_red(self) -> None:
        meta = json.loads(json.dumps(self.metadata))
        package = next(p for p in meta["packages"] if p["name"] == "solidcore-record")
        new_id = f"{REGISTRY}#solidcore-record@{package['version']}"
        result = run_check("--metadata", str(self.substitute_identity(meta, "solidcore-record", REGISTRY, new_id)))
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("solidcore-record", result.stderr)

    def test_local_workspace_engine_rewritten_as_registry_is_red(self) -> None:
        meta = json.loads(json.dumps(self.metadata))
        package = next(p for p in meta["packages"] if p["name"] == "solidcraft-engine")
        new_id = f"{REGISTRY}#solidcraft-engine@{package['version']}"
        result = run_check("--metadata", str(self.substitute_identity(meta, "solidcraft-engine", REGISTRY, new_id)))
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("solidcraft-engine", result.stderr)

    def test_all_node_deps_removed_is_red(self) -> None:
        meta = json.loads(json.dumps(self.metadata))
        for node in meta["resolve"]["nodes"]:
            node.pop("deps", None)
        result = run_check("--metadata", str(self.write_meta(meta)))
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("deps", result.stderr.lower())

    def test_unknown_id_in_node_dependencies_is_red(self) -> None:
        meta = json.loads(json.dumps(self.metadata))
        meta["resolve"]["nodes"][0].setdefault("dependencies", []).append("registry+https://example.invalid/index#unknown@1.0.0")
        result = run_check("--metadata", str(self.write_meta(meta)))
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("dependencies", result.stderr.lower())

    def test_real_graph_shape_and_edge_agreement(self) -> None:
        import collections

        counts = collections.Counter(
            "local" if p.get("source") is None else ("git" if p["source"].startswith("git+") else "registry")
            for p in self.metadata["packages"]
        )
        self.assertEqual((len(self.metadata["packages"]), counts["registry"], counts["git"], counts["local"]), (665, 589, 0, 76))
        self.assertEqual(len(self.metadata["resolve"]["nodes"]), 665)
        for node in self.metadata["resolve"]["nodes"]:
            self.assertEqual(set(node["dependencies"]), {dep["pkg"] for dep in node["deps"]}, node["id"])

    def test_malformed_and_unreadable_metadata_are_red(self) -> None:
        with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False) as file:
            file.write('{"packages": [')
            malformed = file.name
        try:
            result = run_check("--metadata", malformed)
        finally:
            Path(malformed).unlink()
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("malformed metadata", result.stderr)
        result = run_check("--metadata", "/no/such/metadata.json")
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("unreadable metadata", result.stderr)

    def metadata_path(self) -> Path:
        # Keep a temp file alive for the duration of one test via a directory we clean lazily.
        path = Path(tempfile.mkdtemp(prefix="closure-guard-")) / "metadata.json"
        path.write_text(json.dumps(self.metadata))
        self.addCleanup(lambda: __import__("shutil").rmtree(path.parent, ignore_errors=True))
        return path

    def write_meta(self, meta: dict) -> Path:
        path = self.metadata_path()
        path.write_text(json.dumps(meta))
        return path

    def substitute_identity(self, meta: dict, name: str, source: str, new_id: str) -> Path:
        """Coherently relabel one package and every workspace/graph reference to it."""
        package = next(p for p in meta["packages"] if p["name"] == name)
        old_id = package["id"]
        package["source"] = source
        package["id"] = new_id
        for key in ("workspace_members", "workspace_default_members"):
            if key in meta:
                meta[key] = [new_id if member == old_id else member for member in meta[key]]
        for node in meta["resolve"]["nodes"]:
            if node["id"] == old_id:
                node["id"] = new_id
            for dep in node.get("deps", []):
                if dep.get("pkg") == old_id:
                    dep["pkg"] = new_id
            if old_id in node.get("dependencies", []):
                node["dependencies"] = [new_id if dep_id == old_id else dep_id for dep_id in node["dependencies"]]
        if meta["resolve"].get("root") == old_id:
            meta["resolve"]["root"] = new_id
        for owner in meta["packages"]:
            for dep in owner.get("dependencies", []):
                if dep.get("name") == name:
                    dep["source"] = source
        return self.write_meta(meta)


if __name__ == "__main__":
    unittest.main(verbosity=2)
