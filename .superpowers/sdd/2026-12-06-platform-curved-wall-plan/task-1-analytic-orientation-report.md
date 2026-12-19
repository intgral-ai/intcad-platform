# Task 1 — analytic shell orientation

## Scope and implementation order

Implement the source Tube gate only. Keep prism/start-cap signs and native split selection unwired until their separate analytic proof exists. Reviewed the private plan (Task 1 and Task 2 cap provenance), ledger, native-orientation preflight, and the corner-join report. The supplied world-axis witness replaces native exterior classification, not native record/structure validation.

1. Build a native closed Tube in code, save/reopen it, and show that structural validation and manifoldness alone accept a canonically inverted copy.
2. Prove outwardness in a private Kernel module: prove the shell shape and unsigned wall/edge routing; match both cap rings to the physical rims; enclose both full cap charts; derive strict axial and radial gaps; certify a single transverse intersection with the outer wall on a negative-world-Y half-line; exclude all other geometry on that tail; finally compare the actual outer face use.
3. Replay the exact captured Tube records and canonical inversions from both cases. Record focused checks and carry no capture geometry into source.

No orientation from native ray/point classification, labels alone, triangulation or mass properties. No cap-selection, Doc/Engine work, dependency/pin changes, or publication.

## Proof boundary

- The gate begins with `validate_built`, native import, and native manifold incidence, not `All`. It requires one closed face shell shared between one material and the outside record region. The two wall face uses, each seam, the four rims, the two distinct caps and the four rim vertices exhaust that record. Each cap connects a rim of each wall; each rim vertex has two wall corners joined through the seam and one cap corner joined through the rim. The relative face-use incidences survive global inversion; the geometry checks do not require a sign from the shell.
- The wall proofs establish strict angular monotonicity, full turn, positive weights, physical rim/lift agreement, and strictly axial generators. In the native UV connector walk each seam-corner gap has equal angular coordinates on both ends; the straight connector lies on that same seam line. Together with the exact full-width rims this closes the chart rectangle without changing any curve.
- Each cap is a plane whose XY projection is nonsingular. Its two closed quadratic pcurves have the active knots and positive weights of their matched physical rims. Coefficient bounds prove lift agreement over the full active parameter range. Angular turns and disjoint radial intervals give nested simple rings with the correct outer/inner winding relative to the plane chart. The altitude enclosure includes the entire stored chart using the actual plane axes, the full pcurve and physical-rim control hulls and the rim vertices. It does not replace the tilted plane by a constant height.
- Choose a representable height strictly between both wall end enclosures and both cap/rim/vertex altitude bounds. Try an exact line through the outer chart centre, then two transverse shifts derived from the proved radial gap (not surface samples). Reprove one strict turn about the chosen planar origin, with no angular knot at the crossing line, and exclude the physical seam by an outward interval of its full active line. The negative-Y radial crossing is unique and transverse; its Y is strictly below a bound on the entire inner band and inner seam. The second outer crossing is toward positive Y. The caps, rims and vertices cannot meet any part of the tail at the chosen height. The negative-Y component of the raw outer chart normal has the sign of `-dX/du * dZ/dv`; compare the shell use with that normal only after the geometric witness succeeds.

## Evidence

Platform `c8e43bb6456660199f7604bf14c17dba07eb12af`; committed native pins and lock unchanged. `task-1-analytic-orientation-manifest.log` verifies SHA-256 and size of all six capture files and confirms the two Tube records are identical. Cargo JSON parsing uses `float_roundtrip`; the private replay reads the original records and inverts only copies.

`task-1-analytic-orientation-red.log`: compile succeeded on Rust 1.99.1, exit 101 on the named generated Tube inversion test. Both records passed structural validation and native manifoldness; with only those checks the inverted shell incorrectly returned `Ok(())`. The failure is at the sign expectation, not at setup.

`task-1-analytic-orientation-focused-replay.log`: exit 0, all three tests under `splitface::tests::tube_orientation -- --nocapture`. Both captured originals passed, and each structurally accepted canonical inversion reached and failed the final sign comparison. The generated persistent fixture passed with an extruded circular bore; its canonical inversion returned `Inward`. An interior cap-pcurve coefficient displacement retained structural/native manifold validity but failed the full cap/rim link. An unsupported solid cylinder and malformed record also refused. The earlier two-cylinder subtraction fixture refused at the unsupported inner-band gate (`task-1-analytic-orientation-cylindrical-bore.log`); no production criteria were loosened. The temporary replay test was archived as `task-1-analytic-orientation-replay.rs.txt` and removed from source.

All Cargo invocations used `--locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 -p solidcraft-kernel --lib`, with Rust 1.99.1 and the existing exclusive target `$HOME/.cache/intcad-platform-ci/workspace-d9d4070.YQQCO6`.

`task-1-analytic-orientation-green.log`: final source without the temporary replay, filter `splitface::tests::`; 39 passed, 0 failed, no test-build warnings. `rustfmt --edition 2024 --check crates/kernel/src/splitface.rs` passed.

`task-1-analytic-orientation-build.log`: final Kernel library built successfully (exit 0); 78 unsuppressed warnings from the still-unwired proofs, one unused re-export and 77 dead-code diagnostics. No Engine build, qualification, commit, or push.

The incremental `task-1-analytic-orientation.diff` SHA-256 is `f176fee625612d6ef31b797f972b2e735b8621d1544921fbd0a7cf5efe8857e7`. It changes only Kernel `splitface.rs`, `splitface/source_band.rs`, `splitface/source_band/trim.rs`, and adds `splitface/source_band/orientation.rs`. `git apply --check --whitespace=error-all` against the verified prior source snapshots, and `git diff --check` in the checkout, passed. The prior Doc/Engine diff remains `d3bc4101279ccbdc8b927dca492f1b5163a9be6e1d12047b76c925ea17245009`; the committed lock remains `c70683b9fc8614bbefe38149b2047ee2aae4b49ec9493dfdcd12f8e60253d941`.

The cap/start-part orientation proof and native cap selection are still pending. This slice does not change a cut or imply that an Engine regression passes.
