"""Exercise canonical per-selection manifests for real closed compile samples."""

from functools import lru_cache
from hashlib import sha256
from io import BytesIO
import json
import os
from pathlib import Path
import random
import re
import unittest
from zipfile import ZipFile

import release_eligibility_manifest as manifest
from release_eligibility_build import normalized_closure


SAMPLE_PATH = os.environ.get("INTCAD_PLATFORM_SAMPLE_DIR")
SAMPLE_DIR = Path(SAMPLE_PATH) if SAMPLE_PATH else None
ARCHIVES = {
    "x86_64-unknown-linux-gnu": "artifact-15965663931.zip",
    "x86_64-pc-windows-msvc": "artifact-15966798682.zip",
    "aarch64-apple-darwin": "artifact-15967140832.zip",
}
# Digests derived from the complete same-attempt hosted sample (run 47596538344/1).
# Windows and macOS archives are observed hosted samples, not qualification evidence.
EXPECTED = {
    "x86_64-unknown-linux-gnu": {
        "compile-native.log": (
            "881eece67c68f3f3ecf8a56cf0c63d7818ee399028f436114eff4918daae675a", 209, 23, 0),
        "doc-all.log": (
            "a21253eb1fb994e6084fdf6a996fad8d7b754e09cbc5d837f8666a89b70a0d6b", 178, 23, 12),
        "compile-supplement-boolean.log": (
            "644d649ac98caa3ce984c24a1fbbca9679a9b20ea68562ba44f7f10d92c5627d", 65, 14, 0),
        "compile-supplement-bounds.log": (
            "5752d5bd4e79a1c3cad96ac13f1b784bb2de361befd07c75dd845f7e7c7d9ba4", 170, 23, 0),
    },
    "x86_64-pc-windows-msvc": {
        "compile-native.log": (
            "8084139087ca2756cd27802c928123905e78848f013218c69702b6b061e5793f", 211, 22, 0),
        "doc-all.log": (
            "8d2b995e8c9c74a0b89c0daa9a2ecc0ed6f897dd895f529e95851e4a8789b998", 180, 22, 12),
        "compile-supplement-boolean.log": (
            "818c08a881dc5dd552209040e786402e780f846aaa166cf1dde7db3d555f5b11", 63, 13, 0),
        "compile-supplement-bounds.log": (
            "077aa4eb35a2e077001d35ef10ea5fee1ab0548ac6d55c5447d252e1ed8192af", 172, 22, 0),
    },
    "aarch64-apple-darwin": {
        "compile-native.log": (
            "5ae62372ef5794d9a833e71448fdcf63104b7e8448f726c56eeb9e3910a85944", 218, 26, 0),
        "doc-all.log": (
            "a4a3a7d5eb8acb087cc92077d414b3794ea01a9301dc534faff014bf4663bec5", 187, 26, 12),
        "compile-supplement-boolean.log": (
            "7f77acbb9c04bf0ec32b2b318a0f5afd1d387d6beeab2e460023ad99f8c8d54a", 64, 14, 0),
        "compile-supplement-bounds.log": (
            "148e46350385e50195ac54314bc4ae608e788375a0247fcf76cfbc6242f08134", 178, 26, 0),
    },
}
ARCHIVES_PRESENT = SAMPLE_DIR is not None and all(
    (SAMPLE_DIR / name).is_file() for name in ARCHIVES.values()
)


def archive_bytes(target):
    if SAMPLE_DIR is None:
        raise ValueError("Set INTCAD_PLATFORM_SAMPLE_DIR to replay hosted samples")
    return (SAMPLE_DIR / ARCHIVES[target]).read_bytes()


@lru_cache(maxsize=None)
def baseline(target):
    return manifest.normalize_archive(archive_bytes(target))


@lru_cache(maxsize=None)
def baseline_manifests(target):
    return manifest.normalize_archive(archive_bytes(target), include_manifests=True)


def read_files(raw):
    with ZipFile(BytesIO(raw)) as archive:
        return {name: archive.read(name) for name in archive.namelist()}


def lane_record_and_files(target):
    """Re-shape one closed compile sample as a qualification lane at its own output root."""
    files = replace_in_members(read_files(archive_bytes(target)),
                               [("platform-compile-sample", "platform-regression")])
    record = json.loads(files["sample.json"])
    record["kind"] = manifest.LANE_KIND
    record["measured"] = {"buildContext": {
        "lockedClosureSha256": record["measured"]["lockedClosureSha256"],
    }}
    files["sample.json"] = (json.dumps(record) + "\n").encode()
    return record, {name: files[name] for name in manifest.SELECTION_MEMBERS}


def repack(files, *, update_hashes=True):
    record = json.loads(files["sample.json"])
    if update_hashes:
        record["files"] = {
            name: sha256(content).hexdigest()
            for name, content in files.items() if name != "sample.json"
        }
    files = dict(files)
    files["sample.json"] = (json.dumps(record) + "\n").encode()
    buffer = BytesIO()
    with ZipFile(buffer, "w") as archive:
        for name, content in files.items():
            archive.writestr(name, content)
    return buffer.getvalue()


