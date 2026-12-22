#!/usr/bin/env python3
"""Structured Platform closure contract.

Reads `cargo metadata --locked` as JSON (never grep over raw output), then verifies:

- no forbidden private/product package is in the resolved graph;
- every package has an id, every workspace member is a real non-null id, and the resolved graph
  covers every package and only references known ids;
- every path/workspace package has an absolute, real manifest path inside this candidate root,
  its path id names that exact directory, and its name is in the approved workspace set;
- the vendored kernel's packages are local paths under solidcore/crates and are not members;
- no git package is in the graph;
- the Engine's flattened `cargo tree --locked -e normal,build,dev,features` has no private
  package, including indented transitive entries.

Exit 0 only when all checks pass. Exit 2 for malformed, unreadable, missing-id/null-member or
otherwise structurally invalid metadata; exit 1 for a closure violation.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# Private or product packages, and upstream's UI toolkit crates and apps: none may be in the graph.
FORBIDDEN = {
    "solidcraft-dfm-rules",
    "solidcraft-agent-task",
    "solidcraft-agent-task-engine",
    "solidcraft-account-native",
    "solidcraft-mcp",
    "solidcraft-mcp-server",
    "solidcraft-3dx-client",
    "solidcraft-gpu",
    "solidcraft-space-mouse",
    "solidcraft-suspend-clock",
    "solidcraft-ui-egui",
    "solidcraft-ui-kit",
    "solidcraft-ui-intent",
    "solidcraft-ui-registry",
    "solidcraft-ui-text-macros",
    "solidcraft-look",
    "solidcraft-theme",
    "solidcraft-control-egui",
    "solidcraft-viewport-egui",
    "solidcraft-viewport-gpu",
    "solidcraft-window-gpu",
    "solidcraft-design-preview",
    "solidcraft-exchange",
    "solidcraft-display-units",
    "solidcraft",
    "solidcraft-cli",
    "solidcraft-web",
}
# The workspace members: the engine-side crates imported from upstream (scripts/import_upstream.py).
APPROVED_WORKSPACE = {
    "craft-plugin",
    "craft-plugin-wasm",
    "craft-script",
    "solidcraft-bookmarks",
    "solidcraft-cadmpeg",
    "solidcraft-color",
    "solidcraft-control",
    "solidcraft-derive",
    "solidcraft-doc",
    "solidcraft-dynamics",
    "solidcraft-engine",
    "solidcraft-engine-app",
    "solidcraft-engine-cam",
    "solidcraft-feature-cam",
    "solidcraft-feature-cell-grid",
    "solidcraft-feature-contact",
    "solidcraft-feature-drawing",
    "solidcraft-feature-fabrication",
    "solidcraft-feature-forms",
    "solidcraft-feature-frames",
    "solidcraft-feature-holes",
    "solidcraft-feature-mesh-fit",
    "solidcraft-feature-plastic",
    "solidcraft-feature-route",
    "solidcraft-feature-shaft-spline",
    "solidcraft-feature-sheet-metal",
    "solidcraft-feature-weld",
    "solidcraft-format",
    "solidcraft-geom",
    "solidcraft-icon-svg",
    "solidcraft-image-orientation",
    "solidcraft-io",
    "solidcraft-kernel",
    "solidcraft-kernel-api",
    "solidcraft-kernel-probe",
    "solidcraft-kernel-services",
    "solidcraft-kernel-solidcore",
    "solidcraft-math",
    "solidcraft-panel-layout",
    "solidcraft-profile",
    "solidcraft-render",
    "solidcraft-sketch",
    "solidcraft-smlib",
    "solidcraft-testkit",
    "solidcraft-ui-text",
    "solidcraft-viewport",
    "solidcraft-views",
    "solidcraft-weld-curved",
}
# The vendored kernel: path packages under solidcore/crates that are not workspace members.
APPROVED_VENDORED = {
    "cad-geom",
    "cad-mesh",
    "cad-refusals",
    "cad-values",
    "solidcore",
    "solidcore-blend",
    "solidcore-cadir",
    "solidcore-convert",
    "solidcore-deform",
    "solidcore-develop",
    "solidcore-faceted",
    "solidcore-failure",
    "solidcore-forms",
    "solidcore-hlr",
    "solidcore-kernel",
    "solidcore-local",
    "solidcore-meshfit",
    "solidcore-numerics",
    "solidcore-nurbs",
    "solidcore-offset",
    "solidcore-ops",
    "solidcore-par",
    "solidcore-record",
    "solidcore-step",
    "solidcore-sweep",
    "solidcore-tess",
    "solidcore-threads",
    "solidcore-weld-values",
}
VENDORED_ROOT = "solidcore/crates"
APPROVED_REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
# No git source is approved: the kernel is vendored.
APPROVED_GIT: dict[str, dict[str, str]] = {}


def fail(message: str, code: int = 1) -> None:
    print(f"CONTRACT FAIL: {message}", file=sys.stderr)
    raise SystemExit(code)


def read_json(path: Path) -> dict:
    try:
        text = path.read_text()
    except OSError as error:
        fail(f"unreadable metadata {path}: {error}", 2)
    try:
        value = json.loads(text)
    except json.JSONDecodeError as error:
        fail(f"malformed metadata {path}: {error}", 2)
    if not isinstance(value, dict) or not isinstance(value.get("packages"), list):
        fail(f"metadata {path} is not a Cargo metadata object", 2)
    return value


def check_metadata(meta: dict, root: Path) -> None:
    packages = meta.get("packages")
    if not isinstance(packages, list) or not packages:
        fail("metadata has no packages", 2)
    private: list[str] = []
    outside: list[str] = []
    unapproved_git: list[str] = []
    unknown_path: list[str] = []
    unknown_names: list[str] = []
    duplicate_ids: list[str] = []
    path_identities: set[Path] = set()
    by_id: dict[str, dict] = {}
    for package in packages:
        if not isinstance(package, dict):
            fail("metadata package entry is malformed", 2)
        package_id = package.get("id")
        if not isinstance(package_id, str) or not package_id:
            fail("metadata package is missing a non-null id", 2)
        if package_id in by_id:
            duplicate_ids.append(package_id)
        by_id[package_id] = package
        name = package.get("name")
        if not isinstance(name, str) or not name:
            fail(f"metadata package {package_id} has no name", 2)
        if name in FORBIDDEN:
            private.append(name)
            continue
        if name.startswith(("solidcraft-", "solidcore", "craft-", "cad-")) and name not in APPROVED_WORKSPACE | APPROVED_VENDORED:
            unknown_names.append(name)
        source = package.get("source")
        manifest = package.get("manifest_path")
        # Bind the approved name to its required source kind independently of the id, so a
        # coherent rewrite of source, id, workspace members and graph edges cannot swap a Git
        # or local package for a registry package of the same name.
        if name in APPROVED_GIT and not (isinstance(source, str) and source.startswith("git+")):
            unapproved_git.append(f"{name} is an approved Git package but its source is {source!r}")
            continue
        if name in APPROVED_WORKSPACE | APPROVED_VENDORED and source is not None:
            fail(f"approved local package {name} is not a canonical local path: source {source}", 1)
        if source is None:
            if name not in APPROVED_WORKSPACE | APPROVED_VENDORED:
                unknown_path.append(name)
            if not isinstance(manifest, str) or not manifest:
                fail(f"path package {name} has no manifest path", 2)
            path = Path(manifest)
            if not path.is_absolute():
                fail(f"path package {name} has a relative manifest path: {manifest}", 2)
            resolved = path.resolve()
            if not resolved.is_file():
                fail(f"path package {name} manifest does not exist: {manifest}", 2)
            try:
                resolved.relative_to(root.resolve())
            except ValueError:
                outside.append(f"{name} ({manifest})")
            canonical_dir = resolved.parent
            vendored_root = (root / VENDORED_ROOT).resolve()
            if (name in APPROVED_VENDORED) != (vendored_root in canonical_dir.parents):
                fail(f"path package {name} is on the wrong side of {VENDORED_ROOT}: {manifest}", 1)
            if canonical_dir in path_identities:
                fail(f"path identity is shared by more than one package: {canonical_dir}", 2)
            path_identities.add(canonical_dir)
            allowed_ids = {
                f"path+{canonical_dir.as_uri()}#{name}@{package.get('version')}",
                f"path+{canonical_dir.as_uri()}#{package.get('version')}",
            }
            if package_id not in allowed_ids:
                fail(f"path package {name} id is not its canonical local identity: {package_id}", 2)
        elif isinstance(source, str) and source.startswith("git+"):
            identity = APPROVED_GIT.get(name)
            if identity is None:
                unapproved_git.append(f"{name} ({source})")
                continue
            expected_source = f"{identity['base']}#{identity['rev']}"
            if source != expected_source or package.get("version") != identity["version"]:
                unapproved_git.append(f"{name} ({source})")
                continue
            allowed_ids = {
                expected_source,
                f"{identity['base']}#{identity['version']}",
                f"{identity['base']}#{name}@{identity['version']}",
            }
            if package_id not in allowed_ids:
                unapproved_git.append(f"{name} has an inconsistent id ({package_id})")
        elif isinstance(source, str) and source.startswith("registry+"):
            if source != APPROVED_REGISTRY:
                fail(f"package {name} uses a non-approved registry source: {source}", 1)
            expected_id = f"{APPROVED_REGISTRY}#{name}@{package.get('version')}"
            if package_id != expected_id:
                fail(f"package {name} id is inconsistent with its registry source: {package_id}", 1)
        else:
            fail(f"package {name} has an unrecognized source", 2)

    if duplicate_ids:
        fail(f"duplicate package ids: {', '.join(duplicate_ids[:4])}", 2)
    if private:
        fail(f"private packages in metadata: {', '.join(sorted(private))}")
    if unknown_names:
        fail(f"unknown solidcraft, solidcore or craft packages: {', '.join(sorted(unknown_names))}")
    if unapproved_git:
        fail(f"unapproved git identities: {', '.join(unapproved_git[:4])}")
    if outside:
        fail(f"path packages outside the candidate root: {', '.join(outside[:4])}")
    if unknown_path:
        fail(f"unknown path packages: {', '.join(sorted(unknown_path))}")

    members = meta.get("workspace_members")
    if not isinstance(members, list) or not members:
        fail("metadata has no workspace members", 2)
    if any(not isinstance(member, str) or not member for member in members):
        fail("metadata workspace member is null or not an id", 2)
    if any(member not in by_id for member in members):
        fail("metadata workspace member is missing from packages", 2)
    member_names = {by_id[member]["name"] for member in members}
    if member_names & APPROVED_VENDORED:
        fail(f"vendored kernel packages are workspace members: {sorted(member_names & APPROVED_VENDORED)}", 1)
    if member_names != APPROVED_WORKSPACE:
        fail(
            "workspace members are not the approved set: "
            f"missing={sorted(APPROVED_WORKSPACE - member_names)} unknown={sorted(member_names - APPROVED_WORKSPACE)}",
            1,
        )
    # Every workspace member must stay a canonical local path package, not just carry an
    # approved name; the identity check above already validated each path package's id.
    for member in members:
        if by_id[member].get("source") is not None:
            fail(f"workspace member {by_id[member]['name']} is not a canonical local path package", 1)

    resolve = meta.get("resolve")
    if not isinstance(resolve, dict) or not isinstance(resolve.get("nodes"), list) or not resolve["nodes"]:
        fail("metadata has no resolved package graph", 2)
    resolved_ids: set[str] = set()
    for node in resolve["nodes"]:
        if not isinstance(node, dict):
            fail("metadata resolve node is malformed", 2)
        node_id = node.get("id")
        if not isinstance(node_id, str) or not node_id:
            fail("metadata resolve node is missing a non-null id", 2)
        if node_id not in by_id:
            fail(f"resolved package id is unknown: {node_id}", 2)
        if node_id in resolved_ids:
            fail(f"duplicate resolved package id: {node_id}", 2)
        resolved_ids.add(node_id)
        if "deps" not in node or not isinstance(node["deps"], list):
            fail(f"resolve node {node_id} has no deps edge list", 1)
        dependencies = node.get("dependencies")
        if not isinstance(dependencies, list):
            fail(f"resolve node {node_id} has no dependencies edge list", 1)
        dep_ids: set[str] = set()
        for dep in node["deps"]:
            dep_id = dep.get("pkg") if isinstance(dep, dict) else None
            if not isinstance(dep_id, str) or dep_id not in by_id:
                fail(f"resolved edge names an unknown package id: {dep_id!r}", 1)
            dep_ids.add(dep_id)
        for dep_id in dependencies:
            if not isinstance(dep_id, str) or dep_id not in by_id:
                fail(f"resolve dependencies edge names an unknown package id: {dep_id!r}", 1)
        if set(dependencies) != dep_ids:
            fail(f"resolve node {node_id} deps and dependencies edge lists disagree", 1)
    if resolved_ids != set(by_id):
        missing = set(by_id) - resolved_ids
        fail(f"resolved graph does not cover every package; missing={sorted(missing)[:4]}", 2)
    root_id = resolve.get("root")
    if root_id is not None and root_id not in by_id:
        fail(f"resolved root is an unknown package id: {root_id}", 2)
    if not any(package.get("name") == "solidcraft-engine" for package in packages):
        fail("metadata has no solidcraft-engine package")


def check_tree_text(text: str, label: str) -> None:
    seen = 0
    engine = False
    for line in text.splitlines():
        if not line.strip():
            continue
        stripped = re.sub(r"^[│├└─\s]+", "", line)
        match = re.match(r"([A-Za-z0-9_-]+) v\d", stripped)
        if not match:
            if stripped.startswith("error:"):
                fail(f"tree reports an error: {stripped}", 2)
            continue
        name = match.group(1)
        seen += 1
        if name == "solidcraft-engine":
            engine = True
        if name in FORBIDDEN:
            fail(f"private package in Engine tree: {name}")
    if seen == 0:
        fail(f"tree {label} has no package entries", 2)
    if not engine:
        fail(f"tree {label} does not contain solidcraft-engine", 2)


def run_cargo(args: list[str]) -> str:
    cargo = os.environ.get("CARGO", "cargo")
    try:
        out = subprocess.run([cargo, *args], cwd=ROOT, text=True, capture_output=True)
    except OSError as error:
        fail(f"cannot run cargo: {error}", 2)
    if out.returncode != 0:
        fail(f"{cargo} {' '.join(args)} failed ({out.returncode}): {out.stderr.strip()}", 2)
    return out.stdout


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--metadata", type=Path, help="scan this metadata JSON instead of running cargo")
    parser.add_argument("--tree", type=Path, help="scan this tree text (with --metadata)")
    parser.add_argument("--root", type=Path, default=ROOT, help="candidate root for path containment")
    args = parser.parse_args()

    if args.metadata:
        meta = read_json(args.metadata)
        check_metadata(meta, args.root)
        if args.tree is not None:
            try:
                tree_text = args.tree.read_text()
            except OSError as error:
                fail(f"unreadable tree {args.tree}: {error}", 2)
            check_tree_text(tree_text, str(args.tree))
    else:
        metadata_text = run_cargo(["metadata", "--locked", "--format-version", "1"])
        try:
            meta = json.loads(metadata_text)
        except json.JSONDecodeError as error:
            fail(f"cargo metadata emitted malformed JSON: {error}", 2)
        check_metadata(meta, args.root)
        tree_text = run_cargo(["tree", "--locked", "-e", "normal,build,dev,features", "-p", "solidcraft-engine", "--prefix", "none"])
        check_tree_text(tree_text, "cargo tree")
    print("CONTRACT PASS: structured metadata and Engine tree contain no private package or unapproved identity")


if __name__ == "__main__":
    main()
