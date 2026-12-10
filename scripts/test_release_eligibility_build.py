"""Validate shared Cargo and rustdoc compile evidence."""

import json
import unittest

from release_eligibility import EligibilityError, check_build_environment
import release_eligibility_build
from release_eligibility_build import (
    BuildEvidenceError, compiled_test_units, normalized_closure, rustdoc_units,
)


TARGET = "x86_64-unknown-linux-gnu"
PACKAGE = "path+file:///candidate/geom#solidcraft-geom@0.1.3"
CI_PROFILE = {"test": True, "opt_level": "1", "debuginfo": "line-tables-only",
              "debug_assertions": False, "overflow_checks": True}


def metadata(package=PACKAGE, features=None):
    return json.dumps({
        "version": 1, "workspace_members": [package],
        "packages": [{"id": package, "name": "solidcraft-geom", "version": "0.1.3", "source": None,
                      "manifest_path": "/candidate/geom/Cargo.toml"}],
        "resolve": {"nodes": [{"id": package, "features": features or [], "deps": []}]},
    }).encode()


def compile_log(*, fresh=False, features=None, with_rustc=True):
    cargo_event = {
        "reason": "compiler-artifact", "package_id": PACKAGE,
        "target": {"name": "solidcraft_geom", "kind": ["lib"], "src_path": "/candidate/geom/src/lib.rs"},
        "profile": CI_PROFILE, "features": features or [], "fresh": fresh,
        "executable": "/build/deps/solidcraft_geom-0123456789abcdef",
        "filenames": ["/build/deps/solidcraft_geom-0123456789abcdef"],
    }
    lines = ["     Running `rustc --crate-name solidcraft_geom crates/geom/src/lib.rs --test "
             "-C opt-level=1 -C debuginfo=line-tables-only -C overflow-checks=on --target " + TARGET + "`"] if with_rustc else []
    lines.extend((json.dumps(cargo_event), '{"reason":"build-finished","success":true}'))
    return "\n".join(lines).encode()


NATIVE_DEPS = f"/build/{TARGET}/ci/deps"
PINNED_RUSTC = "/toolchain/bin/rustc"
WINDOWS_RUSTC = r"C:\Program Files\Rust\bin\rustc.exe"
SUFFIX = "-0123456789abcdef"
GEOM_OUTPUTS = [f"{NATIVE_DEPS}/libsolidcraft_geom{SUFFIX}.{ext}" for ext in ("rmeta", "rlib")]
PEER_OUTPUT = f"{NATIVE_DEPS}/libpeer-fedcba9876543210.rlib"


def unit_event(name="solidcraft_geom", *, source="/candidate/geom/src/lib.rs", outputs=GEOM_OUTPUTS,
               kind="lib", fresh=False, package=PACKAGE):
    return {
        "reason": "compiler-artifact", "package_id": package, "manifest_path": "/candidate/geom/Cargo.toml",
        "target": {"name": name, "kind": [kind], "crate_types": ["bin" if kind in ("custom-build", "test") else kind],
                   "src_path": source, "edition": "2024", "doc": True, "doctest": True, "test": True},
        "profile": {**CI_PROFILE, "test": False}, "features": [], "filenames": outputs,
        "executable": None, "fresh": fresh,
    }


def unit_command(name="solidcraft_geom", *, source="geom/src/lib.rs", out=NATIVE_DEPS,
                 suffix=SUFFIX, target=TARGET, extern=""):
    return (f"{PINNED_RUSTC} --crate-name {name} --edition=2024 {source} --emit=dep-info,metadata,link "
            f"-C extra-filename={suffix} --out-dir {out}" + (f" --target {target}" if target else "")
            + (f" --extern {extern}" if extern else ""))


def unit_log(*rows):
    lines = [json.dumps(row) if isinstance(row, dict) else f"     Running `{row}`" for row in rows]
    return "\n".join([*lines, '{"reason":"build-finished","success":true}']).encode()


