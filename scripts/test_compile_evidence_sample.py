"""Exercise compile sampling and its workflow registration boundary."""

from copy import deepcopy
from hashlib import sha256
from io import BytesIO
import json
from pathlib import Path
import re
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import collect_compile_evidence_sample as sample
import release_eligibility as eligibility
from release_eligibility_build import normalized_closure
from release_eligibility_policy import inventory_digest


class SampleWorkflowRegistrationTests(unittest.TestCase):
    def test_sampler_and_eligibility_have_separate_workflow_entry_points(self):
        root = Path(__file__).resolve().parents[1]
        workflows = root / ".github/workflows"
        sampler = workflows / "compile-evidence-sample.yml"
        self.assertTrue(sampler.is_file(), "sample dispatch workflow is absent")
        qualification = workflows / "release-eligibility.yml"
        self.assertTrue(qualification.is_file(), "eligibility dispatch workflow is absent")

        def run_steps(text):
            steps = re.finditer(r"(?m)^( {4,})(?:- )?(run:[^\n]*(?:\n\1 +[^\n]*)*)", text)
            return [" ".join(step[2].split()) for step in steps]

        # Closed run-step list: the sampler is the only repository entry point,
        # and no local action or reusable workflow can add an indirect entry point.
        text = sampler.read_text()
        self.assertEqual(
            run_steps(text),
            [
                "run: rustup toolchain install 1.99.1 --profile minimal",
                'run: >- python -B scripts/collect_compile_evidence_sample.py '
                '--source platform-source --target "$NATIVE_TARGET" '
                '--output "$RUNNER_TEMP/platform-compile-sample"',
            ],
        )
        self.assertEqual(
            re.findall(r"(?m)^ +(?:- )?uses:[ \t]*([^@\n]+)(?:@[^\n]+)?$", text),
            ["actions/checkout", "actions/checkout", "actions/upload-artifact"],
        )
        self.assertEqual(
            run_steps(qualification.read_text()),
            [
                "run: rustup toolchain install 1.99.1 --profile minimal",
                'run: >- python -B scripts/release_eligibility.py '
                '--source platform-source --target "$NATIVE_TARGET" '
                '--output "$RUNNER_TEMP/platform-regression"',
                'run: >- python -B scripts/admit_release_eligibility.py '
                '--output "$RUNNER_TEMP/platform-release-eligibility.json"',
            ],
        )
        self.assertIn("    timeout-minutes: 240\n", qualification.read_text())
        self.assertEqual(
            re.findall(r"(?m)^ +(?:- )?uses:[ \t]*([^@\n]+)(?:@[^\n]+)?$", qualification.read_text()),
            ["actions/checkout", "actions/checkout", "actions/upload-artifact",
             "actions/upload-artifact", "actions/checkout", "actions/upload-artifact"],
        )
        diagnostics = re.search(r"(?ms)^      - name: Upload failure diagnostics separately\n(.*?)(?=^\n)", qualification.read_text())
        self.assertIsNotNone(diagnostics)
        self.assertIn("if: ${{ failure() }}", diagnostics.group(1))
        self.assertIn("platform-regression-diagnostics-${{ github.run_id }}-${{ github.run_attempt }}-${{ matrix.target }}", diagnostics.group(1))
        self.assertNotIn("lane.json", diagnostics.group(1))
        paths = re.findall(r"(?m)^          path: \|\n((?: {12}[^\n]+\n)+)", qualification.read_text())
        self.assertEqual(len(paths), 2)
        for target in eligibility.TARGETS:
            self.assertCountEqual(
                paths[0].splitlines(),
                [f"            ${{{{ runner.temp }}}}/platform-regression/{name}"
                 for name in {*eligibility.commands(target), "metadata.stderr.log", "lane.json"}],
            )
        self.assertEqual(paths[1].splitlines(),
                         ["            ${{ runner.temp }}/platform-regression-diagnostics/"])

        for workflow in sorted([*workflows.glob("*.yml"), *workflows.glob("*.yaml")]):
            with self.subTest(workflow=workflow.name):
                text = workflow.read_text()
                if workflow != sampler:
                    self.assertNotRegex(text, r"\bcollect_compile_evidence_sample\.py\b")
                if workflow != qualification:
                    self.assertNotRegex(text, r"\b(?:admit_)?release_eligibility\.py\b")


