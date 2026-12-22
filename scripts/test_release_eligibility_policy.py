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
        "compile-native.log": (209, 23, 0, "c83e2a6fdbd58852fa6411f7240f8efb3ba58a1fdc851f8fe5620c37fe8b5c06"),
        "doc-all.log": (178, 23, 12, "622ed5790eefa56fd34d427e6344e497f11c902fa6a4fa72b7a187760d7da9de"),
        "compile-supplement-boolean.log": (65, 14, 0, "804c015fcee4b4eb8ad2fd5dc06ca0797034fb97e0060e504763fcd0754a0b40"),
        "compile-supplement-bounds.log": (170, 23, 0, "4e60420197a5b1d87784a94ba6134328179897def35cb9b10c11f1cecc43ffed"),
    },
    "x86_64-pc-windows-msvc": {
        "compile-native.log": (211, 22, 0, "2c6b5effc6183d6d66719a7b2d0a58bd26a11bd007fe55c4c0bd8ea44493f4d5"),
        "doc-all.log": (180, 22, 12, "d71e7402461bbb9bd45e3a892fd223ecbfc903a3b9720174b67974ce1e623468"),
        "compile-supplement-boolean.log": (63, 13, 0, "1568808aeabd4ba6d2b726ec7555ff08c0aedbcd9a66364de12e82327e678bc1"),
        "compile-supplement-bounds.log": (172, 22, 0, "33ef76bc153e2a7119a81d0a372615589e7308d74931fb6ae0713bd98c95da3c"),
    },
    "aarch64-apple-darwin": {
        "compile-native.log": (218, 26, 0, "c5876908eca3447e9499f1a31b082f0b8bd2a84e9d359eca754e90aad52e36a4"),
        "doc-all.log": (187, 26, 12, "317ce4bafbc76a3a55dff508c557cc0b3a0c53740fc4f028bd517d09e8ed7268"),
        "compile-supplement-boolean.log": (64, 14, 0, "e8de55c21a9ca0668010f71c35bba572f584b9337fe251e7ffbb8fb8648bb503"),
        "compile-supplement-bounds.log": (178, 26, 0, "808971efd01223e6da0ff283204d0006d5c315349e18a2ec8562894d05a24c71"),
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
            "revision": "02b4f5166895589d9044d491fc6679d352a60ac9",
            "tree": "c941eb69e2d29f4df23c9f6e63a5996aa7289f4b",
            "lockSha256": "194a99fa3929a15b8bad1bd14f38192df0d9954fdaeba5d174c720e88263e0e1",
        })
        self.assertEqual({target: p["native-all"]["cases"] for target, p in policy["targets"].items()}, {
            "x86_64-unknown-linux-gnu": 7006, "x86_64-pc-windows-msvc": 6945, "aarch64-apple-darwin": 6996,
        })
        # Independent pin of the 12 identity digests and cardinalities derived
        # from the three verified inventory artifacts, not from a future run.
        self.assertEqual(inventory_digest(policy["targets"]),
                         "4415e21213774c9c5d1c53b81ca879fcf3202d52229cf6a5f719c521bce2e110")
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
