import json
import unittest
from urllib.parse import parse_qs, urlparse

from cache_publish import PublishError
from cache_publish_entry import s3_client
import cache_publish_sessions as sessions
from cache_publish_sessions import scoped_sessions

try:
    from botocore.config import Config
    from botocore.session import Session
except ImportError:
    Session = None


PREFIX = "shared/d2/sccache/int1501/" + "a" * 64 + "/run-41-1/"
KEY = PREFIX + "3/2/d/32dad12969aa44dd19be21d397d58b4c37d0db0cb93a9b5bfcac5e90ce0691b1"
ROLE = "arn:aws:iam::568714296605:role/Existing-Platform-CI"
READER_ROLE = "arn:aws:iam::568714296605:role/Existing-Platform-Readback"
BUCKET_ARN = "arn:aws:s3:::intgral-intcad-ci-cache-568714296605-eu-west-2"


class STS:
    def __init__(self, repeat_key=False, second_failure=False, omit_second_token=False):
        self.calls = []
        self.repeat_key = repeat_key
        self.second_failure = second_failure
        self.omit_second_token = omit_second_token

    def assume_role_with_web_identity(self, **kwargs):
        self.calls.append(kwargs)
        count = len(self.calls)
        if count == 2 and self.second_failure:
            raise RuntimeError("simulated STS refusal")
        creds = {"AccessKeyId": f"temporary-{1 if self.repeat_key else count}",
                 "SecretAccessKey": f"fake-secret-{count}", "SessionToken": f"fake-token-{count}"}
        if count == 2 and self.omit_second_token:
            del creds["SessionToken"]
        return {"Credentials": creds}


class SessionsTests(unittest.TestCase):
    def test_platform_writer_uses_existing_role_and_never_requests_get(self):
        sts = STS()
        client = sessions.scoped_platform_writer(sts, lambda creds: creds["AccessKeyId"],
                                                "mock.jwt", 41, PREFIX, KEY)
        self.assertEqual(client, "temporary-1")
        call, = sts.calls
        self.assertEqual(call["RoleArn"], "arn:aws:iam::568714296605:role/IntCAD-Platform-CI-Cache")
        self.assertEqual(call["DurationSeconds"], 900)
        self.assertEqual(json.loads(call["Policy"])["Statement"], [
            {"Effect": "Allow", "Action": "s3:ListBucket", "Resource": BUCKET_ARN,
             "Condition": {"StringEquals": {"s3:prefix": PREFIX}}},
            {"Effect": "Allow", "Action": "s3:PutObject", "Resource": BUCKET_ARN + "/" + KEY,
             "Condition": {"StringEquals": {"s3:if-none-match": "*",
                                            "s3:x-amz-server-side-encryption": "AES256"}}},
        ])

    def test_platform_writer_rejects_private_scope_before_sts(self):
        sts = STS()
        with self.assertRaises(PublishError):
            sessions.scoped_platform_writer(sts, dict, "mock.jwt", 41,
                                            PREFIX.replace("shared/", "client-private/"),
                                            KEY.replace("shared/", "client-private/"))
        self.assertEqual(sts.calls, [])

    def test_issue_two_distinct_sessions_with_disjoint_exact_policies(self):
        sts = STS()
        writer, reader = scoped_sessions(sts, lambda creds: creds["AccessKeyId"],
                                         "mock.jwt", ROLE, READER_ROLE, 41, PREFIX, KEY)
        self.assertEqual((writer, reader), ("temporary-1", "temporary-2"))
        put, readback = sts.calls
        for call in sts.calls:
            self.assertEqual(call["DurationSeconds"], 900)
        self.assertEqual((put["RoleArn"], readback["RoleArn"]), (ROLE, READER_ROLE))
        self.assertNotEqual(put["RoleSessionName"], readback["RoleSessionName"])
        self.assertEqual(json.loads(put["Policy"])["Statement"], [{
            "Effect": "Allow", "Action": "s3:PutObject", "Resource": BUCKET_ARN + "/" + KEY,
            "Condition": {"StringEquals": {"s3:if-none-match": "*",
                                           "s3:x-amz-server-side-encryption": "AES256"}},
        }])
        self.assertEqual(json.loads(readback["Policy"])["Statement"], [
            {"Effect": "Allow", "Action": "s3:ListBucket", "Resource": BUCKET_ARN,
             "Condition": {"StringEquals": {"s3:prefix": PREFIX}}},
            {"Effect": "Allow", "Action": "s3:GetObject", "Resource": BUCKET_ARN + "/" + KEY},
        ])

    def test_reject_wrong_account_prefix_key_or_run_before_sts(self):
        for role, run, prefix, key in (
            (ROLE.replace("568714296605", "123456789012"), 41, PREFIX, KEY),
            (ROLE, 41, PREFIX.replace("shared/", "client-private/"), KEY),
            (ROLE, 41, PREFIX, KEY + "*"),
            (ROLE, 42, PREFIX, KEY),
        ):
            with self.subTest(role=role, run=run, prefix=prefix), self.assertRaises(PublishError):
                sts = STS()
                try:
                    scoped_sessions(sts, dict, "mock.jwt", role, READER_ROLE, run, prefix, key)
                finally:
                    self.assertEqual(sts.calls, [])

    def test_same_role_is_rejected_before_sts(self):
        sts = STS()
        with self.assertRaisesRegex(PublishError, "distinct"):
            scoped_sessions(sts, dict, "mock.jwt", ROLE, ROLE, 41, PREFIX, KEY)
        self.assertEqual(sts.calls, [])

    def test_same_issued_credential_cannot_create_adapters(self):
        sts = STS(repeat_key=True)
        created = []
        with self.assertRaises(PublishError):
            scoped_sessions(sts, created.append, "mock.jwt", ROLE, READER_ROLE, 41, PREFIX, KEY)
        self.assertEqual(created, [])

    def test_neither_client_is_created_if_second_session_fails_or_is_incomplete(self):
        for sts, exception in ((STS(second_failure=True), RuntimeError),
                               (STS(omit_second_token=True), PublishError)):
            with self.subTest(exception=exception):
                created = []
                with self.assertRaises(exception):
                    scoped_sessions(sts, created.append, "mock.jwt", ROLE, READER_ROLE, 41, PREFIX, KEY)
                self.assertEqual(len(sts.calls), 2)
                self.assertEqual(created, [])

    @unittest.skipIf(Session is None, "botocore is required for offline client composition")
    def test_two_explicit_sessions_reach_actual_sdk_factory_without_network(self):
        sts = STS()
        writer, reader = scoped_sessions(sts, lambda creds: s3_client(Session().create_client, Config, creds),
                                         "mock.jwt", ROLE, READER_ROLE, 41, PREFIX, KEY)
        self.assertIsNot(writer, reader)
        for number, client, operation in ((1, writer, "put_object"), (2, reader, "get_object")):
            signed = client.generate_presigned_url(operation, Params={"Bucket": BUCKET_ARN.removeprefix("arn:aws:s3:::"),
                                                                       "Key": KEY}, ExpiresIn=60)
            query = {key.lower(): value[0] for key, value in parse_qs(urlparse(signed).query).items()}
            self.assertEqual(query.get("awsaccesskeyid") or query["x-amz-credential"].split("/")[0],
                             f"temporary-{number}")
            self.assertEqual(query["x-amz-security-token"], f"fake-token-{number}")
