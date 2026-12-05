"""Exercise qualification collection and the exact-three admission boundary."""

from copy import deepcopy
import unittest

import release_eligibility as eligibility


class EligibilityTests(unittest.TestCase):
    def setUp(self):
        self.context = {"controlSha": "a" * 40, "runId": 3301, "runAttempt": 1}
        self.policy = "b" * 64
        self.lanes = {target: {
            **self.context, "target": target, "policySha256": self.policy, "conclusion": "success",
            "jobId": i, "artifactId": i + 10, "artifactSha256": "sha256:" + "c" * 64,
            "recordSha256": "d" * 64,
        } for i, target in enumerate(eligibility.TARGETS, 1)}

    def test_only_exact_three_successful_same_attempt_lanes_emit_eligibility(self):
        record = eligibility.aggregate(self.context, self.policy, list(self.lanes.values()))
        self.assertEqual(record["kind"], "platform-release-eligibility")
        self.assertEqual(record["runAttempt"], 1)
        self.assertEqual(set(record["lanes"]), set(self.lanes))
        for bad in (
            list(self.lanes.values())[:-1],
            [*self.lanes.values(), next(iter(self.lanes.values()))],
        ):
            with self.assertRaises(eligibility.EligibilityError):
                eligibility.aggregate(self.context, self.policy, bad)

    def test_failed_mixed_or_duplicate_lane_receipts_are_rejected(self):
        for change in (
            {"runAttempt": 2}, {"runId": 3300}, {"controlSha": "e" * 40},
            {"conclusion": "failure"}, {"policySha256": "e" * 64},
            {"jobId": 2}, {"artifactId": 12}, {"artifactSha256": "c" * 64},
        ):
            lanes = deepcopy(list(self.lanes.values()))
            lanes[0].update(change)
            with self.subTest(change=change), self.assertRaises(eligibility.EligibilityError):
                eligibility.aggregate(self.context, self.policy, lanes)

    def test_commands_fetch_once_then_list_execute_and_select_exact_supplements(self):
        target = "x86_64-unknown-linux-gnu"
        commands = eligibility.commands(target)
        self.assertEqual(commands["fetch.log"], ("cargo", "fetch", "--locked", "--target", target))
        self.assertTrue(all("--offline" in cmd for file, cmd in commands.items() if file != "fetch.log"))
        self.assertIn("--verbose", commands["compile-native.log"])
        self.assertIn("--no-run", commands["compile-native.log"])
        for kind in ("native", "doc"):
            self.assertIn("--list", commands[f"{kind}-all.log"])
            self.assertNotIn("--list", commands[f"{kind}-results.log"])
            self.assertIn("--no-fail-fast", commands[f"{kind}-results.log"])
        self.assertEqual(commands["supplement-boolean.log"][-3:],
                         ("crossing_cylinders_union_moved_far", "--ignored", "--exact"))
        self.assertEqual(commands["supplement-bounds.log"][-3:],
                         ("measure_surface_tests::a_cylinders_bounding_box_is_its_exact_one", "--ignored", "--exact"))

    def test_doc_first_build_and_executions_emit_artifact_events(self):
        commands = eligibility.commands("x86_64-unknown-linux-gnu")
        for stage in ("doc-all.log", "doc-ignored.log", "doc-results.log"):
            with self.subTest(stage=stage):
                self.assertIn("--verbose", commands[stage])
                self.assertIn("--message-format=json-render-diagnostics", commands[stage])
        for stage in ("native-results.log", "supplement-boolean.log", "supplement-bounds.log"):
            with self.subTest(stage=stage):
                self.assertIn("--message-format=json-render-diagnostics", commands[stage])
                self.assertNotIn("--verbose", commands[stage])