def replace_in_members(files, pairs):
    replaced = {}
    for name, content in files.items():
        if name != "sample.json":
            for old, new in pairs:
                content = content.replace(old.encode(), new.encode())
                content = content.replace(json.dumps(old)[1:-1].encode(),
                                          json.dumps(new)[1:-1].encode())
            replaced[name] = content
        else:
            record = json.loads(content)
            for old, new in pairs:
                for key, value in record["paths"].items():
                    record["paths"][key] = value.replace(old, new)
            replaced[name] = (json.dumps(record) + "\n").encode()
    return replaced


def shuffle_events(files, seed=11):
    shuffled = {}
    for name, content in files.items():
        if name == "sample.json" or not name.endswith(".log"):
            shuffled[name] = content
            continue
        lines = content.decode().splitlines(keepends=True)
        indexes = [index for index, line in enumerate(lines) if line.startswith('{"reason":')]
        events = [lines[index] for index in indexes]
        random.Random(seed).shuffle(events)
        for index, event in zip(indexes, events):
            lines[index] = event
        shuffled[name] = "".join(lines).encode()
    return shuffled


def rewrite_generated(files):
    token = re.compile(rb"(?<![0-9a-f])[0-9a-f]{16}(?![0-9a-f])")
    rewritten = {}
    changed = 0
    for name, content in files.items():
        if name == "sample.json":
            rewritten[name] = content
            continue

        def substitute(match):
            nonlocal changed
            changed += 1
            return sha256(b"generated:" + match.group(0)).hexdigest()[:16].encode()

        rewritten[name] = token.sub(substitute, content)
    if not changed:
        raise AssertionError("sample has no generated identifiers")
    return rewritten


