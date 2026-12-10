"""Tests for the fixed native inventory and explicit ignored-test dispositions."""

from copy import deepcopy
import json
from pathlib import Path
import unittest

from release_eligibility_policy import (
    PolicyError, ignored_dispositions, inventory_digest, require_selection_manifests,
    selection_manifest_pin, selection_manifest_pins, verify_inventory,
)


SELECTION_PINS = {
    "x86_64-unknown-linux-gnu": {
        "compile-native.log": (209, 23, 0, "881eece67c68f3f3ecf8a56cf0c63d7818ee399028f436114eff4918daae675a"),
        "doc-all.log": (178, 23, 12, "a21253eb1fb994e6084fdf6a996fad8d7b754e09cbc5d837f8666a89b70a0d6b"),
        "compile-supplement-boolean.log": (65, 14, 0, "644d649ac98caa3ce984c24a1fbbca9679a9b20ea68562ba44f7f10d92c5627d"),
        "compile-supplement-bounds.log": (170, 23, 0, "5752d5bd4e79a1c3cad96ac13f1b784bb2de361befd07c75dd845f7e7c7d9ba4"),
    },
    "x86_64-pc-windows-msvc": {
        "compile-native.log": (211, 22, 0, "8084139087ca2756cd27802c928123905e78848f013218c69702b6b061e5793f"),
        "doc-all.log": (180, 22, 12, "8d2b995e8c9c74a0b89c0daa9a2ecc0ed6f897dd895f529e95851e4a8789b998"),
        "compile-supplement-boolean.log": (63, 13, 0, "818c08a881dc5dd552209040e786402e780f846aaa166cf1dde7db3d555f5b11"),
        "compile-supplement-bounds.log": (172, 22, 0, "077aa4eb35a2e077001d35ef10ea5fee1ab0548ac6d55c5447d252e1ed8192af"),
    },
    "aarch64-apple-darwin": {
        "compile-native.log": (218, 26, 0, "5ae62372ef5794d9a833e71448fdcf63104b7e8448f726c56eeb9e3910a85944"),
        "doc-all.log": (187, 26, 12, "a4a3a7d5eb8acb087cc92077d414b3794ea01a9301dc534faff014bf4663bec5"),
        "compile-supplement-boolean.log": (64, 14, 0, "7f77acbb9c04bf0ec32b2b318a0f5afd1d387d6beeab2e460023ad99f8c8d54a"),
        "compile-supplement-bounds.log": (178, 26, 0, "148e46350385e50195ac54314bc4ae608e788375a0247fcf76cfbc6242f08134"),
    },
}


def selection_rows():
    return {
        target: {
            stage: {"units": counts[0], "buildScripts": counts[1], "rustdoc": counts[2], "sha256": counts[3]}
            for stage, counts in stages.items()
        }
        for target, stages in SELECTION_PINS.items()
    }


