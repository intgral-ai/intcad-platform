"""Create and independently read back one pristine public cache object.

No AWS credentials or network clients are created here. The trusted caller
must admit the protected producer run, isolate its build from credentials,
and supply a narrowly authorized, retry-disabled writer and an independent
read-only client.
An exception returns no admission record; this module never overwrites,
deletes, retries, or writes to a private prefix.
"""

import base64
import hashlib
import json
import re

from cache_prewarm import MAX_BYTES, PLATFORM_REV, TARGET

BUCKET = "intgral-intcad-ci-cache-568714296605-eu-west-2"
OWNER = "568714296605"


class PublishError(ValueError):
    pass


def require(condition, message):
    if not condition:
        raise PublishError(message)


def _digest(data):
    return hashlib.sha256(data).hexdigest()


def _strict_json(raw):
    def pairs(items):
        obj = dict(items)
        require(len(obj) == len(items), "duplicate receipt field")
        return obj
    try:
        return json.loads(raw, object_pairs_hook=pairs)
    except (json.JSONDecodeError, UnicodeError) as error:
        raise PublishError("malformed producer receipt") from error


def _admit(raw, pinned_receipt, workflow_sha, run, data):
    require(type(raw) is bytes and 0 < len(raw) <= 64 * 1024 and _digest(raw) == pinned_receipt,
            "receipt differs from the admitted bytes")
    require(type(run) is int and 0 < run < 10**20
            and isinstance(workflow_sha, str) and re.fullmatch(r"[a-f0-9]{40}", workflow_sha),
            "invalid expected workflow identity")
    record = _strict_json(raw)
    require(isinstance(record, dict)
            and all(type(record.get(k)) is int for k in ("schema", "repository_id", "attempt", "run_id"))
            and (record["schema"], record["repository_id"], record["attempt"], record["run_id"])
                == (1, 1472230006, 1, run)
            and record.get("workflow_sha") == workflow_sha
            and record.get("platform_revision") == PLATFORM_REV
            and record.get("rust") == "1.99.1" and record.get("sccache") == "0.18.0",
            "protected producer identity mismatch")
    compile = record.get("compile")
    lock = record.get("lock_sha256")
    package = f"git+https://github.com/intgral-ai/intcad-platform?rev={PLATFORM_REV}#solidcraft-geom@0.1.3"
    require(isinstance(lock, str) and re.fullmatch(r"[a-f0-9]{64}", lock)
            and isinstance(compile, dict)
            and set(compile) == {"package_id", "features", "profile", "target", "invocation_sha256"}
            and compile["package_id"] == package and compile["target"] == TARGET
            and compile["profile"] == "release", "invalid public build context")
    features, invocation = compile["features"], compile["invocation_sha256"]
    require(isinstance(invocation, str) and re.fullmatch(r"[a-f0-9]{64}", invocation)
            and isinstance(features, list) and all(isinstance(f, str) for f in features)
            and features == sorted(set(features)), "invalid public invocation context")
    # Canonical version-1 context encoding consumed by the Client copier.
    context = {k: record[k] for k in ("platform_revision", "lock_sha256", "compile")}
    context_sha = _digest(json.dumps(context, separators=(",", ":"), sort_keys=True).encode())
    prefix = f"shared/d2/sccache/int1501/{context_sha}/run-{run}-1/"
    objects = record.get("objects")
    require(isinstance(objects, list) and len(objects) == 1, "expected a single producer object")
    obj, = objects
    require(isinstance(obj, dict) and set(obj) == {"suffix", "bytes", "sha256"}, "invalid object row")
    suffix = obj["suffix"]
    require(isinstance(suffix, str), "invalid stock suffix")
    key = suffix.rsplit("/", 1)[-1]
    require(re.fullmatch(r"[a-f0-9]{64}", key) and suffix == f"{key[0]}/{key[1]}/{key[2]}/{key}"
            and type(obj["bytes"]) is int and 0 < obj["bytes"] <= MAX_BYTES
            and type(data) is bytes and len(data) == obj["bytes"] and _digest(data) == obj["sha256"],
            "stock key, object length, or SHA-256 mismatch")
    return prefix, context_sha, obj