@unittest.skipUnless(ARCHIVES_PRESENT, "verified compile sample archives are unavailable")
class ObservedSampleManifestTests(unittest.TestCase):
    def test_normative_selection_digests_and_counts(self):
        for target, expected in EXPECTED.items():
            with self.subTest(target=target):
                result = baseline(target)
                self.assertEqual(result["kind"], "platform-selection-manifests")
                self.assertEqual(result["schemaVersion"], 1)
                self.assertEqual(result["target"], target)
                self.assertEqual(set(result["selectionManifests"]), set(manifest.STAGES))
                for stage, (digest, units, scripts, rustdoc) in expected.items():
                    self.assertEqual(result["selectionManifests"][stage], {
                        "units": units, "buildScripts": scripts, "rustdoc": rustdoc,
                        "sha256": digest,
                    })

    def test_qualification_lane_records_reuse_the_canonical_manifests(self):
        for target in EXPECTED:
            with self.subTest(target=target):
                record, files = lane_record_and_files(target)
                documents = manifest.canonical_manifests(
                    record, files, target=target, kind=manifest.LANE_KIND,
                    output_name=manifest.LANE_OUTPUT_NAME)
                self.assertEqual(manifest.manifest_summary(target, documents), baseline(target))

    def test_public_policy_pins_match_the_reviewed_sample_manifests(self):
        policy = json.loads(Path(__file__).with_name("release-eligibility-policy.json").read_text())
        self.assertEqual(set(policy["selectionManifests"]), set(EXPECTED))
        for target, stages in EXPECTED.items():
            with self.subTest(target=target):
                self.assertEqual(set(policy["selectionManifests"][target]), set(manifest.STAGES))
                for stage, (digest, units, scripts, rustdoc) in stages.items():
                    self.assertEqual(policy["selectionManifests"][target][stage], {
                        "units": units, "buildScripts": scripts, "rustdoc": rustdoc, "sha256": digest,
                    })

    def test_manifest_scope_members_and_target_are_explicit(self):
        target = "x86_64-unknown-linux-gnu"
        record, files = lane_record_and_files(target)
        lane = {"kind": manifest.LANE_KIND, "output_name": manifest.LANE_OUTPUT_NAME}
        with self.assertRaisesRegex(manifest.ManifestError, "kind and output root"):
            manifest.canonical_manifests(record, files, kind=manifest.LANE_KIND,
                                         output_name=manifest.SAMPLE_OUTPUT_NAME)
        with self.assertRaisesRegex(manifest.ManifestError, "kind and output root"):
            manifest.canonical_manifests(record, files, kind="unreviewed",
                                         output_name=manifest.LANE_OUTPUT_NAME)
        for incomplete in ("fetch.log", "compile-supplement-bounds.log"):
            with self.subTest(missing=incomplete):
                with self.assertRaisesRegex(manifest.ManifestError, "selection members are incomplete"):
                    manifest.canonical_manifests(
                        record, {name: content for name, content in files.items() if name != incomplete}, **lane)
        with self.assertRaisesRegex(manifest.ManifestError, "target or profile differs"):
            manifest.canonical_manifests(record, files, target="aarch64-apple-darwin", **lane)
        sample_record = json.loads(read_files(archive_bytes(target))["sample.json"])
        with self.assertRaisesRegex(manifest.ManifestError, "supported Platform evidence record"):
            manifest.canonical_manifests(sample_record, files, **lane)

    def test_manifests_use_only_validated_roots_and_generated_tokens(self):
        for target in EXPECTED:
            with self.subTest(target=target):
                raw = archive_bytes(target)
                result = baseline_manifests(target)
                text = manifest.canonical_json(result["manifests"])
                record = json.loads(read_files(raw)["sample.json"])
                for name, value in record["paths"].items():
                    self.assertNotIn(value, text, name)
                for marker in ("index.crates.io-", "/registry/src/", "/git/checkouts/",
                               "/home/runner", "/Users/runner", "D:\\\\"):
                    self.assertNotIn(marker, text)
                for stage, document in result["manifests"].items():
                    unit_ids = {unit["id"] for unit in document["units"]}
                    self.assertEqual(len(unit_ids), len(document["units"]))
                    for unit in document["units"]:
                        self.assertRegex(unit["id"], r"^[0-9a-f]{16}$")
                        self.assertTrue(unit["target"]["source"].startswith("{"))
                        self.assertTrue(all(path.startswith("{target}/") for path in unit["outputs"]))
                        metadata = [value for value in unit["argv"] if "metadata=" in value]
                        extra = [value for value in unit["argv"] if "extra-filename=" in value]
                        self.assertEqual(metadata, [f"metadata={unit['id']}"])
                        self.assertEqual(extra, [f"extra-filename=-{unit['id']}"])
                        if unit["executable"] is not None:
                            self.assertIn(unit["executable"], unit["outputs"])
                    for event in document["buildScripts"]:
                        self.assertRegex(event["id"], r"^[0-9a-f]{16}$")
                        self.assertIn(f"-{event['id']}/out", event["outDir"])
                        self.assertTrue(event["buildUnits"])
                        self.assertTrue(set(event["buildUnits"]) <= unit_ids)
                    for row in document["rustdoc"]:
                        self.assertIn(row["sourceUnit"], unit_ids)
                        self.assertIn("--test-args", row["argv"])
                        self.assertIn("--list", row["argv"])

    def test_shared_units_keep_one_identity_across_selections(self):
        for target in EXPECTED:
            with self.subTest(target=target):
                documents = baseline_manifests(target)["manifests"]
                native = {unit["id"]: unit for unit in documents["compile-native.log"]["units"]}
                document = documents["doc-all.log"]
                overlap = [unit for unit in document["units"] if unit["id"] in native]
                self.assertGreater(len(overlap), 0)
                for unit in overlap:
                    self.assertEqual(unit, native[unit["id"]])

    def test_doc_invocations_keep_roles_selectors_and_one_source_unit(self):
        for target in EXPECTED:
            with self.subTest(target=target):
                document = baseline_manifests(target)["manifests"]["doc-all.log"]
                self.assertEqual(len(document["rustdoc"]), 12)
                self.assertEqual(len({row["suite"] for row in document["rustdoc"]}), 12)
                roles = {row["suite"]: row["role"] for row in document["rustdoc"]}
                self.assertEqual(roles.pop("solidcraft_derive"), "host")
                self.assertEqual(set(roles.values()), {"target"})
                for row in document["rustdoc"]:
                    self.assertEqual(row["argv"].count("--test-args"), 1)
                    if row["role"] == "host":
                        self.assertNotIn("--target", row["argv"])
                    else:
                        self.assertIn("--target", row["argv"])

    def test_build_script_effects_keep_order_and_exact_environment(self):
        for target in EXPECTED:
            with self.subTest(target=target):
                raw = archive_bytes(target)
                files = read_files(raw)
                document = baseline_manifests(target)["manifests"]["compile-native.log"]
                metadata = json.loads(files["metadata.json"])
                names = {row["id"]: (row["name"], row["version"]) for row in metadata["packages"]}
                events = [json.loads(line) for line in files["compile-native.log"].splitlines()
                          if line.startswith(b'{"reason":"build-script-executed"')]
                self.assertTrue(events)
                for event in events:
                    name, version = names[event["package_id"]]
                    out_dir = event["out_dir"].replace("\\", "/")
                    role = "target" if f"/{target}/ci/build/" in out_dir else "host"
                    matches = [row for row in document["buildScripts"]
                               if row["package"]["name"] == name
                               and row["package"]["version"] == version
                               and row["role"] == role]
                    self.assertEqual(len(matches), 1, (name, role))
                    row = matches[0]
                    self.assertEqual(row["cfgs"], event["cfgs"])
                    self.assertEqual(row["env"], event["env"])
                    self.assertEqual(row["linkedLibs"], event["linked_libs"])
                    self.assertEqual(len(row["linkedPaths"]), len(event["linked_paths"]))
                    if event["linked_paths"]:
                        self.assertNotEqual(row["linkedPaths"], event["linked_paths"])
                        self.assertTrue(all("{" in value for value in row["linkedPaths"]))

    def test_build_script_units_are_scoped_by_package_and_role(self):
        for target in EXPECTED:
            with self.subTest(target=target):
                document = baseline_manifests(target)["manifests"]["compile-native.log"]
                units = {unit["id"]: unit for unit in document["units"]}
                rows = {(row["package"]["name"], row["role"]): row
                        for row in document["buildScripts"]}
                host = rows[("generic-array", "host")]
                native = rows[("generic-array", "target")]
                self.assertEqual(len(host["buildUnits"]), 1)
                self.assertEqual(host["buildUnits"], native["buildUnits"])
                self.assertEqual(units[host["buildUnits"][0]]["target"]["kind"],
                                 ["custom-build"])
                if target == "aarch64-apple-darwin":
                    host = rows[("libc", "host")]
                    native = rows[("libc", "target")]
                    self.assertEqual(len(host["buildUnits"]), 1)
                    self.assertEqual(len(native["buildUnits"]), 1)
                    self.assertNotEqual(host["buildUnits"], native["buildUnits"])
                    self.assertEqual(units[host["buildUnits"][0]]["features"], [])
                    self.assertEqual(units[native["buildUnits"][0]]["features"],
                                     ["default", "extra_traits", "std"])

    def test_build_script_variant_and_execution_omissions_change_or_fail(self):
        target = "aarch64-apple-darwin"
        raw = archive_bytes(target)
        reference = baseline(target)["selectionManifests"]

        def role(event):
            return "target" if f"/{target}/ci/build/" in event["out_dir"].replace("\\", "/") else "host"

        def remove_lines(files, predicate, *, stage="compile-native.log"):
            lines = files[stage].splitlines(keepends=True)
            kept, removed = [], 0
            for line in lines:
                if predicate(line):
                    removed += 1
                    continue
                kept.append(line)
            files = dict(files)
            files[stage] = b"".join(kept)
            return files

        # Dropping a complete variant pair (artifact, its rustc invocation and
        # its execution) leaves a smaller but consistent selection.
        for features in (["default", "extra_traits", "std"],):
            with self.subTest(omitted_variant=features):
                artifact = next(json.loads(line) for line in
                                read_files(raw)["compile-native.log"].splitlines()
                                if line.startswith(b'{"reason":"compiler-artifact"')
                                and "#libc@0.2.190" in line.decode()
                                and b'"kind":["custom-build"]' in line
                                and json.loads(line)["features"] == features)
                directory = artifact["filenames"][0].replace("\\", "/").rsplit("/", 1)[0]
                expected_role = "target"

                def artifact_line(line):
                    if not line.startswith(b'{"reason":"compiler-artifact"'):
                        return False
                    event = json.loads(line)
                    return ("#libc@0.2.190" in event.get("package_id", "")
                            and event["target"].get("kind") == ["custom-build"]
                            and event.get("features", []) == features)

                def drop(line, present):
                    if artifact_line(line):
                        return True
                    if line.strip().startswith(b"Running `"):
                        return directory.encode() in line
                    if line.startswith(b'{"reason":"build-script-executed"'):
                        event = json.loads(line)
                        return (present and "#libc@0.2.190" in event.get("package_id", "")
                                and role(event) == expected_role)
                    return False

                files = read_files(raw)
                for stage in manifest.STAGES:
                    present = any(artifact_line(line)
                                  for line in files[stage].splitlines())
                    files = remove_lines(files, lambda line, present=present: drop(line, present),
                                         stage=stage)
                after = manifest.normalize_archive(repack(files))["selectionManifests"]
                self.assertNotEqual(after, reference)

        # Dropping a host or target execution that shares a custom-build unit
        # with the other role is consistent but changes the digest.
        for dropped_role in ("host", "target"):
            with self.subTest(dropped_execution=dropped_role):
                files = remove_lines(read_files(raw), lambda line, dropped_role=dropped_role: (
                    line.startswith(b'{"reason":"build-script-executed"')
                    and "#generic-array@0.14.7" in line.decode()
                    and role(json.loads(line)) == dropped_role))
                after = manifest.normalize_archive(repack(files))["selectionManifests"]
                self.assertNotEqual(after, reference)

        # Dropping the only execution for one variant is an incomplete
        # selection and fails before canonicalization.
        files = remove_lines(read_files(raw), lambda line: (
            line.startswith(b'{"reason":"build-script-executed"')
            and "#libc@0.2.190" in line.decode()
            and role(json.loads(line)) == "target"))
        with self.assertRaisesRegex(manifest.ManifestError, "role-scoped execution"):
            manifest.normalize_archive(repack(files))

        # Duplicating an execution is rejected rather than counted twice.
        files = read_files(raw)
        lines = files["compile-native.log"].splitlines(keepends=True)
        for index, line in enumerate(lines):
            if line.startswith(b'{"reason":"build-script-executed"'):
                event = json.loads(line)
                if ("#generic-array@0.14.7" in event.get("package_id", "")
                        and role(event) == "host"):
                    lines.insert(index + 1, line)
                    break
        files["compile-native.log"] = b"".join(lines)
        with self.assertRaisesRegex(manifest.ManifestError, "duplicate build-script"):
            manifest.normalize_archive(repack(files))

    def test_embedded_path_values_are_rejected_end_to_end(self):
        target = "x86_64-unknown-linux-gnu"
        raw = archive_bytes(target)
        mutations = (
            ("compile-native.log", b"--emit=dep-info,metadata,link",
             b"--emit=dep-info=/home/runner/out"),
            ("compile-native.log", b'feature="default"',
             b'feature="/home/runner/default"'),
            ("compile-native.log", b"cfg(docsrs,test)", b"cfg(/home/runner)"),
            ("compile-native.log", b"cfg(docsrs,test)", b"cfg(C:relative)"),
            ("compile-native.log", b"cfg(docsrs,test)", b"cfg(..)"),
            ("compile-native.log", b'feature="default"', b'feature="C:relative"'),
            ("doc-all.log", b"--test-args --list", b"--test-args /home/runner/list"),
        )
        for stage, before, after in mutations:
            with self.subTest(stage=stage, value=after):
                files = read_files(raw)
                self.assertIn(before, files[stage])
                files[stage] = files[stage].replace(before, after, 1)
                with self.assertRaisesRegex(
                        (ValueError, AssertionError),
                        "path-like|drive-relative|dot path|rustdoc"):
                    manifest.normalize_archive(repack(files))
        # Windows drive forms are rejected too.
        target = "x86_64-pc-windows-msvc"
        raw = archive_bytes(target)
        files = read_files(raw)
        files["compile-native.log"] = files["compile-native.log"].replace(
            b"--emit=dep-info,metadata,link", b"--emit=dep-info=D:\\a\\out", 1)
        with self.assertRaisesRegex((ValueError, AssertionError), "path-like|emit"):
            manifest.normalize_archive(repack(files))

    def test_measured_closure_evidence_is_mandatory(self):
        target = "x86_64-unknown-linux-gnu"
        raw = archive_bytes(target)
        base_record = json.loads(read_files(raw)["sample.json"])
        for mutation, pattern in (
            ("missing", "measured evidence is missing"),
            ("not-dict", "measured evidence is missing"),
            ("missing-lock", "closure is missing"),
            ("bad-lock", "closure is missing or malformed"),
            ("wrong-lock", "closure differs"),
        ):
            with self.subTest(mutation=mutation):
                files = read_files(raw)
                record = dict(base_record)
                if mutation == "missing":
                    record.pop("measured", None)
                elif mutation == "not-dict":
                    record["measured"] = []
                elif mutation == "missing-lock":
                    record["measured"] = {}
                elif mutation == "bad-lock":
                    record["measured"] = {"lockedClosureSha256": "bad"}
                else:
                    record["measured"] = {"lockedClosureSha256": "0" * 64}
                files["sample.json"] = (json.dumps(record) + "\n").encode()
                with self.assertRaisesRegex(manifest.ManifestError, pattern):
                    manifest.normalize_archive(repack(files))

    def test_non_object_cargo_metadata_is_a_manifest_error(self):
        target = "x86_64-unknown-linux-gnu"
        raw = archive_bytes(target)
        for content, pattern in ((b"[]", "not an object"),
                                 (b'{"packages": 1}', "shape is invalid")):
            with self.subTest(content=content):
                files = read_files(raw)
                files["metadata.json"] = content
                with self.assertRaisesRegex(manifest.ManifestError, pattern):
                    manifest.normalize_archive(repack(files))

    def test_path_relocation_preserves_digests(self):
        relocations = {
            "x86_64-unknown-linux-gnu": [("/home/runner", "/tmp/opencode/relocated-linux")],
            "aarch64-apple-darwin": [("/Users/runner", "/tmp/opencode/relocated-macos")],
            "x86_64-pc-windows-msvc": [("D:\\a", "E:\\relocated\\a"),
                                       ("C:\\Users\\runneradmin", "E:\\relocated\\runneradmin")],
        }
        for target, pairs in relocations.items():
            with self.subTest(target=target):
                raw = archive_bytes(target)
                before = baseline(target)["selectionManifests"]
                files = replace_in_members(read_files(raw), pairs)
                after = manifest.normalize_archive(repack(files))["selectionManifests"]
                self.assertEqual(before, after)

    def test_reordering_independent_event_rows_preserves_digests(self):
        for target in EXPECTED:
            with self.subTest(target=target):
                raw = archive_bytes(target)
                before = baseline(target)["selectionManifests"]
                files = shuffle_events(read_files(raw))
                after = manifest.normalize_archive(repack(files))["selectionManifests"]
                self.assertEqual(before, after)

    def test_rewriting_generated_identifiers_preserves_digests(self):
        for target in EXPECTED:
            with self.subTest(target=target):
                raw = archive_bytes(target)
                before = baseline(target)["selectionManifests"]
                original = read_files(raw)
                files = rewrite_generated(original)
                self.assertNotEqual(files["compile-native.log"],
                                    original["compile-native.log"])
                after = manifest.normalize_archive(repack(files))["selectionManifests"]
                self.assertEqual(before, after)

    def test_flag_feature_provenance_and_build_effect_mutations_change_digest(self):
        target = "x86_64-unknown-linux-gnu"
        raw = archive_bytes(target)
        reference = baseline(target)["selectionManifests"]

        def changed(files, *, sync_measured=False):
            if sync_measured:
                _, closure = normalized_closure(files["metadata.json"])
                record = json.loads(files["sample.json"])
                record["measured"]["lockedClosureSha256"] = closure
                files = dict(files)
                files["sample.json"] = (json.dumps(record) + "\n").encode()
            return manifest.normalize_archive(repack(files))["selectionManifests"]

        with self.subTest(mutation="flag"):
            files = read_files(raw)
            files["compile-native.log"] = files["compile-native.log"].replace(
                b"-C opt-level=1", b"-C opt-level=3", 1)
            self.assertNotEqual(changed(files), reference)
        with self.subTest(mutation="feature"):
            files = read_files(raw)
            files["compile-native.log"] = files["compile-native.log"].replace(
                b'feature="default"', b'feature="mutated"', 1)
            self.assertNotEqual(changed(files), reference)
        with self.subTest(mutation="provenance"):
            files = {
                name: content.replace(b"f5e8e9a29e0c9b7cf6c4040a5bc8878382b3c62f",
                                      b"f5e8e9a29e0c9b7cf6c4040a5bc8878382b3c62e")
                for name, content in read_files(raw).items()
            }
            self.assertNotEqual(changed(files, sync_measured=True), reference)
        with self.subTest(mutation="build-script-cfg"):
            files = read_files(raw)
            lines = files["compile-native.log"].splitlines(keepends=True)
            for index, line in enumerate(lines):
                if line.startswith(b'{"reason":"build-script-executed"'):
                    event = json.loads(line)
                    event["cfgs"] = event["cfgs"] + ["mutated_cfg"]
                    lines[index] = (json.dumps(event) + "\n").encode()
                    break
            files["compile-native.log"] = b"".join(lines)
            self.assertNotEqual(changed(files), reference)
        with self.subTest(mutation="build-script-env"):
            files = read_files(raw)
            lines = files["compile-native.log"].splitlines(keepends=True)
            for index, line in enumerate(lines):
                if line.startswith(b'{"reason":"build-script-executed"'):
                    event = json.loads(line)
                    event["env"] = event["env"] + [["MUTATED", "value"]]
                    lines[index] = (json.dumps(event) + "\n").encode()
                    break
            files["compile-native.log"] = b"".join(lines)
            self.assertNotEqual(changed(files), reference)
        with self.subTest(mutation="extern-target"):
            files = read_files(raw)
            text = files["compile-native.log"].decode()
            target_match = re.search(r"--extern ([A-Za-z0-9_-]+)=([^\s`]+)", text)
            self.assertIsNotNone(target_match)
            paths = re.findall(r'"filenames":\["([^"]+)"', text)
            replacement = next(path for path in paths
                               if path != target_match.group(2) and path.endswith(".rlib"))
            text = (text[:target_match.start()]
                    + f"--extern {target_match.group(1)}={replacement}"
                    + text[target_match.end():])
            files["compile-native.log"] = text.encode()
            self.assertNotEqual(changed(files), reference)

    def test_selector_dependency_and_unknown_rows_are_rejected(self):
        target = "x86_64-unknown-linux-gnu"
        raw = archive_bytes(target)

        def rejected(files, pattern):
            with self.assertRaisesRegex((ValueError, AssertionError), pattern):
                manifest.normalize_archive(repack(files))

        with self.subTest(rejection="selector"):
            files = read_files(raw)
            files["doc-all.log"] = files["doc-all.log"].replace(
                b"--test-args --list", b"--test-args --ignored", 1)
            rejected(files, "rustdoc")
        with self.subTest(rejection="fresh-dependency"):
            files = read_files(raw)
            lines = files["doc-all.log"].splitlines(keepends=True)
            files["doc-all.log"] = b"".join(
                line for line in lines
                if not (line.startswith(b'{"reason":"compiler-artifact"')
                        and b'"name":"log"' in line))
            rejected(files, "extern")
        with self.subTest(rejection="missing-build-execution"):
            files = read_files(raw)
            lines = files["compile-native.log"].splitlines(keepends=True)
            for index, line in enumerate(lines):
                if line.startswith(b'{"reason":"build-script-executed"'):
                    del lines[index]
                    break
            files["compile-native.log"] = b"".join(lines)
            rejected(files, "build-script")
        with self.subTest(rejection="duplicate-build-execution"):
            files = read_files(raw)
            lines = files["compile-native.log"].splitlines(keepends=True)
            for index, line in enumerate(lines):
                if line.startswith(b'{"reason":"build-script-executed"'):
                    lines.insert(index + 1, line)
                    break
            files["compile-native.log"] = b"".join(lines)
            rejected(files, "duplicate build-script")
        with self.subTest(rejection="response-file"):
            files = read_files(raw)
            files["compile-native.log"] = self.append_to_first_rustc(
                files["compile-native.log"], b" @args")
            rejected(files, "response-file")
        with self.subTest(rejection="unknown-flag"):
            files = read_files(raw)
            files["compile-native.log"] = self.append_to_first_rustc(
                files["compile-native.log"], b" --unreviewed")
            rejected(files, "unsupported compiler option")
        with self.subTest(rejection="out-of-root-path"):
            files = read_files(raw)
            files["compile-native.log"] = self.append_to_first_rustc(
                files["compile-native.log"], b" -L native=/usr/lib")
            rejected(files, "outside the validated sample roots")
        with self.subTest(rejection="role"):
            files = read_files(raw)
            lines = files["compile-native.log"].splitlines(keepends=True)
            for index, line in enumerate(lines):
                if b"crate-name build_script_build" in line and line.strip().startswith(b"Running `"):
                    lines[index] = line.rstrip(b"\n")[:-1] + (
                        b" --target x86_64-unknown-linux-gnu`\n")
                    break
            files["compile-native.log"] = b"".join(lines)
            rejected(files, "no matching rustc invocation")

    @staticmethod
    def append_to_first_rustc(raw, suffix):
        lines = raw.decode().splitlines(keepends=True)
        for index, line in enumerate(lines):
            if line.strip().startswith("Running `") and "rustc" in line:
                ends = line.rstrip("\n")
                if not ends.endswith("`"):
                    raise AssertionError("unexpected Cargo invocation format")
                lines[index] = ends[:-1] + suffix.decode() + "`\n"
                return "".join(lines).encode()
        raise AssertionError("no rustc invocation")


