# Task 1 — cap selection: native orientation preflight

The initial blocker below is historical. See **Kernel selector follow-up** for the scoped implementation after the analytic sign and tolerant Tube-collar reviews.

**Blocked before production wiring.** The existing Kernel API does not supply the exterior-hit evidence needed to use `SectionClearance` on the actual selected and returned shells. No cap-selection API or fallback was added. Read the private plan (global constraints, Task 1 and cap provenance in Task 2), `progress.md` (corner re-review and cap-history handoff), and `task-1-loop-clearance-report.md` (native winding, identity contract, and exact replay).

## Pinned native evidence

- Platform checkout `c8e43bb6456660199f7604bf14c17dba07eb12af`; Solidcore pin `b8847093a112c576a5da026969be3a409e37cc39`; lock SHA-256 `c70683b9fc8614bbefe38149b2047ee2aae4b49ec9493dfdcd12f8e60253d941`.
- `crates/kernel/src/splitface.rs`: `split_body(SplitTool::Face)` on a closed solid uses the actual chosen face’s carrier, extended for the split. `brought_back` validates native results and matches numbering for history over the prism; `sliced` carries that history through lump extraction. Those are the right split and history sources, not a separate orientation certificate.
- `crates/smlib/src/core/measure.rs:305–352` maps `All` to `Level2` and summarizes validation. In pinned `topology/brep/validation/assert_valid/brep.rs:91–101`, test #8 compares the result of `find_infinite_region` with the stored infinite region. Tests #10–11/#17 check closed face-use shells. `topology/brep/p2.rs:183–199` separately checks manifold edges, no shell vertices and at least two regions. Neither closure nor manifold incidence fixes the global sign.
- `topology/brep/p9.rs:306–398` casts from outside a native bounding box and aims at points on edges. These evaluations choose a ray; a successful call is not necessarily a hit. `topology/brep/p2.rs:1809–1820` returns the **already stored** infinite region when the solve has zero intersections and marks the intersection `Unknown`. The caller at `p9.rs:418–429` discards that distinction: any successful ray assigns `hit.region` and returns `true`. The retries trigger on failure, not on that no-hit success. Thus #8 can confirm only the stored label, rather than the exterior side found from the boundary. `CheckReport` cannot distinguish these two passing paths.
- `crates/smlib/src/import.rs:112–137` maps record face directions to region uses; `export.rs:819–857` maps the empty-side use relative to the exported chart. Export does not independently establish that the empty-side use faces the unbounded space. A native solid slice and checked split history do not expose that information for the actual returned object. The bounded local section proof needs it for its interpretation of the trim branch.
- `classify_point` returns an inside/outside/boundary result, not native ray-hit provenance; checking points would also violate the no-sampling constraint. `mass_properties` uses signed integration but does not expose a certified interval for the volume sign. No sign from mass properties was used as proof.

## Cap identities

The existing `ExtrudeCap` construction metadata is a hint, not the requested geometric authority: `crates/kernel/src/smlib_sweeps.rs:349–384` classifies roles with a tessellation and proximity; `extrude_sources` uses those roles. `crates/kernel/src/native/metadata.rs:278–284` can also restore face-source metadata from persistence. Do not treat either the metadata or the captured cap numbers as verification of a whole cap. Independent cap validation will still be needed after the orientation gate is resolved.

The selector order remains: verify original cap identities, run the actual selected-face split, count all start-cap-owning parts before filtering, then require far-cap absence, valid closed single-material shell, and precisely one generated section certified for the actual source/record/face IDs. Do not collapse the failure cases into fallback or use the target as a history operand.

## Diagnostic

Temporary test `splitface::tests::cap_selection_native_orientation_diagnostic` saved out of source in `task-1-cap-selection-orientation.rs.txt`. It creates a cylinder and real split parts, and reads the existing private capture records. The inversion control flips all shell-use directions on a copy; no live record, geometry, tolerance or pin is changed. The first run (`task-1-cap-selection-orientation.log`) passed the untouched records but the flipped controls failed canonical ordering before native validation. The second run canonically renumbers the flipped copies before validation to distinguish that recorder rejection from the native behavior.

```sh
cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 \
  -p solidcraft-kernel --lib -- \
  --exact splitface::tests::cap_selection_native_orientation_diagnostic --nocapture
```

