# Task 1 — retained-solid outward sign

**Scope:** constructive sign only, conditional on independently valid tolerant native boundary geometry. This does not settle the exact Tube-join policy, validate 3D cap/wall intersections, select a split result, or wire a cut. Read `continuation-plan.md`, `progress.md` and the conditionally approved `task-1-prism-orientation-report.md`.

Worktree `platform-section-joints`, detached at `c8e43bb6456660199f7604bf14c17dba07eb12af`. Original Rust/pins and exclusive target unchanged. Both private capture records are read from their original manifest-checked files; all six evidence files match by length and SHA-256 (`task-1-retained-orientation-manifest.log`).

## Proof obligations

- `retained_start_outward` takes the actual retained record, explicit cap and section in that record, and signed original travel along the cap's world axis. Test harnesses derive those identities from the original prism and checked native split lineage; the gate does not select parts or infer identity.
- One closed material shell, two uses per edge, six reciprocal quads and eight unique cyclic vertex links in three opposed combinatorial families. The generated end uses the travel family only for incidence, not as a plane. Four entire side planes miss the line through the verified cap interior. The inherited cap's actual four-line trim uses native unsnapped UV connectors and must have positive raw winding there.
- Factor the generated rectangle walk and geometric error limits out of the existing signed clearance. The raw chart basis, not the shell-use sign, determines angular order; shell use enters only as relative incidence. `restricted_hull` proves the raw bounded branch strictly off the chart seam, includes the entire UV corner boxes and actual connectors, clips the net at every occupied knot cell, and retains outward bounds for the active lifted edges and vertices. A retimed 3D/UV pair must fail the whole-interval lift test.
- The expanded hull of the generated section and its spatial boundary must be strictly behind the cap in original travel. Every other active straight edge is enclosed on its actual parameter interval, not extended to a nominal 3D line, and every vertex is checked separately. The resulting transverse line exits toward infinity with no competing boundary. Only after those checks does the gate compare the recorded cap use with the exit direction.

## Evidence

`task-1-retained-orientation-red.log`: exact `splitface::tests::retained_orientation_rejects_a_canonical_inversion_in_each_direction`, exit 101 at the inversion assertion. Structural-only native import/manifold acceptance incorrectly returned `Ok(())` on the inverted record after accepting its original.

`task-1-retained-orientation-focused-replay.log`: `splitface::tests::retained_orientation -- --nocapture` with `ORIENTATION_REPLAY` set to the verified capture directory. All three tests passed (exit 0). The exact retained records with local cap/section F1/F3 (negative travel) and F0/F5 (positive travel) reached sign acceptance; the two canonical inversions remained native manifold solids and returned `Inward`. The verified generated splits did the same in both directions. Moving an interior pcurve knot without modifying its endpoints or physical edge returned `Unsupported("restricted generated section")` in both directions; reversing the travel input without inverting the record returned `Unsupported("section not strictly behind start")`. The private harness is archived as `task-1-retained-orientation-replay.rs.txt`, not in the Rust source.

The initial direct-native-box fixture's split reached but did not satisfy the restricted generated-section check (`task-1-retained-orientation-native-box-refusal.log`); that refusal was not weakened. The final generated fixture uses the existing Kernel section fixture's stock construction and the same real selected-face native split.

All Cargo commands use `--locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 -p solidcraft-kernel --lib`, Rust 1.99.1 and the existing exclusive `$HOME/.cache/intcad-platform-ci/workspace-d9d4070.YQQCO6` target.

`task-1-retained-orientation-green.log`: both exact retained tests passed on final source with no test-build warnings. The six focused `splitface::tests::section_clearance` regressions and both `splitface::tests::prism_orientation` controls also passed. Scoped `rustfmt --edition 2024 --check crates/kernel/src/splitface.rs` passed.

`task-1-retained-orientation-build.log`: Kernel library build passed (exit 0), with 97 unsuppressed warnings from unlinked proof code.

`task-1-retained-orientation.diff` SHA-256 `df9feca79da53bbd1350217295710af5e3cc3ddfc2f6b2bd5cc3ac482c54a09d`; only Kernel `splitface.rs`, `splitface/source_band/{atlas,section,prism_orientation}.rs` changed. `git apply --check --whitespace=error-all` against the saved pre-slice files and `git diff --check` in the checkout passed. Tube orientation, seam/trim and rim files are byte-identical. Doc/Engine diff remains `d3bc4101279ccbdc8b927dca492f1b5163a9be6e1d12047b76c925ea17245009`; Cargo.lock remains `c70683b9fc8614bbefe38149b2047ee2aae4b49ec9493dfdcd12f8e60253d941`. No broad suite, Engine build, cut integration, dependencies/pin changes, commits or push.
