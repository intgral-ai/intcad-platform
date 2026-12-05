from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from shutil import which
import socket
import subprocess
import sys
from threading import Thread
import unittest
from unittest.mock import Mock

import cache_publish_entry as entry
from cache_publish import PublishError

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
        config.assert_called_once_with(region_name="eu-west-2", retries={"mode": "standard", "total_max_attempts": 1},
                                      connect_timeout=5, read_timeout=15, ignore_configured_endpoint_urls=True)
        client.assert_called_once_with("s3", aws_access_key_id="temporary-key", aws_secret_access_key="secret",
                                       aws_session_token="token", config=config.return_value)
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
                        return Session().create_client(*args, **kwargs,
                                                       endpoint_url=f"http://127.0.0.1:{server.server_port}")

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
