# Task 1 — Generated loop and strict source clearance (private)

The Kernel predicate is private and uncalled by the cut path. It operates on one generated face identified by checked native history, not on a choice between cut parts. It requires the established structural validation and trusted outward native shell orientation.

## Proof

- Require one connected closed shell for a single material region. The selected generated face has exactly one loop, four distinct edges, four distinct shared vertices, and four distinct adjoining faces in that shell. Check each actual backlink and opposite shell-relative edge direction. The shell flag is not a branch or region witness.
- Require two monotone angular cubic pcurves and two affine constant-angle generators. The actual rational arcs have strict projected direction and the physical generators have the corresponding axial direction. Compare native loop order and direction to the four ordered sides, with the UV transposition accounted for. Four disjoint corner boxes isolate the joins: each monotone side visits each of its adjacent boxes once, and outside the boxes the four sides are disjoint graphs. Contracting the boxes for the topological argument gives the simple positively oriented rectangle in the native chart. The proof does not assert literal equality or simplicity of an arbitrarily snapped UV join.
- Keep the whole corner boxes for geometry, bound their lifted distance to the shared native vertex and require that bound plus the corresponding edge residual to fit the existing vertex/edge/record tolerances. Opposite side corridors must also remain geometrically separated after residuals. Thus any local tolerance joins are covered; no pcurve or vertex is moved.
- Enclose the whole bounded component and joins by the full angular/axial box derived from the pcurve control hulls, not from the face domain or corner points alone. Map every occupied angular cell to the selected source using the exact paired local fractions, restricting the tensor before taking the rational convex hull. Closed clipping checks both candidates at knots. The whole interval must exclude the source seam lift and lie in one strict open physical half-plane through the axis (no long complement). Derive a transverse distance to the source seam generator. Use both affine world-height maps outward within their proved domains; the generated height interval must fit strictly between source end heights, not extrapolate a nominal inverse.
- Combine the paired form, both carrier bounds, source seam and maximum rim errors, corner allowance and maximum generated edge error outward. The minimum geometric margin includes the two axial margins, seam, half-plane, and half the opposing-side gaps. Available geometric and vertex allowances may tighten `generated::lift_bound` but never increase a record or edge tolerance. All four edges must return an enclosure and the composed lower margin must be positive.

This is narrow native tolerance-join containment, not a statement that the stored unsnapped UV endpoints coincide or that arbitrary hole/loop types are supported. Cap uniqueness, split routing, and Doc integration are untouched.

## Local TDD

Worktree `platform-section-joints`, detached at `c8e43bb6456660199f7604bf14c17dba07eb12af`, remote `https://github.com/intgral-ai/intcad-platform.git`. Linux x86_64, Rust/Cargo 1.99.1, original lock SHA-256 `c70683b9fc8614bbefe38149b2047ee2aae4b49ec9493dfdcd12f8e60253d941`, exclusive target `$HOME/.cache/intcad-platform-ci/workspace-d9d4070.YQQCO6`.

```sh
cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 \
  -p solidcraft-kernel --lib splitface::tests::section_clearance
```

- `task-1-loop-clearance-red.log`: exit 101; both refusal tests ran and the native positive failed at the unimplemented check.
- `task-1-loop-clearance-focused.log`: exit 0, three initial durable tests passed. Both native solid sides pass the local rectangle test; a section above the source, a section reaching the rim, and a reversed loop with consistent relative shell references refuse.
- `task-1-loop-clearance-gates-red.log`: same filtered command, exit 101 (3 pass, 2 fail). Temporarily omitting the axial clearance terms and ignoring edge proof outcomes caused false acceptance of the outside section and the single retimed edge. Both gates were restored.
- `task-1-loop-clearance-green.log`: final filter `splitface::tests::`, with the private harness removed. Exit 0, all 36 tests passed without test-build warnings. Scoped Rust 1.99.1 `rustfmt --edition 2024 --check crates/kernel/src/splitface.rs` passed.
- `task-1-loop-clearance-build.log`: `cargo build --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 -p solidcraft-kernel --lib`; exit 0. The unwired private proofs emit 66 warnings: one unused re-export and 65 dead-code diagnostics. The build log names every item; none are masked.

