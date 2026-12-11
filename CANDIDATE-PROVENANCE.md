# Local Platform candidate provenance

- Reviewed Task 1 input: commit `82c96484d492ec51eb72e40cd0436786f2bc9493`,
  tree `18895b2f5bb7a5362677e87702ae89480eaa93de`, 1,475 files.
- Task 3 change: the deterministic notice projection below plus this provenance refresh.
  No other candidate path changed.
- Export method: every exported file is read from the reviewed Git object, never from a
  worktree.
- State: local standalone audit root on branch `int1501/outbound-candidate`, no remote,
  no inherited history. Local evidence only; no public clearance.
- Workspace references in this file are relative to the task SDD workspace `W` and are
  outside this repository.
- The exact export authority is the Task 3 R2 manifest sidecar
  `outbound-manifest-task3-r3.tsv` in `W`; its SHA-256 is recorded in the external task
  evidence. It has 1,475 target rows and covers this tree exactly.
- The older `../2026-11-30-int-1501-d2-platform/platform-source-map-r1.tsv` map, in the
  sibling D2 SDD workspace and outside this repository, is historical and
  non-authoritative: it has 1,480 targets for a superseded tree and does not describe
  this exact 1,475-path export.

This candidate keeps the generic API/engine closure (`geom`, `kernel`, `smlib`, `step`,
`sketch`, `render`, `profile`, `doc`, `io`, `engine`, `derive`, `testkit`), the reviewed
generic Engine integration suites, and the build inputs and fixtures those crates need.
The source-pinned `tests/ssi-corpus` (jyviko/ssi-corpus b04c8a6) is included so
`solidcraft-smlib`'s default `ssi_corpus` target runs. Its 119 corpus cases are
MIT OR Apache-2.0; the 25 `y23_*` cases are derived from Yang, Jia and Yan 2023
(CC BY 4.0 paper), while their case files are MIT OR Apache-2.0, as the corpus README
and `ATTRIBUTION.md` record.

## Asset dispositions

- Six font files for the three retained families are present: `LiberationSans-Regular.ttf`,
  `BIZUDPGothic-Regular.ttf`, `IBMPlexSans-Variable.ttf`, each with its `OFL.txt`
  under `assets/fonts/{liberation-sans,biz-udp-gothic,ibm-plex-sans}/`.
- Removed from this Platform tree and held only in private source: the Craft UI
  `CraftUI-SC.otf` and `CraftUI-TC.otf` fonts with their OFL notices, and the
  desktop-only `IBMPlexMono-Regular.ttf` with its OFL notice. Craft UI SC was a
  web-runtime font, but the frozen desktop test suite also embeds it
  (`crates/ui-egui/src/fonts.rs:2133`); this does not change the disposition or
  establish a licence violation.
- The identical Plex OFL blob is retained only at `assets/fonts/ibm-plex-sans/OFL.txt`;
  no other path may carry it.
- Both held SELENE payloads (`assets/render/selene/materials/appearance-pack.json` and
  `assets/render/selene/scenes/shots.json`) are absent. The render catalog uses the
  reviewed neutral empty projection, not held records or substitute data under legacy IDs.

The following source classes were deliberately not exported:

- private DFM rule crate, engine DFM service/commands/schema/facts, DFM fixtures and
  project factory/critical data;
- part tickets/goals, Agent setup, accounts and entitlement/billing;
- product UI/brand/icons/themes, apps, packaging, service configs and Assistant/Mastra;
- the owner battery-case designs (`battery-tpu-case.sc` and `battery-tpu-case-v2.sc`) and
  their owner-fixture regression modules; their boundary is NO-GO pending reviewed
  synthetic equivalents. A later Client-owned replacement path is recorded as
  `tests/fixtures/rim-cut-synthetic.sc` and `tests/fixtures/pleat-join-synthetic.sc`;
  no such files are added here;
- the physical reference material pack and the optional bundled texture/HDR exports;
- restricted or unreviewed assets outside the render catalog metadata and fonts listed in
  `ATTRIBUTION.md`.

`LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE`, `DISCLAIMER.md`, `ATTRIBUTION.md` and the
project notices are frozen provenance records. `ATTRIBUTION.md` retains history rows for
paths absent from this candidate; those rows are not evidence of presence, use or
clearance. The notices are not a rights clearance.

## Notice projection authority

`THIRD-PARTY-LICENSES.txt` is the deterministic Platform projection, not the frozen
full-product notice and not a hand edit.

- Authority: `scripts-task3/project_notices.py` in `W`, a reviewed offline projection.
  The stock `xtask` licence generator is excluded from this repository and hardcodes the
  removed
  bundled-font entries, so regeneration by that generator is `NOT_RUN`.
- Input: notice blob `d4d5d63c22b46c49f0255e9678b9e0f5090fbb32`, SHA-256
  `747cf147eb767f49a18b1f8f0e8651b5930ac66cd4bdd47329ef3ba3531d7e63`,
  997,650 bytes / 18,746 lines.
