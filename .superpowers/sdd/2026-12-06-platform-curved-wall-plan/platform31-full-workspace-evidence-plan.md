# Platform #31 full workspace evidence plan

> **For agentic workers:** Use `subagent-driven-development` or `executing-plans` for an approved workflow change. This is private preparation; no workflow, Docs, source pin, or RC change was made.

**Goal:** Prove the unrestricted workspace suite passed on one Platform commit on Linux, macOS, and Windows independently of the v3 release gate.

**Architecture:** Verify one public candidate identity and locked dependency closure before running independent native jobs. Preserve each job's provenance and outcome; aggregate only exact same-candidate, complete passes. The existing named release-eligibility workflow remains scoped and unchanged.

**Environment:** Linux Ubuntu 22.04 `x86_64-unknown-linux-gnu`, macOS 15 `aarch64-apple-darwin`, Windows 2025 `x86_64-pc-windows-msvc`; workspace Rust 1.99.1 and existing `ci` profile. These targets match the current qualification matrix without reusing its case filters.

## Task 1 — Candidate and entry point

- [ ] Wait for fixed native dependencies to be fetchable by exact Git SHA and for their reviewed provenance/lock/allowlist to agree. Verify the candidate immutable Platform SHA, tree, lock blob/hash and closure on clean checkout; no `paths`, patched checkout, or `PROPTEST_CASES`/bless override.
- [ ] Use an approved CI entry point that actually runs the unrestricted tests. Current `main` at `1932375babb9fe5b8f9905d3db48c58bbbce042b` has no such entry point; `release_eligibility.py::commands` uses `--exact REQUIRED_CASES` for native results and writes `fullWorkspaceSuite: excluded`. If a separate CI workflow is needed, review cutoff, entry availability, pinned checkout/Rust/artifact actions, read-only permissions, target labels, and failure handling first. Never substitute a PR merge ref for the intended public candidate; verify `git rev-parse HEAD` in each job. No promotion, rerun of old RC, credentials addition, or v3 policy edit.

## Task 2 — Execute full matrix and admit results

- [ ] Prepare dependencies through an authorized locked fetch/cache for each platform, then use the same `cargo test --locked --offline --profile ci --target <target> --workspace --no-fail-fast` across all three. Do not add test filters, suppress doctests, reduce property cases, or convert failures to `continue-on-error`. Retain normal ignored test dispositions separately; do not count them as passing.
- [ ] In each job save Platform SHA/tree/dirty state, exact lock identity and admitted native Git revisions, runner target and pinned toolchain, exact test command, complete results and exit code, sufficient runner/run/attempt/artifact association. Preserve evidence on test failure, but let the job fail. No secret environment dumps or private local archives in public artifacts.
- [ ] Confirm remotely for all three: complete successful execution, same immutable candidate and dependency closure, actual tests including doctests, no unexplained skipped/empty target. A successful compile-only job or existing v3 job is insufficient. Report failures by case and platform if any. Only then review/update maintained `intcad-doc`, with its revision, required documentation checks and no conflation with earlier v3 qualification.
