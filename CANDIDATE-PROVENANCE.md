# Platform source provenance

This file records where the source in this repository comes from, what was deliberately left
out, and what is still unresolved. It is a record, not a rights clearance.

## Sources

| Part | Source | How it is recorded |
| --- | --- | --- |
| Engine-side crates under `crates/`, the kernel under `solidcore/`, and the data they read | [tangency-labs/solidcraft](https://github.com/tangency-labs/solidcraft) at `fce2fded25a4b3be77c5ecab483a929d5c53c3b6` (21 December 2026), MIT OR Apache-2.0; `solidcore/` is Apache-2.0 | `scripts/import_upstream.py` names every imported path. `UPSTREAM-PATHS.txt` lists each file with the SHA-256 of upstream's bytes. |
| Changes on top of the import | This repository's commits after the import commit | `scripts/import_upstream.py <checkout> --check` counts the files that differ from upstream. |
| CI, qualification and eligibility scripts, `tests/corpus/`, this file and the contributor guide | Intcad | Git history of this repository. |

Before this import the repository held the tree exported on 1 December 2026 from Intcad's
former single repository, which was a fork of upstream at
`06749ac464e16357d0375b78e6b3cac214066493` (5 November 2026). That tree and its record are in
this repository's history up to `caf589440c2c6bdaab3a5d473dd3fb181123252d`.

## The kernel

The kernel is upstream's `solidcore/` tree, vendored: its crates, manifests, licence, notice
and attribution. Its fixtures, documentation, scripts and CI are not imported, because its own
test suites run in its repository.

Until the import the kernel was a git dependency on `intgral-ai/solidcore` at
`8f9c2dbc83ca7f14b2ca27602614bd1c91a95ea5`, a fork of `tangency-labs/solidcore` at `8ddce90`
with several public upstream changes and two Intgral adaptations: a strict curve-on-face
classifier (`25477b1`) and a station-range correction for the edge-leader cut (`a36be71`).
Whether upstream's kernel at the imported commit covers those two adaptations is **not yet
checked**. That fork's own `FORK-NOTICE.md` records its changes.

## Deliberately not imported

`scripts/import_upstream.py` never copies these upstream files (`EXCLUDED`):

- `crates/engine/src/tests/fixtures/battery-tpu-case.sc` and `battery-tpu-case-v2.sc`, the
  owner's battery-case designs, and the two test modules that read them
  (`crates/engine/src/tests/pleat_join.rs`, `rim_cut.rs`). Their boundary is NO-GO pending
  reviewed synthetic equivalents.
- `crates/engine/src/agent_setup.rs`, which writes MCP server entries into AI clients'
  settings. Agent setup belongs to the client.
- `crates/viewport/src/app_icon.rs`, which draws upstream's app icon. The icon is under
  upstream's brand licence (`LICENSE-BRAND`).

These upstream directories and classes are outside the imported paths:

- apps, UI toolkit crates, the MCP server, `vendor/` (upstream's patched `egui` and `winit`
  and its Open CASCADE bindings), packaging, upstream's `xtask` and its documentation;
- render payloads: the starter texture and HDR exports and the two SELENE payloads. The
  render catalogue, the starter manifests and the physical material reference data are
  imported;
- upstream's fonts other than the files under `assets/fonts/` and
  `crates/sketch/assets/fonts/`;
- `tests/oracle`, `tests/tools`, and `tests/kernel-cases` except its `import` cases and one
  boolean case that tests here read.

Not imported, with the feature that named them left declared:

- the plugin runtime (`crates/craft-plugin-wasm`, the engine's `plugins` feature) and the script
  runtime (`crates/script`, the engine's `scripts` feature). Neither feature builds here.
  Without `scripts` a generator package that has a script is refused when it is loaded.
- Open CASCADE: `backend-occt` stays declared and does not build.

## Notices

- `THIRD-PARTY-LICENSES.txt` is written by `scripts/third_party_licences.py` from `Cargo.lock`
  and the crates' own licence files. It covers what `solidcraft-engine` is built from on any
  platform, without the two runtimes.
- `ATTRIBUTION.md` lists every non-code asset. Its rows for imported files are upstream's,
  copied as they stand. `scripts/check_attribution.py` checks that every asset has a row and
  every row a file.
- `cargo deny check licenses sources bans` checks dependency licences against the allow-list
  in `deny.toml` and allows no git source.

## Unresolved

- Public redistribution rights are not cleared by this record. Upstream states the licence of
  each imported asset in its attribution table; those statements were copied, not verified.
- One imported test model is under ODC-By-1.0
  (`tests/step-regressions/curve_warnings_block.step`, cut from a CADGenBench part) and one is a
  NIST CTC model in the public domain (`crates/kernel-solidcore/tests/fixtures/nist_ctc_01_asme1_rd.stp`).
- The two Intgral kernel adaptations named above.
- The engine still holds upstream's plugin management code, which can fetch plugin packages
  from GitHub over HTTPS. Only the plugin runtime is behind a feature.
- User-visible text still carries upstream's product name in places. Intcad's wording changes
  from before the import are not yet replayed.
