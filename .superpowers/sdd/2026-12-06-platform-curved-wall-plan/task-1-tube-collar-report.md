# Task 1 — bounded native-tolerant Tube collar

Scope: the approved four wall/annulus links of the supported ruled Tube only. Read `continuation-plan.md` and `task-1-tube-collar-preflight.md`. Neither the stored geometry nor the tolerances are repaired, moved or expanded in production. The gate does not certify exact embedding, select a split part, or wire a cut.

Baseline: detached `platform-section-joints` at `c8e43bb6456660199f7604bf14c17dba07eb12af`; Cargo.lock hash `c70683b9fc8614bbefe38149b2047ee2aae4b49ec9493dfdcd12f8e60253d941`. The controller explicitly released the existing exclusive target `$HOME/.cache/intcad-platform-ci/workspace-d9d4070.YQQCO6` before Cargo was run. Commands use pinned Rust 1.99.1, `--locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 -p solidcraft-kernel --lib`. Doc/Engine carried diff hash before work: `d3bc4101279ccbdc8b927dca492f1b5163a9be6e1d12047b76c925ea17245009`.

## Behavioral RED

`task-1-tube-collar-red.log`: exact `splitface::tests::tube_collar_refuses_a_cap_plane_crossing_beyond_original_budget` exited 101 at `over-budget cap-plane crossing was accepted`. The known generated Tube and the copy with only the actual cap plane moved both passed structural and native manifold checks. The independent test enclosure proved the moved plane met the actual active wall ruling inside its interval with a displacement strictly above the unchanged tightest original budget. Failure was not a setup, compiler, or native-import error.

## Implemented contract

- `tube_admissible` reuses the exact source carrier, seam, rim, reciprocal cap-loop assignment and full active cap-to-rim lift work. The cap rings must remain inside their actual planar chart domains. Positive rational span and turning checks give one radius per shared polar direction; no fitted circle replaces a stored trim.
- Each complete angular cell contributes signed wall-end numerator and inward-ruling slope coefficients. The slope has a strict sign on the whole cell. Bound *any* cap-plane intersection by a coefficient ratio with the stored positive weights and the actual plane normal's axial component. Separately bound the axis-parallel physical seam's crossing on the same plane.
- Sum whole-interval wall/rim and cap/rim distances, seam/vertex allowance, largest wall/seam axial displacement, and the same-ray planar radial-strip bound with outward arithmetic. Each collar must fit strictly below the tightest original record/rim/seam/shared-vertex tolerance. Profiles need not agree inside that collar. Beyond it the proved interior side ordering holds. Radial envelopes separate the complete outer and inner boundary strips; actual cap domains and expanded altitude envelopes separate the two ends.
- After those geometric checks, the independent transverse exterior witness chooses its height **between the expanded end collars**, establishes the shell sign, and checks the recorded wall and cap uses. Native `All` is additional verification only; its region label or no-hit fallback cannot supply a corner, collar, or sign proof.

## Focused replay and scope checks

`task-1-tube-collar-focused-replay.log`: three tests passed (exit 0; `splitface::tests::tube_collar -- --nocapture`). All four links passed on each original r18/r20 capture, and each structurally accepted canonical inversion returned `Inward` after passing the geometric gate. The two captures contain the same Tube record. The previously recorded exact coefficient diagnostic was rerun with matching output; all six manifest hashes and lengths still match. The temporary native replay harness is saved in `task-1-tube-collar-replay.rs.txt` and was removed from source.

The generated tests accepted the original Tube and one-ULP cap-origin offsets in both directions. Translation and tilt with independently proved over-budget crossing both refused. A `3/4`-budget translation was accepted by the older separate-link/sign check but rejected by summed collar budget; the proof does not sum independent “pass” flags. Interchanging the actual cap's outer/inner directed rim uses, then canonicalizing, retained native manifold incidence but failed the explicit annular link check. No geometry from private captures remains in source. No new Engine hole test was run; existing additional-trim refusals have not been replaced or loosened.

`task-1-tube-collar-green.log`: both exact durable collar tests passed after removal of the replay. Both focused Tube orientation controls and all five source-rim regressions also passed; no test-build warnings. Scoped Rustfmt passed. `task-1-tube-collar-build.log`: private Kernel library build exit 0; 111 unsuppressed warnings from the remaining unwired proof code.

`task-1-tube-collar.diff` SHA-256 `ed317edd134d4aeff3e5a798779ddddbd6083680b93623f81bf18cf35be4808d`: only `crates/kernel/src/splitface.rs`, `crates/kernel/src/splitface/source_band/orientation.rs`, and the new `crates/kernel/src/splitface/source_band/orientation/collar.rs`. The patch applies to the verified pre-slice snapshots (`git apply --check --whitespace=error-all`); `git diff --check` passed. Doc/Engine carried diff and Cargo.lock hashes equal the baselines. Atlas, rim, seam/trim, prism and retained-section source files are unchanged.

No broad suite, production selector, Doc/Engine wiring or verification, dependency/pin changes, commits or push. Independent review of the tolerance-aware gate remains required before using it in a production cut.
