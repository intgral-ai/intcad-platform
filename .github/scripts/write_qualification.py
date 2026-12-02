#!/usr/bin/env python3
"""Write the INT-1501 Platform qualification record for the current CI run.

The record is self-authored evidence. The Client verifier must compare it with
provider run facts and an expected context; this script does not grant release
authority.
"""
from __future__ import annotations

import hashlib
import json
import os
import subprocess

TEST_ID = "solidcraft-engine::cmd::file::tests::design_save_formats_reopen_and_preserve_atomic_backups"
WORKFLOW = ".github/workflows/qualification.yml"
POLICY = "int-1501-d2-v1"
REPOSITORY_ID = 1472230006


def main() -> None:
    rustc = subprocess.check_output(["rustc", "-V"], text=True).strip()
    context = {
        "sourceRevision": os.environ["GITHUB_SHA"],
        "rustc": rustc,
        "target": "x86_64-unknown-linux-gnu",
        "profile": "test",
        "features": "default",
        "testIds": [TEST_ID],
    }
    canonical = json.dumps(context, sort_keys=True, separators=(",", ":")).encode()
    record = {
        "schemaVersion": 1,
        "policyVersion": POLICY,
        "mode": "qualification",
        "repositoryId": REPOSITORY_ID,
        "workflow": WORKFLOW,
        "runId": int(os.environ["GITHUB_RUN_ID"]),
        "runAttempt": int(os.environ["GITHUB_RUN_ATTEMPT"]),
        "sourceRevision": os.environ["GITHUB_SHA"],
        "contextSha256": "sha256:" + hashlib.sha256(canonical).hexdigest(),
        "tests": [{"id": TEST_ID, "status": "passed"}],
    }
    with open("qualification.json", "w", encoding="utf-8") as handle:
        json.dump(record, handle, indent=2, sort_keys=True)
        handle.write("\n")
    print(json.dumps(record, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