class CompileObservationTests(unittest.TestCase):
    def observe(self, *rows, earlier=None, target=TARGET, workspace="/candidate"):
        windows = target.endswith("-windows-msvc")
        return release_eligibility_build.observe_compile_units(
            unit_log(*rows), self.packages, target, earlier=earlier, workspace_root=workspace,
            target_root=r"D:\Build Space" if windows else "/build",
            rustc_path=WINDOWS_RUSTC if windows else PINNED_RUSTC,
        )

    def setUp(self):
        self.packages, _ = normalized_closure(metadata())

    def test_cold_records_sorted_paths_event_and_decoded_argv(self):
        event, command = unit_event(), unit_command()
        event["features"] = ["first"]
        self.packages[PACKAGE]["features"] = ["first"]
        expected = {
            (f"{NATIVE_DEPS}/libsolidcraft_geom{SUFFIX}.rlib", f"{NATIVE_DEPS}/libsolidcraft_geom{SUFFIX}.rmeta"): {
                "event": {key: value for key, value in event.items() if key != "fresh"},
                "argv": ["--crate-name", "solidcraft_geom", "--edition=2024", "geom/src/lib.rs",
                         "--emit=dep-info,metadata,link", "-C", f"extra-filename={SUFFIX}",
                         "--out-dir", NATIVE_DEPS, "--target", TARGET],
            },
        }
        self.assertEqual(self.observe(command, event), expected)

    def test_fresh_replays_the_identical_registry_entry_only(self):
        event = unit_event()
        earlier = self.observe(unit_command(), event)
        self.assertEqual(self.observe({**event, "fresh": True}, earlier=earlier), earlier)
        for profile in ({**event["profile"], "opt_level": "3"}, {**event["profile"], "test": 0}):
            with self.subTest(profile=profile), self.assertRaises(BuildEvidenceError):
                self.observe({**event, "fresh": True, "profile": profile}, earlier=earlier)
        with self.assertRaises(BuildEvidenceError):
            self.observe({**event, "fresh": "true"}, earlier=earlier)

    def test_rejects_missing_or_duplicate_compile_evidence(self):
        event, command = unit_event(), unit_command()
        for rows, diagnostic in (
            ((command,), "orphan"),
            ((event,), "no matching"),
            ((command, command, event), "multiple matching"),
            ((command, event, event), "overlap"),
            ((command, f"{PINNED_RUSTC} @args", event), "unsupported"),
            ((), "no compiler artifacts"),
        ):
            with self.subTest(rows=rows), self.assertRaisesRegex(BuildEvidenceError, diagnostic):
                self.observe(*rows)

    def test_compiler_name_as_an_absolute_wrapper_argument_does_not_count(self):
        with self.assertRaisesRegex(BuildEvidenceError, "unpinned rustc"):
            self.observe("/tools/wrapper " + unit_command(), unit_event())

    def test_extra_unpinned_rustc_is_rejected_even_when_the_pinned_invocation_matches(self):
        command = unit_command()
        for unpinned in ("/other/bin/rustc", "rustc", "./rustc", "tools/bin/rustc",
                         "/opt/Rust Install/bin/rustc"):
            with self.subTest(unpinned=unpinned), self.assertRaisesRegex(BuildEvidenceError, "unpinned rustc"):
                self.observe(command, unit_event(), command.replace(PINNED_RUSTC, unpinned, 1))

    def test_response_file_after_valid_rustc_options_is_rejected(self):
        for response in ("@args", "'@another args.txt'"):
            with self.subTest(response=response), self.assertRaises(BuildEvidenceError):
                self.observe(f"{unit_command()} {response}", unit_event())

    def test_linux_double_slash_root_does_not_hide_an_overlapping_output(self):
        path = GEOM_OUTPUTS[0]
        with self.assertRaisesRegex(BuildEvidenceError, "overlap"):
            self.observe(unit_command(), unit_event(outputs=[path]),
                         unit_command(out="/" + NATIVE_DEPS), unit_event(outputs=["/" + path]))

    def test_other_target_and_outside_root_are_not_host_placements(self):
        for directory in ("/build/aarch64-apple-darwin/ci/deps", "/another/ci/deps"):
            output = f"{directory}/libsolidcraft_geom{SUFFIX}.rlib"
            with self.subTest(directory=directory), self.assertRaises(BuildEvidenceError):
                self.observe(unit_command(out=directory, target=None), unit_event(outputs=[output]))

    def test_native_output_requires_a_supported_exact_ending(self):
        for ending in (".extra.rlib", ".rlib.extra", ".dylib", ".dll", ""):
            output = f"{NATIVE_DEPS}/libsolidcraft_geom{SUFFIX}{ending}"
            with self.subTest(ending=ending), self.assertRaises(BuildEvidenceError):
                self.observe(unit_command(), unit_event(outputs=[output]))

    def test_malformed_artifact_fields_are_rejected_cold_and_cached(self):
        event = unit_event()
        mutations = [
            ("executable", {**event, "executable": True}),
            ("manifest_path", {**event, "manifest_path": None}),
            ("unknown provider field", {**event, "provider_metadata": {"unreviewed": True}}),
            ("missing nullable executable", {name: value for name, value in event.items() if name != "executable"}),
        ]
        for section, replacements in (
            ("target", {"kind": "lib", "crate_types": "lib", "name": 1, "src_path": False, "edition": 2024,
                        "doc": 1, "doctest": 0, "test": 1}),
            ("profile", {"test": 0, "opt_level": 1, "debuginfo": False, "debug_assertions": 1, "overflow_checks": 1}),
        ):
            for name, replacement in replacements.items():
                mutations.append((f"{section}.{name}", {**event, section: {**event[section], name: replacement}}))
        mutations.append(("target.crate_types entry", {**event, "target": {**event["target"], "crate_types": [0]}}))
        for field, changed in mutations:
            with self.subTest(stage="cold", field=field), self.assertRaises(BuildEvidenceError):
                self.observe(unit_command(), changed)
            old = {tuple(sorted(GEOM_OUTPUTS)): {
                "event": {key: value for key, value in changed.items() if key != "fresh"},
                "argv": unit_command().split()[1:],
            }}
            with self.subTest(stage="cached", field=field), self.assertRaises(BuildEvidenceError):
                self.observe({**changed, "fresh": True}, earlier=old)

    def test_retained_profile_type_variants_and_nullable_executable_are_preserved(self):
        lib = unit_event()
        lib["profile"] = {**lib["profile"], "opt_level": "2", "debuginfo": 0}
        executable = f"{NATIVE_DEPS}/suite{SUFFIX}"
        test = unit_event("suite", kind="test", source="/candidate/geom/tests/suite.rs", outputs=[executable])
        test["profile"] = CI_PROFILE
        test["executable"] = executable
        earlier = self.observe(unit_command(), lib,
                               unit_command("suite", source="geom/tests/suite.rs") + " --test", test)
        self.assertEqual(earlier[(executable,)]["event"]["executable"], executable)
        self.assertEqual(self.observe({**lib, "fresh": True}, {**test, "fresh": True}, earlier=earlier), earlier)

    def test_macos_proc_macro_accepts_dylib_but_not_linux_or_windows_outputs(self):
        target = "aarch64-apple-darwin"
        command = unit_command("derive", out="/build/ci/deps", target=None)
        prefix = f"/build/ci/deps/libderive{SUFFIX}"
        macro = unit_event("derive", kind="proc-macro", outputs=[prefix + ".dylib"])
        self.assertEqual(list(self.observe(command, macro, target=target)), [(prefix + ".dylib",)])
        for ending in (".so", ".dll", ".extra.dylib"):
            with self.subTest(ending=ending), self.assertRaises(BuildEvidenceError):
                self.observe(command, {**macro, "filenames": [prefix + ending]}, target=target)

    def test_rejects_empty_duplicate_or_overlapping_artifact_filenames(self):
        for outputs, diagnostic in (([], "no output"), ([GEOM_OUTPUTS[0], GEOM_OUTPUTS[0]], "overlap"),
                                    ([GEOM_OUTPUTS[0], f"{NATIVE_DEPS}/./" + GEOM_OUTPUTS[0].rsplit("/", 1)[1]],
                                     "overlap")):
            with self.subTest(outputs=outputs), self.assertRaisesRegex(BuildEvidenceError, diagnostic):
                self.observe(unit_event(outputs=outputs))
        with self.assertRaisesRegex(BuildEvidenceError, "overlap"):
            self.observe(unit_event(), unit_event(outputs=[GEOM_OUTPUTS[0]]))

    def test_one_invocation_cannot_satisfy_two_disjoint_artifact_events(self):
        with self.assertRaisesRegex(BuildEvidenceError, "matched multiple"):
            self.observe(unit_command(), *(unit_event(outputs=[path]) for path in GEOM_OUTPUTS))

    def test_native_join_requires_source_directory_target_and_actual_filename_suffix(self):
        for command in (
            unit_command(name="other"),
            unit_command(source="other/src/lib.rs"),
            unit_command(out=NATIVE_DEPS.replace("/build/", "/different/")),
            unit_command(target=None),
            unit_command(target="aarch64-apple-darwin"),
            unit_command().replace(f"--target {TARGET}", f"--target {TARGET} --target {TARGET}"),
            unit_command(suffix="-fedcba9876543210"),
            unit_command() + f" -C extra-filename={SUFFIX}",
        ):
            with self.subTest(command=command), self.assertRaises(BuildEvidenceError):
                self.observe(command, unit_event())
        with self.assertRaises(BuildEvidenceError):
            bad_output = f"{NATIVE_DEPS}/libsolidcraft_geom{SUFFIX}0.rlib"
            self.observe(unit_command(), unit_event(outputs=[GEOM_OUTPUTS[0], bad_output]))

    def test_source_and_output_directory_are_compared_as_normalized_runner_paths(self):
        normal = self.observe(unit_command(), unit_event())
        via_dot_paths = self.observe(unit_command(source="geom/src/../src/lib.rs", out=NATIVE_DEPS + "/."),
                                     unit_event())
        self.assertEqual(list(normal), list(via_dot_paths))

    def test_fresh_extern_must_be_in_the_current_selection(self):
        peer = unit_event("peer", source="/candidate/geom/src/peer.rs", outputs=[PEER_OUTPUT])
        command = unit_command("peer", source="geom/src/peer.rs", suffix="-fedcba9876543210")
        geom = unit_event()
        earlier = self.observe(command, peer, unit_command(extern=f"peer={PEER_OUTPUT}"), geom)
        fresh_geom, fresh_peer = ({**event, "fresh": True} for event in (geom, peer))
        self.assertEqual(self.observe(fresh_geom, fresh_peer, earlier=earlier), earlier)
        with self.assertRaisesRegex(BuildEvidenceError, "extern is missing"):
            self.observe(fresh_geom, earlier=earlier)
        self.assertEqual(list(self.observe(fresh_peer, earlier=earlier)), [(PEER_OUTPUT,)])

    def test_fresh_output_from_an_unrelated_directory_is_not_previously_measured(self):
        earlier = self.observe(unit_command(), unit_event())
        with self.assertRaisesRegex(BuildEvidenceError, "compile output placement"):
            self.observe(unit_event(outputs=[p.replace("/build/", "/other/") for p in GEOM_OUTPUTS], fresh=True),
                         earlier=earlier)

    def test_host_proc_macro_build_script_and_host_dependency_use_host_placement(self):
        macro = unit_event("derive", source="/candidate/geom/src/lib.rs", kind="proc-macro",
                           outputs=[f"/build/ci/deps/libderive{SUFFIX}.so"])
        macro_cmd = unit_command("derive", out="/build/ci/deps", target=None)
        host_dep = unit_event("peer", source="/candidate/geom/src/peer.rs",
                              outputs=[f"/build/ci/deps/libpeer{SUFFIX}.rlib"])
        peer_cmd = unit_command("peer", source="geom/src/peer.rs", out="/build/ci/deps", target=None)
        script_dir = f"/build/ci/build/geom{SUFFIX}"
        script = unit_event("build-script-build", source="/registry/geom/build.rs", kind="custom-build",
                            outputs=[f"{script_dir}/build-script-build"])
        script_cmd = unit_command("build_script_build", source="/registry/geom/build.rs", out=script_dir,
                                  target=None)
        measured = self.observe(macro_cmd, peer_cmd, script_cmd, macro, host_dep, script)
        self.assertEqual(measured[(f"{script_dir}/build-script-build",)]["argv"][1], "build_script_build")
        self.assertEqual(len(measured), 3)
        for command, artifact in ((macro_cmd + f" --target {TARGET}", macro),
                                  (script_cmd.replace(script_dir, script_dir + "0"), script),
                                  (script_cmd.replace("/registry/geom/build.rs", "/other/geom/build.rs"), script),
                                  (script_cmd.replace("build_script_build", "other_script"), script),
                                  (script_cmd, {**script, "filenames": [f"{script_dir}/other-build"]})):
            with self.subTest(command=command, artifact=artifact), self.assertRaises(BuildEvidenceError):
                self.observe(command, artifact)

    def test_msvc_build_script_allows_only_its_executable_and_optional_pdb(self):
        target = "x86_64-pc-windows-msvc"
        directory = fr"D:\Build Space\ci\build\proc-macro2{SUFFIX}"
        exe = fr"{directory}\build-script-build.exe"
        pdb = fr"{directory}\build_script_build.pdb"
        event = unit_event("build-script-build", source=r"C:\Candidate\geom\build.rs", kind="custom-build",
                           outputs=[exe, pdb])
        command = (r'C:\Program Files\Rust\bin\rustc.exe --crate-name build_script_build --edition=2024 '
                   fr'geom\build.rs -C extra-filename={SUFFIX} --out-dir "{directory}"')
        self.assertEqual(len(self.observe(command, event, target=target, workspace="C:/Candidate")), 1)
        for files in ([pdb], [exe, fr"{directory}\unrelated.pdb"]):
            with self.subTest(files=files), self.assertRaises(BuildEvidenceError):
                self.observe(command, event | {"filenames": files}, target=target, workspace="C:/Candidate")

    def test_windows_runner_paths_keep_drives_and_require_the_same_output_directory(self):
        target = "x86_64-pc-windows-msvc"
        deps = fr"D:\Build Space\{target}\ci\deps"
        output = fr"{deps}\libsolidcraft_geom{SUFFIX}.rlib"
        event = unit_event(source=r"C:\Candidate\geom\src\lib.rs", outputs=[output])
        command = (r'C:\Program Files\Rust\bin\rustc.exe --crate-name solidcraft_geom --edition=2024 '
                   fr'geom\src\lib.rs -C extra-filename={SUFFIX} --out-dir "{deps}" --target {target}')
        observed = self.observe(command, event, target=target, workspace="C:/Candidate")
        self.assertEqual(list(observed), [(f"D:/Build Space/{target}/ci/deps/libsolidcraft_geom{SUFFIX}.rlib",)])
        self.assertEqual(next(iter(observed.values()))["event"]["filenames"], [output])
        with self.assertRaises(BuildEvidenceError):
            self.observe(command.replace("D:", "E:"), event, target=target, workspace="C:/Candidate")
        with self.assertRaisesRegex(BuildEvidenceError, "unpinned rustc"):
            self.observe(r"E:\tools\wrapper.exe " + command, event, target=target, workspace="C:/Candidate")

    def test_windows_wrapper_followed_by_relative_compiler_path_does_not_count(self):
        target = "x86_64-pc-windows-msvc"
        deps = fr"D:\Build Space\{target}\ci\deps"
        event = unit_event(source=r"C:\Candidate\geom\src\lib.rs",
                           outputs=[fr"{deps}\libsolidcraft_geom{SUFFIX}.rlib"])
        args = (r'--crate-name solidcraft_geom --edition=2024 geom\src\lib.rs '
                fr'-C extra-filename={SUFFIX} --out-dir "{deps}" --target {target}')
        for program in (r"C:\Tools\wrapper.exe rustc.exe", r"C:\Tools\wrapper.exe .\rustc.exe",
                        r"C:\Unpinned\rustc.exe", "rustc.exe"):
            with self.subTest(program=program), self.assertRaisesRegex(BuildEvidenceError, "no matching|unpinned rustc"):
                self.observe(f"{program} {args}", event, target=target, workspace="C:/Candidate")

    def test_windows_artifact_aliases_do_not_add_outputs(self):
        target = "x86_64-pc-windows-msvc"
        deps = fr"D:\Build Space\{target}\ci\deps"
        output = fr"{deps}\libsolidcraft_geom{SUFFIX}.rlib"
        command = (r'C:\Program Files\Rust\bin\rustc.exe --crate-name solidcraft_geom --edition=2024 '
                   fr'geom\src\lib.rs -C extra-filename={SUFFIX} --out-dir "{deps}" --target {target}')
        for alias in (output + ".", output + " ", output.lower().replace("\\", "/")):
            event = unit_event(source=r"C:\Candidate\geom\src\lib.rs", outputs=[output, alias])
            with self.subTest(alias=alias), self.assertRaises(BuildEvidenceError):
                self.observe(command, event, target=target, workspace="C:/Candidate")

    def test_windows_proc_macro_accepts_named_import_library_not_unknown_extension(self):
        target = "x86_64-pc-windows-msvc"
        prefix = fr"D:\Build Space\ci\deps\derive{SUFFIX}"
        outputs = [prefix + ending for ending in (".dll", ".dll.lib", ".pdb")]
        event = unit_event("derive", kind="proc-macro", source=r"C:\Candidate\geom\src\lib.rs", outputs=outputs)
        command = (r'C:\Program Files\Rust\bin\rustc.exe --crate-name derive --edition=2024 '
                   fr'geom\src\lib.rs -C extra-filename={SUFFIX} --out-dir "D:\Build Space\ci\deps"')
        measured = self.observe(command, event, target=target, workspace="C:/Candidate")
        self.assertEqual(list(measured), [tuple(path.replace("\\", "/") for path in outputs)])
        with self.assertRaises(BuildEvidenceError):
            self.observe(command, {**event, "filenames": [prefix + ".dll.extra.lib"]},
                         target=target, workspace="C:/Candidate")


