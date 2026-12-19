# Step 2 — selector review blockers closed

Scope: the private Kernel selector only. No Doc route in this commit.

## Boundary premise and collar witness

`clip_prism::trim_prism_to_cylindrical_face` now proves `joins::prism_boundary`
before `prism_start_outward`, and `joins::retained_boundary` before
`retained_start_outward`. `native_valid` (SMLib `All`) is still run, but only as
an additional check; it is no longer the sign helpers' boundary-validity
premise.

The collar witness was already `orientation::SelectedCollars`: it borrows the
same source `Brep`, binds the selected band ID, and `require_gap` uses
`section::restricted_hull`'s conservative physical Z enclosure strictly between
`end_collars[0].hi` and `end_collars[1].lo`. No other frame is accepted by
`proved_tube` (`Wall::of` requires the world-Z carrier axis). New control
`selected_collars_decline_a_tube_around_another_world_axis` builds an X-axis
Tube and requires `Unsupported`.

Existing controls rerun and pass: identity mismatch (`&copy` or another band ID
returns `WrongSource`), one-ULP and exact collar overlap (`CollarContact`),
section contact/overlap through the public entry, and the strict-gap positive.

## Diagnostics and warnings

The Kernel library build is warning-free. Only test-used Tube helpers
(`tube_outward`, `tube_admissible`, the test seam re-export) are `cfg(test)`;
no `#[allow]` suppression was added. `joins` was integrated, not scoped test-only.

## Checks

```sh
nice -n 10 cargo test --locked --offline --profile ci \
  --target x86_64-unknown-linux-gnu -j 6 -p solidcraft-kernel --lib splitface::
```

`task-2-kernel-splitface.log`: exit 0, 58 passed.

`task-2-frame-control.log`: the non-world-Z control alone passed.
`task-2-clippy-lib.log`: `cargo clippy ... -p solidcraft-kernel -p solidcraft-doc
-p solidcraft-engine --lib`, exit 0. The only warning is the pre-existing
`collapsible_if` in untouched `crates/engine/src/validation/mod.rs` (no diff from
`c8e43bb`); no Kernel/Doc warning.

`task-2-clippy-tests.log`: `--lib --tests` is blocked by the workspace's existing
`unreachable!` policy in pre-existing Kernel tests (55 errors) before reaching
this slice; it is recorded, not treated as a passing gate. `--lib` is the Clippy
gate for the touched crates.

`task-2-fmt.log`: `rustfmt --edition 2024 --check` on the touched files, exit 0.
(Crate-wide `cargo fmt --all --check` also reports pre-existing drift in
untouched engine files; not changed.)
