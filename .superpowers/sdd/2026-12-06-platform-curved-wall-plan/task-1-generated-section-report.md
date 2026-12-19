# Task 1 — Generated section active-edge numerics (private)

This slice proves local pcurve-to-physical-edge residuals for the supplied generated chart. It is not a certificate for a section, a comparison to the selected source, or a cut path.

## Proof and limits

- The private `source_band::generated::lift_bound` recognizes either native axis order of the supplied clamped angular-quadratic × axial-linear, positive-weight NURBS chart. It supports a monotone-angular four-span polynomial cubic pcurve paired with an active rational quadratic edge (including a strict subinterval of its knot domain), or a constant-angle affine pcurve paired with the active line parameter. Pcurves must cover precisely the corresponding edge's active interval. No loop or shell orientation is inferred from this comparison.
- Restrict the physical edge to the exact pcurve-knot spans with outward blossom arithmetic. For each span, compose the chart's tensor Bernstein basis with the pcurve on every candidate angular cell; cross-multiply by the physical rational edge. All three resulting numerator coordinates, at degree at most eleven, are bounded from their coefficients. The cell polynomial extension encloses its cross-multiplied residual on the whole parameter subinterval; the positive denominator floor is used only on the subset where that cell applies. The difference bound is an L1 upper bound in mm over the whole active edge.
- A Bernstein hull determines all candidate angular cells, with closed overlap at knots. Every candidate must pass; de Casteljau subdivision tightens the bounds when needed, without selecting an approximate knot preimage. Each edge is limited to depth 14 and 1024 visited nodes. An unsupported record, numeric ambiguity, or exhausted budget is inconclusive. Length budget is the minimum of the two original tolerances; no samples, added epsilon, or altered pcurve/edge coordinates.
- **Not proved here:** generated label-to-form/selected-source carrier association, oriented simple four-side topology (including transposition parity, relative shell context and shared corner incidence), periodic lift in the **source** chart, branch or trim margins, and combined residual with the source and seam proofs. The independently reviewed source routines and their structural validation/native shell-orientation precondition are unchanged. No generated section has been declared contained.

## Local TDD

Worktree `platform-section-joints`, detached at `c8e43bb6456660199f7604bf14c17dba07eb12af`, remote `https://github.com/intgral-ai/intcad-platform.git`. Linux x86_64, Rust/Cargo 1.99.1, committed lock SHA-256 `c70683b9fc8614bbefe38149b2047ee2aae4b49ec9493dfdcd12f8e60253d941`, exclusive target `$HOME/.cache/intcad-platform-ci/workspace-d9d4070.YQQCO6`.

```sh
cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 \
  -p solidcraft-kernel --lib splitface::tests::generated_section
```

- `task-1-generated-section-red.log`: exit 101. The positive native split reached the unimplemented active-lift assertion after checking the two cubic sides; the two-interior-mutation refusal test ran.
- `task-1-generated-section-focused.log`: exit 0, both tests passed. The native fixture checks both opposite generated faces and all four edge uses. Negative controls keep both endpoints: one changes axial motion in a cubic interior, the other preserves the pcurve's locus but moves its interior knot timing.
- `task-1-generated-section-budget-red.log`: same Cargo flags with `-- --exact splitface::tests::generated_section_refuses_cubic_interior_excursion_and_retiming`; exit 101. Removing the strict residual-budget gate let the interior excursion through despite unchanged endpoints. The budget gate was restored.
- `task-1-generated-section-green.log`: final filter `splitface::tests::` after removal of the private test harness. Exit 0, all 26 tests passed without test-build warnings; scoped `rustfmt --edition 2024 --check crates/kernel/src/splitface.rs` passed.
- `task-1-generated-section-build.log`: `cargo build --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 -p solidcraft-kernel --lib`; exit 0. All 47 warnings are from the private unwired proofs: one unused re-export and 46 dead-code diagnostics (33 preexisting, 13 in the generated module). The log names each item; none are masked.

## Private diagnostic

```sh
GENERATED_SECTION_REPLAY="$HOME/.cache/intcad-platform-ci/platform31-curved-records.PUJasb" \
  cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 \
  -p solidcraft-kernel --lib -- --exact splitface::tests::generated_section_replay_private_active_edges --nocapture
```

`task-1-generated-section-replay.log`: exit 0. The full split records passed `validate_built`; faces, parameterizing forms and edge coefficients matched the separate capture fields via typed round-trip serialization. All six manifest hashes and lengths matched (`task-1-generated-section-manifest.log`). The temporary replay harness is archived as `task-1-generated-section-replay.rs.txt` in this ignored ledger; no capture was copied into the source.

| Native capture | Generated faces / active edge uses | Largest generator bound (mm) | Largest cubic-arc bound (mm) |
|---|---:|---:|---:|
| r20 | 2 / 8 | `4.634912938034508e-13` | `5.522442603052623e-9` |
| r18 | 4 / 16 | `6.920967557878085e-13` | `1.827939800092276e-5` |

Both UV transpositions and the r18 cubic crossings of a carrier knot were covered. These are local outward bounds, not paired-atlas clearances. In particular, the r18 proof exits when it has a bound below the original `2e-5` mm budget; this early stopping result is not a tight error estimate and must not be reused as an already-composed or sufficiently small margin.

## Diff and preserved baseline

`task-1-generated-section.diff` (SHA-256 `a2f36d02be2b4d7b946cab93bc4e96430231bf147f371aa3cf8847ec4d61e77f`) is incremental over the prior Kernel file hashes; `git apply --check` against the saved prior contents and `git diff --check` both passed. Existing source verification changed only by adding a private module declaration; `rim.rs` and `trim.rs` remained byte-identical. The before/after Doc/Engine diff SHA-256 is unchanged at `d3bc4101279ccbdc8b927dca492f1b5163a9be6e1d12047b76c925ea17245009`. No Engine rerun, broad suite, qualification, commit, push, pin change, or Docs edits. Worktree and target retained.
