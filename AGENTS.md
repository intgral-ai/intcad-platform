# IntCAD Platform contributor guide

This public Rust workspace owns the generic CAD engine, document model,
persistence, and geometry libraries. A qualification result is not a product
release or a grant of rights to redistribute assets.

## Shared: Find the applicable guidance

- Check the remote, branch, full commit, and working-tree status before editing.
  Follow the instructions in the checkout you change.
- Before changing documented behavior, start at the protected
  [team Wiki index](https://intcad-doc-wiki-staging.up.railway.app/) or
  `docs/index.md` in an authorized documentation checkout. Read the
  [repository workflow](https://intcad-doc-wiki-staging.up.railway.app/system/repository-workflow/)
  and the current topic for the change. For changes to documentation routing,
  also read the [Wiki design](https://intcad-doc-wiki-staging.up.railway.app/proposals/documentation-wiki-v1-design/)
  and its supersession notice. A proposal is not implementation evidence.
- If required context is inaccessible, name the gap and ask the maintainer.
  When citing the hosted Wiki, record its signed-in `/revision.txt` in the
  private handoff. Keep private revisions, material, and access details out of
  public commits and PRs.

## Platform scope

- Keep the generic CAD engine, document, IO and geometry crates only. Private
  DFM rules/facts, part tickets/goals, Agent/MCP setup, accounts, entitlement, product
  UI, apps, packaging and service configuration must not enter this repository.
- A package or command that only exists to serve one of those private systems does not
  belong here. Do not reintroduce it through a dependency, registry entry, schema,
  error string, test fixture or cached resource.
- Do not add a second serialization, a mock engine, a path override to a private
  checkout, a weakened test, or a renamed file format.

## Code

- Layer order: `geom -> sketch/kernel/render -> doc -> io -> engine`. A lower layer
  must not depend on a higher one.
- Non-test code contains no `unsafe`, `unwrap`, `expect`, `panic!`, `todo!` or
  `unimplemented!`. Errors carry what the caller needs to act on.
- Model decisions use exact geometry; approximate display data is never authoritative.
- Every user-visible action is a registered command. Programmatic commands never open
  dialogs. Keep command ids, schemas and persistence stable.

## Files, assets and tests

- A design-format change is one new pending file, not an edit of shared format state.
- Every non-code asset is listed in `ATTRIBUTION.md` with author, source and licence.
- Platform candidates preserve pre-existing design compatibility and the generic
  save/reopen regression.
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

Check that the named test ran and passed. The
[qualification workflow](.github/workflows/qualification.yml) defines its CI
environment. Desktop build, launch, and packaging do not apply here. For a
root-instructions-only change, check the diff and referenced paths; no Rust
build or workflow dispatch is needed. Use a separate Cargo target directory
for concurrent builds.

## Shared: Review and handoff

Open a scoped PR from a short-lived branch to `main` for maintainer review.
Report the public base and head SHAs, working-tree status, changed paths,
commands, environment, results, and checks not run. For an instructions
change, record the root blob with `git rev-parse HEAD:AGENTS.md`. After
approved integration, verify the resulting commit and root on the target
branch before reporting the change as landed.
