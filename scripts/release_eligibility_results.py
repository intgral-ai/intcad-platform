"""Reconcile the pinned native suite and case identities with libtest outcomes."""

from collections import Counter
import re


class ResultError(ValueError):
    """A required runtime outcome is absent, ambiguous or not passing."""


SUMMARY = re.compile(
    r"test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured; "
    r"(\d+) filtered out; finished in \d+(?:\.\d+)?s"
)


def require(condition, reason):
    if not condition:
        raise ResultError(reason)


def suite_header(line):
    native = re.fullmatch(r"\s*Running (?:unittests )?(.+) \((.+)\)", line)
    doc = re.fullmatch(r"\s*Doc-tests (\w+)", line)
    if native:
        path = native[1].replace("\\", "/")
        exe = native[2].replace("\\", "/").rsplit("/", 1)[-1]
        stem, n = re.subn(r"-[0-9a-f]{16}(?:\.exe)?$", "", exe)
        require(n == 1, "unexpected test executable identity")
        return f"{stem} [{path}]"
    return doc[1] if doc else None


def parse_results(raw):
    suites = {}
    filtered = {}
    suite = None
    announced = None
    rows = {}
    progressing = set()
    for line in raw.decode("utf-8").splitlines():
        header = suite_header(line)
        if header is not None:
            require(suite is None and header not in suites, "incomplete or duplicate result suite")
            suite = header
        elif (running := re.fullmatch(r"running (\d+) tests?", line)):
            require(suite is not None and announced is None, "missing or repeated suite test count")
            announced = int(running[1])
        elif (case := re.fullmatch(r"test (.+) \.\.\. (ok|ignored(?:, .+)?)", line)):
            require(suite is not None and announced is not None and case[1] not in rows,
                    "missing suite or duplicate result case")
            rows[case[1]] = "passed" if case[2] == "ok" else "ignored"
        elif (progress := re.fullmatch(r"test (.+) has been running for over \d+ seconds", line)):
            require(suite is not None and announced is not None, "test progress outside a running suite")
            progressing.add(progress[1])
        elif line.startswith("test result:"):
            summary = SUMMARY.fullmatch(line)
            require(suite is not None and summary is not None, "failed or malformed test summary")
            passed, failed, ignored, measured, omitted = map(int, summary.groups())
            totals = Counter(rows.values())
            require(announced == len(rows) and passed == totals["passed"] and ignored == totals["ignored"]
                    and failed == measured == 0
                    and all(rows.get(case) == "passed" for case in progressing),
                    "suite results disagree with test counts")
            suites[suite], filtered[suite] = rows, omitted
            suite = None
            announced = None
            rows = {}
            progressing.clear()
        elif line.startswith("test "):
            raise ResultError("failed or unrecognized runtime case outcome")
    require(suite is None and suites, "no complete test result or unfinished suite")
    return suites, filtered


def reconcile_results(listed, ignored, raw):
    results, filtered = parse_results(raw)
    require(results.keys() == listed.keys() == ignored.keys() and not any(filtered.values()),
            "missing/extra result suite or filtered full-suite run")
    expected = {}
    for suite, cases in listed.items():
        skipped = set(ignored[suite])
        require(skipped <= set(cases), "ignored identity is outside the listed suite")
        expected[suite] = {case: "ignored" if case in skipped else "passed" for case in cases}
    require(results == expected, "executed case identities or outcomes do not match policy")
    return results


def verify_supplement(suite, case, raw):
    results, _ = parse_results(raw)
    require(results == {suite: {case: "passed"}}, "required supplement did not actually run and pass")


def verify_required_cases(listed, raw, required):
    """Require exactly the reviewed release cases to run and pass, ignoring filters."""
    results, _ = parse_results(raw)
    rows = {(suite, case): status for suite, cases in results.items() for case, status in cases.items()}
    require(all(status == "passed" for status in rows.values()), "a selected native case did not pass")
    require(set(rows) == set(required), "executed native cases differ from the reviewed selection")
    for suite, case in required:
        require(suite in listed and case in listed[suite], "selected native case is outside the pinned inventory")
    proofs = {}
    for suite, case in required:
        proofs.setdefault(suite, {})[case] = "passed"
    return proofs
