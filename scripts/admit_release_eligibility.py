"""Read native evidence back from GitHub by ID and emit an exact-three record."""

import argparse
from datetime import datetime, timezone
from hashlib import sha256
from io import BytesIO
import json
import os
from pathlib import Path
import re
from zipfile import BadZipFile, ZipFile

from eligibility_bounded_io import run_bounded
from release_eligibility import (
    EVIDENCE_LIMIT, PATH_PROOF_PREFIX, REPO_ID, TARGETS, WORKFLOW_REF, aggregate, check_controller, commands,
    evidence_members, path_proof, read_policy, reconcile, require, validate_recording_paths, validate_tool_versions,
)
from release_test_inventory import query


API = "repos/intgral-ai/intcad-platform/actions"
JOB_PREFIX = "Native regression ("
GATE_JOB = "Bind three native results"
IMAGE_NAMES = {
    "ubuntu22": ("ubuntu-22.04",), "macos15": ("macos-15-arm64",),
    "win25": ("windows-2025",), "win25-vs2026": ("windows-2025", "windows-2025-vs2026"),
}


def artifact_name(context, target):
    return f"platform-regression-{context['runId']}-1-{target}"


def artifact_transport(context, target, job, artifact, joblog, raw):
    _, _, expected_label, _ = TARGETS[target]
    expires = artifact["expires_at"]
    if expires.endswith("Z"):
        expires = expires[:-1] + "+00:00"
    # The caller fetches jobs from the authenticated attempt-1 endpoint.
    # Reject a conflicting per-job attempt when the API repeats it.
    job_attempt = job.get("run_attempt", 1)
    require(job["name"] == f"{JOB_PREFIX}{target})" and job["labels"] == [expected_label]
            and job["run_id"] == context["runId"] and type(job_attempt) is int
            and job_attempt == context["runAttempt"] == 1
            and job["status"] == "completed" and job["conclusion"] == "success",
            "provider native job does not match the successful first attempt")
    require(artifact["name"] == artifact_name(context, target)
            and artifact["workflow_run"] == {
                "id": context["runId"], "repository_id": REPO_ID, "head_repository_id": REPO_ID,
                "head_branch": "main", "head_sha": context["controlSha"],
            } and artifact["expired"] is False
            and datetime.fromisoformat(expires) > datetime.now(timezone.utc),
            "artifact scope or retention mismatch")
    require(re.search(rf"\bArtifact ID is {artifact['id']}\b", joblog), "job did not report that artifact upload")
    digest = "sha256:" + sha256(raw).hexdigest()
    require(artifact["digest"] == digest and artifact["size_in_bytes"] == len(raw)
            and len(raw) <= EVIDENCE_LIMIT, "archive bytes do not match the provider digest and size")
    return digest


