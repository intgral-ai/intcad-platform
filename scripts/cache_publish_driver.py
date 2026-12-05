"""Trusted handoff from a completed isolated Platform build to the publisher."""

from contextlib import ExitStack
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess

from cache_prewarm import MAX_BYTES, make_receipt
from cache_publish import PublishError, _admit, _strict_json, publish_seed, require

RECEIPT_LIMIT = 64 * 1024
DIR_FLAGS = os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC
FILE_FLAGS = os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC


@dataclass(frozen=True)
class Candidate:
    receipt: bytes
    receipt_sha256: str
    prefix: str
    object: dict
    data: bytes


def isolated_command(root):
    """Construct the Jammy sandbox argv; root is a fresh trusted staging directory."""
    root = Path(root).absolute()
    command = [
        "bwrap", "--unshare-all", "--die-with-parent", "--new-session",
        "--cap-drop", "ALL", "--clearenv", "--proc", "/proc", "--dev", "/dev",
        "--tmpfs", "/tmp", "--dir", "/home/build", "--dir", "/run",
    ]
    for path in ("/usr", "/lib", "/lib64", "/etc/alternatives"):
        command.extend(("--ro-bind", path, path))
    command.extend(("--symlink", "usr/bin", "/bin"))
    for name, mountpoint in (("fixture", "/src/desktop"), ("cargo", "/cargo"),
                             ("tools", "/tools"), ("controls", "/controls")):
        command.extend(("--ro-bind", str(root / name), mountpoint))
    for name, mountpoint in (("cache", "/cache"), ("target", "/target"), ("output", "/out")):
        command.extend(("--bind", str(root / name), mountpoint))
    for name, value in {
        "PATH": "/usr/bin:/bin", "HOME": "/home/build", "LC_ALL": "C.UTF-8",
        "CARGO_HOME": "/cargo", "CARGO_TARGET_DIR": "/target", "CARGO_INCREMENTAL": "0",
        "CARGO_NET_OFFLINE": "true", "RUSTC": "/tools/bin/rustc",
        "SCCACHE_DIR": "/cache", "SCCACHE_SERVER_UDS": "/tmp/sccache.sock",
        "SCCACHE_CACHE_SIZE": "16M", "SCCACHE_BINARY": "/controls/sccache",
        "PREWARM_REQUEST": "/out/prewarm-request.json", "RUSTC_WRAPPER": "/controls/rustc-wrapper",
    }.items():
        command.extend(("--setenv", name, value))
    command.extend(("--chdir", "/src/desktop", "--", "/bin/bash", "/controls/build-prewarm.sh"))
    return command


def run_isolated_build(root, workflow_sha, run):
    """Run the staged build and generate its typed receipt after namespace exit."""
    with (root / "sandbox.log").open("xb") as log:
        subprocess.run(isolated_command(root), check=True, timeout=540,
                       stdin=subprocess.DEVNULL, stdout=log, stderr=log,
                       env={"PATH": "/usr/bin:/bin"})
    # Do not let the receipt generator follow paths written by the build.
    # Its inputs are bounded regular files copied after sandbox teardown.
    root_fd = os.open(root, DIR_FLAGS)
    try:
        def read_output(name):
            return _read(root_fd, ("output", name), MAX_BYTES)

        obj, _ = _read_object(root_fd)
        receipt = make_receipt(
            _strict_json(read_output("stats.json")),
            _read(root_fd, ("fixture", "Cargo.lock"), MAX_BYTES),
            _strict_json(read_output("metadata.json")),
            [_strict_json(line) for line in read_output("artifacts.jsonl").splitlines()],
            _strict_json(read_output("prewarm-request.json")), run, workflow_sha, obj,
        )
    finally:
        os.close(root_fd)
    with (root / "prewarm.json").open("x", encoding="utf-8") as stream:
        print(json.dumps(receipt, sort_keys=True, separators=(",", ":")), file=stream)


def _read(root_fd, parts, limit):
    with ExitStack() as stack:
        fd = root_fd
        for part in parts[:-1]:
            fd = os.open(part, DIR_FLAGS, dir_fd=fd)
            stack.callback(os.close, fd)
        fd = os.open(parts[-1], FILE_FLAGS, dir_fd=fd)
        with os.fdopen(fd, "rb") as stream:
            info = os.fstat(stream.fileno())
            require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1
                    and 0 < info.st_size <= limit, "invalid producer output file")
            data = stream.read(limit + 1)
            require(len(data) == info.st_size, "producer output size changed")
            return data


def _require_fresh(root_fd):
    info = os.fstat(root_fd)
    require(info.st_uid == os.geteuid() and info.st_mode & 0o077 == 0,
            "producer stage must be controller-owned and private")
    try:
        os.stat("prewarm.json", dir_fd=root_fd, follow_symlinks=False)
    except FileNotFoundError:
        pass
    else:
        raise PublishError("expected a fresh producer stage, not an existing receipt")
    for name in ("cache", "target", "output"):
        try:
            fd = os.open(name, DIR_FLAGS, dir_fd=root_fd)
        except FileNotFoundError:
            continue
        except OSError as error:
            raise PublishError("expected a fresh producer directory") from error
        try:
            with os.scandir(fd) as entries:
                require(next(entries, None) is None, "expected a fresh producer directory")
        finally:
            os.close(fd)


def _read_object(root_fd):
    def sole_name(fd):
        with os.scandir(fd) as entries:
            item = next(entries, None)
            require(item is not None and next(entries, None) is None,
                    "expected a single stock object")
            return item.name

    with ExitStack() as stack:
        fd = os.open("cache", DIR_FLAGS, dir_fd=root_fd)
        stack.callback(os.close, fd)
        shards = []
        for _ in range(2):
            shard = sole_name(fd)
            require(re.fullmatch(r"[a-f0-9]", shard), "invalid stock shard")
            shards.append(shard)
            fd = os.open(shard, DIR_FLAGS, dir_fd=fd)
            stack.callback(os.close, fd)
        key = sole_name(fd)
        require(re.fullmatch(r"[a-f0-9]{64}", key) and shards == list(key[:2]), "invalid stock key")
        data = _read(fd, (key,), MAX_BYTES)
    return {"suffix": f"{key[0]}/{key[1]}/{key[2]}/{key}", "bytes": len(data),
            "sha256": hashlib.sha256(data).hexdigest()}, data


def build_candidate(root, workflow_sha, run, build):
    """Read bounded immutable copies after the build and before requesting sessions.

    The trusted caller owns the parent of root and must ensure that build()
    has torn down the entire compile namespace before returning.
    """
    try:
        root_fd = os.open(root, DIR_FLAGS)
    except OSError as error:
        raise PublishError("invalid producer output directory") from error
    try:
        _require_fresh(root_fd)
        build(root)
        try:
            receipt = _read(root_fd, ("prewarm.json",), RECEIPT_LIMIT)
            obj, data = _read_object(root_fd)
        except OSError as error:
            raise PublishError("cannot read producer outputs safely") from error
    finally:
        os.close(root_fd)
    digest = hashlib.sha256(receipt).hexdigest()
    prefix, _, admitted = _admit(receipt, digest, workflow_sha, run, data)
    require(admitted == obj, "receipt stock key differs from build object")
    return Candidate(receipt, digest, prefix, obj, data)


def run_publish(root, workflow_sha, run, build, sessions):
    candidate = build_candidate(root, workflow_sha, run, build)
    writer, reader = sessions(candidate.prefix, candidate.prefix + candidate.object["suffix"])
    return publish_seed(writer, reader, candidate.receipt, candidate.receipt_sha256,
                        workflow_sha, run, candidate.data)
