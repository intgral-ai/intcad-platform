## Task 1: Establish the unsuppressed baseline and capture the changed span

**Files:** Native `crates/solidcore/src/intersect/surface_intersector/p3.rs::test_point_with`, `p4.rs::trace_curve_with`, `p2.rs::flush_curve`; Platform `crates/kernel/src/curvecorner_tests.rs` (existing test, unchanged).

**Interface:** Private `TerminalSnap { prior: TsectId, trial: TsectPnt, snapped: TsectId, kind: SnapKind }` in the SSI trace module. `trial` is an owned snapshot of pre-snap values, not an alias of the slot overwritten in place; `SnapKind` distinguishes a through point from an end point. Expose this only on the two-point fillet route; do not alter other callers' public signatures.

- [ ] Verify the git identity and dependency closure, then run the unchanged Platform regression with no exclusion guard: `cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu -p solidcraft-kernel --lib blend::corner_tests::corner_blends_hold_at_any_scale -- --exact`. Record the actual first RED with the tested source/lock/override status. An earlier CCI failure is a separate prerequisite; do not treat it as evidence about the terminal gate.
- [ ] Add focused tests in the existing `p3.rs` test module: `test_point_reports_changed_terminal_span` verifies `prior` unchanged, pre-snap candidate retained for comparison, and snapped endpoint exactly the selected contact; `test_point_reports_growth_snap_without_done` verifies that validation cannot be skipped on the growth branch. Run `cargo test --locked --offline -p solidcore --lib test_point_reports_` and observe RED from missing behavior, not a failed build.
- [ ] Add the private snap record and route it to the fillet caller. Keep the currently accepted contact test unchanged. Run those tests and the existing `test_point_` tests to GREEN. Record source and review the task.