class BuildEvidenceTests(unittest.TestCase):
    def test_closure_normalizes_only_workspace_path_and_keeps_effective_features(self):
        _, before = normalized_closure(metadata())
        _, moved = normalized_closure(metadata(PACKAGE.replace("/candidate", "/other-checkout")))
        _, changed = normalized_closure(metadata(features=["optional"]))
        self.assertEqual(before, moved)
        self.assertNotEqual(before, changed)
        with self.assertRaises(BuildEvidenceError):
            normalized_closure(b'{"version":1,"packages":[],"workspace_members":[],"resolve":null}')

    def test_fresh_supplement_must_match_a_previously_observed_test_unit(self):
        packages, _ = normalized_closure(metadata())
        suites = {"solidcraft_geom [src/lib.rs]"}
        compiled = compiled_test_units(compile_log(), packages, TARGET)
        self.assertEqual(set(compiled), suites)
        fresh = compile_log(fresh=True, with_rustc=False)
        self.assertEqual(compiled_test_units(fresh, packages, TARGET, previously=compiled), compiled)
        for raw in (b"fixture", compile_log(with_rustc=False), compile_log(features=["unexpected"]),
                    fresh.replace(b"0123456789abcdef", b"fedcba9876543210")):
            with self.subTest(raw=raw), self.assertRaises(BuildEvidenceError):
                compiled_test_units(raw, packages, TARGET, previously=compiled)

    def test_doctest_context_requires_real_rustdoc_invocation_on_the_target(self):
        invocation = (f"     Running `rustdoc --crate-type lib --crate-name solidcraft_geom "
                      f"--test crates/geom/src/lib.rs --target {TARGET} --test-args --list`\n")
        raw = ('{"reason":"build-finished","success":true}\n   Doc-tests solidcraft_geom\n' + invocation).encode()
        self.assertEqual(rustdoc_units(raw, TARGET, {"solidcraft_geom"}, test_args=("--list",)).keys(),
                         {"solidcraft_geom"})
        for bad in (b"fixture", raw.replace(TARGET.encode(), b"aarch64-apple-darwin"),
                    raw.replace(invocation.encode(), b""),
                    raw.replace(b"--list`", b"--list --cfg unreviewed`"),
                    raw.replace(b"--list`", b"--list --test-args --skip --test-args a_case`")):
            with self.assertRaises(BuildEvidenceError):
                rustdoc_units(bad, TARGET, {"solidcraft_geom"}, test_args=("--list",))

    def test_proc_macro_doctest_has_host_unit_without_target_option(self):
        raw = (b'{"reason":"build-finished","success":true}\n'
               b'Doc-tests solidcraft_derive\n'
               b'     Running `rustdoc --crate-type proc-macro --crate-name solidcraft_derive '
               b'--test crates/derive/src/lib.rs --test-args --list`\n')
        self.assertEqual(rustdoc_units(raw, TARGET, {"solidcraft_derive"}, test_args=("--list",)).keys(),
                         {"solidcraft_derive"})
        for altered in (raw.replace(b"proc-macro", b"lib"),
                        raw.replace(b"--list`", f"--list --target {TARGET}`".encode()),
                        raw.replace(b"proc-macro", b"proc-macro --crate-type proc-macro")):
            with self.subTest(altered=altered), self.assertRaises(BuildEvidenceError):
                rustdoc_units(altered, TARGET, {"solidcraft_derive"}, test_args=("--list",))

    def test_native_test_requires_the_reviewed_effective_profile(self):
        packages, _ = normalized_closure(metadata())
        raw = compile_log().replace(b'"opt_level": "1"', b'"opt_level": "3"')
        with self.assertRaises(BuildEvidenceError):
            compiled_test_units(raw, packages, TARGET)

    def test_executed_test_path_must_be_the_measured_executable(self):
        packages, _ = normalized_closure(metadata())
        compiled = release_eligibility_build.test_units(compile_log(), packages, TARGET, {"solidcraft_geom [src/lib.rs]"})
        raw = b"     Running unittests src/lib.rs (/build/deps/solidcraft_geom-0123456789abcdef)\n"
        release_eligibility_build.verify_executed_binaries(raw, compiled)
        with self.assertRaises(BuildEvidenceError):
            release_eligibility_build.verify_executed_binaries(raw.replace(b"/build/", b"/other/"), compiled)

    def test_collector_rejects_inherited_cargo_and_compiler_overrides(self):
        check_build_environment({"PATH": "/usr/bin", "RUSTUP_TOOLCHAIN": "1.99.1",
                                 "CARGO_HOME": "/overwritten-by-collector"})
        for key, value in {
            "CARGO_BUILD_RUSTFLAGS": "-Copt-level=3", "RUSTDOCFLAGS": "--cfg unreviewed",
            "CARGO_BUILD_RUSTDOCFLAGS": "--cfg unreviewed", "CARGO_ENCODED_RUSTDOCFLAGS": "",
            "cargo_build_rustc_wrapper": "/unreviewed", "CARGO_INCREMENTAL": "1",
        }.items():
            with self.subTest(key=key), self.assertRaises(EligibilityError):
                check_build_environment({key: value})

    def test_compiler_arguments_decode_cargo_windows_display(self):
        command = (r'C:\Program Files\Rust\bin\rustc.exe --crate-name solidcraft_geom '
                   r'--cfg "feature=\"exact\"" --out-dir "C:\Build Space\\"')
        self.assertEqual(
            release_eligibility_build.compiler_argv(command, "rustc", "x86_64-pc-windows-msvc"),
            ["--crate-name", "solidcraft_geom", "--cfg", 'feature="exact"', "--out-dir", "C:\\Build Space\\"],
        )

    def test_native_test_does_not_accept_a_second_target_setting(self):
        packages, _ = normalized_closure(metadata())
        raw = compile_log().replace(TARGET.encode() + b"`", TARGET.encode() + b" --target aarch64-apple-darwin`")
        with self.assertRaises(BuildEvidenceError):
            compiled_test_units(raw, packages, TARGET)

    def test_build_command_must_start_with_the_compiler_not_encode_it_as_an_argument(self):
        packages, _ = normalized_closure(metadata())
        raw = compile_log().replace(b"Running `rustc", b"Running `echo rustc")
        with self.assertRaises(BuildEvidenceError):
            compiled_test_units(raw, packages, TARGET)

    def test_fresh_compiler_externs_require_dependency_artifacts_in_this_selection(self):
        packages, _ = normalized_closure(metadata())
        dependency = "registry+https://example.invalid/index#peer@1.0.0"
        packages[dependency] = {"package": ["registry+https://example.invalid/index", "peer", "1.0.0"],
                                "features": [], "manifest": "/registry/peer/Cargo.toml"}
        event = {"reason": "compiler-artifact", "package_id": dependency, "features": [],
                 "profile": {"test": False}, "filenames": ["/build/deps/libpeer.rlib"]}
        raw = compile_log().replace(b"`\n{", b" --extern peer=/build/deps/libpeer.rlib`\n{")
        self.assertEqual(set(compiled_test_units(json.dumps(event).encode() + b"\n" + raw, packages, TARGET)),
                         {"solidcraft_geom [src/lib.rs]"})
        with self.assertRaises(BuildEvidenceError):
            compiled_test_units(raw, packages, TARGET)

    def test_native_test_codegen_does_not_override_profile(self):
        packages, _ = normalized_closure(metadata())
        for suffix in (b"-Copt-level=3", b"-C opt-level=3", b"--codegen=opt-level=3", b"-Cdebug-assertions=on"):
            with self.subTest(suffix=suffix), self.assertRaises(BuildEvidenceError):
                raw = compile_log().replace(b"`\n{", b" " + suffix + b"`\n{")
                compiled_test_units(raw, packages, TARGET)
