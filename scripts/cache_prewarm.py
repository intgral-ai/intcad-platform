"""Produce a bounded, typed receipt for one stock sccache disk object."""

import argparse
import hashlib
import json
from pathlib import Path
import re

PLATFORM_REV = "bf8988db47105666e33d29a5fad32d4d95d857db"
TARGET = "x86_64-unknown-linux-gnu"
MAX_BYTES = 8 * 1024 * 1024


def inventory(root):
    if root.is_symlink() or not root.is_dir():
        raise ValueError("expected a real cache directory")
    files = []
    for entry in root.rglob("*"):
        if entry.is_symlink() or not (entry.is_file() or entry.is_dir()):
            raise ValueError("unsupported cache entry")
        if entry.is_file():
            files.append(entry)
            if len(files) > 1:
                raise ValueError("expected exactly one object")
    if len(files) != 1:
        raise ValueError("expected exactly one object")
    obj = files[0]
    key = obj.name
    if not re.fullmatch(r"[a-f0-9]{64}", key) or obj.relative_to(root).parts != (key[0], key[1], key):
        raise ValueError("invalid stock cache path")
    with obj.open("rb") as stream:
        content = stream.read(MAX_BYTES + 1)
    if not 0 < len(content) <= MAX_BYTES:
        raise ValueError("cache object outside size limit")
    return {"suffix": f"{key[0]}/{key[1]}/{key[2]}/{key}",
            "bytes": len(content), "sha256": hashlib.sha256(content).hexdigest()}


def compile_context(metadata, artifacts, request):
    package, = [p for p in metadata["packages"] if p["name"] == "solidcraft-geom"]
    source = f"git+https://github.com/intgral-ai/intcad-platform?rev={PLATFORM_REV}"
    if package["source"] != f"{source}#{PLATFORM_REV}" or package["version"] != "0.1.3":
        raise ValueError("unexpected resolved Git unit")
    artifact, = [a for a in artifacts if a["reason"] == "compiler-artifact"
                 and a["package_id"] == package["id"] and a["target"]["name"] == "solidcraft_geom"]
    checkout = Path(package["manifest_path"]).parent
    argv = request["argv"]
    if (request["cwd"] != str(checkout) or not checkout.is_relative_to("/cargo/git/checkouts")
        or request["primary_package"] is not False or request["cargo_net_offline"] != "true"
        or argv[0] != "/tools/bin/rustc" or str(checkout / "src/lib.rs") not in argv
        or argv[argv.index("--crate-name") + 1] != "solidcraft_geom"
        or argv[argv.index("--target") + 1] != TARGET or argv[argv.index("--crate-type") + 1] != "lib"
        or "opt-level=3" not in argv or artifact["profile"]["opt_level"] != "3"
        or artifact["target"]["kind"] != ["lib"] or artifact["fresh"] is not False):
        raise ValueError("unexpected rustc context")
    features = sorted(a[9:-1] for a in argv if re.fullmatch(r'feature="[^"]+"', a))
    if features != sorted(artifact["features"]):
        raise ValueError("feature disagreement")
    return {"package_id": package["id"], "features": features, "profile": "release", "target": TARGET,
            "invocation_sha256": hashlib.sha256(json.dumps(request, sort_keys=True).encode()).hexdigest()}


def make_receipt(stats, lock, metadata, artifacts, request, run_id, workflow_sha, obj):
    if run_id <= 0 or not re.fullmatch(r"[a-f0-9]{40}", workflow_sha):
        raise ValueError("invalid run identity")
    stats = stats["stats"]
    if (stats["compile_requests"] != 1 or stats["cache_writes"] != 1
        or stats["compilations"] != 1 or stats["cache_misses"]["counts"] != {"Rust": 1}
        or stats["cache_hits"]["counts"] or stats["cache_errors"]["counts"]
        or any(stats[name] for name in
               ("cache_read_errors", "cache_write_errors", "cache_timeouts", "compile_fails"))):
        raise ValueError("expected one clean producer miss and write")
    return {
        "schema": 1, "repository_id": 1472230006, "run_id": run_id, "attempt": 1,
        "workflow_sha": workflow_sha, "platform_revision": PLATFORM_REV,
        "lock_sha256": hashlib.sha256(lock).hexdigest(),
        "rust": "1.99.1", "sccache": "0.18.0", "compile": compile_context(metadata, artifacts, request),
        "objects": [obj],
    }


def main():
    parser = argparse.ArgumentParser()
    for arg in ("cache", "stats", "lock", "metadata", "artifacts", "request"):
        parser.add_argument(arg, type=Path)
    parser.add_argument("run_id", type=int)
    parser.add_argument("workflow_sha")
    args = parser.parse_args()
    try:
        receipt = make_receipt(
            json.loads(args.stats.read_bytes()), args.lock.read_bytes(),
            json.loads(args.metadata.read_bytes()),
            [json.loads(line) for line in args.artifacts.read_text().splitlines()],
            json.loads(args.request.read_bytes()), args.run_id, args.workflow_sha, inventory(args.cache),
        )
    except ValueError as error:
        parser.error(str(error))
    print(json.dumps(receipt, sort_keys=True, separators=(",", ":")))


if __name__ == "__main__":
    main()
