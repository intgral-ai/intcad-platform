import base64
import hashlib
import io
import json
from types import SimpleNamespace
import unittest

import cache_publish


OBJ = b"stock cache bytes"
DIGEST = hashlib.sha256(OBJ).hexdigest()
K = "abc" + "9" * 61
SUFFIX = f"a/b/c/{K}"
BUCKET = "intgral-intcad-ci-cache-568714296605-eu-west-2"
OWNER = "568714296605"
WORKFLOW = "1" * 40
REV = "bf8988db47105666e33d29a5fad32d4d95d857db"


class Reader:
    def __init__(self, objects):
        self.objects = objects
        self.calls = []
        self.bad_readback = False
        self.race_on_readback = False
        self.truncated = False
        self.encryption = "AES256"

    def list_objects_v2(self, **kwargs):
        self.calls.append(("list", kwargs))
        if kwargs["Bucket"] != BUCKET or kwargs["ExpectedBucketOwner"] != OWNER:
            raise RuntimeError("unexpected bucket identity")
        if self.truncated:
            return {"IsTruncated": True, "Contents": []}
        keys = [k for k in self.objects if k.startswith(kwargs["Prefix"])]
        return {"IsTruncated": False, "Contents": [
            {"Key": k, "Size": len(self.objects[k]), "ETag": '"object"'} for k in keys
        ]}

    def get_object(self, **kwargs):
        self.calls.append(("get", kwargs))
        if kwargs["Bucket"] != BUCKET or kwargs["ExpectedBucketOwner"] != OWNER or kwargs["IfMatch"] != '"object"':
            raise RuntimeError("conditional read identity mismatch")
        body = self.objects[kwargs["Key"]]
        if self.bad_readback:
            body = b"!" * len(body)
        if self.race_on_readback:
            self.objects[kwargs["Key"].rsplit("/", 4)[0] + "/extra"] = OBJ
        return {"ContentLength": len(body), "ETag": '"object"', "ServerSideEncryption": self.encryption,
                "Body": io.BytesIO(body)}


class Writer:
    def __init__(self, objects):
        self.objects = objects
        self.calls = []
        self.race = False

    def put_object(self, **kwargs):
        self.calls.append(kwargs)
        actual = base64.b64encode(hashlib.sha256(kwargs["Body"]).digest()).decode("ascii")
        if kwargs["Bucket"] != BUCKET or kwargs["ExpectedBucketOwner"] != OWNER or kwargs["ChecksumSHA256"] != actual:
            raise RuntimeError("bucket or write checksum mismatch")
        key = kwargs["Key"]
        if self.race:
            self.objects[key] = b"another writer"
        if key in self.objects and kwargs["IfNoneMatch"] == "*":
            raise RuntimeError("precondition failed")
        self.objects[key] = kwargs["Body"]
        return {"ETag": '"object"'}


