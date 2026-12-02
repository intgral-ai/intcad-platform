# Platform candidate rules

This repository is a local, product-free Platform candidate exported from the frozen
Intcad source commit `70e6855475aa55906128f8b7fd022259fbf062a4`. It is not a release,
has no remote, and grants no public rights.

## Scope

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
