"""Protected-run admission and explicit, no-retry S3 client construction.

The caller must run in the reviewed GitHub environment and supply separate,
short-lived credentials from the owner-approved STS policies. This module
does not mint credentials or enable the workflow.
"""

import argparse
import os
from pathlib import Path
import re

from cache_publish import PublishError, require
from cache_publish_driver import build_candidate, run_isolated_build
from cache_publish_sessions import require_temporary_credentials

WORKFLOW_REF = "intgral-ai/intcad-platform/.github/workflows/cache-publish.yml@refs/heads/main"
QUALIFIED_SUFFIX = "3/2/d/32dad12969aa44dd19be21d397d58b4c37d0db0cb93a9b5bfcac5e90ce0691b1"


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


def s3_client(client, config, credentials):
    """Construct a regional S3 client from one explicit temporary session."""
    require_temporary_credentials(credentials)
    s3 = client(
        "s3", aws_access_key_id=credentials["AccessKeyId"],
        aws_secret_access_key=credentials["SecretAccessKey"], aws_session_token=credentials["SessionToken"],
        config=config(region_name="eu-west-2", retries={"mode": "standard", "total_max_attempts": 1},
                      connect_timeout=5, read_timeout=15, ignore_configured_endpoint_urls=True),
    )
    # S3 region redirects use an independent botocore handler, not the
    # configured standard retry budget. Enforce the limit at the send boundary
    # even if an SDK middleware schedules another PutObject attempt.
    attempted = False

    def single_put(**_kwargs):
        nonlocal attempted
        require(not attempted, "a second cache PUT is forbidden")
        attempted = True

    s3.meta.events.register_first("before-send.s3.PutObject", single_put)
    return s3


def main():
    parser = argparse.ArgumentParser(description="Qualify a protected publication run without cloud access")
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--check-admission", action="store_true")
    mode.add_argument("--build-only-stage", type=Path)
    args = parser.parse_args()

    def controller(sha, run):
        if args.check_admission:
            print("Admission passed; no cloud operations enabled.")
            return
        result = build_candidate(args.build_only_stage, sha, run,
                                 lambda root: run_isolated_build(root, sha, run))
        require(result.object["suffix"] == QUALIFIED_SUFFIX, "isolated build changed the qualified stock key")
        print(f"Isolated stock object verified locally ({result.object['bytes']} bytes); no cloud operations enabled.")

    try:
        run_authorized(os.environ, controller)
    except PublishError as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