class PublishTests(unittest.TestCase):
    def setUp(self):
        self.objects = {}
        self.reader = Reader(self.objects)
        self.writer = Writer(self.objects)
        self.build = {"platform_revision": REV, "lock_sha256": "2" * 64,
                      "compile": {"package_id": f"git+https://github.com/intgral-ai/intcad-platform?rev={REV}#solidcraft-geom@0.1.3",
                                  "features": [], "profile": "release", "target": "x86_64-unknown-linux-gnu",
                                  "invocation_sha256": "3" * 64}}
        self.receipt = self.build | {
            "schema": 1, "repository_id": 1472230006, "run_id": 41, "attempt": 1, "workflow_sha": WORKFLOW,
            "rust": "1.99.1", "sccache": "0.18.0",
            "objects": [{"suffix": SUFFIX, "sha256": DIGEST, "bytes": len(OBJ)}],
        }
        context = hashlib.sha256(json.dumps(self.build, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
        self.prefix = f"shared/d2/sccache/int1501/{context}/run-41-1/"

    def publish(self, *, raw=None, object_bytes=OBJ, digest=None, run=41, workflow=WORKFLOW):
        raw = json.dumps(self.receipt).encode() if raw is None else raw
        return cache_publish.publish_seed(self.writer, self.reader, raw,
                                          digest or hashlib.sha256(raw).hexdigest(), workflow, run, object_bytes)

    def test_original_suffix_conditional_create_and_independent_readback(self):
        result = self.publish()
        self.assertEqual(result["shared_prefix"], self.prefix)
        self.assertEqual(result["object"], self.receipt["objects"][0])
        put, = self.writer.calls
        self.assertEqual((put["Key"], put["IfNoneMatch"], put["Body"]), (self.prefix + SUFFIX, "*", OBJ))
        self.assertEqual(put["ServerSideEncryption"], "AES256")
        self.assertEqual([op for op, _ in self.reader.calls], ["list", "list", "get", "list"])
        self.assertEqual(self.reader.calls[2][1]["IfMatch"], '"object"')

    def test_pending_create_uses_list_put_only_and_binds_producer_receipt(self):
        store = SimpleNamespace(list_objects_v2=self.reader.list_objects_v2, put_object=self.writer.put_object)
        raw = json.dumps(self.receipt).encode()
        digest = hashlib.sha256(raw).hexdigest()
        result = cache_publish.create_pending_seed(store, raw, digest, WORKFLOW, 41, OBJ)
        self.assertEqual(result, {
            "schema": 1, "state": "pending-client-readback", "producer_run": 41,
            "producer_workflow_sha": WORKFLOW, "receipt_sha256": digest,
            "public_context_sha256": self.prefix.split("/")[4], "shared_prefix": self.prefix,
            "object": self.receipt["objects"][0],
        })
        self.assertEqual([op for op, _ in self.reader.calls], ["list"])
        put, = self.writer.calls
        self.assertEqual((put["Key"], put["Body"], put["IfNoneMatch"], put["ServerSideEncryption"]),
                         (self.prefix + SUFFIX, OBJ, "*", "AES256"))

    def test_pending_create_does_not_retry_after_ambiguous_write(self):
        def lost_response(**kwargs):
            self.writer.put_object(**kwargs)
            raise TimeoutError("response lost after put")

        store = SimpleNamespace(list_objects_v2=self.reader.list_objects_v2, put_object=lost_response)
        raw = json.dumps(self.receipt).encode()
        with self.assertRaises(TimeoutError):
            cache_publish.create_pending_seed(store, raw, hashlib.sha256(raw).hexdigest(), WORKFLOW, 41, OBJ)
        self.assertEqual(len(self.writer.calls), 1)
        self.assertEqual(self.objects, {self.prefix + SUFFIX: OBJ})

    def test_mismatched_producer_or_object_never_acquires_storage(self):
        for args in ({"digest": "0" * 64}, {"run": 42}, {"workflow": "0" * 40},
                     {"object_bytes": b"!" * len(OBJ)}):
            with self.subTest(args=args), self.assertRaises(cache_publish.PublishError):
                self.publish(**args)
        self.assertEqual(self.reader.calls, [])
        self.assertEqual(self.writer.calls, [])

    def test_ambiguous_receipt_is_rejected_before_list(self):
        raw = b'{"run_id":99,' + json.dumps(self.receipt).encode()[1:]
        with self.assertRaises(cache_publish.PublishError):
            self.publish(raw=raw)
        self.assertEqual(self.reader.calls, [])

    def test_preexisting_prefix_and_racing_key_are_not_overwritten(self):
        key = self.prefix + SUFFIX
        self.objects[key] = b"original"
        with self.assertRaises(cache_publish.PublishError):
            self.publish()
        self.assertEqual(self.writer.calls, [])
        self.objects.clear()
        self.writer.race = True
        with self.assertRaises(RuntimeError):
            self.publish()
        self.assertEqual(self.objects[key], b"another writer")

    def test_wrong_bytes_or_extra_object_at_readback_gives_no_receipt(self):
        for mode in ("bad_readback", "race_on_readback"):
            self.objects.clear()
            self.reader.bad_readback = self.reader.race_on_readback = False
            setattr(self.reader, mode, True)
            with self.subTest(mode=mode), self.assertRaises(cache_publish.PublishError):
                self.publish()

    def test_wrong_readback_encryption_gives_no_receipt(self):
        self.reader.encryption = "aws:kms"
        with self.assertRaisesRegex(cache_publish.PublishError, "encryption mismatch"):
            self.publish()

    def test_truncated_listing_rejects_before_put(self):
        self.reader.truncated = True
        with self.assertRaises(cache_publish.PublishError):
            self.publish()
        self.assertEqual(self.writer.calls, [])
