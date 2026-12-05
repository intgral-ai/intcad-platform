import base64
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
import os
from pathlib import Path
from shutil import which
import socket
import subprocess
import sys
from tempfile import TemporaryDirectory
from threading import Thread
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

import cache_publish_entry as entry
from cache_publish import PublishError
from test_cache_publish import DIGEST, OBJ, REV, Reader, SUFFIX, Writer

try:
    from botocore.config import Config
    from botocore.exceptions import BotoCoreError, ClientError
    from botocore.session import Session
except ImportError:
    Session = None


class EntryTests(unittest.TestCase):
    def setUp(self):
        sha = "a" * 40
        self.env = {
            "CACHE_PUBLISH_ENABLED": "true", "CACHE_PUBLISH_APPROVED_SHA": sha,
            "CACHE_PUBLISH_APPROVED_ACTOR_ID": "1234", "GITHUB_ACTOR_ID": "1234",
            "GITHUB_REPOSITORY": "intgral-ai/intcad-platform", "GITHUB_REPOSITORY_ID": "1472230006",
            "GITHUB_REF": "refs/heads/main", "GITHUB_REF_PROTECTED": "true",
            "GITHUB_EVENT_NAME": "workflow_dispatch", "GITHUB_RUN_ATTEMPT": "1", "GITHUB_RUN_ID": "42",
            "GITHUB_SHA": sha, "GITHUB_WORKFLOW_SHA": sha,
            "GITHUB_WORKFLOW_REF": "intgral-ai/intcad-platform/.github/workflows/cache-publish.yml@refs/heads/main",
        }

    def live_approval(self):
        writer = "arn:aws:iam::568714296605:role/IntCAD-Platform-CI-Cache"
        subject = "repo:intgral-ai@317688259/intcad-platform@1472230006:ref:refs/heads/main"
        sha = "a" * 40
        binding = hashlib.sha256(f"trusted-setup-v1\n{sha}\n{writer}\n{subject}\n".encode()).hexdigest()
        return self.env | {
            "CACHE_PUBLISH_LIVE_ENABLED": "true", "CACHE_PUBLISH_HOSTED_SHA": sha,
            "CACHE_PUBLISH_AUTHORITY_SHA": sha, "CACHE_PUBLISH_AUTHORITY_DIGEST": binding,
            "CACHE_PUBLISH_HOST_OIDC_BOUNDARY": "trusted-setup-v1",
        }

    def claim_token(self, **overrides):
        claims = {
            "iss": "https://token.actions.githubusercontent.com", "aud": "sts.amazonaws.com",
            "sub": "repo:intgral-ai@317688259/intcad-platform@1472230006:ref:refs/heads/main",
            "repository_id": "1472230006", "ref": "refs/heads/main",
            "workflow_ref": self.env["GITHUB_WORKFLOW_REF"], "workflow_sha": self.env["GITHUB_SHA"],
            "sha": self.env["GITHUB_SHA"], "run_id": "42", "run_attempt": "1",
            "actor_id": "1234", "event_name": "workflow_dispatch",
        } | overrides
        encoded = base64.urlsafe_b64encode(json.dumps(claims).encode()).decode().rstrip("=")
        return f"fake.{encoded}.signature"

    def test_default_disabled_and_wrong_identity_never_calls_controller(self):
        controller = Mock()
        for field, wrong in {
            "CACHE_PUBLISH_ENABLED": None, "CACHE_PUBLISH_APPROVED_ACTOR_ID": "",
            "GITHUB_ACTOR_ID": "4321", "GITHUB_REPOSITORY_ID": "1",
            "GITHUB_REF": "refs/heads/other", "GITHUB_REF_PROTECTED": "false",
            "GITHUB_EVENT_NAME": "push", "GITHUB_RUN_ATTEMPT": "2", "GITHUB_RUN_ID": "0",
            "GITHUB_WORKFLOW_SHA": "b" * 40, "GITHUB_SHA": "c" * 40,
            "GITHUB_WORKFLOW_REF": "other", "CACHE_PUBLISH_APPROVED_SHA": "a" * 39,
        }.items():
            with self.subTest(field=field), self.assertRaises(PublishError):
                env = self.env | {field: wrong}
                entry.run_authorized(env, controller)
        controller.assert_not_called()

    def test_exact_manual_protected_run_calls_controller_once(self):
        controller = Mock(return_value={"published": True})
        self.assertEqual(entry.run_authorized(self.env, controller), {"published": True})
        controller.assert_called_once_with("a" * 40, 42)

    def test_live_gate_checks_hosted_and_owner_approval_before_build(self):
        controller = Mock()
        for values in ({}, {"CACHE_PUBLISH_LIVE_ENABLED": "true"},
                       {"CACHE_PUBLISH_LIVE_ENABLED": "true", "CACHE_PUBLISH_HOSTED_SHA": "a" * 40}):
            with self.subTest(values=values), self.assertRaises(PublishError):
                entry.run_live_authorized(self.env | values, controller)
        controller.assert_not_called()
        for mismatch in ({"CACHE_PUBLISH_AUTHORITY_DIGEST": "0" * 64},
                         {"CACHE_PUBLISH_HOST_OIDC_BOUNDARY": ""}):
            with self.subTest(mismatch=mismatch), self.assertRaises(PublishError):
                entry.run_live_authorized(self.live_approval() | mismatch, controller)
        entry.run_live_authorized(self.live_approval(), controller)
        controller.assert_called_once_with("a" * 40, 42)

    def test_owner_binding_cannot_approve_old_environment_subject(self):
        env = self.live_approval()
        role = "arn:aws:iam::568714296605:role/IntCAD-Platform-CI-Cache"
        old = "repo:intgral-ai@317688259/intcad-platform@1472230006:environment:platform-cache-publication-live"
        sha = env["GITHUB_SHA"]
        env["CACHE_PUBLISH_AUTHORITY_DIGEST"] = hashlib.sha256(
            f"trusted-setup-v1\n{sha}\n{role}\n{old}\n".encode()).hexdigest()
        with self.assertRaises(PublishError):
            entry.run_live_authorized(env, lambda *_: self.fail("controller should not run"))

    def test_existing_role_claim_is_exact_and_mismatch_stops_before_sts(self):
        entry.require_platform_claims(self.claim_token(), self.env, "a" * 40, 42)
        for override in (
            {"sub": "repo:intgral-ai/intcad-platform:ref:refs/heads/main"},
            {"sub": "repo:intgral-ai@317688259/intcad-platform@1472230006:environment:live"},
            {"aud": "other"}, {"actor_id": "42"}, {"run_attempt": "2"}, {"workflow_sha": "b" * 40},
        ):
            with self.subTest(override=override), patch.object(entry, "github_token", return_value=self.claim_token(**override)):
                with self.assertRaisesRegex(PublishError, "OIDC claims"):
                    entry.publish_live(SimpleNamespace(), "a" * 40, 42, self.env)

    @unittest.skipIf(Session is None, "botocore is required for send-boundary verification")
    def test_sts_wrong_host_stops_before_oidc_token_can_be_sent(self):
        sdk = Session()
        create = sdk.create_client
        transport = Mock()

        def endpoint(service, **kwargs):
            self.assertEqual(kwargs["endpoint_url"], "https://sts.eu-west-2.amazonaws.com")
            self.assertEqual(kwargs["config"].proxies, {})
            kwargs["endpoint_url"] = "https://127.0.0.1:8443"
            client = create(service, **kwargs)
            client._endpoint.http_session.send = transport
            return client

        candidate = SimpleNamespace(prefix=f"shared/d2/sccache/int1501/{'0' * 64}/run-42-1/",
                                    object={"suffix": SUFFIX})
        with (patch.object(entry, "github_token", return_value=self.claim_token()),
              patch("botocore.session.Session", return_value=sdk), patch.object(sdk, "create_client", endpoint)):
            with self.assertRaisesRegex(PublishError, "AWS destination"):
                entry.publish_live(candidate, "a" * 40, 42, self.env)
        transport.assert_not_called()

    @unittest.skipIf(Session is None, "botocore is required for live-adapter composition")
    def test_live_adapter_composes_one_platform_session_and_create_only_handoff(self):
        context = {"platform_revision": REV, "lock_sha256": "2" * 64, "compile": {
            "package_id": f"git+https://github.com/intgral-ai/intcad-platform?rev={REV}#solidcraft-geom@0.1.3",
            "features": [], "profile": "release", "target": "x86_64-unknown-linux-gnu", "invocation_sha256": "3" * 64,
        }}
        obj = {"suffix": SUFFIX, "bytes": len(OBJ), "sha256": DIGEST}
        raw = json.dumps(context | {"schema": 1, "repository_id": 1472230006, "run_id": 42, "attempt": 1,
                                    "workflow_sha": "a" * 40, "rust": "1.99.1", "sccache": "0.18.0",
                                    "objects": [obj]}).encode()
        context_sha = hashlib.sha256(json.dumps(context, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
        prefix = f"shared/d2/sccache/int1501/{context_sha}/run-42-1/"
        candidate = SimpleNamespace(receipt=raw, receipt_sha256=hashlib.sha256(raw).hexdigest(), prefix=prefix,
                                    object=obj, data=OBJ)
        objects = {}
        reader, writer = Reader(objects), Writer(objects)
        store = SimpleNamespace(list_objects_v2=reader.list_objects_v2, put_object=writer.put_object)
        sts = Mock()
        sts.assume_role_with_web_identity.return_value = {
            "Credentials": {"AccessKeyId": "test", "SecretAccessKey": "fake", "SessionToken": "mock"}
        }
        with (patch.object(entry, "github_token", return_value=self.claim_token()),
              patch("botocore.session.Session") as sdk, patch.object(entry, "s3_client", return_value=store)):
            sdk.return_value.create_client.return_value = sts
            pending = entry.publish_live(candidate, "a" * 40, 42, self.env)
        self.assertEqual(pending["state"], "pending-client-readback")
        self.assertEqual(objects, {prefix + SUFFIX: OBJ})
        self.assertEqual([op for op, _ in reader.calls], ["list"])
        self.assertEqual(len(writer.calls), 1)
        sts.assume_role_with_web_identity.assert_called_once()
        self.assertEqual(sts.assume_role_with_web_identity.call_args.kwargs["RoleArn"],
                         "arn:aws:iam::568714296605:role/IntCAD-Platform-CI-Cache")

    def test_github_token_rejects_other_host_or_audience_before_http(self):
        for url in ("http://pipelines.actions.githubusercontent.com/token",
                    "https://actions.githubusercontent.com.example.org/token",
                    "https://user@pipelines.actions.githubusercontent.com/token",
                    "https://pipelines.actions.githubusercontent.com/token?audience=other"):
            with self.subTest(url=url), patch.object(entry, "build_opener") as opener:
                with self.assertRaises(PublishError):
                    entry.github_token({"ACTIONS_ID_TOKEN_REQUEST_URL": url,
                                        "ACTIONS_ID_TOKEN_REQUEST_TOKEN": "fake-bearer"})
                opener.assert_not_called()
        with patch.object(entry, "build_opener") as opener:
            response = opener.return_value.open
            response.return_value.__enter__.return_value = io.BytesIO(b'{"value":"fake.header.signature"}')
            self.assertEqual(entry.github_token({
                "ACTIONS_ID_TOKEN_REQUEST_URL": "https://pipelines.actions.githubusercontent.com/token?v=2",
                "ACTIONS_ID_TOKEN_REQUEST_TOKEN": "fake-bearer",
            }), "fake.header.signature")
            request = response.call_args.args[0]
            self.assertEqual(request.full_url,
                             "https://pipelines.actions.githubusercontent.com/token?v=2&audience=sts.amazonaws.com")
            self.assertEqual(request.get_header("Authorization"), "Bearer fake-bearer")
            with self.assertRaises(PublishError):
                opener.call_args.args[1].redirect_request()

    def test_live_command_writes_only_typed_pending_receipts_after_successful_put(self):
        env = self.live_approval()
        candidate = SimpleNamespace(object={"suffix": entry.QUALIFIED_SUFFIX}, receipt=b'{"schema":1}\n')
        for failed in (True, False):
            with self.subTest(failed=failed), TemporaryDirectory() as root:
                output = Path(root) / "receipts"
                argv = ["entry", "--publish-stage", root, "--receipt-dir", str(output)]
                with (patch.dict(os.environ, env, clear=True), patch.object(sys, "argv", argv),
                      patch.object(entry, "build_candidate", return_value=candidate),
                      patch.object(entry, "publish_live") as publish, patch("sys.stderr", io.StringIO()),
                      patch("sys.stdout", io.StringIO())):
                    def create(*_args):
                        self.assertEqual(list(output.iterdir()), [])
                        if failed:
                            raise RuntimeError("private-provider-secret")
                        return {"schema": 1, "state": "pending-client-readback"}

                    publish.side_effect = create
                    if failed:
                        with self.assertRaises(SystemExit) as raised:
                            entry.main()
                        self.assertEqual(raised.exception.code, 1)
                        self.assertEqual(list(output.iterdir()), [])
                        self.assertNotIn("private-provider-secret", sys.stderr.getvalue())
                    else:
                        entry.main()
                        self.assertEqual({path.name for path in output.iterdir()},
                                         {"prewarm.json", "publication.json"})
                        self.assertEqual((output / "prewarm.json").read_bytes(), candidate.receipt)
                        self.assertEqual(json.loads((output / "publication.json").read_bytes())["state"],
                                         "pending-client-readback")

    def test_failed_build_or_changed_key_never_calls_provider(self):
        for failed in (True, False):
            with self.subTest(failed=failed), TemporaryDirectory() as root:
                output = Path(root) / "receipts"
                argv = ["entry", "--publish-stage", root, "--receipt-dir", str(output)]
                with (patch.dict(os.environ, self.live_approval(), clear=True),
                      patch.object(sys, "argv", argv), patch.object(entry, "publish_live") as publish,
                      patch.object(entry, "build_candidate",
                                   return_value=SimpleNamespace(object={"suffix": "wrong"}),
                                   side_effect=PublishError("build failed") if failed else None),
                      patch("sys.stderr", io.StringIO()), self.assertRaises(SystemExit)):
                    entry.main()
                publish.assert_not_called()
                self.assertFalse(output.exists())

    def test_live_workflow_binds_subject_before_checkout_without_github_environment(self):
        workflow = Path(entry.__file__).resolve().parents[1] / ".github/workflows/cache-publish.yml"
        live = workflow.read_text().split("\n  publish:\n", 1)[1]
        self.assertNotIn("\n    environment:", live)
        first, checkout, *_ = live.split("\n    steps:\n", 1)[1].split("\n      - ")
        self.assertTrue(first.startswith("      - name: Check live approval before checkout\n"))
        self.assertTrue(checkout.startswith("uses: actions/checkout@"))
        bash = which("bash")
        self.assertIsNotNone(bash)
        command = [bash, "-c", first.split("\n        run: |\n", 1)[1]]
        env = self.live_approval() | {"PATH": os.environ["PATH"]}
        for override in ({"CACHE_PUBLISH_AUTHORITY_DIGEST": "0" * 64},
                         {"CACHE_PUBLISH_HOST_OIDC_BOUNDARY": ""}, {"GITHUB_WORKFLOW_SHA": "b" * 40}):
            with self.subTest(override=override):
                self.assertNotEqual(subprocess.run(command, env=env | override, capture_output=True,
                                                   timeout=5).returncode, 0)
        self.assertEqual(subprocess.run(command, env=env, capture_output=True, timeout=5).returncode, 0)

    def test_workflow_admission_command_is_default_deny(self):
        command = [sys.executable, "-EB", str(Path(entry.__file__)), "--check-admission"]
        disabled = subprocess.run(command, env={}, capture_output=True, text=True, timeout=5)
        self.assertEqual(disabled.returncode, 1)
        self.assertIn("publication is disabled", disabled.stderr)
        enabled = subprocess.run(command, env=self.env, capture_output=True, text=True, timeout=5)
        self.assertEqual(enabled.returncode, 0, enabled.stderr)
        self.assertIn("no cloud operations", enabled.stdout)

    def test_workflow_runs_identity_gate_before_checkout(self):
        workflow = Path(entry.__file__).resolve().parents[1] / ".github/workflows/cache-publish.yml"
        steps = workflow.read_text().split("\n    steps:\n", 1)[1].split("\n      - ")
        first, checkout, *_ = steps
        self.assertTrue(first.startswith("      - name: Check approval before checkout\n"))
        self.assertTrue(checkout.startswith("uses: actions/checkout@"))
        script = first.split("\n        run: |\n", 1)[1]
        bash = which("bash")
        self.assertIsNotNone(bash)
        command = [bash, "-c", script]
        for override in (
            {"CACHE_PUBLISH_ENABLED": ""}, {"GITHUB_ACTOR_ID": "4321"},
            {"GITHUB_SHA": "b" * 40}, {"GITHUB_WORKFLOW_SHA": "c" * 40},
        ):
            with self.subTest(override=override):
                bad = subprocess.run(command, env=self.env | override,
                                     capture_output=True, timeout=5)
                self.assertNotEqual(bad.returncode, 0)
        good = subprocess.run(command, env=self.env, capture_output=True, timeout=5)
        self.assertEqual(good.returncode, 0, good.stderr)

    def test_s3_client_requires_explicit_temporary_credentials_and_zero_retries(self):
        client, config = Mock(), Mock()
        credentials = {"AccessKeyId": "temporary-key", "SecretAccessKey": "secret", "SessionToken": "token"}
        self.assertIs(entry.s3_client(client, config, credentials), client.return_value)
        config.assert_called_once_with(
            region_name="eu-west-2", retries={"mode": "standard", "total_max_attempts": 1},
            connect_timeout=5, read_timeout=15, ignore_configured_endpoint_urls=True, proxies={},
            use_fips_endpoint=False, use_dualstack_endpoint=False, s3={"addressing_style": "path"},
        )
        client.assert_called_once_with("s3", aws_access_key_id="temporary-key", aws_secret_access_key="secret",
                                       aws_session_token="token", config=config.return_value,
                                       endpoint_url="https://s3.eu-west-2.amazonaws.com",
                                       verify="/etc/ssl/certs/ca-certificates.crt")
        client.reset_mock()
        with self.assertRaises(PublishError):
            entry.s3_client(client, config, credentials | {"SessionToken": ""})
        client.assert_not_called()

    @unittest.skipIf(Session is None, "botocore is required for loopback HTTP verification")
    def test_failed_put_never_reaches_http_server_twice(self):
        for failure in (301, 307, 503, "disconnect"):
            attempts = []

            class Handler(BaseHTTPRequestHandler):
                def log_message(self, *_args):
                    pass

                def do_PUT(self):
                    attempts.append(self.rfile.read(int(self.headers["Content-Length"])))
                    if failure == "disconnect":
                        self.connection.shutdown(socket.SHUT_RDWR)
                        self.close_connection = True
                        return
                    self.send_response(failure)
                    if failure in (301, 307):
                        self.send_header("Location", f"http://127.0.0.1:{self.server.server_port}/redirect")
                        self.send_header("x-amz-bucket-region", "eu-west-1")
                    self.end_headers()
                    self.wfile.write(b"<Error><Code>PermanentRedirect</Code></Error>" if failure in (301, 307)
                                     else b"<Error><Code>SlowDown</Code></Error>")

            with self.subTest(failure=failure), ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
                thread = Thread(target=server.serve_forever, daemon=True)
                thread.start()
                try:
                    def client(*args, **kwargs):
                        kwargs["endpoint_url"] = f"http://127.0.0.1:{server.server_port}"
                        return Session().create_client(*args, **kwargs)

                    with patch.object(entry, "require_aws_destination", return_value=None):
                        writer = entry.s3_client(client, Config, {
                            "AccessKeyId": "test", "SecretAccessKey": "local-test", "SessionToken": "fake",
                        })
                        with self.assertRaises((BotoCoreError, ClientError, PublishError)):
                            writer.put_object(Bucket="loopback-bucket", Key="original", Body=b"object",
                                              ContentLength=6, IfNoneMatch="*")
                    self.assertEqual(attempts, [b"object"])
                finally:
                    server.shutdown()
                    thread.join()
