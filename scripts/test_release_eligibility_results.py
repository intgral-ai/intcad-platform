"""Exercise exact runtime identities instead of relying on Cargo totals."""

import unittest

from release_eligibility_results import (
    ResultError, reconcile_results, verify_required_cases, verify_supplement,
)


SUITE = "engine [src/lib.rs]"
HEADER = r"     Running unittests src\lib.rs (D:\a b\deps\engine-0123456789abcdef.exe)" + "\n"


def report(rows, *, passed, ignored, filtered=0):
    return (HEADER + f"\nrunning {len(rows)} tests\n" + "\n".join(rows) + "\n\n"
            f"test result: ok. {passed} passed; 0 failed; {ignored} ignored; 0 measured; "
            f"{filtered} filtered out; finished in 0.02s\n").encode()


class ReleaseResultsTests(unittest.TestCase):
    def test_native_execution_reconciles_exact_cases_and_retains_ignore(self):
        raw = report(["test foo::a ... ok", "test foo::b ... ignored, reason"], passed=1, ignored=1)
        self.assertEqual(reconcile_results({SUITE: ["foo::a", "foo::b"]}, {SUITE: ["foo::b"]}, raw),
                         {SUITE: {"foo::a": "passed", "foo::b": "ignored"}})

    def test_identity_substitution_and_runtime_skip_fail_even_with_plausible_totals(self):
        for rows in (["test foo::c ... ok", "test foo::b ... ignored"],
                     ["test foo::a ... ignored", "test foo::b ... ok"]):
            with self.subTest(rows=rows), self.assertRaises(ResultError):
                reconcile_results({SUITE: ["foo::a", "foo::b"]}, {SUITE: ["foo::b"]},
                                  report(rows, passed=1, ignored=1))

    def test_slow_test_warning_is_not_a_result_but_still_requires_one(self):
        raw = report(["test foo::a ... ok"], passed=1, ignored=0)
        progress = b"test foo::a has been running for over 60 seconds\n"
        self.assertEqual(reconcile_results({SUITE: ["foo::a"]}, {SUITE: []},
                                           raw.replace(b"test foo::a", progress + b"test foo::a")),
                         {SUITE: {"foo::a": "passed"}})
        with self.assertRaises(ResultError):
            reconcile_results({SUITE: ["foo::a"]}, {SUITE: []}, raw.replace(b"test foo::a ... ok", progress))

    def test_required_supplement_never_uses_zero_cases_or_the_normal_ignored_row(self):
        verify_supplement(SUITE, "foo::a", report(["test foo::a ... ok"], passed=1, ignored=0, filtered=16))
        for raw in (report([], passed=0, ignored=0, filtered=16),
                    report(["test foo::a ... ignored"], passed=0, ignored=1, filtered=16),
                    report(["test foo::b ... ok"], passed=1, ignored=0, filtered=16)):
            with self.subTest(raw=raw), self.assertRaises(ResultError):
                verify_supplement(SUITE, "foo::a", raw)

    def test_missing_suite_filtered_cases_and_bad_summary_fail(self):
        raw = report(["test foo::a ... ok"], passed=1, ignored=0)
        cases = {SUITE: ["foo::a"], "geom [src/lib.rs]": []}
        with self.assertRaises(ResultError):
            reconcile_results(cases, {suite: [] for suite in cases}, raw)
        for wrong in (raw.replace(b"0 filtered out", b"1 filtered out"),
                      raw.replace(b"1 passed", b"0 passed"),
                      raw.replace(b"test foo::a ... ok", b"test foo::a ... ok\ntest foo::b ... FAILED")):
            with self.subTest(wrong=wrong), self.assertRaises(ResultError):
                reconcile_results({SUITE: ["foo::a"]}, {SUITE: []}, wrong)


class RequiredCaseTests(unittest.TestCase):
    def test_filters_admit_exactly_the_reviewed_cases(self):
        raw = report(["test foo::a ... ok"], passed=1, ignored=0, filtered=16)
        self.assertEqual(verify_required_cases({SUITE: ["foo::a", "foo::b"]}, raw, [(SUITE, "foo::a")]),
                         {SUITE: {"foo::a": "passed"}})

    def test_required_cases_keep_their_own_suite(self):
        engine = report(["test foo::a ... ok"], passed=1, ignored=0, filtered=16)
        geom = engine.replace(b"engine-0123456789abcdef.exe", b"geom-0123456789abcdef.exe")
        geom = geom.replace(b"foo::a", b"bar::c")
        required = [(SUITE, "foo::a"), ("geom [src/lib.rs]", "bar::c")]
        self.assertEqual(
            verify_required_cases({SUITE: ["foo::a"], "geom [src/lib.rs]": ["bar::c"]},
                                  engine + geom, required),
            {SUITE: {"foo::a": "passed"}, "geom [src/lib.rs]": {"bar::c": "passed"}})

    def test_missing_extra_ignored_or_unknown_required_cases_fail(self):
        raw = report(["test foo::a ... ok"], passed=1, ignored=0, filtered=16)
        for listed, raw_case, required in (
            ({SUITE: ["foo::a", "foo::b"]},
             report(["test foo::a ... ok", "test foo::b ... ok"], passed=2, ignored=0, filtered=15),
             [(SUITE, "foo::a")]),
            ({SUITE: ["foo::a"]}, report([], passed=0, ignored=0, filtered=17), [(SUITE, "foo::a")]),
            ({SUITE: ["foo::a"]},
             report(["test foo::a ... ignored"], passed=0, ignored=1, filtered=16),
             [(SUITE, "foo::a")]),
            ({SUITE: []}, raw, [(SUITE, "foo::a")]),
        ):
            with self.subTest(required=required, raw=raw_case), self.assertRaises(ResultError):
                verify_required_cases(listed, raw_case, required)
