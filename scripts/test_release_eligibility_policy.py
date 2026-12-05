"""Tests for the fixed native inventory and explicit ignored-test dispositions."""

from copy import deepcopy
import json
from pathlib import Path
import unittest

from release_eligibility_policy import PolicyError, inventory_digest, verify_inventory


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

    def test_ignored_dispositions_are_exact_not_missing_duplicate_or_unknown(self):
        first, second = self.policy["ignored"]
        for rows in ([first], [first, second, first], [first | {"disposition": "pass"}, second]):
            with self.subTest(rows=rows), self.assertRaises(PolicyError):
                verify_inventory(self.policy | {"ignored": rows}, self.target, self.listings)

    def test_public_policy_keeps_two_required_supplements_and_two_limits(self):
        policy = json.loads(Path(__file__).with_name("release-eligibility-policy.json").read_text())
        self.assertEqual(policy["source"]["revision"], "bf8988db47105666e33d29a5fad32d4d95d857db")
        self.assertEqual({target: p["native-all"]["cases"] for target, p in policy["targets"].items()}, {
            "x86_64-unknown-linux-gnu": 6756, "x86_64-pc-windows-msvc": 6696, "aarch64-apple-darwin": 6746,
        })
        approvals = {
            kind: {r["case"] for r in policy["ignored"] if r["disposition"] == kind}
            for kind in ("required-supplement", "known-limitation")
        }
        self.assertEqual(approvals, {
            "required-supplement": {"crossing_cylinders_union_moved_far",
                                    "measure_surface_tests::a_cylinders_bounding_box_is_its_exact_one"},
            "known-limitation": {"measure_surface_tests::a_cylinders_volume_is_its_exact_value",
                                 "tests::solidcore_refuses_an_ascii_file_of_junk"},
        })
