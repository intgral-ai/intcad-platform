"""Validate actual Cargo and rustdoc build evidence before trusting outcomes."""

import json
import unittest

from release_eligibility import EligibilityError, check_build_environment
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
    }
    lines = ["     Running `rustc --crate-name solidcraft_geom crates/geom/src/lib.rs --test --target " + TARGET + "`"] if with_rustc else []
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
        invocation = f"     Running `rustdoc --crate-name solidcraft_geom --test crates/geom/src/lib.rs --target {TARGET}`\n"
        raw = ('{"reason":"build-finished","success":true}\n   Doc-tests solidcraft_geom\n' + invocation).encode()
        self.assertEqual(rustdoc_units(raw, TARGET, {"solidcraft_geom"}).keys(), {"solidcraft_geom"})
        for bad in (b"fixture", raw.replace(TARGET.encode(), b"aarch64-apple-darwin"),
                    raw.replace(invocation.encode(), b"")):
            with self.assertRaises(BuildEvidenceError):
                rustdoc_units(bad, TARGET, {"solidcraft_geom"})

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