def _list(reader, prefix):
    page = reader.list_objects_v2(Bucket=BUCKET, ExpectedBucketOwner=OWNER, Prefix=prefix, MaxKeys=2)
    rows = page.get("Contents", [])
    require(page.get("IsTruncated") is False and not page.get("CommonPrefixes")
            and isinstance(rows, list) and len(rows) <= 1, "shared run prefix contains unexpected entries")
    return rows


def _create(writer, key, obj, object_bytes):
    result = writer.put_object(
        Bucket=BUCKET, ExpectedBucketOwner=OWNER, Key=key, Body=object_bytes,
        ContentLength=obj["bytes"], IfNoneMatch="*", ServerSideEncryption="AES256",
        ChecksumSHA256=base64.b64encode(bytes.fromhex(obj["sha256"])).decode("ascii"),
    )
    etag = result.get("ETag")
    require(isinstance(etag, str) and bool(etag), "write is missing object identity")
    return etag


def create_pending_seed(store, raw_receipt, receipt_sha256, workflow_sha, run, object_bytes):
    """Create one object without claiming independent readback.

    The trusted caller must enforce exclusive prefix authority and a single
    wire PUT. The adapter needs only prefix listing and conditional creation;
    Client must independently verify the exact bytes and prefix.
    """
    prefix, context, obj = _admit(raw_receipt, receipt_sha256, workflow_sha, run, object_bytes)
    require(not _list(store, prefix), "shared run prefix must start empty")
    _create(store, prefix + obj["suffix"], obj, object_bytes)
    return {"schema": 1, "state": "pending-client-readback", "producer_run": run,
            "producer_workflow_sha": workflow_sha, "receipt_sha256": receipt_sha256,
            "shared_prefix": prefix, "public_context_sha256": context, "object": obj}


def publish_seed(writer, reader, raw_receipt, receipt_sha256, workflow_sha, run, object_bytes):
    """Publish one admitted object to the derived prefix, with immutable bytes.

    The caller must establish that the admitted receipt and object originate
    from this run and that the short-lived sessions are scoped to the exact
    exclusive prefix. Separate adapters are not proof of separate credentials.
    """
    require(writer is not reader, "independent reader required")
    prefix, context, obj = _admit(raw_receipt, receipt_sha256, workflow_sha, run, object_bytes)
    require(not _list(reader, prefix), "shared run prefix must start empty")
    key = prefix + obj["suffix"]
    etag = _create(writer, key, obj, object_bytes)
    expected = {"Key": key, "Size": obj["bytes"], "ETag": etag}

    def confirm_listing():
        entries = _list(reader, prefix)
        require(len(entries) == 1 and isinstance(entries[0], dict)
                and all(entries[0].get(field) == value for field, value in expected.items()),
                "unexpected post-write object listing")

    confirm_listing()
    response = reader.get_object(Bucket=BUCKET, ExpectedBucketOwner=OWNER, Key=key, IfMatch=etag)
    body = response["Body"]
    try:
        require(response.get("ContentLength") == obj["bytes"] and response.get("ETag") == etag
                and response.get("ServerSideEncryption") == "AES256", "readback identity or encryption mismatch")
        data = body.read(obj["bytes"] + 1)
        require(len(data) == obj["bytes"] and _digest(data) == obj["sha256"], "readback SHA-256 mismatch")
    finally:
        body.close()
    confirm_listing()
    return {"schema": 1, "producer_run": run, "producer_workflow_sha": workflow_sha,
            "receipt_sha256": receipt_sha256, "shared_prefix": prefix, "public_context_sha256": context, "object": obj}