def verify_archive(context, policy, pin, target, job, artifact, joblog, raw):
    digest = artifact_transport(context, target, job, artifact, joblog, raw)
    with ZipFile(BytesIO(raw)) as z:
        names = evidence_members(target)
        require(len(z.namelist()) == len(names) + 1 and set(z.namelist()) == names | {"lane.json"}
                and sum(entry.file_size for entry in z.infolist()) <= EVIDENCE_LIMIT,
                "native archive membership or expanded size is invalid")
        record = z.read("lane.json")
        lane = json.loads(record)
        scope = {
            **context, "target": target, "policySha256": pin, "kind": "platform-native-regression",
            "schemaVersion": 1, "workflowRef": WORKFLOW_REF, "repositoryId": REPO_ID,
            "source": policy["source"], "profile": "ci", "conclusion": "success",
        }
        require(all(lane.get(key) == value for key, value in scope.items()), "native evidence scope mismatch")
        require(lane["commands"] == {name: list(argv) for name, argv in commands(target).items()},
                "native evidence command set mismatch")
        runner = lane["runner"]
        os_, arch, label, images = TARGETS[target]
        require((runner["RUNNER_ENVIRONMENT"], runner["RUNNER_OS"], runner["RUNNER_ARCH"],
                 runner["INVENTORY_RUNNER_LABEL"]) == ("github-hosted", os_, arch, label)
                and runner["ImageOS"] in images
                and any(re.search(rf"\bImage: {re.escape(image)}\s*\n[^\n]*\bVersion: "
                                  rf"{re.escape(runner['ImageVersion'])}\s*$", joblog, re.M)
                        for image in IMAGE_NAMES[runner["ImageOS"]]), "provider job image does not match native record")
        validate_tool_versions(lane["tools"], target)
        lines = [re.sub(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z ", "", line)
                 for line in joblog.splitlines()]
        require([line for line in lines if line.startswith(PATH_PROOF_PREFIX)] == [path_proof(lane["paths"])],
                "native path provenance differs from the provider job log")
        validate_recording_paths(lane["paths"], target)
        require(set(lane["files"]) == names and all(
            sha256(z.read(name)).hexdigest() == expected for name, expected in lane["files"].items()),
            "native member digest differs")
        require(lane["measured"] == reconcile(policy, target, z.read, lane["paths"], lane["tools"]),
                "native result evidence differs")
    return {
        **context, "target": target, "policySha256": pin, "conclusion": job["conclusion"], "jobId": job["id"],
        "artifactId": artifact["id"], "artifactSha256": digest, "recordSha256": sha256(record).hexdigest(),
    }


def provider(path, *, limit=1024 * 1024):
    stdout, stderr = BytesIO(), BytesIO()
    status = run_bounded(("gh", "api", "--allow-escape-sequences", f"{API}/{path}"),
                         stdout=stdout, stderr=stderr, limit=limit)
    require(status == 0, "provider read failed")
    return stdout.getvalue()


def provider_json(path):
    return json.loads(provider(path))


def admit(context, policy, pin, output):
    run = context["runId"]
    run_path = f"runs/{run}/attempts/1"
    provider_run = provider_json(run_path)
    require(provider_run["id"] == run and provider_run["run_attempt"] == 1
            and provider_run["head_sha"] == context["controlSha"] and provider_run["head_branch"] == "main"
            and provider_run["event"] == "workflow_dispatch" and provider_run["repository"]["id"] == REPO_ID
            and provider_run["path"] == ".github/workflows/release-eligibility.yml", "provider run identity differs")
    job_response = provider_json(f"{run_path}/jobs?per_page=10")
    artifact_response = provider_json(f"runs/{run}/artifacts?per_page=10")
    jobs, listed = job_response["jobs"], artifact_response["artifacts"]
    require(job_response["total_count"] == len(jobs) == len(TARGETS) + 1
            and artifact_response["total_count"] == len(listed) == len(TARGETS),
            "unexpected job or artifact set")
    by_job, by_artifact = {j["name"]: j for j in jobs}, {a["name"]: a for a in listed}
    require(set(by_job) == {GATE_JOB} | {f"{JOB_PREFIX}{target})" for target in TARGETS}
            and set(by_artifact) == {artifact_name(context, target) for target in TARGETS},
            "native jobs or artifact names are missing, extra or ambiguous")
    receipts = []
    for target in TARGETS:
        job = by_job[f"{JOB_PREFIX}{target})"]
        artifact = by_artifact[artifact_name(context, target)]
        aid, jid = artifact["id"], job["id"]
        require(type(aid) is int and aid > 0 and type(jid) is int and jid > 0
                and 0 < artifact["size_in_bytes"] <= EVIDENCE_LIMIT, "invalid provider identity or size")
        meta = provider_json(f"artifacts/{aid}")
        require(all(meta[k] == artifact[k] for k in ("id", "name", "digest", "size_in_bytes", "expired", "expires_at")),
                "provider by-ID artifact metadata differs")
        log = provider(f"jobs/{jid}/logs").decode("utf-8", errors="replace")
        archive = provider(f"artifacts/{aid}/zip", limit=meta["size_in_bytes"])
        receipts.append(verify_archive(context, policy, pin, target, job, meta, log, archive))
    record = aggregate(context, pin, receipts)
    with output.open("x", encoding="utf-8") as stream:
        json.dump(record, stream, sort_keys=True, indent=2)
        stream.write("\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    try:
        control = Path(__file__).resolve().parent.parent
        context = check_controller(os.environ, query(control, "git", "rev-parse", "HEAD"))
        policy, pin = read_policy(control)
        admit(context, policy, pin, args.output)
    except (BadZipFile, KeyError, OSError, TypeError, ValueError) as exc:
        parser.exit(1, f"Platform eligibility aggregate blocked: {exc}\n")


if __name__ == "__main__":
    main()
