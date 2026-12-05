"""Protected-run admission, offline build and guarded cache publication."""

import argparse
import base64
import binascii
from functools import partial
import hashlib
import json
import os
from pathlib import Path
import re
from urllib.parse import parse_qsl, urlsplit
from urllib.request import HTTPRedirectHandler, ProxyHandler, Request, build_opener

from cache_publish import PublishError, _strict_json, create_pending_seed, require
from cache_publish_driver import build_candidate, run_isolated_build
from cache_publish_sessions import PLATFORM_ROLE, require_temporary_credentials, scoped_platform_writer

WORKFLOW_REF = "intgral-ai/intcad-platform/.github/workflows/cache-publish.yml@refs/heads/main"
PLATFORM_SUBJECT = "repo:intgral-ai@317688259/intcad-platform@1472230006:ref:refs/heads/main"
QUALIFIED_SUFFIX = "3/2/d/32dad12969aa44dd19be21d397d58b4c37d0db0cb93a9b5bfcac5e90ce0691b1"
HOST_OIDC_BOUNDARY = "trusted-setup-v1"
AWS_ENDPOINTS = {"sts": "sts.eu-west-2.amazonaws.com", "s3": "s3.eu-west-2.amazonaws.com"}
SYSTEM_CA = "/etc/ssl/certs/ca-certificates.crt"
AWS_SETTINGS = {"region_name": "eu-west-2", "retries": {"mode": "standard", "total_max_attempts": 1},
                "connect_timeout": 5, "read_timeout": 15, "ignore_configured_endpoint_urls": True,
                "proxies": {}, "use_fips_endpoint": False, "use_dualstack_endpoint": False}


def run_authorized(env, controller):
    require(env.get("CACHE_PUBLISH_ENABLED") == "true", "cache publication is disabled")
    sha = env.get("CACHE_PUBLISH_APPROVED_SHA", "")
    actor = env.get("CACHE_PUBLISH_APPROVED_ACTOR_ID", "")
    run = env.get("GITHUB_RUN_ID", "")
    require(all(isinstance(value, str) for value in (sha, actor, run))
            and re.fullmatch(r"[a-f0-9]{40}", sha)
            and re.fullmatch(r"[1-9][0-9]{0,19}", actor)
            and re.fullmatch(r"[1-9][0-9]{0,19}", run), "cache publication identity not configured")
    expected = {
        "GITHUB_REPOSITORY": "intgral-ai/intcad-platform",
        "GITHUB_REPOSITORY_ID": "1472230006",
        "GITHUB_REF": "refs/heads/main",
        "GITHUB_REF_PROTECTED": "true",
        "GITHUB_WORKFLOW_REF": WORKFLOW_REF,
        "GITHUB_EVENT_NAME": "workflow_dispatch",
        "GITHUB_RUN_ATTEMPT": "1",
        "GITHUB_ACTOR_ID": actor,
        "GITHUB_SHA": sha,
        "GITHUB_WORKFLOW_SHA": sha,
    }
    require(all(env.get(field) == value for field, value in expected.items()),
            "cache publication run is not authorized")
    return controller(sha, int(run))


def run_live_authorized(env, controller):
    def checked(sha, run):
        require(env.get("CACHE_PUBLISH_LIVE_ENABLED") == "true"
                and env.get("CACHE_PUBLISH_HOSTED_SHA") == sha
                and env.get("CACHE_PUBLISH_AUTHORITY_SHA") == sha,
                "live cache publication lacks hosted and authority approvals for this SHA")
        require(env.get("CACHE_PUBLISH_HOST_OIDC_BOUNDARY") == HOST_OIDC_BOUNDARY,
                "job-wide OIDC capability and trusted setup are not approved")
        binding = hashlib.sha256(
            f"{HOST_OIDC_BOUNDARY}\n{sha}\n{PLATFORM_ROLE}\n{PLATFORM_SUBJECT}\n".encode()
        ).hexdigest()
        require(env.get("CACHE_PUBLISH_AUTHORITY_DIGEST") == binding,
                "Platform role and immutable subject do not match the owner-approved binding")
        return controller(sha, run)

    return run_authorized(env, checked)


class _NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *_args, **_kwargs):
        raise PublishError("OIDC request redirect refused")


