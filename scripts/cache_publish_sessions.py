"""Create separate STS session policies for a single admitted stock object.

The workflow owner must separately verify role trust, base permissions, bucket
policy, and exclusive prefix authority; this only installs session limits.
"""

import json
import re

from cache_publish import BUCKET, OWNER, require

BUCKET_ARN = f"arn:aws:s3:::{BUCKET}"
PLATFORM_ROLE = f"arn:aws:iam::{OWNER}:role/IntCAD-Platform-CI-Cache"


def require_temporary_credentials(credentials):
    fields = ("AccessKeyId", "SecretAccessKey", "SessionToken")
    require(isinstance(credentials, dict)
            and all(isinstance(credentials.get(key), str) and credentials[key] for key in fields),
            "an explicit temporary cache session is required")


def require_role_pair(write_role, read_role):
    require(all(isinstance(role, str) and re.fullmatch(fr"arn:aws:iam::{OWNER}:role/[\w+=,.@/-]+",
                                                       role, re.ASCII)
                for role in (write_role, read_role)), "invalid owner-approved role pair")
    require(write_role.lower() != read_role.lower(), "distinct writer and readback roles are required")


def _resource(run, prefix, key):
    require(type(run) is int and 0 < run < 10**20, "invalid cache producer run")
    require(isinstance(prefix, str)
            and re.fullmatch(fr"shared/d2/sccache/int1501/[a-f0-9]{{64}}/run-{run}-1/", prefix),
            "invalid shared cache run prefix")
    require(isinstance(key, str) and key.startswith(prefix), "invalid shared cache key")
    stock = key.rsplit("/", 1)[-1]
    require(re.fullmatch(r"[a-f0-9]{64}", stock)
            and key == f"{prefix}{stock[0]}/{stock[1]}/{stock[2]}/{stock}",
            "invalid original cache key")
    return f"{BUCKET_ARN}/{key}"


def _assume(sts, token, role, run, purpose, rules):
    require(isinstance(token, str) and bool(token), "missing protected workflow identity")
    response = sts.assume_role_with_web_identity(
        RoleArn=role, RoleSessionName=f"int1452-{run}-{purpose}", WebIdentityToken=token,
        DurationSeconds=900, Policy=json.dumps({"Version": "2012-10-17", "Statement": rules},
                                               separators=(",", ":")),
    )
    creds = response.get("Credentials")
    require_temporary_credentials(creds)
    return creds


def _put_rule(resource):
    return {"Effect": "Allow", "Action": "s3:PutObject", "Resource": resource,
         "Condition": {"StringEquals": {"s3:if-none-match": "*",
                                        "s3:x-amz-server-side-encryption": "AES256"}}}


def _list_rule(prefix):
    return {"Effect": "Allow", "Action": "s3:ListBucket", "Resource": BUCKET_ARN,
            "Condition": {"StringEquals": {"s3:prefix": prefix}}}


def scoped_platform_writer(sts, make_client, token, run, prefix, key):
    """Request only list-at-prefix and conditional put-at-key as Platform."""
    resource = _resource(run, prefix, key)
    return make_client(_assume(sts, token, PLATFORM_ROLE, run, "writer",
                               [_list_rule(prefix), _put_rule(resource)]))


def scoped_sessions(sts, make_client, token, write_role, read_role, run, prefix, key):
    """Issue two 15-minute sessions using an injected, trusted STS client."""
    resource = _resource(run, prefix, key)
    require_role_pair(write_role, read_role)
    writer = _assume(sts, token, write_role, run, "writer", [_put_rule(resource)])
    reader = _assume(sts, token, read_role, run, "reader", [
        _list_rule(prefix),
        {"Effect": "Allow", "Action": "s3:GetObject", "Resource": resource},
    ])
    require(writer["AccessKeyId"] != reader["AccessKeyId"], "independent readback session required")
    return make_client(writer), make_client(reader)
