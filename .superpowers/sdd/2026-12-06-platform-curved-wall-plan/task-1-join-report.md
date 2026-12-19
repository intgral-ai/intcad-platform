# Task 1 — shared planar joins for the prism and retained solid

Scope: replace the native-`All` boundary premise of the two sign helpers with an
independent local join certificate. No geometry, tolerance, record or format
change. The strict selected-trim clearance and Tube collar contract are untouched.

## Contract

`crates/kernel/src/splitface/source_band/joins.rs` certifies, for the original
six-plane prism and for the retained clipped solid:

- each edge has two uses on two distinct faces;
- each planar use's stored pcurve is lifted on the whole active edge interval and
  compared with the actual 3D line or rational-quadratic arc in the same knots,
  with outward-rounded Bernstein coefficient bounds; both directed uses are
  composed outward (line: degree 1; arc: degree 2, positive weights);
- the generated-section use of the retained solid is certified by the existing
  `generated::lift_bound` on its complete active interval; only the exact
  `section` face may be cylindrical;
- each link must fit the same tightest per-link tolerances
  `min(record, edge, both vertex)`; `2e-5 mm` on the actual records;
- each vertex must meet exactly three faces in one directed cycle, and each
  face's stored UV loop turn must be positive about its natural normal; the
  `forward`/outward relation remains the separate sign helper's conclusion;
- extra loops, non-four-sided faces, other surface families, mismatched pcurve
  intervals/forms and unresolved joins refuse as `Unsupported`.

`clip_prism::trim_prism_to_cylindrical_face` now proves `joins::prism_boundary`
before `prism_start_outward`, and `joins::retained_boundary` before
`retained_start_outward`. `native_valid` remains an additional check.

## Behavioral RED → GREEN

`task-1-join-red.log`: exact

```sh
nice -n 10 cargo test --locked --offline --profile ci \
  --target x86_64-unknown-linux-gnu -j 6 -p solidcraft-kernel --lib \
  splitface::source_band::selector_tests -- --nocapture
```

exit 101. The unchanged public control was accepted; the actual planar mate CV
mutated in the real post-split record (`>0.75 mm` at `t=1/2` vs `2e-5 mm`) and a
reversed pcurve were both accepted. Native `All` and history remained unchanged.

After implementation (`task-1-join-final2.log`, `task-1-join-green.log`): exit 0,
12/12 selector tests. `task-1-join-splitface.log`: filter `splitface::`, 57/57.
The over-budget and reversed planar mates are rejected; one-ULP up/down offsets
are accepted. The control is unchanged.

## Captured positives

`task-1-join-replay.log` (`JOIN_REPLAY=$HOME/.cache/intcad-platform-ci/platform31-curved-records.PUJasb`):
both manifest-verified original records pass `prism_boundary`, and the actual
retained part in each capture passes `retained_boundary` (`y-19`: cap F1 section
F3, negative travel; `y-30`: cap F0 section F5, positive travel). On each
captured retained record, one-ULP UV control offset is accepted; over-budget and
endpoint-reversed controls are rejected. Only test-time clones were edited.

## Build

`task-1-join-build.log`: `cargo build --locked --offline --profile ci
--target x86_64-unknown-linux-gnu -j 6 -p solidcraft-kernel --lib`, exit 0, no
warnings. `tube_outward`/`tube_admissible` and the test-only seam re-export were
moved to `cfg(test)` scope instead of suppressing diagnostics. `git diff
--check` clean. No Engine/Doc run in this slice, no commit before the report,
no push, pin or Docs change.
