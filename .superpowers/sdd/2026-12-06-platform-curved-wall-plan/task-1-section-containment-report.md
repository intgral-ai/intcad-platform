# Task 1 — Selected-source atlas prerequisite (private)

This slice implements atlas association, not a containment predicate. It does not enable a cut or wire Doc/Engine.

## Proved unit

- The selected face is obtained from the supplied source B-rep and index. The function validates both record structures and requires both the selected source's routed seam and physical rim proofs. The caller must still trust outward native shell orientation: record validation and relative uses cannot establish global orientation.
- Nominal radius, perpendicular axis location and label frame directions must match exactly. An axial displacement of the origin is allowed. Neither labels nor face domains can prove chart correspondence. The generated carrier is independently proved over its natural knot box, not assumed valid from its trimmed domain.
- The proved source seam roots the common chart. Each raw clamped four-span angular chart maps its consecutive knots to `0,1,2,3,4` by exact piecewise-affine maps (span coordinates, not radians). This creates a common exact partition even if the raw angular knots, ranges or axis order differ. The planar rational Bernstein coefficient bound checks every closed paired cell at a common local fraction, with positive weight floors and no cyclic search. If the actual cells do not match in that normalization, the predicate declines rather than pretending the physical partition is aligned.
- Each raw axial interval has a nominal affine map to world height derived from the carrier's actual homogeneous seam endpoints. The independently proved axial end enclosures bound departure from that map over the full ruled form. A common normalized angle and common nominal world height (where both full affine charts have that height) gives an L1 pair allowance equal to the planar comparison plus both height deviations, rounded outward. Winding, axial direction, and UV axis transposition retain the natural normal parity; this is not a material or loop-direction inference. Source seam/rim and carrier allowances are returned separately, not treated as a composed trim budget.

## Remaining gates

Prove the generated trim has one simple oriented four-side loop with actual distinct adjoining uses and consistent shell orientation, and bind its physical edges and unsnapped joins to one continuous lift in the selected source atlas. Bound the full curve images in that atlas (including every occupied cell) and refuse periodic complements/retraces and any uncertain seam or rim contact. Combine the source carrier/seam/rim, paired form, generated pcurve-to-edge, and join residuals outward under strict clearance, passing `generated::lift_bound` the original budget or a tighter clearance-driven limit. Atlas pairing alone intentionally says nothing about an outside section or a wrong contour on the right cylinder. Native cap uniqueness, split routing and Doc integration remain later work.

## Local TDD

Worktree `platform-section-joints`, detached at `c8e43bb6456660199f7604bf14c17dba07eb12af`, remote `https://github.com/intgral-ai/intcad-platform.git`. Linux x86_64, Rust/Cargo 1.99.1, original lock SHA-256 `c70683b9fc8614bbefe38149b2047ee2aae4b49ec9493dfdcd12f8e60253d941`, exclusive target `$HOME/.cache/intcad-platform-ci/workspace-d9d4070.YQQCO6`.

```sh
cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 \
  -p solidcraft-kernel --lib splitface::tests::section_atlas
```

- `task-1-section-containment-red.log`: exit 101, the native two-order/shifted-origin acceptance assertion failed at the unimplemented atlas pairing. Wrong radius/phase and displaced source rim controls also ran.
- `task-1-section-containment-focused.log`: exit 0, all three initial tests passed.
- `task-1-section-containment-coefficients-red.log`: same filtered command, exit 101. Temporarily dropping the planar coefficient term incorrectly accepted both the cyclic phase change and the same-circle/same-seam cell-timing change. The wrong-radius assertion and the source-rim refusal continued to hold. The coefficient term was restored.
- `task-1-section-containment-green.log`: final filter `splitface::tests::` (without the temporary replay); exit 0, all 31 tests passed, no test-build warnings. Scoped `rustfmt --edition 2024 --check crates/kernel/src/splitface.rs` passed.
- `task-1-section-containment-build.log`: `cargo build --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 -p solidcraft-kernel --lib`; exit 0. The unwired private proofs emit 53 warnings: one unused re-export and 52 dead-code diagnostics. The build log names all items; none are masked.

## Private association replay

```sh
SECTION_ATLAS_REPLAY="$HOME/.cache/intcad-platform-ci/platform31-curved-records.PUJasb" \
  cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 \
  -p solidcraft-kernel --lib splitface::tests::section_atlas -- --nocapture
```

`task-1-section-containment-replay.log`: exit 0, six tests passed, including one private replay of both original directions and all six generated faces. The full native records passed structural validation in `pair`. Workspace JSON `float_roundtrip` and typed serialization comparisons checked the identity of the selected face, its physical edge forms and generated faces against the independent capture fields. The six manifest hashes and lengths matched `task-1-section-containment-manifest.log`. The temporary replay text is preserved only in `task-1-section-containment-replay.rs.txt` in this ignored ledger.

| Selected source | Generated faces | Max paired form allowance (mm) |
|---|---:|---:|
| F0 / r20 | 2, both UV orders | `9.947598300641415e-14` |
| F3 / r18 | 4, both UV orders | `9.947598300641411e-14` |

The proved source seam retains F3's one-ULP UV gap; no pcurve or chart data was edited in replay. The replay does not evaluate containment. Durable controls also exercise different raw knot partitions, and a parameter change within an otherwise matching circle that preserves the seam and cell endpoints.

## Diff and preserved baseline

`task-1-section-containment.diff` (SHA-256 `9d4e5b135ce89bdb018d2ec61589d770bac4b170487e2057ea02230945efb173`) is incremental over the recorded pre-slice Kernel hashes. `git apply --check` against the saved prior contents and `git diff --check` passed. The existing source carrier entry still checks its original face domain; the new atlas uses the natural box only for the independent generated carrier. `trim.rs` and `generated.rs` are byte-identical to their prior contents; `rim.rs` only exposes its private Bernstein comparison within `source_band`. Doc/Engine diff SHA-256 before and after is `d3bc4101279ccbdc8b927dca492f1b5163a9be6e1d12047b76c925ea17245009`. No Engine test rerun, broader suite, qualification, commit, push, pin change, or Docs edits. Worktree and target retained.
