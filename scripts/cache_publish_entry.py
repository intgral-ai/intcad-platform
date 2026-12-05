"""Protected-run admission and explicit, no-retry S3 client construction.

The caller must run in the reviewed GitHub environment and supply separate,
short-lived credentials from the owner-approved STS policies. This module
does not mint credentials or enable the workflow.
"""

import argparse
import os
import re

from cache_publish import PublishError, require

WORKFLOW_REF = "intgral-ai/intcad-platform/.github/workflows/cache-publish.yml@refs/heads/main"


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
    fields = ("AccessKeyId", "SecretAccessKey", "SessionToken")
    require(all(isinstance(credentials.get(key), str) and credentials[key] for key in fields),
            "an explicit temporary cache session is required")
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
    parser = argparse.ArgumentParser(description="Check a protected publication run without cloud access")
    parser.add_argument("--check-admission", action="store_true", required=True)
    parser.parse_args()
    try:
        run_authorized(os.environ, lambda _sha, _run: print("Admission passed; no cloud operations enabled."))
    except PublishError as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
