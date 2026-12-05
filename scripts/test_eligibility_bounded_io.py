"""Exercise byte-bounded capture with real subprocesses."""

from io import BytesIO
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

from eligibility_bounded_io import OutputLimitError, run_bounded


class RunBoundedTests(unittest.TestCase):
    def test_merged_capture_preserves_order_at_exact_limit(self):
        output = BytesIO()
        command = (
            sys.executable, "-c",
            r"import os; os.write(1, b'\xff'); os.write(2, b'err'); os.write(1, b'end')",
        )
        self.assertEqual(run_bounded(command, stdout=output, stderr=output, limit=7), 0)
        self.assertEqual(output.getvalue(), b"\xfferrend")

    def test_merged_overflow_kills_the_child_before_it_can_finish(self):
        output = BytesIO()
        with TemporaryDirectory() as directory:
            marker = Path(directory, "finished")
            command = (
                sys.executable, "-c",
                "import os, pathlib, sys, time;"
                "os.write(1, b'abcd'); os.write(2, b'efgh');"
                "time.sleep(2); pathlib.Path(sys.argv[1]).touch()",
                str(marker),
            )
            with self.assertRaises(OutputLimitError):
                run_bounded(command, stdout=output, stderr=output, limit=6)
            self.assertFalse(marker.exists())
        self.assertEqual(output.getvalue(), b"abcdef")

    def test_split_streams_share_one_limit(self):
        stdout, stderr = BytesIO(), BytesIO()
        command = sys.executable, "-c", "import os; os.write(1, b'abcd'); os.write(2, b'1234')"
        with self.assertRaises(OutputLimitError):
            run_bounded(command, stdout=stdout, stderr=stderr, limit=6)

        self.assertEqual(len(stdout.getvalue()) + len(stderr.getvalue()), 6)
        self.assertIn(stdout.getvalue(), (b"ab", b"abcd"))
        self.assertIn(stderr.getvalue(), (b"12", b"1234"))

    def test_failure_status_is_returned_with_split_output(self):
        stdout, stderr = BytesIO(), BytesIO()
        command = (
            sys.executable, "-c",
            "import os, sys; os.write(1, b'partial'); os.write(2, b'failed'); sys.exit(17)",
        )
        self.assertEqual(run_bounded(command, stdout=stdout, stderr=stderr, limit=20), 17)
        self.assertEqual(stdout.getvalue(), b"partial")
        self.assertEqual(stderr.getvalue(), b"failed")

    def test_zero_limit_allows_an_empty_stream(self):
        output = BytesIO()
        self.assertEqual(
            run_bounded((sys.executable, "-c", "pass"), stdout=output, stderr=output, limit=0),
            0,
        )
        self.assertEqual(output.getvalue(), b"")

    def test_negative_limit_is_rejected_before_launch(self):
        output = BytesIO()
        with TemporaryDirectory() as directory:
            marker = Path(directory, "started")
            command = (
                sys.executable, "-c",
                "import pathlib, sys; pathlib.Path(sys.argv[1]).touch()",
                str(marker),
            )
            with self.assertRaises(ValueError):
                run_bounded(command, stdout=output, stderr=output, limit=-1)
            self.assertFalse(marker.exists())

    def test_cwd_and_env_are_forwarded(self):
        output = BytesIO()
        with TemporaryDirectory() as directory:
            Path(directory, "marker").touch()
            command = (
                sys.executable, "-c",
                "import os, pathlib; assert pathlib.Path('marker').is_file();"
                "os.write(1, os.environ['BOUNDED_IO_TEST'].encode('ascii'))",
            )
            env = dict(os.environ, BOUNDED_IO_TEST="passed")
            self.assertEqual(
                run_bounded(command, stdout=output, stderr=output, limit=6, cwd=directory, env=env),
                0,
            )
        self.assertEqual(output.getvalue(), b"passed")
