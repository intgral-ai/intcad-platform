# Intcad pinned fork of SolidCore

This repository is a fork of [tangency-labs/solidcore](https://github.com/tangency-labs/solidcore)
at commit `8ddce901671f1cebd9214a31d21895d725e886c8` (Apache-2.0).

At the pinned `b8847093a112c576a5da026969be3a409e37cc39` snapshot Intgral
carried one upstream change, `78623e16604c701a827806c3f923655f21e8d041`
(public upstream):

- `crates/solidcore/src/intersect/surface_intersector/p1.rs`
- `crates/solidcore/src/intersect/surface_intersector/p2.rs`

Purpose: let Intcad v0.1.3 pass the normal result checks for an overlapping
sphere/cylinder union in both operand orders.

This fork branch's current list is that pinned change plus:

- `dedee58fa2547f71c3cea642c250a86ffb77fc74` (#2357, WR-464; public upstream,
  fork `758829c`), in
  `crates/solidcore/src/offset/offset_geometry_creation.rs`. Purpose: under
  `offset_missing_surface_fails`, ask whether a face use's offset collapses
  before the offset is made, not only after it yields no surface. For a cone,
  sphere, torus or round of revolution the two orders agree; a ball patch's
  exact offset refuses to pass its centre with `SM_ERR_INVALID_INPUT`, so a
  box rounded r 1.5 all round failed to shell 2 in even in process. Asked
  first, its corners collapse and the shell builds: 15305.435766881, its
  closed form to 1.9e-14. Without the flag nothing changes.
- `23a97889b8a3d4e631130cd2e69036613ddeb134` (merge of public upstream PR
  #2369, fixing the #2310 setback corner; commits `3cf220bac`, `130056eff`,
  `7ff69b080`, `6c87a7323`, `7b59ad6f8`, `71aaad79e`, all by Brett Lawson),
  in:
  - `crates/solidcore/src/blend/blend_corner/{ball,setback,swept}.rs`
  - `crates/solidcore/src/blend/blend_setback.rs` and
    `crates/solidcore/src/blend/blend_setback/{certify,graph,qp,scale}.rs`
  - `crates/solidcore/src/blend/fillet_corner/topology.rs`
  - `crates/solidcore/src/blend/fillet_executive/{p1,p3,p3_tests,session}.rs`
  - `crates/solidcore/src/blend/fillet_executive/session/ease.rs`
  - `crates/solidcore/src/blend/fillet_geom/p2.rs`, `crates/solidcore/src/kernel.rs`
  - `crates/difftest/src/units/blend_fillet_executive_p{2,3}.rs`
  - `crates/solidcore/tests/{fork_870c970_blend_setback,fork_smlib104_setback_corner,fork_smlib104_unequal_box_corner,issue_2369_g2_setback_corner}.rs`
    and the three `crates/solidcore/tests/data/issue_2369_g2_*.smb` fixtures
  - `plan/upstream-issues/WR-616--addendum-2026-11-02-setback-corner-certified-convex.md`

  Purpose: build SMLib's `SmBlendSetback` corner for three rounds that meet
  at a vertex, certified convex and grown in scale until its fill certifies,
  where the previous port refused or kept a smaller patch. The corner a later
  round meets at a mitre becomes the three-round setback corner (the `(2,2,3)`
  and `(2,3,4)` cases: 15 faces, G1 across every seam) instead of a smooth
  patch or a refusal. The squash includes the merge's own conflict
  resolutions; outside the `session.rs` merge its added lines are the
  upstream first-parent delta.
- `69061cc3cdaa9de769e918d64a7fc8e9325a9148` (public upstream #2491;
  test-only, by Brett Lawson), in
  `crates/solidcore/tests/fork_smlib104_setback_corner.rs`: exclude
  `fillet_exact_round_classes` from the fork-parity `all_fixes` list only.
  That flag carries the solidcore-native exact line spine (#2419, WR-669
  addendum) the fork does not have, which moves the flag-off volumes by about
  1e-10; the pins, tolerances, other tests and Platform policy are unchanged.
  Upstream later removed temporary ignores in `671609ca9`; this tree has none
  of those ignores (only the two dump helpers are ignored) and none were
  added.
- `d5ace450e74bd0719da1c364992aa827e03f051e` (public upstream PR #2984,
  merged as `02ed76491`, issue #2695; by bherbruck), in:
  - `crates/solidcore/src/intersect/adv_surface_intersector.rs`
  - `crates/solidcore/tests/fillet_rounds_meeting_at_a_knife_edge.rs` (new test)
  - the upstream `docs/ssi.md` two-line hunk is **omitted**: that page does not
    exist at this fork base

  Purpose: count singular directions as one only when they are the same
  direction (dot above `1 - 1e-6`) instead of upstream's `0.9` window (25.8°),
  which read two branches crossing at a small angle as one tangent curve. It
  makes rounding two top edges meeting at a knife-edge tip work below r 2.21.
  This is unconditional: no `UpstreamFixes` flag is added or changed. The
  port's patch-id intentionally differs from upstream's because of the omitted
  documentation hunk.
- `a26f816897e482d43f2e390d0681753d658f9b58` (public upstream #2520, WR-727;
  `fix: a point contact inside a seam edge keeps its vertex in the boolean
  cleanup (opt-in, WR-727, #2520)`), in:
  - `crates/solidcore/src/kernel.rs`
  - `crates/solidcore/src/topology/vertex.rs`
  - `crates/solidcore/tests/boolean_api.rs` (both point-contact tests)
  - `plan/upstream-issues/WR-727--topological-vertex-ignores-a-point-contacts-vertex-loop.md`

  Purpose: `SmVertex::IsTopologicalVertex` counts only a vertex's edges, so a
  vertex that is also a vertex loop in another face (two solids touching at
  one point inside a seam edge) passed the cleanup, which then joined the
  edge's two halves through `DeleteTopologicalVertex` and moved the other
  face's vertex loop to the far end. The opt-in
  `UpstreamFixes::topological_vertex_has_only_edge_uses` makes such a vertex
  non-topological; the flag is off in native. No check is disabled or skipped.
- `3c203047aa6ef1d446682b860175f631cc7dbcd0` (public upstream, merge of
  PR #2642, #2560; branch commit `9c080d4e0a28c8e1752d7c0753fef2bc5b9e51b2`;
  first-parent diff
  `f24a9b769d88ffab22fa3b56912b3e0b4fa8784d..3c203047`), in:
  - `crates/solidcore/src/surface/surface/assert_valid.rs`
  - `plan/upstream-issues/WR-737--point-grid-monotonic-reads-one-ulp-of-noise-as-a-reversal.md`
    (added verbatim; the local port had omitted it)

  Purpose: AssertValid test #5 uses a rounding-aware monotonicity walk, so a
  collapsed pole row carrying one ulp of coordinate noise is not read as a
  reversal. It is **unflagged** (`UpstreamFixes` unchanged); the five upstream
  tests are included unchanged. The squash author is Markus Reichart; its
  donor commit dropped the upstream `Co-Authored-By` trailer, which is restored
  in the commit message. No check is disabled or skipped.
- `8a2f508218546508b3ec4cb84866c378f82c9e5c` (public upstream #16717, by
  raykholo; native subset), in:
  - `crates/solidcore/src/curve/curve/p2.rs`
  - `crates/solidcore/src/geom.rs`
  - `crates/solidcore/src/geom/plane_height.rs`
  - `crates/solidcore/src/topology/face.rs`
  - `crates/solidcore/src/topology/face/curve_on.rs`

  Purpose: an Extrude Cut or Join up to a curved/slanted face bounds its tool
  by the picked face's extended surface instead of passing the face, with an
  exact section-on-face check. The port carries only the native kernel subset;
  the `solidcore-ops` and CLI layers are not in this repository. No check is
  disabled or skipped in those two upstream predicate files.
- `82e654550212518b6c1ca6075dda691583f180c4` (public upstream #3005 part 1
  of 3, by jyviko; "Local operation: unmoved faces keep their edges; a
  certified reach and seam rule; an unsound result is refused"), a subset in
  `crates/solidcore/src/intersect/surface_drop_curve.rs` only: compute
  `along_seam` from the iso curve's middle point (`is_on_seam`), and remove a
  solution whose image across the seam lies on the iso curve (`on_iso` /
  `across`), plus the self-contained test
  `a_line_along_a_cone_seam_drops_to_both_seam_lines`.

  Purpose: an iso curve that leaves the seam must also remove the seam's
  image across it; the pre-existing seam-image removal at tolerance 0.0 stays
  unchanged. The pinned code removed that image only on an exact
  floating-point match between two separately computed routes to the same UV
  value, so a cylinder side section could be returned twice (observed on
  aarch64-apple-darwin). This is unconditional: no `UpstreamFixes` flag is
  added or changed and no tolerance is changed. The donor's unrelated
  blank-line deletion and everything else in #3005 (offset reach, local
  operation, surface extend, goldens, difftest, tests and fixtures) are not
  taken.
- `676f5e2c9ceeadce399100c4b743357c07e6e8a2` (public upstream #15010,
  "Fillet definitions through the record: Surface::Blend", by jyviko;
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`), a subset in
  `crates/solidcore/src/blend/fillet_standard_solver/p2.rs` only: the single
  24-line hunk in `CircularCrossSectionFsg::definition_surface` cuts the
  edge's leader to the stations' parameter range before the round is built.
  That leader is every edge-backed `VariableRadius` leader, whether its edge
  is a line, a spline or a conic; the unbounded line is the motivating case.

  Purpose: an unbounded line is held as a two-point NURB a million times the
  part's size, whose control points round at about 1e-9 mm, and each move of
  the round's frame carried that rounding into the leader, past the round's
  bound (`leader(1)` moved from y = 20 to 19.999999998137355); in the
  Platform regression the edited round's seed was 4.27e-4 mm off its
  stations. Cut, the leader's control points are of the part's size and the
  round is built on the cut curve, so build and re-certification solve the
  same stations. No new `UpstreamFixes` flag is added; the existing
  definition-generator gates still apply. No tolerance is changed.
  Everything else in #15010 is not taken: the `Surface::Blend` record
  (solidcore-record, solidcore-convert, solidcore-ops),
  `surface/implicit.rs`, the `fillet_section/certificate.rs` change, the
  donor's core `error.rs` change, the record validation tests, the
  procedural-blend record/convert and tess/STEP/topology side, its tests
  (`derive_revolved_supports.rs`, `solidcore-record/src/brep/tests.rs` and
  `data/*.jsonl`), and the SolidCraft-side record integration.

  Disclosed limit: no fixture in this fork was shown to reach the cut on a
  non-line (curved) leader; the behavior there is the upstream hunk's.
- Intgral local correction, not upstream: in the same
  `p2::definition_surface`, the clamped station ends are compared in order
  and the leader is cut only when they form a positive-length range
  different from the whole. For a positive overlap the trim receives the
  identical interval as the donor code; when the stations are wholly
  disjoint from the leader's interval the leader stays uncut, the pinned
  (pre-port) behavior, where the donor code (`Extent1d::from_min_max` swaps
  reversed ends) would request a trim that fails. It has no flag because it
  restores the pinned behavior in that case and changes nothing else; no
  tolerance is changed; upstream has no correction for this at the time of
  the port.
- Intgral local hardening, not upstream: `topology/face/curve_on_strict.rs` and
  `p2::classify_interval_on_face_strict`. A classifier failure propagates; an
  empty classification, a coverage gap or non-finite/reversed endpoints is an
  error (inconclusive), never `true`. The upstream `curve_on` entry point and
  its callers/tests are unchanged. No tolerance is changed.
- the local law-corner port series below, ported from the same public
  `tangency-labs/solidcore` history.

No check is disabled, relaxed or skipped. The upstream `LICENSE` and `NOTICE`
files are retained unmodified.

## Intgral adaptations

The fork also carries the following Intgral-local adaptation, which is not an
upstream change:

- Tracer-local adaptation of the upstream #2510 tolerance-scope rule
  (`d1e23b669514120ae15862651acdf64cac9df4a3` and
  `de230408725948ed2a02e2befadc912e2668e6cf`), in
  `crates/solidcore/src/blend/fillet_geom/surface_plane_curve.rs`: the
  surface-plane curve tracer asks a procedural blend's certified net, with the
  caller's orders and flags unchanged, only when the net's stored bound is
  finite and positive and within the tracer's request (`0.1 * tol`); every
  other surface keeps its own dispatch. Includes the adaptation's unit tests.
  It is not a cherry-pick of those upstream commits and not full #2510 parity:
  it adds no kernel or `NetScope` tolerance state, changes no other call site,
  and adds no environment counters or wrapper change.

## Local law-corner port series (local fork port, not part of the pinned source)

On top of `b8847093a112c576a5da026969be3a409e37cc39` this branch carries a
local port of the public `tangency-labs/solidcore` law-corner work. It is not
part of the pinned Intcad source and is carried for Platform review. All ported
changes are Apache-2.0 from the same public repository; the upstream `LICENSE`
and `NOTICE` are unchanged.

Source→port map (upstream SHA → adaptation; every other pick is exact):

| Upstream SHA | Author | Adaptation in this checkout |
|---|---|---|
| `25ee959d8` | bherbruck | b884's newer `Replace3DCurve` kept; private offset helper left alone and `brep_p2::replace_curve` carries 25ee's body; p10 helpers renamed `subdivide_face_surface`/`subdivide_edge_curve`; `subdivide_face_counts_v_knots` added to `UpstreamFixes`; the four baseline harness paths kept unchanged; solidcore test + fixtures carried. |
| `d94139534` | jyviko | `FilletGeom::exact_class` added, but b884's pre-#2485 `fillet_exact.rs` is kept (the flag only labels the face log); `set_back_fills` omitted there (added later by #2369); `blend_face_marks` kept. |
| `5dcc35ae0` | Karl Von Richter | exact |
| `7e5fb57d2` | Karl Von Richter | exact |
| `60d732e95` | Karl Von Richter | exact |
| `88f4a3c0e` | Karl Von Richter | exact (added prerequisite: 05953b9be calls `FilletLaw::corner_parameters`) |
| `05953b9be` | Karl Von Richter | merged with b884's WR-468 extended-rail-end through knots (both lists kept, corners after them) |
| `356c06ca2` | Karl Von Richter | exact |
| `01bb85794` | Karl Von Richter | #2486 chamfer definition field/branch omitted (pre-b884 fork feature) |
| `4155e1268` | Karl Von Richter | exact |
| `bc78dcca3` | Karl Von Richter | exact |
| `d57f720e9` | Karl Von Richter | `set_back_fills` omitted; `radius_corner_surfaces` kept |
| `52f8bee8a` | Karl Von Richter | exact |
| `5709f1ae2` | Karl Von Richter | exact |
| `f92e6a8a8` | Karl Von Richter | exact |
| `7a3158f51` | Karl Von Richter | exact |
| `b679b3aa7` | Karl Von Richter | exact |
| `02b731788` | Karl Von Richter | exact |
| `b89ac1ad2` | Karl Von Richter | exact (test commit between 02b731788 and 0981e4d44) |
| `0981e4d44` | Karl Von Richter | exact |
| `84dccf13b` | jyviko | ledger data only (`tests/data/blend_definition_ledger/offset.md`) |
| `570c8d430` | Markus Reichart | the new first-station start is gated on a law-cornered piece (`law_round.range.is_some()`); whole and smooth law rounds keep `c_min`; the piece-ends change is carried |
| `9cf06ff15` | Markus Reichart | kernel half only: `filleting_split_and_logged` hoisted so `do_filleting` splits at the law's corners; `solidcore-ops` half omitted |

Excluded from this port:

- `bcdc52e3b` and the separate #2488/#2357 Ball/Swept/End corner-definition
  series. `bcdc52e3b` needs `fillet_corner::p1::nurbs_curve` (#2488),
  `procedural_blend::corner::CornerDefinition` and
  `Surface::set_corner_definition` (#2357), none present in b884.
- The 157 intervening commits that touch the same files, and the
  difftest/FFI/C++ harness/plan additions of `25ee959d8`.

What the exclusion means: a law-cornered dip still builds its zone as the
older `BallPatch`-represented sphere surface (`sphere_zone`); its geometry,
volume, split and validity are the tested ones, but the zone face does not
carry #2357's `CornerDefinition` record. A later consumer that asks the
surface for `corner_definition()` will get none, and the face log treats it as
a corner-ball patch rather than as the newer definition record. There is no
geometry or check relaxation.

On this fork branch, changes to upstream code are limited to the pinned
`78623e16` patch, the `dedee58fa` patch, the `23a97889b` #2369 setback squash,
the `69061cc3c` #2491 test-only change, the `d5ace450e` #2984 intersect change
(without its `docs/ssi.md` hunk), the `a26f816` WR-727 change, the `3c203047`
WR-737 change, the `8a2f50821` #16717 native subset, the `82e654550` #3005
part 1 seam-image subset, the `676f5e2c9` #15010 edge-leader subset, and the
local law-corner series above; the tracer adaptation, the strict classifier
and the local station-range correction are Intgral-local.
`git diff 8ddce901671f1cebd9214a31d21895d725e886c8` shows all of them.