The exclusive target was `$HOME/.cache/intcad-platform-ci/workspace-d9d4070.YQQCO6`, with Rust 1.99.1 from the same Nix toolchain as the preceding slice. `LOOP_CLEARANCE_REPLAY` pointed to the unchanged private capture directory.

`task-1-cap-selection-orientation-canonical.log`: exact command passed (exit 0). All 12 untouched records were native manifold solids and passed `All`. All 12 globally inverted, canonically ordered copies still passed the manifold predicate and failed `All` specifically at #8 (`Bad Infinite Region`). This shows #8 detects these inversions; it does not show that other passing checks involved a hit, or rule out its no-hit fallback. The diagnostic was removed from source; no permanent code diff was made for this slice.

After removing the diagnostic, `git diff --check` passed. The `splitface.rs`, `source_band.rs`, `lib.rs`, and lock hashes match the preflight baselines. The existing Doc/Engine diff still hashes to `d3bc4101279ccbdc8b927dca492f1b5163a9be6e1d12047b76c925ea17245009`. No cap-selection RED/GREEN suite or reachable-library warning check was run because there is no production implementation. No Engine build, qualification, commit, or push.

## Unblock

One possible follow-up at the native boundary is to expose affirmative evidence from the pinned ray solver for a checked exterior ray: require an actual unambiguous nearest boundary hit with the start-side region being the infinite region; return inconclusive for `Unknown`, no hit, or unresolved sectors. This needs its own audit and an orientation reversal control; checking the returned region alone is not enough. Alternatively supply a conservative sign witness for the actual complete trimmed shell, or checked construction provenance covering the actual objects and carried through split/export. None of these is provided by the current Kernel-facing API, and none was substituted here.

## Kernel selector follow-up

The analytic prism and retained-shell sign slices and tolerant Tube collars were independently reviewed before this follow-up. Read the durable `continuation-plan.md`, including its mandatory expanded-collar world-Z gate. The controller released the existing exclusive `$HOME/.cache/intcad-platform-ci/workspace-d9d4070.YQQCO6` target, then a `/proc` command-line/environment inspection confirmed no Cargo/Rust process used it. The a445 build used its separate target and was untouched. Same detached `c8e43bb6456660199f7604bf14c17dba07eb12af` and locked/offline Rust 1.99.1.

### Behavioral RED before production changes

The temporary test-only scaffold exercised actual native-split bodies and checked `[prism]` lineage. `task-1-cap-selector-red.log`: the intentionally far-first scaffold returned `Ok((1, 1, 3))` where the two start owners require `AmbiguousStart` (exit 101 at assertion). `task-1-cap-selector-controls-red.log`: missing cap, far retained and duplicate generated-face controls also reached the wrong-acceptance assertions. The first independent collar comparator fixture had no certifiable section and is not a RED result. Switched those comparator-only probes to the previously proved real generated section fixture, with test-only collar endpoints anchored to that section's actual extent. `task-1-cap-selector-fixture-controls-red.log`: four contact/one-ULP overlap cases and both source substitutions were wrongly accepted; an actual native miss was incorrectly reported as `SectionCount`, not `Unsplit`. All were behavioral assertions (exit 101), not compile/import failures.

Exact RED syntax (additional named cases in the logs):

```sh
cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu -j 4 \
  -p solidcraft-kernel --lib -- \
  --exact splitface::source_band::selector_tdd::collar_selector_counts_start_owners_before_filtering_far
```

### Kernel contract

