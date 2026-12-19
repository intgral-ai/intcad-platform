# Remaining red worklist — candidate 764435cc + SolidCore b884 (consolidated 2026-12-08 13:4x, read-only explore ses_da8e70377…)

Stock reference: `~/.cache/intcad-platform-ci/workspace-c8e43bb.log` (tree-identical to 764435c; 20 failures). Composition (WR-727 + shell + #2369): `platform31-global-composition-workspace.17wNV4` (17 failures).

| # | Test | Stock? | Cause | Upstream | State / gate |
|---|---|---|---|---|---|
| a | kernel corner_blends_hold_at_any_scale | FAIL | CCI bad_trim → SSI terminal → F5 mesh volume | — | in progress (CCI stage impl, SSI BACK/ARC proofs) |
| b | variable 2→5 (kernel variable, history, engine chord part 1) | FAIL | plane tracer exact eval stalls | #2510 adaptation | fix APPROVED for port branch (guard.patch 378d8d1e…) |
| c | law-corner (kernel corner mid, smlib balls-union, engine edit insert, engine chord rest) | FAIL | wrapper refusal; b884 lacks law_corners | 9+ commits | port in progress `platform31-lawcorner-port.kFkJFI` (user approved) |
| 1 | engine a_refused_cyl_sphere_join | PASS stock; FAIL under global WR-727 (`Some(Apart)` vs `None`) | WR-727 a26f81689 changes join eligibility | — | A/B "valid separation vs regression" not run; WR-727 policy decision |
| 13 | boolean_props ×3 (#29 Face crosses Seam) | FAIL stock; PASS under WR-727 | point-loop cleanup | a26f81689 | same decision as 1 |
| 2 | engine cut_to_the_far_side_of_a_curved_wall | FAIL | bounded cylindrical far-side stop not wired | none | curved-wall SDD; gate: extend Tube-only tolerance contract to prism/retained joins (user) |
| 3 | engine a_fillet_round_a_boss_reports_its_radius | FAIL | export labels NURBS not Torus; e003944 fix broke pleats (reverted) | none | design A (face_surface observation fallback) needs API approval |
| 4 | engine a_later_round_at_a_mitred_corner | PASS stock; FAIL under #2369 (7928.1426 vs 7928.7430) | #2369 builds 15-face corner; test doc says value "waits for solidcore#2310" | #2369 23a97889b | needs test expectation update paired with #2369 (user) |
| 12 | kernel three_rounds_at_a_corner | FAIL stock (10 vs 15 faces); PASS under #2369 | needs #2310 corner | #2369 | isolated b884 run missing |
| 5 | engine fillet_fit_taper_closes_to_a_point | FAIL | p5 calc_edge_on_extended_edge 1001 at closing point | none (upstream red) | root-caused, no fix |
| 6 | kernel a_round_ending_in_an_earlier_round | FAIL | E13 point_on_plane_solve OutOfBounds iter 6 | none (upstream red) | root-caused, no fix |
| 7,8,9 | kernel corner_g2 ×3 | FAIL | Platform fill.rs matched_patch has no box constraints (overrun pre-sew) | none (upstream red) | needs constrained-fill design |
| 10 | kernel a_setback_not_past_the_radius_is_refused | FAIL | wrapper NByNConvex builds Ok(15) at 5.5; named least 5.9345 non-convex in replay | upstream PR #14731 passes w/ native 5d0 | mechanism unknown |
| 11 | engine shell_tangent_chain_that_opens_every_face | FAIL stock; PASS with donor | offset collapse-before-make | dedee58fa | verified focused, needs review/promotion |

Upstream-red note: rows 3,5,6,7,8,9 are also FAIL in archived upstream native-Linux log `a445-setback.PODkiW/r5-at-fit.PsADO0/upstream-native-linux.log` (upstream known-failing).
Conflicts: WR-727 (13 vs 1); #2369 (12 vs 4, changes 8's reason); boss export vs pleats; native file overlap among 2→5, law-corner, SSI, CCI (serialize integration).
