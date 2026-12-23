# IntCAD Platform contributor guide

This public Rust workspace owns the generic CAD engine, document model,
persistence, and geometry libraries. A qualification result is not a product
release or a grant of rights to redistribute assets.

## Shared: Find the applicable guidance

- Start with Platform GitHub Issues and PRs for Platform tasks and evidence.
  Use the [engineering workflow](https://github.com/intgral-ai/intcad-doc/blob/main/docs/system/repository-workflow.md)
  with authorized access. Use Fast Path for clear, low-risk work and
  Spec-driven Path when a separate design is needed.
  Linear is for product coordination; authorized Docs holds maintained PRDs,
  Specs, and Plans. Confirm scope, applicable design revision, and blockers.
  Report access gaps privately. Keep restricted tasks, links, and evidence
  private. Choose tools that satisfy the Platform checks below.
- Check the remote, branch, full commit, and working-tree status before editing.
  Follow the instructions in the checkout you change.
- Before changing documented behavior, open the
  [documentation source index](https://github.com/intgral-ai/intcad-doc/blob/main/docs/index.md)
  with authorized access, or open `docs/index.md` from the root of your Docs
  checkout. Follow its relative links to the current topic. Read the
  [repository workflow](https://intcad-doc-wiki-staging.up.railway.app/system/repository-workflow/)
  at `docs/system/repository-workflow.md` in that checkout. Read any relevant
  proposal or documentation PR. For documentation routing, follow the
  [documentation lifecycle and publication rules](https://intcad-doc-wiki-staging.up.railway.app/system/repository-workflow/#documentation-lifecycle-and-publication).
  A proposal is not implementation evidence.
- Before writing or reviewing maintained technical documentation, read the
  [documentation maintenance standard](https://github.com/intgral-ai/intcad-doc/blob/main/docs/system/repository-workflow.md#documentation-navigability-standard).
  In the handoff, name the sections reviewed and evidence checked, and report
  any gaps. If you cannot read the standard, say so; do not claim compliance.
- In the private handoff, record the Docs source commit and the head SHA of
  any Docs PR you reviewed. If you cite the [hosted Wiki](https://intcad-doc-wiki-staging.up.railway.app/),
  separately record the revision you read from `/revision.txt` after sign-in.
  Neither identifies the public Platform commit you tested. If a required
  source, PR, topic, or hosted revision is unavailable, report the gap and
  ask the maintainer. Keep private revisions, content, and access details out
  of public commits and PRs.

## Platform scope

- Keep the generic CAD engine and the libraries it needs: geometry, sketch, the kernel with its
  interface layer, document, IO, the engine, the feature crates (`feature-*`), the data crates
  that have no UI toolkit (viewport, views, text catalogues, panel placement), and the kernel
  vendored under `solidcore/`.
- These must not enter this repository: UI toolkit code, apps, packaging, the plugin and script
  runtimes, render texture and HDR payloads, brand material, private DFM rules/facts, part
  tickets/goals, Agent/MCP setup, accounts, entitlement and service configuration.
- A package or command that only exists to serve one of those private systems does not
  belong here. Do not reintroduce it through a dependency, registry entry, schema,
  error string, test fixture or cached resource.
- Do not add a second serialization, a mock engine, a path override to a private
  checkout, a weakened test, or a renamed file format.

## Upstream

- The engine-side crates, `solidcore/` and the data they read come from
  [tangency-labs/solidcraft](https://github.com/tangency-labs/solidcraft) at the commit named in
  `scripts/import_upstream.py`. `UPSTREAM-PATHS.txt` lists every imported file with its
  SHA-256, and `scripts/import_upstream.py <checkout> --check` reports what differs here.
- Upstream's code is the base: change an imported file only where this repository must differ,
  and keep the change small so that the next import stays readable. Files this repository must
  not hold are named in the script's `EXCLUDED` list with the reason.
- Upstream's plugin runtime (`craft-plugin-wasm`) and script runtime (`craft-script`) are not
  imported. The engine's `plugins` and `scripts` features stay declared and do not build.

## Code

- Layer order: `geom`, `kernel`, `sketch` and `render` are below `doc`, `doc` is below `io`, and
  `io` is below `engine`. A lower layer must not depend on a higher one.
- Non-test code contains no `unsafe`, `unwrap`, `expect`, `panic!`, `todo!` or
  `unimplemented!`. Errors carry what the caller needs to act on.
- Model decisions use exact geometry; approximate display data is never authoritative.
- Every user-visible action is a registered command. Programmatic commands never open
  dialogs. Keep command ids, schemas and persistence stable.

## Files, assets and tests

- A design-format change is one new pending file, not an edit of shared format state.
- Every non-code asset is listed in `ATTRIBUTION.md` with author, source and licence.
- Platform candidates keep designs of format 50 and earlier, and of every format saved since
  the upstream sync, opening, and keep the generic save/reopen regression. Designs in
  Intcad's own formats 51 and 52 are refused with the reason (`UNMIGRATED_FORMATS`).
- `ATTRIBUTION.md` and `THIRD-PARTY-LICENSES.txt` are checked by
  `scripts/check_attribution.py` and `scripts/third_party_licences.py --check`; dependency
  licences by `cargo deny check licenses sources bans`.
- Tests go in the area's existing test file. Never report an unrun check.

## Provenance

`CANDIDATE-PROVENANCE.md` records the exact source, the positive path map, the excluded
private classes and the unresolved rights. Do not add a source file whose rights or
provenance are unclear.

## Build, test, and run

From the workspace root, use the Rust version in `rust-toolchain.toml` and
the committed `Cargo.lock`. Local Cargo defaults to offline mode; use a
prepared dependency cache. For the save/reopen qualification, this command
builds the engine library test target and runs the named regression:

```sh
cargo test --locked -p solidcraft-engine --lib -- --exact cmd::file::tests::design_save_formats_reopen_and_preserve_atomic_backups
```

Check that the named test ran and passed. To qualify a Platform candidate,
manually dispatch the [qualification workflow](.github/workflows/qualification.yml)
on a supported ref pointing to that candidate. Before reporting qualification,
verify that the run succeeded and its head SHA matches the full candidate SHA.
Desktop build, launch, and packaging do not apply here. For a
root-instructions-only change, check the diff and referenced paths; no Rust
build or workflow dispatch is needed. Use a separate Cargo target directory
for concurrent builds.

The [full-workspace gate](.github/workflows/workspace-full.yml) is separate
from manual save/reopen qualification. It runs by manual dispatch, or when a
same-repository pull request carrying `full-workspace` is labeled, updated,
or reopened. It runs on Linux x86_64, Windows x86_64, and macOS arm64, each
through [one call](.github/workflows/workspace-target.yml) of its own, so a
target's shards start when its own archive is ready. Each
target builds one cargo-nextest archive of every test
(`cargo nextest archive --workspace --lib --bins --tests --cargo-profile ci --locked`),
runs it in eight shards (`--partition count:i/8`, profile `ci` of
`.config/nextest.toml`, no retries), and runs the documentation tests on
Linux and Windows (on macOS they would bring the build too near the job limit).
`scripts/workspace_shards.py` then judges each target from its shards' JUnit
reports: every listed test must have run exactly once.
`tests/KNOWN_FAILING_TESTS` is an enforced ledger: every listed test must
still run and fail by a panic on every target, and no other test may fail. An
unlisted failure, a listed test that passes, a crash or a timeout fails the
gate. Remove a ledger entry in the same change that makes its test pass. The
bind job records the three verdicts for one head SHA and ledger. The gate
sets `PROPTEST_CASES=0`: property tests replay committed regression seeds
without drawing new inputs, and fixed `#[test]` cases run as before.

## Shared: Review and handoff

Open a scoped PR from a short-lived branch to `main` for maintainer review.
Report the public base and head SHAs, working-tree status, changed paths,
commands, environment, results, and checks not run. For an instructions
change, record the root blob with `git rev-parse HEAD:AGENTS.md`. After
approved integration, verify the resulting commit and root on the target
branch before reporting the change as landed.