class PolicyTests(unittest.TestCase):
    def setUp(self):
        self.target = "x86_64-pc-windows-msvc"
        self.listings = {
            "native-all": {"engine [src/lib.rs]": ["optional", "required"]},
            "native-ignored": {"engine [src/lib.rs]": ["optional"]},
            "doc-all": {"engine": [r"crates\engine\src\lib.rs - Example (line 3)"]},
            "doc-ignored": {"engine": [r"crates\engine\src\lib.rs - Example (line 3)"]},
        }
        self.policy = {
            "targets": {self.target: {
                stage: {"sha256": inventory_digest(suites), "suites": 1, "cases": len(next(iter(suites.values())))}
                for stage, suites in self.listings.items()
            }},
            "ignored": [
                {"stage": "native-ignored", "suite": "engine [src/lib.rs]", "case": "optional",
                 "targets": [self.target], "disposition": "known-limitation", "reason": "public scope"},
                {"stage": "doc-ignored", "suite": "engine", "case": "crates/engine/src/lib.rs - Example (line 3)",
                 "targets": [self.target], "disposition": "documentation-only", "reason": "field fragment"},
            ],
        }

    def test_valid_inventory_and_portable_doc_disposition(self):
        verify_inventory(self.policy, self.target, self.listings)

    def test_native_gate_checks_both_listings_and_dispositions_before_docs_exist(self):
        native = {stage: suites for stage, suites in self.listings.items() if stage.startswith("native-")}
        verify_inventory(self.policy, self.target, native, native_only=True)
        with self.assertRaises(PolicyError):
            verify_inventory(self.policy, self.target, {"native-all": native["native-all"]}, native_only=True)
        with self.assertRaises(PolicyError):
            verify_inventory(self.policy | {"ignored": self.policy["ignored"][1:]}, self.target,
                             native, native_only=True)

    def test_same_count_substitution_and_missing_stage_fail(self):
        listings = deepcopy(self.listings)
        listings["native-all"]["engine [src/lib.rs]"] = ["optional", "unreviewed"]
        with self.assertRaises(PolicyError):
            verify_inventory(self.policy, self.target, listings)
        with self.assertRaises(PolicyError):
            verify_inventory(self.policy, self.target, {k: v for k, v in self.listings.items() if k != "doc-all"})

    def test_ignored_identity_must_be_a_member_even_if_pins_are_consistent(self):
        listings = deepcopy(self.listings)
        listings["native-ignored"]["engine [src/lib.rs]"] = ["absent"]
        self.policy["targets"][self.target]["native-ignored"]["sha256"] = inventory_digest(listings["native-ignored"])
        self.policy["ignored"][0]["case"] = "absent"
        with self.assertRaises(PolicyError):
            verify_inventory(self.policy, self.target, listings)

    def test_missing_and_extra_suites_are_rejected(self):
        complete = self.listings["native-all"] | {"another [src/lib.rs]": []}
        for observed in (self.listings["native-all"], complete | {"unexpected [src/lib.rs]": []}):
            with self.subTest(observed=observed), self.assertRaises(PolicyError):
                lanes = self.policy["targets"][self.target]
                pins = lanes | {"native-all": {
                    "sha256": inventory_digest(complete), "suites": 2, "cases": 2,
                }}
                verify_inventory(self.policy | {"targets": {self.target: pins}}, self.target,
                                 self.listings | {"native-all": observed})

    def test_unknown_target_cannot_receive_dispositions(self):
        with self.assertRaises(PolicyError):
            ignored_dispositions(self.policy, "x86_64-apple-darwin")

    def test_ignored_dispositions_are_exact_not_missing_duplicate_or_unknown(self):
        first, second = self.policy["ignored"]
        for rows in ([first], [first, second, first], [first | {"disposition": "pass"}, second]):
            with self.subTest(rows=rows), self.assertRaises(PolicyError):
                verify_inventory(self.policy | {"ignored": rows}, self.target, self.listings)

    def test_public_policy_keeps_two_required_supplements_and_two_limits(self):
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
        # from the three verified inventory artifacts, not from a future run.
        self.assertEqual(inventory_digest(policy["targets"]),
                         "dabc28076fdc0ab9b5d3345d6ff2ec76b75ebb5b6ed0464d554fed676585f554")
        for target in policy["targets"]:
            with self.subTest(target=target):
                rows = ignored_dispositions(policy, target)
                def selected(kind):
                    return {(suite, case) for (_, suite, case), row in rows.items() if row["disposition"] == kind}
                self.assertEqual(selected("required-supplement"), {
                    ("boolean_props [tests/boolean_props.rs]", "crossing_cylinders_union_moved_far"),
                    ("solidcraft_engine [src/lib.rs]", "measure_surface_tests::a_cylinders_bounding_box_is_its_exact_one"),
                })
                self.assertEqual(selected("known-limitation"), {
                    ("solidcraft_engine [src/lib.rs]", "measure_surface_tests::a_cylinders_volume_is_its_exact_value"),
                    ("solidcraft_smlib [src/lib.rs]", "tests::solidcore_refuses_an_ascii_file_of_junk"),
                })
                self.assertEqual(selected("child-of-required-case"), {
                    ("solidcraft_engine [src/lib.rs]", "recovery_host::tests::isolated_adapter_probe"),
                })