- `trim_prism_to_cylindrical_face(prism, start, far, tube, source_face)` takes explicit actual original cap IDs; no position, sample, stop pick or min/max bounds guess supplies identity. Check native original-prism geometry and the existing analytic orientation proof, derive signed lateral travel from its distinct verified planar supports. Use `split_body(SplitTool::Face { body: tube, face: source_face })` on the actual native Tube after the selected-band proof.
- `SelectedCollars` holds the actual Tube record borrow and selected band ID with the **outward-expanded** original cap/collar intervals, after full collar plus native boundary/orientation checks. The assumed `retained_section_bounds` symbol does not exist: use `section::restricted_hull`, whose component 2 is world Z and includes the whole actual generated trim, active spatial edges and join boxes. Require `lower.hi < section.lo && section.hi < upper.lo` without any added tolerance. The identity check executes before comparing any bounds. The signed, identity-bound `SectionClearance` remains a separate requirement.
- Check one-operand split history on every part, count start-cap owners first, and reject ambiguity before inspecting far inheritance. Require one `Kept` start face with sole original start origin, no far origin and exactly one `Generated` origin-free section. Check unchanged physical start outline and inherited planar supports from the original prism; exported pcurve bytes need not be identical. The retained proof checks the actual closed connected native manifold, actual selected cap and section, and outward sign in that signed travel direction. Native `All` complements those proofs on the actual prism and retained body; it is not the outward witness or a substitute for the tolerance-aware Tube certificate.
- Return the native part as-is, preserving one-operand history. Unsupported geometry, absent history or inconclusive clearance refuses; no alternative wall or whole-body fall-through. This is scoped native-tolerant validation of this checked split, not a validator for arbitrary shell inputs or a claim of exact embedding of the Tube. No Doc/Engine routing.

### Native replay and fixture decisions

`task-1-cap-selector-manifest.log`: all six source-capture evidence hashes and lengths verified. `task-1-cap-selector-replay.log`: exact `--ignored --exact splitface::source_band::selector_tdd::collar_selector_exact_private_captures --nocapture` passed for both private original directions. The harness checked the saved split histories against their actual prism, proved the saved generated faces inside the expanded collars, and reran the public entry on the captured prism, Tube and actual selected source face. The new native splits returned the checked one-operand retained part. Runtime acceptance covered both opposite selected bands (r18 and r20). The harness and probes remain in the ignored `task-1-selector-tdd.rs.txt`; no private-capture include remains in source.

The initial generated fixture in `task-1-cap-selector-first-green.log` refused at `UnprovedSection`; this was not counted as a positive. The geometric gates were not widened. `task-1-cap-selector-generated-travel-probe.log` found a freshly generated signed-Y prism and Tube whose native splits pass in both directions when the explicitly declared cap IDs are swapped. The permanent generated control builds that known shape, using a real native split each way, and checks `[prism]` history. Additional generated probes that failed trim or prism winding remain refused.

The durable tests include exact-touch and one-ULP-overlap comparator cases anchored to a real restricted enclosure, wrong record and wrong band using a proved witness, a true native miss, and isolated missing/ambiguous/far/multiple-section history controls. The native-entry contact tests freshly split stocks reaching the lower collar, the upper collar, and beyond the upper collar, and require `CollarContact` rather than a generic failure.

`task-1-cap-selector-green.log`: the owner-count, end-to-end collar-contact/overlap, and both-directions controls each passed as exact named tests. The final focused groups passed: 9 selector, 2 Tube collar, 6 section-clearance, 2 retained-orientation, and 2 prism-orientation tests (21 distinct tests; no failed tests or test-build warnings). Exact and grouped commands are in the log with `exit=0` for each.

`task-1-cap-selector-build.log`: locked/offline Kernel library build passed (exit 0). Three unsuppressed warnings remain from prior diagnostic-only paths: the `trim::seamed_loop` re-export and unused `tube_outward` / `tube_admissible` wrappers. The new selector uses the record-bound `selected_collars` gate instead.

### Change and scope

`task-1-cap-selector.diff`, SHA-256 `c5336c67b4f42947e4f6a31ced51aafbf0821dc293acb4b54626466ae62cdc33`, contains the public Kernel export, selector and tests, and the record-bound Tube witness. It applies against the prior snapshot (`git apply --check --whitespace=error-all`); `git diff --check` passed. No existing test changed. `section.rs` and `prism_orientation.rs` are byte-identical to the prior snapshot. Cargo.lock is unchanged (`c70683b9fc8614bbefe38149b2047ee2aae4b49ec9493dfdcd12f8e60253d941`); the pre-existing Doc/Engine diff remains unchanged (`d3bc4101279ccbdc8b927dca492f1b5163a9be6e1d12047b76c925ea17245009`). No full suite, Engine build, Doc wiring, production fallback, dependencies, pin changes, commits or push.

The exclusive `workspace-d9d4070.YQQCO6` build target was confirmed idle by the same `/proc` environment/command-line inspection after the final build. Released; no further builds are running or scheduled on it by this task.