- Output: blob `9282c6e6549c53d7687a7afe434b26a309555933`, SHA-256
  `212b3e2c3a52f878cbc88d22155123478b29554b906bd0aa1ef812afbffc5f20`,
  997,043 bytes / 18,734 lines.
- The projection removes exactly the three stale four-line bundled-font credit blocks
  (`CraftUI-SC.otf`, `CraftUI-TC.otf`, `IBMPlexMono-Regular.ttf`): 12 lines and 607
  bytes. Every other byte, every dependency identity line, the three retained font
  entries and the OFL text are unchanged.

## Status

This is a local audit candidate, not publication approval. Publication remains **BLOCKED**:
public redistribution rights are not cleared, the non-code attribution gaps and unresolved
exact upstream font revisions remain open, and the SELENE projection authority is the
reviewed Task 1 offline proof rather than stock-generator regeneration. No Server, cloud,
network, signing, push, release, package or Client claim is made, and CI qualification is
not claimed.

## Ported upstream #16717 code sources (v4)

### Current state (v4–v9)

The native pin is `8f9c2dbc83ca7f14b2ca27602614bd1c91a95ea5` on public
`intgral-ai/solidcore`, branch `intcad/v0.1.4-8ddce9`. Over the r1 stack it
adds `7b6538b49dbc220b98b68e7716d66943bc694eec`, the seam-image subset of
public SolidCore `82e654550212518b6c1ca6075dda691583f180c4` (upstream #3005
part 1); `25477b16d01352a27a16363e3ed60f46fab33ced`, the Intgral strict
curve-on-face classifier; `6e1cffb802dac5eb041ca2e6e82ed029149cc092`, the
verbatim subset of public SolidCore
`676f5e2c9ceeadce399100c4b743357c07e6e8a2` (#15010), the edge-leader cut in
`CircularCrossSectionFsg::definition_surface`; `a36be71bc67cddb5eb57e1e031baa39489299c66`,
the Intgral station-range correction (the leader is left uncut when the
stations are wholly disjoint from it); and the composed notices.

Donor commits at full length: SolidCraft #16717
`6d37495a1be5290f518562f8b89548de5969ddff`; SolidCraft
`cb91ccbf434804e59b900ed9726a60414bc57a95`, which changes the bundled
SolidCore `face_line_hits` query; SolidCore
`7074cf76ad01dd144ad89c2b4f1fe2d08f991050`, the cap-plane and curve-on-face
predicate source of the native #16717 subset (its strict classifier is
Intgral hardening, not upstream); and SolidCraft
`74e135a12e2abb90c9fe404ce2cf19c8217cafcf`, the `height_at` direction-rule
reference.

The final assembly was verified locally on Linux x86_64 with the locked
dependency graph and no path override: `cargo tree -i solidcore` reports the
pinned git source at `8f9c2dbc83ca7f14b2ca27602614bd1c91a95ea5`. The
full-workspace gate,
`PROPTEST_CASES=0 cargo test --locked --offline --profile ci --workspace --no-fail-fast`,
passed 6832 tests, ignored 30, and failed 4; the only failures were the four
tests in `tests/KNOWN_FAILING_TESTS`. The gate sets `PROPTEST_CASES=0` (no
random property inputs). With those four skipped, the complement exited 0 with
0 failed. This local result is not three-platform evidence; that comes from the
hosted full-workspace run on the pull request head.

### History

The v4–v9 notes below record earlier review rounds, a proposed pin and
temporary path overrides. They are history, not the current state.

- SolidCraft `6d37495a1be5290f518562f8b89548de5969ddff` (2026-11-14, public
  `https://github.com/tangency-labs/solidcraft`, MIT OR Apache-2.0): the
  `crates/doc/src/eval.rs` hunk and the three engine tests were carried
  verbatim when the upstream Doc/test port landed. The later local routing
  changes (offset refusal, freeform certification/refusal, exact To level,
  contextual split refusal) are Intgral-authored; the original target body is
  unchanged.
- SolidCore `7074cf76ad01dd144ad89c2b4f1fe2d08f991050` (2026-11-14, public
  `https://github.com/tangency-labs/solidcore`, Apache-2.0): the cap-plane and
  curve-on-face predicates are in the proposed native fork. The strict
  classifier is Intgral hardening, not upstream.
- `crates/kernel/src/splitface.rs` duplicates upstream's cap predicate rather
  than calling a native helper and calls the native strict curve-on-face entry
  point; the `prism_part` decision is re-implemented (no `solidcore-ops` at this
  pin) and is not claimed verbatim.
- Buildability: the first Platform commit imports
  `solidcore::topology::face::curve_on_strict`, absent at the committed pin
  `b8847093`; the Platform branch therefore lands together with the native repin
  and lock update. Each commit was verified locally with the path override to
  the v4 native head.