## Private native replay

```sh
LOOP_CLEARANCE_REPLAY="$HOME/.cache/intcad-platform-ci/platform31-curved-records.PUJasb" \
  cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 \
  -p solidcraft-kernel --lib splitface::tests::section_clearance -- --nocapture
```

`task-1-loop-clearance-replay.log`: exit 0, all six tests passed; one replay test covered both original samples and all six generated section faces identified by native recorded history. It verifies face identities via typed round-trip JSON; `atlas::pair` validates the actual full source and solid records before the local test. All six capture manifest hashes and lengths matched (`task-1-loop-clearance-manifest.log`). `task-1-loop-clearance-replay-compile.log` is an earlier type diagnostic, not test evidence. The temporary harness is saved as `task-1-loop-clearance-replay.rs.txt` in this ignored ledger, not in the source.

| Selected native source | Generated faces | Minimum composed lower margin (mm) |
|---|---:|---:|
| F0 / r20 | 2 | `1.9999999944751072` |
| F3 / r18 | 4 | `1.999981720600383` |

F3 keeps the original one-ULP source seam/rim UV gap; the r20 generated UV corner joins also stay unsnapped. The positive results include opposite-wall candidates, as expected: this check is local and makes no assertion about which solid to keep. Additional durable controls reject an exact or one-ULP seam contact, an angular interval covering the long complement, and a record with one cubic edge retimed without moving the endpoints.

## Diff and untouched baseline

`task-1-loop-clearance.diff` (SHA-256 `21698f5a539fcd74de18b924999bb2cb4bd162544ea09b694aa3cfbde5cfc893`) is incremental over the saved pre-slice Kernel files. `git apply --check` against that baseline and `git diff --check` passed. `atlas.rs`, `generated.rs` and `rim.rs` are byte-identical; `trim.rs` exposes only the pre-existing shell/edge-use helpers within `source_band`. Doc/Engine before and after diff SHA-256 is `d3bc4101279ccbdc8b927dca492f1b5163a9be6e1d12047b76c925ea17245009`. No Engine rerun, broad suite, qualification, commit, push, pin change, Docs edit, or release. Worktree and target retained.

## Scoped fix: certify the native UV joins

The previous corner-box contraction did not exclude an interior/interior crossing. The corner boxes still bound geometry, but no longer substitute for a proof of the joins.

- Verified the locked Solidcore checkout `b8847093a112c576a5da026969be3a409e37cc39`: `query/loop.rs:384–412` initializes at the final edge's oriented end; `445–467` uses the active, oriented trim interval; `494–526` accumulates winding across the straight connector from the previous end to the current start. `726–747` carries the endpoint on to the next connector and interprets the accumulated winding. `topology/loopuse.rs:153–185` and `topology/edgeuse/p3.rs:1636–1664` confirm the existing trims are used, not regenerated for this walk. The proof uses this connector **model**, not a numerical native classification result.
- `crates/smlib/src/core/measure.rs:305–310` maps `All` to native `Level2`. The native loop validator calls `check_loop` with its status ignored (`topology/brep/validation/assert_valid/loops.rs:70–82`); `topology/trimming_tools.rs:2501–2559` compares consecutive endpoints and their gaps, not interior curve intersections. The face edge-coincidence check compares range intersections of 3D curves (`topology/brep/validation/assert_valid/face.rs:349–415`), not same-loop UV crossings. Neither pointer/record validation nor `All` substitutes for the new gate.
- Exact rational readback of the original binary64 captures (`task-1-loop-clearance-join-capture.log`) checked all six manifest hashes/lengths. All r18 terminal spans have exactly the generator endpoint height and contacts or inward gaps. Both low-angular r20 arc ends on both faces are outside by exactly `2^-46` UV, with terminal angular control signs `−+++` relative to the generator and all four axial coefficients equal to its endpoint height. High-angular r20 ends are inward. No fixture coefficients entered production code.
- An inward gap has a straight connector terminating at the angularly monotone arc endpoint, with no other intersection. At equal angle permit only a shared endpoint or a connector outside the generator interior. For an outward tail, require the generator angle strictly inside the terminal cubic Bézier span, and **all four** stored axial coefficients exactly equal to the generator's joined endpoint height. The proved minimal loop and traversal order then make the collinear tail and backward connector cancel in winding. A noncollinear interior crossing or an unresolved connection refuses even within the same mm budgets. The original full corner boxes, including canceled tails, still participate in geometric distances and clearance; native near-boundary classification may still report `On` there.
- The private `SectionClearance` holds immutable references to both records and both exact face IDs. Reading the lower bound requires matching those identities. Internal raw margins are no longer reachable in a non-test build; the test adapter recomputes the pair from the supplied records/face IDs. No cut, cap policy, or new trusted-orientation source was added.

