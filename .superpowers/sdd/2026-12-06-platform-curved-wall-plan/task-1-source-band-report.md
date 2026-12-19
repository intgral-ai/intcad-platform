# Task 1 — Source cylinder carrier premise (private)

This slice proves the carrier premise only, not coverage by the trims. It does not alter any cut, publish an API, or certify either selected trimmed face.

## Proof and scope

- The private `crates/kernel/src/splitface/source_band.rs` child recognizes a world-axis-aligned cylinder label and a positive-weight rational tensor: four clamped quadratic angular Bézier spans by one linear axial span. Both parameter orders are recognized. The active face domain must agree with the knot endpoints; this check alone says nothing about trim coverage.
- Equal homogeneous planar coordinates and weights at the two axial ends make the projected angular curve independent of the axial parameter. Coefficient bounds enclose both end heights and give an axial interval covered at every angle by the **untrimmed form**. An identical first/last control row closes the form.
- A strict common determinant sign on all spans and an open half-plane containing each span establish a monotone angular lift. The lift has nonzero magnitude strictly less than two turns; exact closure proves one turn. A fourth-degree Bernstein bound encloses the radial defect, with all interval endpoints rounded outward. It accounts for the stored frame's non-orthonormality and uses the original B-rep length tolerance, not a diagnostic epsilon.
- Unsupported twisted, tilted, unclamped, or ambiguous coefficient input is inconclusive. An exploratory annular sweep produced a transposed, slightly tilted bore and was not accepted by this narrow premise. The durable bore is instead made by subtracting a cylinder extruded from a circle, like the selected source.
- **Still unproved:** routing of the one outer trim and enforcement against an extra or missing loop, exactly-once physical rims, opposite uses of the same seam, material-side orientation, and full-interval carrier/pcurve/edge consistency split at active knots. In particular F3 has a nonzero UV join at the seam/rim; checking shared topology and a bounded geometric join would be required rather than snapping. Even F0's exact UV endpoint joins are not evidence of its edge loci. A subsequent certificate must preserve separation from trim and seam after all residual allowances. No source-band acceptance route is exposed.

## Evidence

Worktree `platform-section-joints`, detached at `c8e43bb6456660199f7604bf14c17dba07eb12af`, remote `https://github.com/intgral-ai/intcad-platform.git`. Linux x86_64; Rust/Cargo 1.99.1; original lock SHA-256 `c70683b9fc8614bbefe38149b2047ee2aae4b49ec9493dfdcd12f8e60253d941`. The exclusive target is `$HOME/.cache/intcad-platform-ci/workspace-d9d4070.YQQCO6`.

```sh
cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 \
  -p solidcraft-kernel --lib splitface::tests::source_band_carrier
```

- `task-1-source-band-red.log`: exit 101, two generated positive assertions failed (stub returned `None`), malformed radius/repeated-wrap control passed. The two earlier compile logs are not RED evidence.
- `task-1-source-band-frame-red.log`: exit 101. The scaled-label frame was incorrectly accepted before the frame enclosure. The exploratory annular sweep was refused for the reason above. `task-1-source-band-replay-compile.log` is not RED evidence.
- `task-1-source-band-replay.log`: exit 0, five tests including the replay. For this run, the same command also passed `-- --nocapture`, and `SOURCE_BAND_REPLAY=$HOME/.cache/intcad-platform-ci/platform31-curved-records.PUJasb`. All six manifest hashes and lengths matched. Replay used the workspace JSON `float_roundtrip` feature, took the `selected_face.index` into the full deserialized `tube_record`, and checked equality to the separately captured `selected_face.face`. The temporary test is archived as `task-1-source-band-replay.rs.txt` in this ignored ledger only.
- `task-1-source-band-retrace-red.log`: exit 101 for the exact test `splitface::tests::source_band_carrier_refuses_a_retraced_half_circle`. A temporary mutation requiring direction within a span but not across spans wrongly accepted a half-circle followed by its reverse. The across-span check was restored.
- `task-1-source-band-green.log`: final command changed the filter to `splitface::tests::`, removed the temporary replay, and ran 13 tests (5 new, 8 preexisting), all passing; exit 0, no warnings.
- `task-1-source-band-build.log`: `cargo build --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 -p solidcraft-kernel --lib`, exit 0. The seven `dead_code` warnings are all from the private, uncalled carrier proof and its helpers; none are masked.

| Exact replay | Carrier radial separation bound (mm) | Trim observation (not a proof) |
|---|---:|---|
| F3 / r18 | `8.37848309250452e-14` | Right seam ends one binary64 step below its adjoining rim in the axial UV coordinate (`19.999999999999996` vs `20.0`). |
| F0 / r20 | `1.064925925220451e-13` | No nonzero join observed at the oriented UV endpoints. |

Both carrier end enclosures are `[-5e-324, 5e-324]` and `[19.999999999999996, 20.000000000000004]` mm. Both used the recorded `2e-5` mm budget, without enlarging it. The private record files did not enter the checkout.

The baseline and final `git diff --no-ext-diff -- crates/doc crates/engine` SHA-256 are both `d3bc4101279ccbdc8b927dca492f1b5163a9be6e1d12047b76c925ea17245009`. Scoped Rust 1.99.1 `rustfmt --edition 2024 --check` and `git diff --check` passed. The two Kernel paths are the only additions to the baseline dirty tree. Worktree and target are retained. No commits, push, pin, Docs edits, broad checks, or qualification.