def github_token(env):
    endpoint = env.get("ACTIONS_ID_TOKEN_REQUEST_URL", "")
    bearer = env.get("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "")
    parts = urlsplit(endpoint)
    require(parts.scheme == "https" and re.fullmatch(
        r"(?:[a-z0-9-]+\.)*actions\.githubusercontent\.com", parts.netloc, re.ASCII
    ) and not parts.fragment and parts.path
        and "audience" not in dict(parse_qsl(parts.query, keep_blank_values=True))
        and re.fullmatch(r"[\x21-\x7e]+", bearer), "invalid GitHub OIDC token endpoint or authorization")
    url = endpoint + ("&" if parts.query else "?") + "audience=sts.amazonaws.com"
    request = Request(url, headers={"Authorization": f"Bearer {bearer}", "Accept": "application/json"})
    with build_opener(ProxyHandler({}), _NoRedirect()).open(request, timeout=10) as response:
        raw = response.read(32769)
    require(len(raw) <= 32768, "OIDC response exceeds size limit")
    data = json.loads(raw)
    token = data.get("value") if isinstance(data, dict) else None
    require(isinstance(token, str) and re.fullmatch(r"[\w-]+\.[\w-]+\.[\w-]+", token, re.ASCII),
            "invalid GitHub OIDC token")
    return token


def require_platform_claims(token, env, sha, run):
    """Reject unexpected claims locally; AWS STS still verifies the signature."""
    try:
        _, payload, _ = token.split(".")
        claims = _strict_json(base64.b64decode(payload + "=" * (-len(payload) % 4), altchars=b"-_", validate=True))
    except (ValueError, binascii.Error) as error:
        raise PublishError("invalid GitHub OIDC claims") from error
    expected = {
        "iss": "https://token.actions.githubusercontent.com", "aud": "sts.amazonaws.com",
        "sub": PLATFORM_SUBJECT, "repository_id": "1472230006", "ref": "refs/heads/main",
        "workflow_ref": WORKFLOW_REF, "sha": sha, "workflow_sha": sha, "run_id": str(run),
        "run_attempt": "1", "actor_id": env.get("GITHUB_ACTOR_ID"), "event_name": "workflow_dispatch",
    }
    require(isinstance(claims, dict) and "environment" not in claims
            and all(isinstance(value, str) and claims.get(field) == value for field, value in expected.items()),
            "GitHub OIDC claims do not match the admitted Platform run")


def require_aws_destination(service, request, **_kwargs):
    target = urlsplit(request.url)
    require(target.scheme == "https" and target.netloc == AWS_ENDPOINTS[service] and not target.fragment,
            "unexpected AWS destination")


def s3_client(client, config, credentials):
    """Construct a regional S3 client from one explicit temporary session."""
    require_temporary_credentials(credentials)
    s3 = client(
        "s3", endpoint_url=f"https://{AWS_ENDPOINTS['s3']}", verify=SYSTEM_CA,
        aws_access_key_id=credentials["AccessKeyId"],
        aws_secret_access_key=credentials["SecretAccessKey"], aws_session_token=credentials["SessionToken"],
        config=config(s3={"addressing_style": "path"}, **AWS_SETTINGS),
    )
    # S3 region redirects use an independent botocore handler, not the
    # configured standard retry budget. Enforce the limit at the send boundary
    # even if an SDK middleware schedules another PutObject attempt.
    attempted = False

    def single_put(**_kwargs):
        nonlocal attempted
        require(not attempted, "a second cache PUT is forbidden")
        attempted = True

    s3.meta.events.register_first("before-send.s3", partial(require_aws_destination, "s3"))
    s3.meta.events.register_first("before-send.s3.PutObject", single_put)
    return s3


def publish_live(candidate, sha, run, env):
    """Called only for the admitted candidate after the compile namespace exits."""
    token = github_token(env)
    require_platform_claims(token, env, sha, run)
    from botocore import UNSIGNED
    from botocore.config import Config
    from botocore.session import Session

    session = Session()
    sts = session.create_client(
        "sts", endpoint_url=f"https://{AWS_ENDPOINTS['sts']}", verify=SYSTEM_CA,
        config=Config(signature_version=UNSIGNED, **AWS_SETTINGS),
    )
    sts.meta.events.register_first("before-send.sts", partial(require_aws_destination, "sts"))
    writer = scoped_platform_writer(
        sts, lambda credentials: s3_client(session.create_client, Config, credentials),
        token, run, candidate.prefix, candidate.prefix + candidate.object["suffix"],
    )
    return create_pending_seed(writer, candidate.receipt, candidate.receipt_sha256, sha, run, candidate.data)


def main():
    parser = argparse.ArgumentParser(description="Qualify or publish one protected Platform stock cache object")
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--check-admission", action="store_true")
    mode.add_argument("--build-only-stage", type=Path)
    mode.add_argument("--publish-stage", type=Path)
    parser.add_argument("--receipt-dir", type=Path)
    args = parser.parse_args()
    if (args.publish_stage is None) != (args.receipt_dir is None):
        parser.error("--publish-stage and --receipt-dir are required together")

    def controller(sha, run):
        if args.check_admission:
            print("Admission passed; no cloud operations enabled.")
            return
        result = build_candidate(args.publish_stage or args.build_only_stage, sha, run,
                                 lambda root: run_isolated_build(root, sha, run))
        require(result.object["suffix"] == QUALIFIED_SUFFIX, "isolated build changed the qualified stock key")
        if args.publish_stage:
            args.receipt_dir.mkdir(mode=0o700)
            try:
                publication = publish_live(result, sha, run, os.environ)
            except Exception:
                # An external error can include response details. Also, after
                # a lost PUT response it may have created the object: no retry.
                raise PublishError("cloud publication did not verify; do not retry the write") from None
            with (args.receipt_dir / "prewarm.json").open("xb") as stream:
                stream.write(result.receipt)
            with (args.receipt_dir / "publication.json").open("x", encoding="utf-8") as stream:
                print(json.dumps(publication, sort_keys=True, separators=(",", ":")), file=stream)
            print("Conditional create acknowledged; independent Client readback pending.")
            return
        print(f"Isolated stock object verified locally ({result.object['bytes']} bytes); no cloud operations enabled.")

    try:
        (run_live_authorized if args.publish_stage else run_authorized)(os.environ, controller)
    except PublishError as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
