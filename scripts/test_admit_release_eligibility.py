"""Test the provider transport and same-attempt qualification boundary."""

from copy import deepcopy
from datetime import datetime
from hashlib import sha256
from io import BytesIO
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile

from admit_release_eligibility import admit, artifact_transport, verify_archive
import release_eligibility_manifest as manifest_module
from release_eligibility import (
    EligibilityError, RECOVERY_PARENTS, RECOVERY_SUITE, REPO_ID, REQUIRED_CASES, SUPPLEMENTS, TARGETS,
    WORKFLOW_REF, commands, read_listings, reconcile,
)
from release_eligibility_build import BuildEvidenceError, normalized_closure, observe_compile_units
from release_eligibility_policy import inventory_digest


class ArtifactTransportTests(unittest.TestCase):
    def setUp(self):
        self.target = "x86_64-unknown-linux-gnu"
        self.context = {"controlSha": "a" * 40, "runId": 331, "runAttempt": 1}
        self.raw = b"archive fixture"
        self.metadata = {
            "id": 812, "name": "platform-regression-331-1-x86_64-unknown-linux-gnu",
            "size_in_bytes": len(self.raw), "digest": "sha256:" + sha256(self.raw).hexdigest(),
            "expired": False, "expires_at": "2099-01-01T00:00:00Z",
            "workflow_run": {"id": 331, "head_sha": "a" * 40, "repository_id": 1472230006,
                             "head_repository_id": 1472230006, "head_branch": "main"},
        }
        self.job = {"id": 77, "name": f"Native regression ({self.target})", "run_id": 331, "run_attempt": 1,
                    "status": "completed", "conclusion": "success", "labels": ["ubuntu-22.04"]}
        self.log = "2026-12-05T19:14:11Z Artifact ID is 812"

    def test_requires_correct_archive_and_upload_receipt(self):
        self.assertEqual(artifact_transport(self.context, self.target, self.job, self.metadata,
                                            self.log, self.raw), self.metadata["digest"])
        for job, meta, log, raw in (
            (self.job, self.metadata, self.log, b"different bytes"),
            (self.job, self.metadata, "Artifact ID is 8120", self.raw),
            (self.job | {"run_attempt": 2}, self.metadata, self.log, self.raw),
            (self.job | {"conclusion": "failure"}, self.metadata, self.log, self.raw),
            (self.job, self.metadata | {"expired": True}, self.log, self.raw),
        ):
            with self.subTest(job=job, artifact=meta["id"], log=log), self.assertRaises(EligibilityError):
                artifact_transport(self.context, self.target, job, meta, log, raw)

    def test_provider_expiry_works_with_python_310_isoformat(self):
        class Python310Datetime(datetime):
            @classmethod
            def fromisoformat(cls, value):
                if value.endswith("Z"):
                    raise ValueError("Python 3.10 does not accept a trailing Z")
                return super().fromisoformat(value)

        with patch("admit_release_eligibility.datetime", Python310Datetime):
            self.assertEqual(artifact_transport(self.context, self.target, self.job, self.metadata,
                                                self.log, self.raw), self.metadata["digest"])

    def test_admit_rejects_provider_archive_with_extra_member_without_emitting_record(self):
        blob = BytesIO()
        with ZipFile(blob, "w") as archive:
            for member in (*commands(self.target), "metadata.stderr.log", "lane.json", "unexpected.log"):
                archive.writestr(member, b"fixture")
        raw = blob.getvalue()
        metadata = self.metadata | {"digest": "sha256:" + sha256(raw).hexdigest(), "size_in_bytes": len(raw)}
        jobs, artifacts = [{"id": 76, "name": "Bind three native results"}], []
        for index, (target, (_, _, label, _)) in enumerate(TARGETS.items()):
            jobs.append(self.job | {"id": 77 + index, "name": f"Native regression ({target})", "labels": [label]})
            artifacts.append(metadata | {"id": 812 + index, "name": f"platform-regression-331-1-{target}"})
        responses = {
            "runs/331/attempts/1": {
                "id": 331, "run_attempt": 1, "head_sha": self.context["controlSha"], "head_branch": "main",
                "event": "workflow_dispatch", "repository": {"id": REPO_ID},
                "path": ".github/workflows/release-eligibility.yml",
            },
            "runs/331/attempts/1/jobs?per_page=10": {"total_count": 4, "jobs": jobs},
            "runs/331/artifacts?per_page=10": {"total_count": 3, "artifacts": artifacts},
            "artifacts/812": metadata,
        }
        downloads = {"jobs/77/logs": self.log.encode(), "artifacts/812/zip": raw}

        def provider(path, *, limit=1024 * 1024):
            if path in downloads:
                self.assertLessEqual(len(downloads[path]), limit)
                return downloads[path]
            return json.dumps(responses[path]).encode()

        with TemporaryDirectory() as temp, patch("admit_release_eligibility.provider", side_effect=provider):
            output = Path(temp) / "eligibility.json"
            with self.assertRaisesRegex(EligibilityError, "archive membership"):
                admit(self.context, {}, "b" * 64, output)
            self.assertFalse(output.exists())

    def test_reconciles_actual_archive_members_and_rejects_fabricated_summary(self):
        workspace, runner_temp = "/runner/work/platform/platform", "/runner/work/_temp"
        source, output = workspace + "/platform-source", runner_temp + "/platform-regression"
        cargo_home, target_root = output + "-cargo", output + "-target"
        deps = f"{target_root}/{self.target}/ci/deps"
        host_deps = f"{target_root}/ci/deps"
        rust_bin = f"/home/runner/.rustup/toolchains/1.99.1-{self.target}/bin"
        paths = {"workspace": workspace, "runnerTemp": runner_temp, "source": source, "target": target_root,
                 "cargoHome": cargo_home, "rustc": rust_bin + "/rustc", "rustdoc": rust_bin + "/rustdoc"}
        suffix = "-0123456789abcdef"
        build_suffix = "abcdef0123456789"
        build_dir = f"{target_root}/ci/build/build_dep-{build_suffix}"
        build_source = f"{cargo_home}/registry/src/index/build_dep-1.0.0"
        build_pkg = "registry+https://github.com/rust-lang/crates.io-index#build_dep@1.0.0"
        build_lib = {"name": "build_dep", "kind": ["lib"], "src_path": f"{build_source}/src/lib.rs",
                     "crate_types": ["lib"], "edition": "2024", "doc": True, "doctest": True, "test": True}
        build_script = {"name": "build-script-build", "kind": ["custom-build"],
                        "src_path": f"{build_source}/build.rs", "crate_types": ["bin"],
                        "edition": "2024", "doc": False, "doctest": False, "test": False}
        profile = {"test": False, "opt_level": "1", "debuginfo": "line-tables-only",
                   "debug_assertions": False, "overflow_checks": True}
        native = {
            "boolean_props [tests/boolean_props.rs]": (f"Running tests/boolean_props.rs ({deps}/boolean_props{suffix})",
                                                        ["crossing_cylinders_union_moved_far"], []),
            RECOVERY_SUITE: (f"Running unittests src/lib.rs ({deps}/solidcraft_engine{suffix})",
                             ["measure_surface_tests::a_cylinders_bounding_box_is_its_exact_one"],
                             [REQUIRED_CASES[0][1], *RECOVERY_PARENTS]),
        }

        def result(header, cases, ignored, filtered=0):
            lines = [header, f"running {len(cases)} tests"]
            lines.extend(f"test {case} ... {'ignored' if case in ignored else 'ok'}" for case in cases)
            lines.append(f"test result: ok. {len(cases)-len(ignored)} passed; 0 failed; {len(ignored)} ignored; "
                         f"0 measured; {filtered} filtered out; finished in 0.02s")
            return "\n".join(lines) + "\n"

        raw = {name: b"fixture" for name in commands(self.target)}
        raw["metadata.stderr.log"] = b""
        for stage, include in (("native-all.log", True), ("native-ignored.log", False)):
            raw[stage] = "".join("\n".join([header, *(case + ": test" for case in [*ignored, *(passed if include else [])]),
                                              f"{len(ignored) + (len(passed) if include else 0)} tests, 0 benchmarks", ""])
                                 for header, ignored, passed in native.values()).encode()
        raw["native-results.log"] = (
            result(native["boolean_props [tests/boolean_props.rs]"][0], [], [], 1)
            + result(native[RECOVERY_SUITE][0], [case for _, case in REQUIRED_CASES], [], 1)
        ).encode()
        raw["doc-all.log"] = raw["doc-ignored.log"] = b"Doc-tests solidcraft_engine\n0 tests, 0 benchmarks\n"
        finished = '{"reason":"build-finished","success":true}\n'
        packages, build_units = [], {}
        dep_source = f"{cargo_home}/registry/src/index/dependency-1.0.0"
        dep_pkg = "registry+https://github.com/rust-lang/crates.io-index#dependency@1.0.0"
        dependency = f"{deps}/libdependency{suffix}.rlib"
        for suite, (name, file, crate, kind) in zip(native, (
            ("boolean_props", "tests/boolean_props.rs", "solidcraft-kernel", "test"),
            ("solidcraft_engine", "src/lib.rs", "solidcraft-engine", "lib"),
        ), strict=True):
            pkg = f"path+file://{source}/{crate}#{crate}@0.1.3"
            manifest = f"{source}/{crate}/Cargo.toml"
            packages.append({"id": pkg, "name": crate, "version": "0.1.3", "source": None,
                             "manifest_path": manifest})
            event = {"reason": "compiler-artifact", "package_id": pkg, "features": [],
                     "manifest_path": manifest,
                     "target": {"name": name, "kind": [kind], "src_path": f"{source}/{crate}/{file}",
                                "crate_types": ["bin" if kind == "test" else "lib"], "edition": "2024",
                                "doc": kind == "lib", "doctest": kind == "lib", "test": True},
                     "profile": {"test": True, "opt_level": "1", "debuginfo": "line-tables-only",
                                 "debug_assertions": False, "overflow_checks": True}, "fresh": False,
                     "executable": f"{deps}/{name}{suffix}",
                     "filenames": [f"{deps}/{name}{suffix}"]}
            packages[-1]["targets"] = [event["target"]]
            extern = f" --extern dependency={dependency}" if kind == "lib" else ""
            invocation = (f"     Running `{paths['rustc']} --crate-name {name} --edition=2024 {crate}/{file} "
                          f"--test -C opt-level=1 -C debuginfo=line-tables-only -C overflow-checks=on "
                          f"--out-dir {deps} -C metadata=fedcba9876543210 -C extra-filename={suffix} "
                          f"--target {self.target}{extern}`\n")
            build_units[suite] = (event, invocation)
        engine, _ = build_units[RECOVERY_SUITE]
        doc_library = engine | {"profile": engine["profile"] | {"test": False}, "executable": None,
                                "filenames": [f"{deps}/libsolidcraft_engine{suffix}.rlib"]}
        dep_event = doc_library | {
            "package_id": dep_pkg, "manifest_path": f"{dep_source}/Cargo.toml", "filenames": [dependency],
            "target": doc_library["target"] | {"name": "dependency", "src_path": f"{dep_source}/src/lib.rs"},
        }

        def artifact(event, fresh):
            return json.dumps(event | {"fresh": fresh}) + "\n"

        def lib_compile(name, file):
            return (f"     Running `{paths['rustc']} --crate-name {name} --edition=2024 {file} "
                    f"--crate-type lib --out-dir {deps} -C metadata=fedcba9876543210 "
                    f"-C extra-filename={suffix} --target {self.target}`\n")

        build_host = {"reason": "compiler-artifact", "package_id": build_pkg, "features": [],
                      "manifest_path": f"{build_source}/Cargo.toml", "target": build_lib,
                      "profile": profile, "fresh": False, "executable": None,
                      "filenames": [f"{host_deps}/libbuild_dep-{build_suffix}.rlib"]}
        build_target = build_host | {"filenames": [f"{deps}/libbuild_dep-{build_suffix}.rlib"]}
        build_custom = {"reason": "compiler-artifact", "package_id": build_pkg, "features": [],
                        "manifest_path": f"{build_source}/Cargo.toml", "target": build_script,
                        "profile": profile, "fresh": False, "executable": None,
                        "filenames": [f"{build_dir}/build-script-build"]}
        build_execution = {"reason": "build-script-executed", "package_id": build_pkg,
                           "linked_libs": [], "linked_paths": [], "cfgs": [], "env": [],
                           "out_dir": f"{build_dir}/out"}
        build_host_command = (
            f"     Running `{paths['rustc']} --crate-name build_dep --edition=2024 {build_source}/src/lib.rs "
            f"--crate-type lib --emit=dep-info,link -C opt-level=1 -C metadata={build_suffix} "
            f"-C extra-filename=-{build_suffix} --out-dir {host_deps}`\n")
        build_target_command = build_host_command.replace(
            f"--out-dir {host_deps}`", f"--target {self.target} --out-dir {deps}`")
        build_custom_command = (
            f"     Running `{paths['rustc']} --crate-name build_script_build --edition=2024 {build_source}/build.rs "
            f"--crate-type bin --emit=dep-info,link -C opt-level=1 -C metadata={build_suffix} "
            f"-C extra-filename=-{build_suffix} --out-dir {build_dir}`\n")
        build_cold = (build_host_command + artifact(build_host, False)
                      + build_target_command + artifact(build_target, False)
                      + build_custom_command + artifact(build_custom, False)
                      + json.dumps(build_execution) + "\n")
        build_warm = (artifact(build_host, True) + artifact(build_target, True)
                      + artifact(build_custom, True) + json.dumps(build_execution) + "\n")

        for stage, args in (("doc-all.log", "--list"), ("doc-ignored.log", "--list --test-args --ignored"),
                            ("doc-results.log", "--format --test-args pretty")):
            cold = stage == "doc-all.log"
            header = ((lib_compile("solidcraft_engine", "solidcraft-engine/src/lib.rs") if cold else "")
                      + artifact(doc_library, not cold) + artifact(dep_event, True) + build_warm + finished
                      + "Doc-tests solidcraft_engine\n"
                      + f"     Running `{paths['rustdoc']} --crate-type lib --crate-name solidcraft_engine "
                        f"--edition=2024 --test solidcraft-engine/src/lib.rs "
                        f"--test-run-directory {source}/solidcraft-engine "
                        f"--target {self.target} --test-args {args} --extern dependency={dependency} "
                        f"-C embed-bitcode=no`")
            raw[stage] = (result(header, [], []) if stage == "doc-results.log"
                          else header + "\n0 tests, 0 benchmarks\n").encode()
        members = [p["id"] for p in packages]
        packages.append({"id": dep_pkg, "name": "dependency", "version": "1.0.0",
                         "source": "registry+https://github.com/rust-lang/crates.io-index",
                         "manifest_path": dep_event["manifest_path"], "targets": [dep_event["target"]]})
        packages.append({"id": build_pkg, "name": "build_dep", "version": "1.0.0",
                         "source": "registry+https://github.com/rust-lang/crates.io-index",
                         "manifest_path": f"{build_source}/Cargo.toml",
                         "targets": [build_lib, build_script]})
        raw["metadata.json"] = json.dumps({
            "version": 1, "workspace_members": members, "packages": packages,
            "workspace_root": source, "target_directory": target_root, "build_directory": target_root,
            "resolve": {"nodes": [{"id": p["id"], "features": [], "deps": []} for p in packages]},
        }).encode()
        cold_dep = lib_compile("dependency", dep_event["target"]["src_path"]) + artifact(dep_event, False)
        warm_dep = artifact(dep_event, True)
        raw["compile-native.log"] = (cold_dep + build_cold + "".join(cmd + artifact(unit, False)
                                                                     for unit, cmd in build_units.values())
                                     + finished).encode()
        warm_native = (warm_dep + build_warm + "".join(artifact(unit, True) for unit, _ in build_units.values())
                       + finished).encode()
        for stage in ("native-all.log", "native-ignored.log", "native-results.log"):
            raw[stage] = warm_native + raw[stage]
        for file, (suite, case, _) in SUPPLEMENTS.items():
            unit, _ = build_units[suite]
            compile_proof = (warm_dep if suite == RECOVERY_SUITE else "") + artifact(unit, True) + build_warm + finished
            raw["compile-" + file] = compile_proof.encode()
            raw[file] = (compile_proof + result(native[suite][0], [case], [], 1)).encode()
        tools = {"cargo": "cargo 1.99.1", **{
            tool: f"{tool} 1.99.1\nhost: {self.target}\nrelease: 1.99.1\n"
                  "commit-hash: 58cf8f9c35b355199727627d07ae34a4e2846d67" for tool in ("rustc", "rustdoc")
        }}
        closure = normalized_closure(raw["metadata.json"])[1]
        source_pin = {"revision": "b" * 40, "tree": "c" * 40, "lockSha256": "d" * 64}
        manifests = manifest_module.canonical_manifests(
            {"schemaVersion": 1, "kind": manifest_module.LANE_KIND, "target": self.target, "profile": "ci",
             "source": source_pin, "paths": paths, "tools": tools,
             "measured": {"buildContext": {"lockedClosureSha256": closure}}},
            {name: raw[name] for name in manifest_module.SELECTION_MEMBERS},
            kind=manifest_module.LANE_KIND, output_name=manifest_module.LANE_OUTPUT_NAME)
        selection_pins = manifest_module.manifest_summary(self.target, manifests)["selectionManifests"]
        policy = {"source": source_pin,
                  "dependencyContexts": {self.target: closure},
                  "selectionManifests": {self.target: selection_pins},
                  "targets": {self.target: {stage: {"sha256": inventory_digest(suites), "suites": len(suites),
                                                   "cases": sum(map(len, suites.values()))}
                                            for stage, suites in read_listings(raw.__getitem__).items()}},
                  "requiredCases": [{"suite": suite, "case": case} for suite, case in REQUIRED_CASES],
                  "ignored": [{"stage": "native-ignored", "suite": suite, "case": case, "targets": "all",
                               "reason": "exact test", "disposition": "required-supplement"}
                              for suite, case, _ in SUPPLEMENTS.values()]}
        pin = "b" * 64
        measured = reconcile(policy, self.target, raw.__getitem__, paths, tools)
        self.assertEqual(measured["nativeScope"], {
            "requiredCases": [{"suite": suite, "case": case} for suite, case in REQUIRED_CASES],
            "fullWorkspaceSuite": "excluded",
        })
        lane = {"schemaVersion": 1, "kind": "platform-native-regression", "repositoryId": REPO_ID,
                "workflowRef": WORKFLOW_REF, **self.context, "target": self.target, "policySha256": pin,
                "source": policy["source"], "profile": "ci", "conclusion": "success",
                "runner": {"RUNNER_ENVIRONMENT": "github-hosted", "RUNNER_OS": "Linux", "RUNNER_ARCH": "X64",
                           "INVENTORY_RUNNER_LABEL": "ubuntu-22.04", "ImageOS": "ubuntu22", "ImageVersion": "2026.1"},
                 "tools": tools,
                 "paths": paths,
                 "commands": commands(self.target), "measured": measured,
                "files": {name: sha256(contents).hexdigest() for name, contents in raw.items()}}
        log = ("Image: ubuntu-22.04\nVersion: 2026.1\n" + self.log
               + "\n2026-12-05T19:10:00Z Platform compile paths: "
               + json.dumps(paths, sort_keys=True, separators=(",", ":")) + "\n")

        def readback(record, joblog=log, *, changes=None, reviewed=None):
            files = raw | (changes or {})
            if changes:
                record = record | {"files": {name: sha256(contents).hexdigest() for name, contents in files.items()}}
            blob = BytesIO()
            with ZipFile(blob, "w") as z:
                for name, contents in files.items():
                    z.writestr(name, contents)
                z.writestr("lane.json", json.dumps(record))
            archive = blob.getvalue()
            meta = self.metadata | {"digest": "sha256:" + sha256(archive).hexdigest(), "size_in_bytes": len(archive)}
            return verify_archive(self.context, reviewed or policy, pin, self.target, self.job, meta, joblog, archive)

        self.assertEqual(readback(lane)["conclusion"], "success")
        for mutated, reason in (
            ("units", "selection manifests differ"),
            ("buildScripts", "selection manifests differ"),
            ("sha256", "selection manifests differ"),
        ):
            with self.subTest(pin=mutated):
                reviewed = deepcopy(policy)
                stage_pin = reviewed["selectionManifests"][self.target]["doc-all.log"]
                stage_pin[mutated] = (stage_pin[mutated] + 1 if mutated != "sha256" else "0" * 64)
                with self.assertRaisesRegex(ValueError, reason):
                    readback(lane, reviewed=reviewed)
        with self.assertRaisesRegex(EligibilityError, "result evidence differs"):
            readback(lane | {"measured": {"outcomes": {}}})
        for stage, contents, reason in (
            ("compile-native.log", b"fixture", "missing successful Cargo build event"),
            ("native-results.log", raw["native-results.log"].replace(warm_dep.encode(), b""), "extern is missing"),
            ("compile-native.log", raw["compile-native.log"].replace(dep_event["manifest_path"].encode(),
                                                                      b"/different/Cargo.toml"), "manifest"),
            ("doc-all.log", raw["doc-all.log"].replace(paths["rustdoc"].encode(), b"/alternate/rustdoc"),
             "unpinned rustdoc"),
            ("doc-all.log", raw["doc-all.log"].replace(b"--test solidcraft-engine/src/lib.rs",
                                                        b"--test other/src/lib.rs"), "rustdoc source"),
            ("doc-all.log", raw["doc-ignored.log"], "no identical earlier measurement"),
            ("supplement-bounds.log", raw["supplement-bounds.log"].replace(warm_dep.encode(), cold_dep.encode()),
             "rebuilt"),
        ):
            original, raw[stage] = raw[stage], contents
            with self.subTest(stage=stage, reason=reason), self.assertRaisesRegex(BuildEvidenceError, reason):
                readback(lane | {"files": lane["files"] | {stage: sha256(contents).hexdigest()}})
            raw[stage] = original
        with self.assertRaisesRegex(EligibilityError, "path provenance"):
            readback(lane | {"paths": paths | {"rustdoc": "/alternate/bin/rustdoc"}})
        with self.assertRaisesRegex(EligibilityError, "pinned rustup toolchain"):
            readback(lane | {"paths": paths | {"rustdoc": "/alternate/bin/rustdoc"}},
                     log.replace(paths["rustdoc"], "/alternate/bin/rustdoc"))
        with self.assertRaisesRegex(EligibilityError, "rustdoc toolchain differs"):
            readback(lane | {"tools": lane["tools"] | {"rustdoc": lane["tools"]["rustdoc"].replace(
                self.target, "aarch64-apple-darwin")}})
        doc_ignored = raw["doc-ignored.log"]
        for label, stage, changed in (
            ("dropped extern", "doc-ignored.log", doc_ignored.replace(f" --extern dependency={dependency}".encode(), b"")),
            ("changed extern", "doc-ignored.log", doc_ignored.replace(b"--extern dependency=", b"--extern renamed=")),
            ("changed codegen", "doc-results.log", raw["doc-results.log"].replace(b"embed-bitcode=no", b"embed-bitcode=yes")),
        ):
            with self.subTest(rustdoc=label), self.assertRaisesRegex(BuildEvidenceError, f"{stage}: rustdoc inputs differ"):
                readback(lane, changes={stage: changed})

        selections = lane["measured"]["buildContext"]["compileSelections"]
        dep_file = dep_event["target"]["src_path"].encode()
        for alternate, forge_metadata, reason in (
            (f"{dep_source}/src/unlisted.rs", False, "locked Cargo target"),
            (f"{dep_source}/../../../../other/src/lib.rs", True, "source subtree"),
        ):
            changes = {stage: content.replace(dep_file, alternate.encode()) for stage, content in raw.items()
                       if dep_file in content and (stage != "metadata.json" or forge_metadata)}
            # Recompute the claimed registry digests from the matching tool and event records, so a stale
            # summary cannot mask the missing source check at independent admission.
            forged_packages, _ = normalized_closure(changes.get("metadata.json", raw["metadata.json"]))
            registry, summaries = {}, []
            for summary in selections:
                stage = summary["stage"]
                observed = observe_compile_units(changes.get(stage, raw[stage]), forged_packages, self.target,
                                                 earlier=registry, workspace_root=source, target_root=target_root,
                                                 rustc_path=paths["rustc"])
                registry.update(observed)
                summaries.append(summary | {"sha256": inventory_digest(sorted(observed.items()))})
            measured = lane["measured"] | {"buildContext": lane["measured"]["buildContext"]
                                                         | {"compileSelections": summaries}}
            with self.subTest(source=alternate), self.assertRaisesRegex(BuildEvidenceError, reason):
                readback(lane | {"measured": measured}, changes=changes)
        self.assertEqual([(row["stage"], row["units"], row["reused"]) for row in selections], [
            ("compile-native.log", 6, 0), ("native-all.log", 6, 6), ("native-ignored.log", 6, 6),
            ("native-results.log", 6, 6), ("doc-all.log", 5, 4), ("doc-ignored.log", 5, 5), ("doc-results.log", 5, 5),
            ("compile-supplement-boolean.log", 4, 4), ("supplement-boolean.log", 4, 4),
            ("compile-supplement-bounds.log", 5, 5), ("supplement-bounds.log", 5, 5),
        ])
        self.assertEqual(selections[0]["sha256"], selections[3]["sha256"])
        self.assertNotEqual(selections[0]["sha256"], selections[4]["sha256"])