class SampleContextFixtureTests(unittest.TestCase):
    def test_reviewed_fixture_keeps_its_source_and_inventory_pins(self):
        policy = json.loads(Path(__file__).with_name("release-eligibility-policy.json").read_text())
        self.assertEqual(policy["source"], {
            "revision": "e8c576e144d40e69d2875eac7c4b4da5d28adede",
            "tree": "2efa85c766d2f8210b43e6c76f1912c423da881c",
            "lockSha256": "194a99fa3929a15b8bad1bd14f38192df0d9954fdaeba5d174c720e88263e0e1",
        })
        self.assertEqual({target: p["native-all"]["cases"] for target, p in policy["targets"].items()}, {
            "x86_64-unknown-linux-gnu": 6865, "x86_64-pc-windows-msvc": 6804, "aarch64-apple-darwin": 6855,
        })
        # Independent pin of the 12 identity digests and cardinalities derived
        # from the three verified native inventories, not from a future run.
        self.assertEqual(inventory_digest(policy["targets"]),
                         "dabc28076fdc0ab9b5d3345d6ff2ec76b75ebb5b6ed0464d554fed676585f554")


NATIVE_FIXTURE_NAMES = """
analysis_levels atomic_commands boolean_props chamfer_curved_holder cursor_target hidden_lines
mesh_export_regressions pleat_regressions revolve_on_axis save_as_cache shell_barrel shell_opening_regressions
shell_regressions sketch_analysis sketch_drag_target solidcraft_derive solidcraft_doc solidcraft_engine
solidcraft_geom solidcraft_io solidcraft_kernel solidcraft_profile solidcraft_render solidcraft_sketch
solidcraft_smlib solidcraft_step solidcraft_testkit ssi_corpus step_export_regressions step_merge_regressions
synthetic_rim_regressions
""".split()