## Ported upstream #16717 — v5 on the r1 stack

- SolidCraft `6d37495a1be5290f518562f8b89548de5969ddff` (MIT OR Apache-2.0):
  the Doc hunk and three engine tests are carried verbatim in commit 2.
  Later local routing changes (offset refusal, freeform certification, exact
  To/From level, straddle check, second-distance refusal, typed split errors)
  are Intgral-authored.
- SolidCore `7074cf76a` (Apache-2.0) predicates are on the r1 native head;
  Intgral's strict classifier is local hardening on the native v5 branch.
- `prism_part` is re-implemented, not copied (no `solidcore-ops` at this pin).
- Buildability: Platform commit 1 imports the strict native entry point, absent
  at the pinned r1 head `16e9bd60`; it lands with the native v5 repin and lock
  update. Local verification used a path replacement with the base Cargo.lock
  restored; no pin or lock reference is committed.

## v6 simplification

- Direction and reach use the selected To face's exact bounding box projected on the extrusion
  direction; the picked point only certifies that it lies on the trimmed face (checked
  record-to-native numbering). A planar/slanted face whose bound reaches the start refuses; closed
  analytic/freeform faces keep the picked-point sign because their picked patch can be one-sided
  while their global bound spans the start. No public `KernelError` variant is added.
- SMLib's pre-start and in-flight cancellation both use the canonical `"{call}: cancelled"`;
  `KernelError::is_cancelled` classifies it and Doc passes it through.
- A second distance on the certified route refuses any exact nonzero value.
- The post-split section-span check and pick-point level are removed.
- Platform commit 1 still needs the native v5/v6 repin; local verification uses a temporary path
  override and the committed base `Cargo.lock` restored.

## v7 upstream direction rule

The certified route now uses upstream HEAD's exact crossing rule (SolidCraft `74e135a`
`height_at`): exact crossings of the selected face by the line through the profile centre along the
extrusion normal, first beyond tolerance on each side, chosen nearest the pick's exact level, with
the further-along side winning a tie. The exact line/face query is the upstream `face_line_hits`
piece (`cb91ccbf43`) implemented on this pin's existing surface/face line-intersection API in
`smlib/src/core/line_hits.rs`; the checked record→native face mapping is used. Reach is start-relative
along the chosen side. No display mesh, pick level or point sign decides direction. Refusals: no
crossing, crossing within tolerance of start, equal opposite crossings, failed exact query.
Square planar To/From keep the planar fast path; a non-square From face refuses; a square planar
From face gives its exact plane level. Any nonzero second distance refuses exactly.
Reach is a start-relative distance past both the selected face's and the whole body's exact bound
on the chosen side. A caught panic in the stop race stays `Internal`; kernel face queries check the
stop at their boundary because `with_body` carries no token.
A sheet-metal partial-depth To face can be parallel to the extrusion and never be crossed by the
centre line; sheet-metal documents keep upstream's legacy pick level for that route, preserving the
existing partial-depth sheet regression, while the solid certified route refuses. This is a
sheet-route compatibility exception, not a picked-point-sign rule for solids.

## v8 review fixes

- Certified travel is `sign(chosen_hit_level - start_level)`, computed after the within-tolerance
  refusal, and that one value drives both the start-relative reach and the trim start/far
  selection. The hit parameter's sign from the profile centre is no longer used.
- The sheet exception is limited to the operation's sheet-machining target: the feature's
  targets, else its participants, else the document's bodies when both are unnamed, tested
  against `st.sheets`. It uses the certified pick level after the exact query succeeded with no
  crossing of the selected face; it never calls the display-mesh `height_at` fallback.
- `certify_point_on_face` passes `KernelError::Internal` and `is_cancelled()` through and gives
  context only to ordinary geometry refusals.
- `face_line_hits` errors for a missing face or a face without a surface, and still validates a
  finite point and a non-zero finite direction. The debug print is removed.

## v9 sheet-gate scope

The no-crossing compatibility exception now asks the sheet module's existing eligibility rule,
`crate::eval::more::any_eligible_sheet`: the feature's targets, else its participants, else its
component's bodies, with `"*"` resolved, and any of those is a sheet body. This is separate from
tool grouping: the tapered and non-To paths keep their original `sheet` flags, byte-identical to
`4ec32c98`.

No model marker links the `TrimWitness` `NewBody` to the later sheet intersect; it is a standalone
NewBody in a session cloned before that feature. The To face owner `CurvedRoof` is a joined solid,
not a sheet body, so the "To face owner is a sheet" fallback would not preserve the byte-unchanged
regression. The criterion used is therefore the existing component-scoped eligibility: the
witness's component contains the sheet, making it a default target; the same rule rejects an
unnamed solid operation in a sheet-free component and an unnamed NewBody to a solid face whose
sheet is in another component.

A non-finite direction fixture is added to the exact line/face query test.