### Fix evidence

`task-1-loop-clearance-joins-red.log`: the exact locked/offline test below exited 101 after the collinear control passed and the noncollinear crossing was wrongly accepted. The two records differ only by one interior axial coefficient (`+1e-8` UV) on an overhanging terminal span. The endpoints, physical edges, and budgets are unchanged. Strict angular monotonicity places the crossing inside the terminal span; its changed axial Bernstein basis is positive there, so it crosses the interior of the generator.

```sh
cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 \
  -p solidcraft-kernel --lib -- --exact splitface::tests::section_clearance_rejects_an_interior_crossing_with_the_same_join_endpoints
```

`task-1-loop-clearance-joins-focused.log`: exit 0, all six focused section tests passed. The native fixture also checks that the bound cannot be used with another source ID, generated face ID, or a bit-equivalent but different record object.

`task-1-loop-clearance-joins-replay.log`: exit 0, the exact test `splitface::tests::section_clearance_replays_private_native_joins --nocapture` (same Cargo flags; `LOOP_CLEARANCE_REPLAY=$HOME/.cache/intcad-platform-ci/platform31-curved-records.PUJasb`). It passed all six original native candidates across both UV orders after checking face and generated edge coefficients against their capture fields with typed round-trip JSON. Checked native history identified the generated faces. The minimum lower bounds are unchanged: `1.9999999944751072 mm` for r20 and `1.999981720600383 mm` for r18. The harness was removed from source and archived only as `task-1-loop-clearance-joins-replay.rs.txt` in this ignored ledger.

`task-1-loop-clearance-joins-mutation-red.log`: the same exact adversarial command exited 101 again when only the `prove_join` results were ignored. The collinear control still passed and the interior crossing was accepted. The gate was restored.

`task-1-loop-clearance-joins-green.log`: same locked/offline Cargo flags, filter `splitface::tests::`. Exit 0, all 37 tests passed on Rust 1.99.1, without test-build warnings. Scoped `rustfmt --edition 2024 --check crates/kernel/src/splitface.rs` passed.

`task-1-loop-clearance-joins-build.log`: `cargo build --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 -p solidcraft-kernel --lib`; exit 0. The unwired proofs emit 69 warnings: one unused re-export and 68 dead-code diagnostics. The log names them all; none are suppressed.

`task-1-loop-clearance-joins.diff` (SHA-256 `635224e1cee6ecdea69e2b9291d26cab9cf0fcbc20b7fa728effb7e60116975d`) is incremental over the prior loop-clearance slice, changing only `crates/kernel/src/splitface.rs` and `crates/kernel/src/splitface/source_band/section.rs`. `git apply --check` against the saved before images and `git diff --check` passed. The prior Doc/Engine diff hash remains `d3bc4101279ccbdc8b927dca492f1b5163a9be6e1d12047b76c925ea17245009` and the committed lock is unchanged. No cap selection, Engine rerun, broad suite, qualification, commit, push, pin change, or Docs edits.
