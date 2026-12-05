"""Validate actual Cargo and rustdoc build evidence before trusting outcomes."""

import json
import unittest

from release_eligibility import EligibilityError, check_build_environment
import release_eligibility_build
from release_eligibility_build import (
    BuildEvidenceError, normalized_closure, rustdoc_units, test_units, verify_executed_binaries,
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
        compiled = test_units(compile_log(), packages, TARGET, suites)
        self.assertEqual(set(compiled), suites)
        fresh = compile_log(fresh=True, with_rustc=False)
        self.assertEqual(test_units(fresh, packages, TARGET, suites, previously=compiled), compiled)
        for raw in (b"fixture", compile_log(with_rustc=False), compile_log(features=["unexpected"]),
                    fresh.replace(b"0123456789abcdef", b"fedcba9876543210")):
            with self.subTest(raw=raw), self.assertRaises(BuildEvidenceError):
                test_units(raw, packages, TARGET, suites, previously=compiled)

    def test_doctest_context_requires_real_rustdoc_invocation_on_the_target(self):
        invocation = (f"     Running `rustdoc --crate-type lib --crate-name solidcraft_geom "
                      f"--test crates/geom/src/lib.rs --target {TARGET} --test-args --format --test-args pretty`\n")
        raw = ('{"reason":"build-finished","success":true}\n   Doc-tests solidcraft_geom\n' + invocation).encode()
        self.assertEqual(rustdoc_units(raw, TARGET, {"solidcraft_geom"}).keys(), {"solidcraft_geom"})
        for bad in (b"fixture", raw.replace(TARGET.encode(), b"aarch64-apple-darwin"),
                    raw.replace(invocation.encode(), b""),
                    raw.replace(b"pretty`", b"pretty --cfg unreviewed`"),
                    raw.replace(b"pretty`", b"pretty --test-args --skip --test-args a_case`")):
            with self.assertRaises(BuildEvidenceError):
                rustdoc_units(bad, TARGET, {"solidcraft_geom"})

    def test_proc_macro_doctest_has_host_unit_without_target_option(self):
        raw = (b'{"reason":"build-finished","success":true}\n'
               b'Doc-tests solidcraft_derive\n'
               b'     Running `rustdoc --crate-type proc-macro --crate-name solidcraft_derive '
               b'--test crates/derive/src/lib.rs --test-args --format --test-args pretty`\n')
        self.assertEqual(rustdoc_units(raw, TARGET, {"solidcraft_derive"}).keys(), {"solidcraft_derive"})
        for altered in (raw.replace(b"proc-macro", b"lib"),
                        raw.replace(b"pretty`", f"pretty --target {TARGET}`".encode()),
                        raw.replace(b"proc-macro", b"proc-macro --crate-type proc-macro")):
            with self.subTest(altered=altered), self.assertRaises(BuildEvidenceError):
                rustdoc_units(altered, TARGET, {"solidcraft_derive"})

    def test_executed_test_path_must_be_the_measured_executable(self):
        packages, _ = normalized_closure(metadata())
        compiled = test_units(compile_log(), packages, TARGET, {"solidcraft_geom [src/lib.rs]"})
        raw = b"     Running unittests src/lib.rs (/build/deps/solidcraft_geom-0123456789abcdef)\n"
        verify_executed_binaries(raw, compiled)
        with self.assertRaises(BuildEvidenceError):
            verify_executed_binaries(raw.replace(b"/build/", b"/other/"), compiled)

    def test_native_test_requires_the_reviewed_effective_profile(self):
        packages, _ = normalized_closure(metadata())
        raw = compile_log().replace(b'"opt_level": "1"', b'"opt_level": "3"')
        with self.assertRaises(BuildEvidenceError):
            test_units(raw, packages, TARGET, {"solidcraft_geom [src/lib.rs]"})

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
            test_units(raw, packages, TARGET, {"solidcraft_geom [src/lib.rs]"})

    def test_build_command_must_start_with_the_compiler_not_encode_it_as_an_argument(self):
        packages, _ = normalized_closure(metadata())
        raw = compile_log().replace(b"Running `rustc", b"Running `echo rustc")
        with self.assertRaises(BuildEvidenceError):
            test_units(raw, packages, TARGET, {"solidcraft_geom [src/lib.rs]"})

    def test_fresh_compiler_externs_require_dependency_artifacts_in_this_selection(self):
        packages, _ = normalized_closure(metadata())
        dependency = "registry+https://example.invalid/index#peer@1.0.0"
        packages[dependency] = {"package": ["registry+https://example.invalid/index", "peer", "1.0.0"],
                                "features": [], "manifest": "/registry/peer/Cargo.toml"}
        event = {"reason": "compiler-artifact", "package_id": dependency, "features": [],
                 "profile": {"test": False}, "filenames": ["/build/deps/libpeer.rlib"]}
        raw = compile_log().replace(b"`\n{", b" --extern peer=/build/deps/libpeer.rlib`\n{")
        test_units(json.dumps(event).encode() + b"\n" + raw, packages, TARGET, {"solidcraft_geom [src/lib.rs]"})
        with self.assertRaises(BuildEvidenceError):
            test_units(raw, packages, TARGET, {"solidcraft_geom [src/lib.rs]"})

    def test_native_test_codegen_does_not_override_profile(self):
        packages, _ = normalized_closure(metadata())
        for suffix in (b"-Copt-level=3", b"-C opt-level=3", b"--codegen=opt-level=3", b"-Cdebug-assertions=on"):
            with self.subTest(suffix=suffix), self.assertRaises(BuildEvidenceError):
                raw = compile_log().replace(b"`\n{", b" " + suffix + b"`\n{")
                test_units(raw, packages, TARGET, {"solidcraft_geom [src/lib.rs]"})
