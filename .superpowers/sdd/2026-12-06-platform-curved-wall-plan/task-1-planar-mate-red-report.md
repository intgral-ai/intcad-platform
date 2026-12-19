# Kernel selector — planar mate behavioral RED

**Reproduced:** `native_selector_refuses_over_budget_planar_mate_trim` compiled, ran one test, and failed only at the final rejection assertion: `existing acceptance let mismatched planar trim through` (Cargo exit 101). No production predicates were replaced or duplicated. A temporary `cfg(test)` hook intercepted the real native split result immediately before the public entry's post-split gates. The unaltered public-entry control succeeded first. This shows a gap in acceptance of an injected post-split record, not that native splitting emits the bad record without injection.

## Control and mutation

Used the existing generated world-Z Tube and lateral prism in `selector_tests::case`. The actual selected Tube face was 0; original prism start/far 0/5; history selected part 1, cap 0, and generated section 5. These are observed IDs, not test constants. Edge 4 was discovered by following its two uses: the cylindrical generated section and the planar mate at face 1, loop 0, position 0. Its active interval was `[0,1]`, from `[5, -14.84523257866513, 7]` to `[5, -14.84523257866513, 10]`.

Changed only the planar mate's degree-one pcurve CV 0 U coordinate from `0` to `1.5`. An undo-and-compare assertion checked the complete record, including unchanged spatial edge, vertices, generated trim, topology, and tolerances. The prism and Tube were unchanged; the original history was reattached unchanged and checked against `[prism]`. `Body::from_record` accepted the edited record without changing its canonical order or contents. `Body::smlib().check(All)` returned the same valid report on both bodies (zero failures); the analytic import path in `crates/smlib/src/import.rs` only reads trim geometry for spline faces, not this analytic planar mate.

At the active midpoint `t=0.5`, direct affine UV-to-plane lift minus the shared 3D line, with outward-rounded arithmetic and no selector geometry predicates, bounded the original residual above by `1.776356839400251e-14 mm` and the altered residual below by `0.749999999999991 mm`. One Cartesian component is enough for the altered lower bound. The unchanged applicable budget `min(record.tolerance, edge.tolerance)` was `2e-5 mm` (both equal). The public entry nevertheless returned `Ok` after selection, inherited boundary, collar gap, outward sign, native `All`, and selected-face clearance.

## Reproduction and cleanup

Detached base `c8e43bb6456660199f7604bf14c17dba07eb12af`. Apply `task-1-planar-mate-red.diff` to the uncommitted cap-selector baseline, then run from the worktree:

```sh
export PATH=/nix/store/53z8sy6irq3kj6nn9n7f3vxnjzff6wwg-rust-default-1.99.1/bin:$PATH
export CARGO_TARGET_DIR=$HOME/.cache/intcad-platform-ci/workspace-d9d4070.YQQCO6
cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 \
  -p solidcraft-kernel --lib -- \
  --exact splitface::source_band::selector_tests::native_selector_refuses_over_budget_planar_mate_trim --nocapture
```

- `task-1-planar-mate-red.log`: exact command, Rust/Cargo 1.99.1, control, provenance, intended failure, exit 101. No compile warnings.
- `task-1-planar-mate-red.diff`: exact temporary source snapshot, SHA-256 `e25a1ca848d4efca2ccf27785dcfcdb5c74674a5048fc236e9ea7045d9d0d785`; verified apply against the cap-selector baseline. Removed from the working tree; all three touched source files match the baseline byte-for-byte, the pre-existing Doc/Engine diff and `Cargo.lock` hashes are unchanged, and `git diff --check` passed.
- Before and after the run, no active Rust processes used the authorized target, and all four Cargo lock files in it could be acquired nonblocking. Target released. No other target, broad suite, fix, routing, commit, or push.
