"""Stream subprocess output under a single byte limit."""

from concurrent.futures import FIRST_EXCEPTION, ThreadPoolExecutor, wait
import subprocess
from threading import Lock
from typing import BinaryIO


class OutputLimitError(ValueError):
    """The command produced more than the allowed number of bytes."""


def run_bounded(
    command, *, stdout: BinaryIO, stderr: BinaryIO, limit: int, cwd=None, env=None,
) -> int:
    """Copy up to limit bytes and return the exit code, or kill on overflow."""
    if limit < 0:
        raise ValueError("subprocess output limit must be nonnegative")

    merged = stdout is stderr
    remaining = limit
    budget_lock = Lock()

    def copy(source, target):
        nonlocal remaining
        while chunk := source.read(64 * 1024):
            with budget_lock:
                allowed = min(len(chunk), remaining)
                pending = memoryview(chunk)[:allowed]
                while pending:
                    written = target.write(pending)
                    if not written:
                        raise OSError("could not write subprocess output")
                    remaining -= written
                    pending = pending[written:]
                if allowed < len(chunk):
                    raise OutputLimitError(f"subprocess output exceeds {limit} bytes")

    # Threads drain both pipes without relying on POSIX-only pipe selection.
    with subprocess.Popen(
        command, cwd=cwd, env=env, stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT if merged else subprocess.PIPE, bufsize=0,
    ) as process, ThreadPoolExecutor(max_workers=1 if merged else 2) as readers:
        try:
            copies = [readers.submit(copy, process.stdout, stdout)]
            if not merged:
                copies.append(readers.submit(copy, process.stderr, stderr))
            finished, _ = wait(copies, return_when=FIRST_EXCEPTION)
            for task in finished:
                task.result()
            return process.wait()
        except BaseException:
            # Kill before joining readers and reaping the process.
            process.kill()
            raise