class PathAndOptionTests(unittest.TestCase):
    target = "x86_64-unknown-linux-gnu"
    workspace = "/runner/work/repo"
    runner_temp = "/runner/work/_temp"
    source = workspace + "/platform-source"
    target_root = runner_temp + "/platform-compile-sample-target"
    cargo_home = runner_temp + "/platform-compile-sample-cargo"
    rustc = "/home/runner/.rustup/toolchains/1.99.1-x86_64-unknown-linux-gnu/bin/rustc"
    rustdoc = rustc.replace("rustc", "rustdoc")

    def paths(self, packages=None):
        return manifest.SamplePaths(self.target, {
            "workspace": self.workspace, "runnerTemp": self.runner_temp,
            "source": self.source, "target": self.target_root,
            "cargoHome": self.cargo_home, "rustc": self.rustc, "rustdoc": self.rustdoc,
        }, packages or {})

    def registry_packages(self):
        package = "registry+https://github.com/rust-lang/crates.io-index"
        package_id = package + "#quote@1.0.47"
        return {package_id: {
            "package": (package, "quote", "1.0.47"),
            "manifest": self.cargo_home + "/registry/src/index.crates.io-deadbeef/quote-1.0.47/Cargo.toml",
            "features": [], "targets": [],
        }}

    def test_target_roots_keep_host_and_native_placements_distinct(self):
        paths = self.paths()
        self.assertEqual(paths._render(Path(self.target_root) / "ci" / "deps"),
                         "{target}/ci/deps")
        self.assertEqual(paths._render(Path(self.target_root) / self.target / "ci" / "deps"),
                         f"{{target}}/{self.target}/ci/deps")

    def test_source_is_never_confused_with_its_workspace_parent(self):
        paths = self.paths()
        self.assertEqual(paths._render(Path(self.source) / "crates" / "geom"),
                         "{source}/crates/geom")
        self.assertEqual(paths._render(Path(self.workspace) / "owner-file"),
                         "{workspace}/owner-file")
        self.assertEqual(paths._render(Path(self.rustc)), "{rustc}")
        self.assertEqual(paths._render(Path(self.rustdoc)), "{rustdoc}")

    def test_registry_package_paths_do_not_retain_cargo_home_hash_directories(self):
        paths = self.paths(self.registry_packages())
        package_root = Path(self.cargo_home) / "registry" / "src" / "index.crates.io-deadbeef" / "quote-1.0.47"
        self.assertEqual(
            paths._render(package_root / "src" / "lib.rs"),
            "{registry+https://github.com/rust-lang/crates.io-index#quote@1.0.47}/src/lib.rs")
        for outside in (Path(self.cargo_home),
                        Path(self.cargo_home) / "registry" / "src" / "index.crates.io-deadbeef",
                        Path("/usr/lib")):
            with self.assertRaises(manifest.ManifestError):
                paths._render(outside)

    def test_embedded_path_payloads_are_rejected(self):
        for name, value, reason in (
            ("--emit", "dep-info=/home/runner/out", "path-like"),
            ("--emit", "link=C:\\a\\out", "path-like"),
            ("--cfg", 'feature="~/x"', "path-like"),
            ("--cfg", 'feature="C:\\x"', "path-like"),
            ("--cfg", 'feature="C:relative"', "path-like"),
            ("--check-cfg", "cfg(/home/runner)", "path-like"),
            ("--test-args", "--list=/home/runner", "path-like"),
            ("--test-args", "--list=C:\\x", "path-like"),
        ):
            with self.subTest(name=name, value=value), self.assertRaisesRegex(
                    manifest.ManifestError, "path-like|drive-relative|dot path"):
                manifest.opaque_value(name, value)

    def test_cfg_payload_path_components_are_rejected_and_forms_preserved(self):
        for name, value in (
            ("--cfg", 'feature="default"'),
            ("--cfg", 'target_arch="x86_64"'),
            ("--check-cfg", "cfg(docsrs,test)"),
            ("--check-cfg", 'cfg(feature, values("default", "proc-macro"))'),
            ("--check-cfg", 'cfg(target_arch, values("x86_64"))'),
            ("--check-cfg", 'cfg(feature, values("1.0"))'),
        ):
            with self.subTest(accepted=value):
                manifest.opaque_value(name, value)
        for name, value in (
            ("--check-cfg", "cfg(C:relative)"),
            ("--check-cfg", "cfg(c:relative)"),
            ("--check-cfg", "cfg(..)"),
            ("--check-cfg", "cfg(.)"),
            ("--cfg", 'feature="C:relative"'),
            ("--cfg", 'feature=".."'),
            ("--cfg", 'feature="."'),
        ):
            with self.subTest(rejected=value), self.assertRaisesRegex(
                    manifest.ManifestError, "path-like|drive-relative|dot path"):
                manifest.opaque_value(name, value)

    def test_generated_tokens_are_replaced_only_as_complete_tokens(self):
        self.assertEqual(
            manifest.replace_generated("libquote-0123456789abcdef.rlib",
                                       "0123456789abcdef", "fedcba9876543210"),
            "libquote-fedcba9876543210.rlib")
        with self.assertRaisesRegex(manifest.ManifestError, "missing"):
            manifest.replace_generated("libquote-0123456789abcdef0.rlib",
                                       "0123456789abcdef", "fedcba9876543210")
        self.assertEqual(
            manifest.replace_generated("libquote-0123456789abcdef-ffffffffffffffff.rlib",
                                       "0123456789abcdef", "fedcba9876543210"),
            "libquote-fedcba9876543210-ffffffffffffffff.rlib")

    def test_unknown_options_paths_and_test_selectors_are_rejected(self):
        paths = self.paths()
        source = Path(self.source) / "src" / "lib.rs"
        base = ["--crate-name", "quote", "--edition=2024", str(source),
                "--out-dir", self.target_root + "/ci/deps",
                "-C", "metadata=0123456789abcdef",
                "-C", "extra-filename=-fedcba9876543210"]
        manifest.normalize_argv(
            base, paths, relative=None, token="0123456789abcdef", expected_input=str(source),
            expected_target=self.target, role_target=False)
        for extra, reason in (
            (["@args"], "response-file"),
            (["--unreviewed"], "unsupported compiler option"),
            (["-L", "native=/usr/lib"], "outside the validated sample roots"),
            (["-C", "debuginfo=/home/runner/debug"], "path-like compiler option"),
            (["--test-args", "--list"], "outside a rustdoc invocation"),
        ):
            with self.subTest(extra=extra), self.assertRaisesRegex(manifest.ManifestError, reason):
                manifest.normalize_argv(
                    base + extra, paths, relative=None, token="0123456789abcdef",
                    expected_input=str(source), expected_target=self.target, role_target=False)

    def test_build_script_event_shape_and_directory_are_closed(self):
        paths = self.paths(self.registry_packages())
        package_id = "registry+https://github.com/rust-lang/crates.io-index#quote@1.0.47"
        event = {
            "reason": "build-script-executed", "package_id": package_id,
            "linked_libs": [], "linked_paths": [], "cfgs": [], "env": [],
            "out_dir": self.target_root + "/ci/build/quote-0123456789abcdef/out",
        }
        packages = {package_id: {
            "package": ("registry+https://github.com/rust-lang/crates.io-index", "quote", "1.0.47"),
            "manifest": self.cargo_home + "/registry/src/x/quote-1.0.47/Cargo.toml",
            "features": [], "targets": [],
        }}
        custom = {package_id: [{"id": "0123456789abcdef", "features": ()}]}
        roles = {package_id: {"host": {()}, "target": {()}}}
        row = manifest.normalize_build_script(event, paths, packages, custom, roles)
        self.assertEqual(row["role"], "host")
        self.assertIn("-", row["outDir"])
        for mutation, reason in (
            (event | {"unexpected": []}, "unexpected build-script-executed event shape"),
            (event | {"out_dir": self.target_root + "/ci/build/other-0123456789abcdef/out"},
             "does not belong to its package"),
            (event | {"out_dir": self.target_root + "/../outside/ci/build/quote-0123456789abcdef/out"},
             "outside the target root"),
        ):
            with self.subTest(reason=reason), self.assertRaisesRegex(manifest.ManifestError, reason):
                manifest.normalize_build_script(mutation, paths, packages, custom, roles)