class SelectionManifestPinTests(unittest.TestCase):
    def setUp(self):
        self.policy = {"targets": {target: {} for target in SELECTION_PINS},
                       "selectionManifests": selection_rows()}

    def test_public_policy_pins_exactly_three_targets_and_four_stages(self):
        policy = json.loads(Path(__file__).with_name("release-eligibility-policy.json").read_text())
        self.assertEqual(policy["policyVersion"], "platform-native-regression-v3")
        self.assertEqual(policy["requiredCases"], [
            {"suite": "solidcraft_engine [src/lib.rs]", "case": "cmd::file::tests::design_save_formats_reopen_and_preserve_atomic_backups"},
            {"suite": "solidcraft_engine [src/lib.rs]", "case": "recovery_host::tests::current_key_precedence_and_empty_fall_back"},
            {"suite": "solidcraft_engine [src/lib.rs]", "case": "recovery_host::tests::explicit_override_bypasses_adoption_and_keeps_data_dir"},
        ])
        self.assertEqual(selection_manifest_pins(policy), selection_rows())
        for target in SELECTION_PINS:
            with self.subTest(target=target):
                self.assertEqual(selection_manifest_pin(policy, target), selection_rows()[target])

    def test_missing_or_extra_target_and_stage_fail_closed(self):
        for mutation in (
            lambda pins: pins.pop("aarch64-apple-darwin"),
            lambda pins: pins.update({"x86_64-apple-darwin": pins["aarch64-apple-darwin"]}),
            lambda pins: pins["aarch64-apple-darwin"].pop("doc-all.log"),
            lambda pins: pins["aarch64-apple-darwin"].update({"compile-extra.log": {}}),
            lambda pins: pins["aarch64-apple-darwin"].update({"native-all": {}}),
        ):
            with self.subTest(mutation=mutation):
                policy = deepcopy(self.policy)
                mutation(policy["selectionManifests"])
                with self.assertRaises(PolicyError):
                    selection_manifest_pins(policy)

    def test_missing_extra_or_invalid_rows_fail_closed(self):
        for row in (
            {"units": 1, "buildScripts": 1, "rustdoc": 0},
            {**selection_rows()["aarch64-apple-darwin"]["doc-all.log"], "extra": 1},
            {**selection_rows()["aarch64-apple-darwin"]["doc-all.log"], "units": True},
            {**selection_rows()["aarch64-apple-darwin"]["doc-all.log"], "buildScripts": -1},
            {**selection_rows()["aarch64-apple-darwin"]["doc-all.log"], "sha256": "A" * 64},
            {**selection_rows()["aarch64-apple-darwin"]["doc-all.log"], "sha256": "a" * 63},
        ):
            with self.subTest(row=row):
                policy = deepcopy(self.policy)
                policy["selectionManifests"]["aarch64-apple-darwin"]["doc-all.log"] = row
                with self.assertRaises(PolicyError):
                    selection_manifest_pins(policy)

    def test_changed_digest_or_counts_do_not_match_the_reviewed_pin(self):
        pin = selection_rows()["aarch64-apple-darwin"]
        self.assertEqual(require_selection_manifests(self.policy, "aarch64-apple-darwin", pin), pin)
        for stage, key, value in (
            ("compile-native.log", "sha256", "0" * 64),
            ("doc-all.log", "units", 186),
            ("compile-supplement-boolean.log", "buildScripts", 15),
            ("compile-supplement-bounds.log", "rustdoc", 1),
        ):
            with self.subTest(stage=stage, key=key):
                changed = deepcopy(pin)
                changed[stage][key] = value
                with self.assertRaisesRegex(PolicyError, "selection manifests differ"):
                    require_selection_manifests(self.policy, "aarch64-apple-darwin", changed)

    def test_unknown_target_cannot_receive_a_selection_pin(self):
        with self.assertRaises(PolicyError):
            selection_manifest_pin(self.policy, "x86_64-apple-darwin")

    def test_another_targets_pin_does_not_match(self):
        policy = deepcopy(self.policy)
        policy["selectionManifests"]["aarch64-apple-darwin"] = deepcopy(
            policy["selectionManifests"]["x86_64-unknown-linux-gnu"])
        with self.assertRaisesRegex(PolicyError, "selection manifests differ"):
            require_selection_manifests(policy, "aarch64-apple-darwin",
                                        selection_rows()["aarch64-apple-darwin"])
