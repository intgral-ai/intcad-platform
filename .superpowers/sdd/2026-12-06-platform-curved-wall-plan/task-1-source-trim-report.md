# Task 1 — Source trim routing and affine seam (private)

This is a partial, uncalled Kernel proof. It is not a certificate for either source band's full physical rims and does not enable a cut.

## Proven block

- `source_band::seamed_loop` requires exactly one four-use loop with monotone affine pcurves on the four sides, in natural CCW order. Both rims traverse the full proven carrier angular interval from one lift of the seam to the other, in opposite senses; an extra loop, diagonal seam, truncated rim pcurve, or wrong period branch cannot stand in for it. Edge/pcurve intervals must agree exactly for this supported form. The carrier premise still independently recognizes both UV orders; this routed block refuses angular-V transposition, and tests both angular and axial reversal on angular-U inputs.
- Two distinct closed rim edges meet the two distinct topological seam vertices. Both seam uses refer to one active line, with opposite traversal, and edge incidence references must match. Rim mates must be on the same material shell and have opposite shell-oriented use directions. Winding, axial direction and label-axis handedness disambiguate the material side under the record shell-orientation contract; this is not independent global validation of a malformed shell.
- Both lifts of the seam are affine over the **whole active edge interval**: the carrier closes exactly in the angular direction and has constant weight along the generator. Their difference from the active 3D line is affine in the same parameter. Bounding both Bernstein coefficients with outward arithmetic bounds the entire difference by convexity; no interior points are sampled. The code uses actual affine pcurve limits. At each join it bounds seam lift to line, line to the shared vertex, and vertex to both rim limits (physical edge endpoints and carrier lift of the pcurve). It includes the prior carrier radial bound, respects the tightest original record/edge/vertex budget, and requires the two join error neighborhoods to stay axially disjoint. A nonzero axial UV join is not equated or snapped.
- **Still open:** the all-interval rational rim pcurve/edge comparison at carrier knots, and exactly-once winding of the physical 3D rim curves (not merely the pcurve lifts). The supported seam does not authorize acceptance of a source trim, section, or cut. No new general arithmetic API, dependency, or integration.

## TDD evidence

Worktree `platform-section-joints`, detached at `c8e43bb6456660199f7604bf14c17dba07eb12af`, remote `https://github.com/intgral-ai/intcad-platform.git`. Linux x86_64, Rust/Cargo 1.99.1, committed lock (`c70683b9fc8614bbefe38149b2047ee2aae4b49ec9493dfdcd12f8e60253d941`), exclusive target `$HOME/.cache/intcad-platform-ci/workspace-d9d4070.YQQCO6`.

```sh
cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 \
  -p solidcraft-kernel --lib splitface::tests::source_trim
```

- `task-1-source-trim-red.log`: exit 101, generated positive with a one-ULP join failed on the unimplemented seam premise; four negative controls ran and passed. The compile logs are not RED evidence.
- `task-1-source-trim-focused.log`: exit 0, six generated tests passed including the two chart-axis reversal variants.
- `task-1-source-trim-orientation-red.log`: same Cargo flags with final args `-- --exact splitface::tests::source_trim_refuses_wrong_material_orientation`. Exit 101; a temporary mutation allowing same-direction shell incidence wrongly accepted a flipped face use. The opposite direction gate was restored.
- `task-1-source-trim-green.log`: final filter `splitface::tests::`, with no private harness in the checkout. Exit 0, 19 tests passed (6 new and all 13 pre-slice tests); no test-build warnings. Scoped `rustfmt --edition 2024 --check crates/kernel/src/splitface.rs` passed, including its child modules.
- `task-1-source-trim-build.log`: `cargo build --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 -p solidcraft-kernel --lib`, exit 0. It reports 24 warnings from the deliberately unwired carrier/trim proof: one unused re-export and 23 `dead_code` diagnostics. None are masked.

## Exact source diagnostic — routed seam only

The supported seam premise was replayed against both private source records with workspace `serde_json` `float_roundtrip`. All six manifest hashes and lengths matched. The test loaded the selected face from the complete captured B-rep and compared it with the separately captured face. It did not attempt to certify the full source trim.

```sh
SOURCE_TRIM_REPLAY="$HOME/.cache/intcad-platform-ci/platform31-curved-records.PUJasb" \
  cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 \
  -p solidcraft-kernel --lib -- --exact splitface::tests::source_trim_replays_private_seams_only --nocapture
```

`task-1-source-trim-seam-replay.log`: exit 0, one test, both records:

| Source | Material side | Seam and join bound (mm) |
|---|---|---:|
| F3 / r18 | Away from axis | `1.8326081393145933e-13` |
| F0 / r20 | Toward axis | `2.166267165648607e-13` |

F3's one-ULP UV join remained nonzero at replay; its lifted geometric disagreement is included in the bound. The temporary harness was removed from the source and archived as `task-1-source-trim-seam-replay.rs.txt` in this ignored ledger. No capture copies entered the checkout.

## Diff and preserved baseline

`task-1-source-trim.diff` (SHA-256 `4991b878d9311f052936b31035f2c94d08db02c54f75311583ccc9ebc2ca35fe`) contains only this slice, including the new untracked file. Its before images matched the two pre-slice Kernel file hashes (which include the independently reviewed premise). The before/after `git diff --no-ext-diff -- crates/doc crates/engine` SHA-256 is unchanged at `d3bc4101279ccbdc8b927dca492f1b5163a9be6e1d12047b76c925ea17245009`; this includes the original Engine regression and the reviewed hole guard. `git diff --check` passed. No Engine rerun, broad suite, qualification, commit, push, Docs change, or pin change. Worktree and target retained.