@unittest.skipUnless(ARCHIVES_PRESENT, "verified compile sample archives are unavailable")
class ArchiveBoundaryTests(unittest.TestCase):
    def test_archive_members_are_closed_and_digests_are_recomputed(self):
        raw = archive_bytes("x86_64-unknown-linux-gnu")
        files = read_files(raw)
        extra = dict(files)
        extra["extra.log"] = b"unexpected\n"
        with self.assertRaisesRegex(manifest.ManifestError, "membership"):
            manifest.normalize_archive(repack(extra))
        missing = dict(files)
        del missing["fetch.log"]
        with self.assertRaisesRegex(manifest.ManifestError, "membership"):
            manifest.normalize_archive(repack(missing))
        tampered = dict(files)
        tampered["compile-native.log"] += b" "
        with self.assertRaisesRegex(manifest.ManifestError, "digest"):
            manifest.normalize_archive(repack(tampered, update_hashes=False))

    def test_archive_target_and_zip_identity_are_checked(self):
        raw = archive_bytes("x86_64-unknown-linux-gnu")
        with self.assertRaisesRegex(manifest.ManifestError, "target"):
            manifest.read_sample(raw, target="aarch64-apple-darwin")
        with self.assertRaisesRegex(manifest.ManifestError, "not a ZIP"):
            manifest.read_sample(b"not a zip")


if __name__ == "__main__":
    unittest.main()