class CompileSampleTests(unittest.TestCase):
    def test_qualification_rejects_sample_even_with_qualification_transport(self):
        from admit_release_eligibility import verify_archive

        paths, tools, files, policy, _ = self.fixture()
        record = self.sample.sample_record(self.context, policy, self.pin, self.target, self.runner, tools, paths, files)
        raw = self.zip_sample(record, files)
        job = {"name": f"Native regression ({self.target})", "labels": ["ubuntu-22.04"],
               "run_id": 331, "run_attempt": 1, "status": "completed", "conclusion": "success"}
        artifact = {"id": 812, "name": f"platform-compile-sample-331-1-{self.target}", "expired": False,
                    "expires_at": "2099-01-01T00:00:00Z", "size_in_bytes": len(raw),
                    "digest": "sha256:" + sha256(raw).hexdigest(), "workflow_run": {
                        "id": 331, "repository_id": 1472230006, "head_repository_id": 1472230006,
                        "head_branch": "main", "head_sha": "a" * 40,
                    }}
        for name, reason in ((artifact["name"], "artifact scope"), (f"platform-regression-331-1-{self.target}",
                                                                   "archive membership")):
            with self.subTest(name=name), self.assertRaisesRegex(eligibility.EligibilityError, reason):
                verify_archive(self.context, policy, self.pin, self.target, job, artifact | {"name": name},
                               "Artifact ID is 812", raw)

    def test_msvc_build_script_debug_sidecar_is_not_an_allowed_process(self):
        target = "x86_64-pc-windows-msvc"
        folder = "D:/build/ci/build/proc-macro2-0123456789abcdef"
        exe = f"{folder}/build-script-build.exe"
        pdb = f"{folder}/build_script_build.pdb"
        selection = {(exe, pdb): {"event": {"target": {"kind": ["custom-build"]}}}}
        paths = {"rustc": "C:/tools/bin/rustc.exe", "rustdoc": "C:/tools/bin/rustdoc.exe"}
        sample.verify_stage_output("compile-native.log", f"     Running `{exe}`\n".encode(),
                                   target, paths, selection)
        with self.assertRaisesRegex(ValueError, "unexpected Cargo process invocation"):
            sample.verify_stage_output("compile-native.log", f"     Running `{pdb}`\n".encode(),
                                       target, paths, selection)
        with self.assertRaisesRegex(ValueError, r"invocation: .*build_script_build\.pdb"):
            sample.verify_stage_output("compile-native.log", f"     Running `{pdb}`\n".encode(),
                                       target, paths, selection)
        sample.verify_stage_output("compile-native.log",
                                   f"     Running `{exe.removesuffix('.exe')}`\n".encode(),
                                   target, paths, selection)

    target = "x86_64-unknown-linux-gnu"
    context = {"controlSha": "a" * 40, "runId": 331, "runAttempt": 1}
    pin = "b" * 64
    workflow_ref = "intgral-ai/intcad-platform/.github/workflows/compile-evidence-sample.yml@refs/heads/main"
    runner = {"RUNNER_ENVIRONMENT": "github-hosted", "RUNNER_OS": "Linux", "RUNNER_ARCH": "X64",
              "INVENTORY_RUNNER_LABEL": "ubuntu-22.04", "ImageOS": "ubuntu22", "ImageVersion": "2026.1"}

    sample = sample

    def controller_env(self):
        return {
            "GITHUB_EVENT_NAME": "workflow_dispatch", "GITHUB_REPOSITORY_ID": "1472230006",
            "GITHUB_REF": "refs/heads/main", "GITHUB_REF_PROTECTED": "true", "GITHUB_WORKFLOW_REF": self.workflow_ref,
            "GITHUB_SHA": "a" * 40, "GITHUB_WORKFLOW_SHA": "a" * 40, "GITHUB_RUN_ATTEMPT": "1",
            "GITHUB_RUN_ID": "331",
        }

    def test_requires_first_dispatch_and_protected_controller_identity(self):
        env = self.controller_env()
        self.assertEqual(self.sample.check_controller(env, "a" * 40), self.context)
        for field, wrong in (
            ("GITHUB_EVENT_NAME", "push"), ("GITHUB_REPOSITORY_ID", "1472230007"),
            ("GITHUB_REF", "refs/tags/main"), ("GITHUB_REF_PROTECTED", "false"),
            ("GITHUB_WORKFLOW_REF", eligibility.WORKFLOW_REF), ("GITHUB_SHA", "b" * 40),
            ("GITHUB_WORKFLOW_SHA", "b" * 40), ("GITHUB_RUN_ATTEMPT", "2"), ("GITHUB_RUN_ID", "0"),
        ):
            with self.subTest(field=field), self.assertRaises(eligibility.EligibilityError):
                self.sample.check_controller(env | {field: wrong}, "a" * 40)
        with self.assertRaises(eligibility.EligibilityError):
            self.sample.check_controller(env, "b" * 40)

    def test_only_approved_commands_in_first_measurement_order(self):
        for target in eligibility.TARGETS:
            with self.subTest(target=target):
                base = ("cargo", "test", "--locked", "--offline", "--profile", "ci")
                verbose = ("--verbose", "--message-format=json-render-diagnostics")
                self.assertEqual(list(self.sample.sample_commands(target).items()), [
                    ("fetch.log", ("cargo", "fetch", "--locked", "--target", target)),
                    ("metadata.json", ("cargo", "metadata", "--locked", "--offline", "--format-version", "1",
                                       "--filter-platform", target)),
                    ("compile-native.log", (*base, "--workspace", "--lib", "--tests", "--target", target,
                                            "--no-run", *verbose)),
                    ("doc-all.log", (*base, "--workspace", "--doc", "--target", target, *verbose, "--", "--list")),
                    ("compile-supplement-boolean.log", (*base, "-p", "solidcraft-kernel", "--test", "boolean_props",
                                                        "--target", target, "--no-run", *verbose)),
                    ("compile-supplement-bounds.log", (*base, "-p", "solidcraft-engine", "--lib",
                                                       "--target", target, "--no-run", *verbose)),
                ])
                approved = self.sample.sample_commands(target)
                self.assertEqual(list(approved), [name for name in eligibility.commands(target) if name in approved])

    def test_workflow_uploads_only_sample_without_admission_or_regression(self):
        workflow = Path(__file__).resolve().parents[1] / ".github/workflows/compile-evidence-sample.yml"
        self.assertTrue(workflow.is_file(), "sample dispatch workflow is absent")
        text = workflow.read_text()
        self.assertIn("on:\n  workflow_dispatch:\n", text)
        self.assertIn("permissions:\n  contents: read\n", text)
        self.assertEqual(text.count("GIT_CONFIG_VALUE_0: 'false'"), 2)
        self.assertEqual(text.count("persist-credentials: false"), 2)
        self.assertIn("github.workflow_sha == github.sha", text)
        self.assertIn("ref: ${{ github.workflow_sha }}", text)
        self.assertIn("ref: e8c576e144d40e69d2875eac7c4b4da5d28adede", text)
        self.assertIn("python -B scripts/collect_compile_evidence_sample.py", text)
        self.assertIn("name: platform-compile-sample-${{ github.run_id }}-${{ github.run_attempt }}-${{ matrix.target }}",
                      text)
        self.assertEqual(text.count("uses: actions/upload-artifact@"), 1)
        for forbidden in ("lane.json", "admit_", "release_eligibility.py", "GH_TOKEN", "id-token", "uses: actions/cache"):
            self.assertNotIn(forbidden, text)

    def fixture(self, workspace="/runner/work/platform/platform", temp="/runner/work/_temp"):
        source, output = workspace + "/platform-source", temp + "/platform-compile-sample"
        rust_bin = f"/home/runner/.rustup/toolchains/1.99.1-{self.target}/bin"
        paths = {"workspace": workspace, "runnerTemp": temp, "source": source, "target": output + "-target",
                 "cargoHome": output + "-cargo", "rustc": rust_bin + "/rustc", "rustdoc": rust_bin + "/rustdoc"}
        tools = {"cargo": "cargo 1.99.1", **{
            tool: f"{tool} 1.99.1\nhost: {self.target}\nrelease: 1.99.1\n"
            "commit-hash: 58cf8f9c35b355199727627d07ae34a4e2846d67" for tool in ("rustc", "rustdoc")
        }}
        crate = "solidcraft_engine"
        deps = f"{paths['target']}/{self.target}/ci/deps"
        dep_id = "registry+https://github.com/rust-lang/crates.io-index#dependency@1.0.0"
        dep_root = f"{paths['cargoHome']}/registry/src/index/dependency-1.0.0"
        workspace_id = f"path+file://{source}/engine#solidcraft-engine@0.1.3"
        kernel_id = f"path+file://{source}/kernel#solidcraft-kernel@0.1.3"
        suffix = "-0123456789abcdef"
        test_suffix = "-fedcba9876543210"

        def unit(pkg, root, name):
            return {"reason": "compiler-artifact", "package_id": pkg, "features": [],
                    "manifest_path": f"{root}/Cargo.toml", "executable": None, "fresh": False,
                    "filenames": [f"{deps}/lib{name}{suffix}.rlib"],
                    "target": {"name": name, "kind": ["lib"], "src_path": f"{root}/src/lib.rs",
                               "crate_types": ["lib"], "edition": "2024", "doc": True, "doctest": True, "test": True},
                    "profile": {"test": False, "opt_level": "1", "debuginfo": "line-tables-only",
                                "debug_assertions": False, "overflow_checks": True}}

        dependency, engine = unit(dep_id, dep_root, "dependency"), unit(workspace_id, f"{source}/engine", crate)
        tests = {}
        for name in NATIVE_FIXTURE_NAMES:
            pkg, root = (kernel_id, f"{source}/kernel") if name == "boolean_props" else (workspace_id, f"{source}/engine")
            event = unit(pkg, root, name)
            event["profile"]["test"] = True
            if not name.startswith("solidcraft_"):
                event["target"].update(kind=["test"], crate_types=["bin"], src_path=f"{root}/tests/{name}.rs")
            event["executable"] = f"{deps}/{name}{test_suffix}"
            event["filenames"] = [event["executable"]]
            tests[name] = event
        packages = [
            {"id": pkg, "name": name, "version": version, "source": origin, "manifest_path": event["manifest_path"],
             "targets": [event["target"]]}
            for pkg, name, version, origin, event in (
                (dep_id, "dependency", "1.0.0", "registry+https://github.com/rust-lang/crates.io-index", dependency),
                (workspace_id, "solidcraft-engine", "0.1.3", None, engine),
                (kernel_id, "solidcraft-kernel", "0.1.3", None, tests["boolean_props"]),
            )
        ]
        packages[1]["targets"].extend(test["target"] for name, test in tests.items()
                                      if name not in (crate, "boolean_props"))
        metadata = json.dumps({
            "version": 1, "workspace_members": [workspace_id, kernel_id], "packages": packages,
            "workspace_root": source, "target_directory": paths["target"], "build_directory": paths["target"],
            "resolve": {"nodes": [{"id": p["id"], "features": [], "deps": []} for p in packages]},
        }).encode()
        extern = f" --extern dependency={dependency['filenames'][0]}"

        def invocation(event, extra=""):
            item = event["target"]
            artifact_suffix = test_suffix if event["profile"]["test"] else suffix
            return (f"     Running `{paths['rustc']} --crate-name {item['name']} --edition=2024 {item['src_path']} "
                    f"--out-dir {deps} -C extra-filename={artifact_suffix} --target {self.target}{extra}`\n").encode()

        finished = b'{"reason":"build-finished","success":true}\n'
        event_line = lambda unit: (json.dumps(unit) + "\n").encode()
        warm_dep = event_line(dependency | {"fresh": True})
        warm = warm_dep + event_line(engine | {"fresh": True}) + finished
        compiled_tests = b"".join(invocation(test, extern +
                                  " --test -C opt-level=1 -C debuginfo=line-tables-only -C overflow-checks=on")
                                  + event_line(test) for test in tests.values())
        docs = (f"Doc-tests {crate}\n     Running `{paths['rustdoc']} --crate-type lib --crate-name {crate} "
                f"--test engine/src/lib.rs --test-run-directory {source}/engine --target {self.target} "
                f"--test-args --list{extern}`\nengine/src/lib.rs - sample (line 1): test\n1 test, 0 benchmarks\n")
        files = {"fetch.log": b"locked fetch\n", "metadata.json": metadata, "metadata.stderr.log": b"",
                 "compile-native.log": invocation(dependency) + event_line(dependency) + invocation(engine, extern)
                 + event_line(engine) + compiled_tests + finished, "doc-all.log": warm + docs.encode(),
                 "compile-supplement-boolean.log": warm_dep + event_line(tests["boolean_props"] | {"fresh": True})
                 + finished,
                 "compile-supplement-bounds.log": warm_dep + event_line(tests[crate] | {"fresh": True}) + finished}
        policy = {"source": {"revision": eligibility.SOURCE, "tree": eligibility.TREE, "lockSha256": eligibility.LOCK},
                  "dependencyContexts": {self.target: normalized_closure(metadata)[1]},
                  "targets": {self.target: {"doc-all": {"suites": 1, "cases": 1, "sha256": inventory_digest(
                      {crate: ["engine/src/lib.rs - sample (line 1)"]})}}}}
        return paths, tools, files, policy, warm_dep

    def test_collector_uses_clean_isolated_roots_and_seals_only_after_capture_and_replay(self):
        with TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            workspace, temp = root / "controller", root / "temp"
            paths, tools, files, policy, _ = self.fixture(str(workspace), str(temp))
            source = Path(paths["source"])
            output = temp / "platform-compile-sample"
            source.mkdir(parents=True)
            temp.mkdir()
            env = self.controller_env() | self.runner | {
                "GITHUB_WORKSPACE": str(workspace), "RUNNER_TEMP": str(temp), "RUSTUP_TOOLCHAIN": "1.99.1",
            }
            responses = {
                ("git", "rev-parse", "HEAD"): self.context["controlSha"], ("cargo", "--version"): tools["cargo"],
                **{("rustup", "which", "--toolchain", "1.99.1", tool): paths[tool] for tool in ("rustc", "rustdoc")},
                **{(paths[tool], "-vV"): tools[tool] for tool in ("rustc", "rustdoc")},
            }
            captured = []
            values = {}
            stages = {tuple(command): name for name, command in self.sample.sample_commands(self.target).items()}

            def bounded(command, *, stdout, stderr, limit, cwd, env):
                self.assertFalse((output / "sample.json").exists())
                name = stages[tuple(command)]
                self.assertEqual((cwd, env["RUSTC"], env["RUSTDOC"]), (source, paths["rustc"], paths["rustdoc"]))
                self.assertEqual((env["CARGO_HOME"], env["CARGO_TARGET_DIR"]), (paths["cargoHome"], paths["target"]))
                self.assertEqual(env["CARGO_NET_OFFLINE"], "false" if name == "fetch.log" else "true")
                self.assertEqual(limit, eligibility.EVIDENCE_LIMIT - sum(map(len, values.values())))
                if name == "fetch.log":
                    self.assertEqual(list(Path(env["CARGO_HOME"]).iterdir()), [])
                    self.assertEqual(list(Path(env["CARGO_TARGET_DIR"]).iterdir()), [])
                stdout.write(files[name])
                result = {name: files[name]}
                if name == "metadata.json":
                    stderr.write(files["metadata.stderr.log"])
                    result["metadata.stderr.log"] = files["metadata.stderr.log"]
                values.update(result)
                captured.append(name)
                return 0

            with (
                patch.object(self.sample, "__file__", str(workspace / "scripts/collect_compile_evidence_sample.py")),
                patch.object(self.sample, "read_policy", return_value=(policy, self.pin)),
                patch.object(self.sample, "source_facts", return_value=(eligibility.SOURCE, eligibility.TREE,
                                                                        eligibility.LOCK, "")) as check_source_facts,
                patch.object(self.sample, "query", side_effect=lambda cwd, *argv: responses[argv]),
                patch.object(self.sample.platform, "freedesktop_os_release",
                             return_value={"ID": "ubuntu", "VERSION_ID": "22.04"}),
                patch.object(self.sample.platform, "system", return_value="Linux"),
                patch.object(eligibility, "run_bounded", side_effect=bounded),
                patch("builtins.print"),
            ):
                with self.assertRaisesRegex(eligibility.EligibilityError, "unexpected compiler"):
                    self.sample.collect(source, output, self.target, env | {"RUSTDOC": "/alternate/rustdoc"})
                self.assertFalse(output.exists())
                self.sample.collect(source, output, self.target, env)
                self.assertEqual(check_source_facts.call_args.args, (source,))
            self.assertEqual(captured, ["fetch.log", "metadata.json", "compile-native.log", "doc-all.log",
                                        "compile-supplement-boolean.log", "compile-supplement-bounds.log"])
            self.assertEqual({p.name for p in output.iterdir()}, set(files) | {"sample.json"})

    @staticmethod
    def zip_sample(record, files):
        buf = BytesIO()
        with ZipFile(buf, "w") as zipfile:
            for name, contents in files.items():
                zipfile.writestr(name, contents)
            zipfile.writestr("sample.json", json.dumps(record))
        return buf.getvalue()

    def test_archive_recomputes_each_member_and_compile_selection_digest(self):
        paths, tools, files, policy, _ = self.fixture()
        record = self.sample.sample_record(self.context, policy, self.pin, self.target, self.runner, tools, paths, files)
        self.assertEqual(record["kind"], "platform-compile-sample")
        self.assertNotIn("conclusion", record)
        self.assertEqual(record["files"], {name: sha256(raw).hexdigest() for name, raw in files.items()})
        selected = record["measured"]["compileSelections"]
        self.assertEqual([(row["stage"], row["units"], row["reused"]) for row in selected], [
            ("compile-native.log", 33, 0), ("doc-all.log", 2, 2),
            ("compile-supplement-boolean.log", 2, 2), ("compile-supplement-bounds.log", 2, 2),
        ])
        self.assertEqual(len({row["sha256"] for row in selected}), 4)
        self.assertEqual(self.sample.verify_sample(self.zip_sample(record, files), self.context, policy, self.pin,
                                                   self.target), record)
        for changed_record, members, reason in (
            (record, files | {"fetch.log": b"substituted"}, "member digest"),
            (record, files | {"native-results.log": b"substituted"}, "membership"),
            (record | {"measured": {}}, files, "record does not match"),
            (record | {"controlSha": "z" * 40}, files, "record does not match"),
            (record | {"runAttempt": True}, files, "record does not match"),
        ):
            with self.subTest(reason=reason), self.assertRaisesRegex(eligibility.EligibilityError, reason):
                self.sample.verify_sample(self.zip_sample(changed_record, members), self.context, policy, self.pin,
                                          self.target)

    def test_archive_rejects_same_attempt_stage_substitution_with_consistent_digests(self):
        paths, tools, files, policy, _ = self.fixture()
        record = self.sample.sample_record(self.context, policy, self.pin, self.target, self.runner, tools, paths, files)
        summaries = record["measured"]["compileSelections"]
        boolean, bounds = summaries[2:]
        invalid = files | {boolean["stage"]: files[bounds["stage"]]}
        forged = record | {"files": {name: sha256(raw).hexdigest() for name, raw in invalid.items()},
                           "measured": record["measured"] | {
                               "compileSelections": [*summaries[:2], bounds | {"stage": boolean["stage"]}, bounds]}}
        with self.assertRaisesRegex(ValueError, "compile-supplement-boolean.log.*compiled test suites"):
            self.sample.verify_sample(self.zip_sample(forged, invalid), self.context, policy, self.pin, self.target)

    def test_archive_rejects_process_and_test_output_outside_the_command_scope(self):
        paths, tools, files, policy, _ = self.fixture()
        record = self.sample.sample_record(self.context, policy, self.pin, self.target, self.runner, tools, paths, files)
        doc_line = next(line for line in files["doc-all.log"].splitlines(keepends=True) if b"Running `" in line)
        for stage, tail, reason in (
            ("compile-native.log", doc_line, "rustdoc"),
            ("doc-all.log", doc_line.rstrip(b"\n") + b"  \n", "process invocation"),
            ("compile-supplement-boolean.log", b"     Running `/tmp/extra-test --quiet`\n", "process"),
            ("compile-supplement-bounds.log", b"  test result: ok. 1 passed; 0 failed\n", "test output"),
            ("fetch.log", b"  running 1 test\n", "test output"),
            ("metadata.stderr.log", b"test unexpected ... ok\n", "test output"),
            ("compile-native.log", b"unexpected::case: test\n1 test, 0 benchmarks\n", "listing"),
            ("doc-all.log", b"unexpected::case: benchmark\n", "listing"),
            ("doc-all.log", b"  test result: ok. 1 passed; 0 failed\n", "test output"),
            ("doc-all.log", b'{"type":"test","event":"ok","name":"unexpected"}\n', "test output"),
        ):
            invalid = files | {stage: files[stage] + tail}
            forged = record | {"files": {name: sha256(raw).hexdigest() for name, raw in invalid.items()}}
            with self.subTest(stage=stage, tail=tail), self.assertRaisesRegex(ValueError, reason):
                self.sample.verify_sample(self.zip_sample(forged, invalid), self.context, policy, self.pin, self.target)

    def test_native_replay_requires_exact_suite_set_not_just_a_valid_build(self):
        paths, _, files, policy, _ = self.fixture()
        stage = "compile-native.log"
        omitted = files[stage].splitlines(keepends=True)
        self.assertEqual(sum(b"synthetic_rim_regressions" in line for line in omitted), 2)
        missing = b"".join(line for line in omitted if b"synthetic_rim_regressions" not in line)
        with self.assertRaisesRegex(ValueError, "compile-native.log.*compiled test suites"):
            self.sample.reconcile_sample(policy, self.target, paths, files | {stage: missing})

    def test_supplement_replay_binds_suite_to_its_workspace_package(self):
        paths, _, files, policy, _ = self.fixture()
        metadata = files["metadata.json"].replace(b'"name": "solidcraft-kernel"', b'"name": "wrong-package"')
        forged_policy = policy | {"dependencyContexts": {self.target: normalized_closure(metadata)[1]}}
        with self.assertRaisesRegex(ValueError, "compile-supplement-boolean.log.*package"):
            self.sample.reconcile_sample(forged_policy, self.target, paths, files | {"metadata.json": metadata})

    def test_raw_replay_rejects_artifact_mismatch_missing_warm_dependency_and_other_doc_list(self):
        paths, tools, files, policy, warm_dep = self.fixture()
        for stage, changed, reason in (
            ("compile-native.log", files["compile-native.log"].replace(
                b'"manifest_path": "/runner/work/platform/platform/', b'"manifest_path": "/alternate/'), "manifest"),
            ("compile-supplement-bounds.log", files["compile-supplement-bounds.log"].replace(warm_dep, b""), "extern"),
            ("doc-all.log", files["doc-all.log"].replace(b"--test-args --list", b"--test-args --ignored"), "selection"),
            ("doc-all.log", files["doc-all.log"].replace(b"- sample (line 1)", b"- sample (line 2)"), "inventory"),
            ("compile-native.log", files["compile-native.log"] +
             b"   Running unittests src/lib.rs (/tmp/solidcraft_engine-0123456789abcdef)\n", "executed binaries"),
        ):
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                self.sample.sample_record(self.context, policy, self.pin, self.target, self.runner, tools, paths,
                                          files | {stage: changed})
        with self.assertRaisesRegex(eligibility.EligibilityError, "closure"):
            self.sample.sample_record(self.context, policy | {"dependencyContexts": {self.target: "other"}},
                                      self.pin, self.target, self.runner, tools, paths, files)
