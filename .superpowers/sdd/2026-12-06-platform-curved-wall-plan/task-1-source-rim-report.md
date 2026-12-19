# Task 1 — Physical source rims (private)

Added the uncalled physical-rim check for the already routed angular-U full-wrap source band. This is not a cut path or a proof of generated-section coverage.

## Proof

- The seam and rim entry points require structurally validated records with trusted native shell-use orientations. Their relative incidence checks do not establish the global orientation of a raw record. The prior uncalled seam bound continues to use the actual pcurve endpoints; a nonzero UV join is not snapped.
- Both physical rims must have four clamped positive-weight rational quadratic spans on the full active edge interval, with exact homogeneous closure. Controls are traversed in increasing *chart* angle, reversing the physical control and knot order when the affine pcurve decreases in native edge parameter. In the same axis-centered projection as the carrier, each span has the carrier's strict directed determinant sign and stays in an open half-plane, so its travel is strictly between zero and a half-turn in that direction. Exact closure then gives one turn. The pointwise comparison must also stay below the carrier's proven radius floor to anchor it to the same branch. The loop routing still requires opposite rim-use directions.
- Pair the four edge spans to the four carrier spans by an exact piecewise-affine warp through their active knots. Under the warp the two sections of the rational curves have the same normalized Bézier parameter. Cross-multiply their coordinate numerators and denominators; the resulting quartic Bernstein coefficients and the positive weights bound the full span, not just its ends. The actual pcurve is not replaced by this warp: its affine angle departure is bounded over every edge span by its two limits. Multiply by the maximum of the carrier's quotient-rule speed bounds over its four cells. The carrier is continuous, so this Lipschitz bound covers the whole interval between warped and actual angles even across uncertain knot preimages. This latter correction accounts for both neighboring cells without snapping or assuming that an uncertain preimage belongs to only one.
- The direct rim L1 residual is separate from the seam corner witness. Acceptance uses the original per-edge and record length tolerances and the radius floor. Transposed/partial or other unsupported routes remain inconclusive; no new dependencies, global arithmetic, generated-section cubic composition, generated-cap checks, Docs, or Doc/Engine edits.

## TDD and environment

Worktree `platform-section-joints`, detached at `c8e43bb6456660199f7604bf14c17dba07eb12af`, remote `https://github.com/intgral-ai/intcad-platform.git`. Linux x86_64; Rust/Cargo 1.99.1, original lock SHA-256 `c70683b9fc8614bbefe38149b2047ee2aae4b49ec9493dfdcd12f8e60253d941`, exclusive target `$HOME/.cache/intcad-platform-ci/workspace-d9d4070.YQQCO6`.

```sh
cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 \
  -p solidcraft-kernel --lib splitface::tests::source_rims
```

- `task-1-source-rim-red.log`: exit 101, the generated acceptance assertion hit the unimplemented rim check; all four refusal tests ran. The acceptance control includes both a one-ULP UV seam gap and an independently perturbed interior knot.
- `task-1-source-rim-focused.log`: exit 0, five focused tests passed. Refusal controls include physical interior displacement with coincident endpoints, rational locus with mismatched knot timing, a different axis at the same seam, reversed winding, a retraced half-turn, and a double wrap.
- `task-1-source-rim-residual-red.log`: same command with filter `splitface::tests::source_rims_refuse_`; exit 101. Temporarily setting the direct residual to zero let through both the displaced interior and the bad knot timing, but the wrong axis and winding controls still refused. The residual gate was restored.
- `task-1-source-rim-green.log`: final filter `splitface::tests::` (without the private harness); exit 0, 24 tests passed, no test-build warnings. Scoped `rustfmt --edition 2024 --check crates/kernel/src/splitface.rs` also passed.
- `task-1-source-rim-build.log`: `cargo build --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 -p solidcraft-kernel --lib`; exit 0. The private unwired proof emits 34 unmasked warnings: one unused re-export and 33 `dead_code` diagnostics.

## Exact native source replay

```sh
SOURCE_RIM_REPLAY="$HOME/.cache/intcad-platform-ci/platform31-curved-records.PUJasb" \
  cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 \
  -p solidcraft-kernel --lib splitface::tests:: -- --nocapture
```

`task-1-source-rim-replay.log`: exit 0; all 25 tests passed, including one private replay against both exact records. The replay used `validate_built` for structure, preserved native shell orientation from the captured B-rep, and checked the selected face and parameterizing form against the separate capture fields. It checked each used edge's active geometry form against the complete captured coefficients. Equality was tested on canonical typed serializations of values loaded with workspace JSON `float_roundtrip`, including signed zero. The six manifest hashes and lengths also matched. The temporary harness was removed from source and archived in `task-1-source-rim-replay.rs.txt`; the private captures remained outside the checkout.

| Source | Seam/joins, separate bound (mm) | Direct first rim L1 bound (mm) | Direct second rim L1 bound (mm) |
|---|---:|---:|---:|
| F3 / r18 | `1.8326081393145933e-13` | `5.230358515044104e-13` | `6.980806812230023e-13` |
| F0 / r20 | `2.166267165648607e-13` | `3.747038482704285e-13` | `5.155714583008003e-13` |

Rims are in the carrier's axial parameter order. F3 keeps its original one-ULP axial seam-to-rim UV gap. The independent exact-rational readback in `task-1-source-rim-manifest.log` also has zero angular knot departure on F0, but nonzero interior departures on F3 (`−1/140737488355328`, `−1/140737488355328`, `−3/281474976710656`); the comparison includes these without equating the original and warped knot positions.

## Diff and untouched baseline

`task-1-source-rim.diff` (SHA-256 `79c1c35374f458449a448a8cbd79e60bbf32ba911a66a4a8bb2ab808b2a8942f`) is incremental over the recorded pre-slice Kernel file hashes. Before and after, `git diff --no-ext-diff -- crates/doc crates/engine` has SHA-256 `d3bc4101279ccbdc8b927dca492f1b5163a9be6e1d12047b76c925ea17245009`; the original Engine regression and reviewed hole guard were not edited. `git diff --check` passed. No Engine rerun, broader suite, qualification, commit, push, or pin change. Worktree and target retained.
