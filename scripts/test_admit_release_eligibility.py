"""Test the provider transport and same-attempt qualification boundary."""

from hashlib import sha256
from io import BytesIO
import json
import unittest
from zipfile import ZipFile

from admit_release_eligibility import artifact_transport, verify_archive
from release_eligibility import (
    EligibilityError, RECOVERY_PARENTS, RECOVERY_SUITE, REPO_ID, SUPPLEMENTS, WORKFLOW_REF, commands, read_listings, reconcile,
)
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

    def test_reconciles_actual_archive_members_and_rejects_fabricated_summary(self):
        native = {
            "boolean_props [tests/boolean_props.rs]": ("Running tests/boolean_props.rs (/deps/boolean_props-0123456789abcdef)",
                                                       ["crossing_cylinders_union_moved_far"], []),
            RECOVERY_SUITE: ("Running unittests src/lib.rs (/deps/solidcraft_engine-0123456789abcdef)",
                             ["measure_surface_tests::a_cylinders_bounding_box_is_its_exact_one"], RECOVERY_PARENTS),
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
        raw["native-results.log"] = "".join(result(header, [*ignored, *passed], ignored)
                                              for header, ignored, passed in native.values()).encode()
        raw["doc-all.log"] = raw["doc-ignored.log"] = b"Doc-tests solidcraft_engine\n0 tests, 0 benchmarks\n"
        raw["doc-results.log"] = result("Doc-tests solidcraft_engine", [], []).encode()
        for file, (suite, case, _) in SUPPLEMENTS.items():
            raw[file] = result(native[suite][0], [case], [], 1).encode()
        policy = {"source": {"revision": "fixture"},
                  "targets": {self.target: {stage: {"sha256": inventory_digest(suites), "suites": len(suites),
                                                   "cases": sum(map(len, suites.values()))}
                                            for stage, suites in read_listings(raw.__getitem__).items()}},
                  "ignored": [{"stage": "native-ignored", "suite": suite, "case": case, "targets": "all",
                               "reason": "exact test", "disposition": "required-supplement"}
                              for suite, case, _ in SUPPLEMENTS.values()]}
        pin = "b" * 64
        lane = {"schemaVersion": 1, "kind": "platform-native-regression", "repositoryId": REPO_ID,
                "workflowRef": WORKFLOW_REF, **self.context, "target": self.target, "policySha256": pin,
                "source": policy["source"], "profile": "ci", "conclusion": "success",
                "runner": {"RUNNER_ENVIRONMENT": "github-hosted", "RUNNER_OS": "Linux", "RUNNER_ARCH": "X64",
                           "INVENTORY_RUNNER_LABEL": "ubuntu-22.04", "ImageOS": "ubuntu22", "ImageVersion": "2026.1"},
                "tools": {"rustc": (f"host: {self.target}\nrelease: 1.99.1\n"
                                    "commit-hash: 58cf8f9c35b355199727627d07ae34a4e2846d67"), "cargo": "cargo 1.99.1",
                          "rustdoc": "rustdoc 1.99.1"},
                "commands": commands(self.target), "measured": reconcile(policy, self.target, raw.__getitem__),
                "files": {name: sha256(contents).hexdigest() for name, contents in raw.items()}}
        log = "Image: ubuntu-22.04\nVersion: 2026.1\n" + self.log

        def readback(record):
            blob = BytesIO()
            with ZipFile(blob, "w") as z:
                for name, contents in raw.items():
                    z.writestr(name, contents)
                z.writestr("lane.json", json.dumps(record))
            archive = blob.getvalue()
            meta = self.metadata | {"digest": "sha256:" + sha256(archive).hexdigest(), "size_in_bytes": len(archive)}
            return verify_archive(self.context, policy, pin, self.target, self.job, meta, log, archive)

        self.assertEqual(readback(lane)["conclusion"], "success")
        with self.assertRaisesRegex(EligibilityError, "result evidence differs"):
            readback(lane | {"measured": {"outcomes": {}}})
