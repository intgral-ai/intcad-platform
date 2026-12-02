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
