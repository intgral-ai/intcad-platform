# Task 2 — Doc route for the bounded cylindrical To cut

Scope: one straight one-sided untapered non-thin Cut to a resolved bounded
circular cylinder, first prism only. The unchanged Engine test is not modified.

## Route

In `crates/doc/src/eval.rs` the Extrude Cut branch builds a `cylinder_cut`
candidate only when all of these hold: operation `Cut`, no thin wall, no
`distance2`, evaluated To offset `0`, not `through_all`, and the resolved
`to_face` is a non-mesh closed non-sheet body whose face is a `Surface::Cylinder`
with exactly one loop. The extra-loop case still returns the existing
"trim loops" refusal; equivalent authored flags cannot bypass it.

When the candidate has exactly one trial prism:

- the trial tool is extended through the target with the target body's
  `outline_bounds()` corners projected on the sketch normal (exact B-rep
  enclosure), not its display mesh. Other curved To targets keep the legacy
  mesh reach;
- `trim_prism_to_cylinder` identifies the two exact caps from the constructed
  body: planar, four-line loops square to the sketch normal, at the exact
  construction start plane and beyond it on the signed travel side. No builder
  mesh tag or requested stop is used;
- `kernel::trim_prism_to_cylindrical_face` receives the resolved target body and
  face index and the two cap IDs. Its own checked history/selector is the
  decision; an inconclusive proof propagates as the feature error (no legacy
  fallback);
- the returned part's history is checked over `[prism]` and wrapped with
  `Traced::step` over that prism.

The existing `to_body`, resolved `(body,face)` from `tst`, and strict
selected-trim containment are unchanged.

## Kernel proof detail exposed by the real record

The second case in the unchanged Engine test cuts from inside the wall to the
outer band. The generated outer section is a transposed chart (`angular_axis=1`,
`natural_outward=false`) and its terminal arc control coefficients differ from
the joined generator height by 1-2 binary64 ULP. `section::prove_join` previously
required exact equality. It now requires the four terminal axial coefficients to
be within `8 * f64::EPSILON * (1 + |v|)` of that height, a rounding bound on the
same stored values, not a record-tolerance increase. The existing adversarial
`section_clearance_rejects_an_interior_crossing_with_the_same_join_endpoints`
(+1e-8 UV) still fails, and all 58 Kernel `splitface::` tests pass.

## Checks

All with locked/offline Rust 1.99.1, `--profile ci --target
x86_64-unknown-linux-gnu -j 6`, target
`$HOME/.cache/intcad-platform-ci/workspace-d9d4070.YQQCO6`.

- `task-2-engine-original.log`: exact unchanged
  `extent_tests::cut_to_the_far_side_of_a_curved_wall`, exit 0. Both original
  volume checks passed (the 20 mm reference and the analytic annulus).
- `task-2-engine-extent.log`: whole `extent_tests::` module, exit 0, 10 passed,
  including the hole/pocket refusal (`...refuses_a_section_crossing_its_hole`,
  five authored variants all "trim-loop refusal and unchanged volume") and the
  new cold-reopen control.
- `task-2-engine-cold-reopen.log`: new durable
  `cut_to_a_cylindrical_wall_survives_a_cold_reopen` (save after the cut, fresh
  `Session`, rebuilt volume, both volume checks), exit 0.
- `task-2-save-reopen.log`: exact
  `cmd::file::tests::design_save_formats_reopen_and_preserve_atomic_backups`,
  exit 0.
- `task-2-kernel-splitface.log`: `splitface::`, exit 0, 58 passed (seam,
  outside, ambiguous, identity and collar controls included).
- `task-2-doc-check.log`: `solidcraft-doc --lib` check, exit 0, no warning.

Engine result: `removed` now equals the reference within `1e-6` and the analytic
wall within `2e-2`; the previous failure (`removed 0, a 20 mm cut
48.20229278227089`) is gone.

No schema, command, persistence or format change; no pin/push/Docs; no broad
workspace suite.
