#!/usr/bin/env python3
"""Copy the engine-side tree of an upstream SolidCraft checkout into this repository.

usage: scripts/import_upstream.py <upstream checkout> [--check | --only <path>...]

The upstream checkout must be a tree of tangency-labs/solidcraft at UPSTREAM_COMMIT, for
example the output of `git archive`. Every path in REPLACED is deleted here and copied from
upstream as it is; nothing else is touched. `--check` copies nothing and exits 1 if a path
here differs from upstream, which is expected once local changes are made on top. `--only`
imports just the named entries of REPLACED and leaves every other path as it is here.

UPSTREAM-PATHS.txt, written by this script, lists every imported file with its SHA-256.
"""
import hashlib
import shutil
import sys
from pathlib import Path

UPSTREAM_REPOSITORY = "https://github.com/tangency-labs/solidcraft"
UPSTREAM_COMMIT = "fce2fded25a4b3be77c5ecab483a929d5c53c3b6"

# Crates on the engine side of upstream's workspace: everything `solidcraft-engine`, its tests
# and the crates below it need. UI toolkit crates, apps, the MCP server and the plugin and script
# runtimes (craft-plugin-wasm, script) are not imported.
CRATES = """
bookmarks cadmpeg color control craft-plugin derive doc dynamics engine
engine-app engine-cam feature-cam feature-cell-grid feature-contact feature-drawing
feature-fabrication feature-forms feature-frames feature-holes feature-mesh-fit feature-plastic
feature-route feature-shaft-spline feature-sheet-metal feature-weld format geom icon-svg
image-orientation io kernel kernel-api kernel-probe kernel-solidcore math panel-layout profile
render sketch smlib testkit ui-text viewport views weld-curved
""".split()

# The vendored kernel. Its fixtures, documentation, scripts and CI are left out: the kernel's own
# test suites run in its repository, not here.
SOLIDCORE = """
solidcore/crates solidcore/Cargo.toml solidcore/Cargo.lock solidcore/LICENSE solidcore/NOTICE
solidcore/ATTRIBUTION.md solidcore/README.md solidcore/layers.toml solidcore/clippy.toml
solidcore/rustfmt.toml solidcore/rust-toolchain.toml solidcore/.cargo solidcore/assets
""".split()

# Workspace configuration and the data the imported crates read at build or test time.
OTHER = """
Cargo.toml Cargo.lock rust-toolchain.toml clippy.toml rustfmt.toml .gitattributes
examples/acceptance examples/regressions examples/chebyshev-motion-trace.json
assets/sheet-metal assets/render/catalog
assets/render/physical/bindings.json assets/render/physical/profiles.json
assets/render/physical/quantities.json assets/render/physical/sources.json
assets/render/physical/exports/native-cards.json
assets/render/starter/environments/manifest.json assets/render/starter/lighting/exports/rigs.json
assets/render/starter/materials/manifest.json assets/render/starter/materials/source/recipes.json
docs/formats docs/review-markups.md docs/plugin-examples docs/book/src/guide/parameters.md
skills/solidcraft-sheetmetal/reference.md
tests/action_matrix tests/fixtures tests/hole_matrix tests/loft tests/projection tests/ssi-corpus
tests/step-conformance tests/step-regressions tests/synthetic-step tests/taper tests/units
tests/kernel-cases/import
tests/kernel-cases/booleans/3612-circular-pattern-of-spoke-tangent-to-hub
tests/QUARANTINED_TESTS
scripts/usd-validate.py
""".split()

# Fonts that only tests read (SIL OFL 1.1; owner's decision, 22 December 2026). Nothing embeds
# them. They are in upstream's `look` crate, which is not imported: its `fonts` folder is here
# so the tests' paths are upstream's.
TEST_FONTS = """
crates/look/fonts/ibm-plex-mono crates/look/fonts/ibm-plex-sans
""".split()

REPLACED = [f"crates/{c}" for c in CRATES] + SOLIDCORE + OTHER + TEST_FONTS

# Files under REPLACED that this repository must not hold, with the reason. They are never
# copied, so they are in no commit here.
EXCLUDED = {
    # The owner's battery-case designs and the regression modules that read them: their
    # boundary is NO-GO (CANDIDATE-PROVENANCE.md). Synthetic cases stand in for them.
    "crates/engine/src/tests/fixtures/battery-tpu-case.sc",
    "crates/engine/src/tests/fixtures/battery-tpu-case-v2.sc",
    "crates/engine/src/tests/pleat_join.rs",
    "crates/engine/src/tests/rim_cut.rs",
    # Writes MCP server entries into AI clients' settings: agent setup belongs to the client.
    "crates/engine/src/agent_setup.rs",
    # Draws upstream's app icon, which is under its brand licence (LICENSE-BRAND).
    "crates/viewport/src/app_icon.rs",
}
# Removed here because upstream no longer has it: `solidcore-step` replaced the STEP crate.
REMOVED = ["crates/step"]


def files(root: Path, rel: str):
    path = root / rel
    if path.is_file():
        found = [rel]
    else:
        found = [f.relative_to(root).as_posix() for f in sorted(p for p in path.rglob("*") if p.is_file())]
    yield from (f for f in found if f not in EXCLUDED)


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main() -> int:
    argv = sys.argv[1:]
    only = argv[argv.index("--only") + 1 :] if "--only" in argv else []
    args = [a for a in (argv[: argv.index("--only")] if "--only" in argv else argv) if a != "--check"]
    check = "--check" in argv
    if len(args) != 1 or any(rel not in REPLACED for rel in only):
        print(__doc__)
        return 2
    upstream, here = Path(args[0]).resolve(), Path(__file__).resolve().parent.parent
    missing = [rel for rel in REPLACED if not (upstream / rel).exists()]
    if missing:
        print("not in the upstream checkout:", *missing, sep="\n  ")
        return 2
    listed = [f for rel in REPLACED for f in files(upstream, rel)]
    if check:
        differ = [f for f in listed if not (here / f).is_file() or digest(here / f) != digest(upstream / f)]
        extra = [f for rel in REPLACED for f in files(here, rel) if not (upstream / f).is_file()]
        print(f"{len(listed)} upstream files, {len(differ)} differ here, {len(extra)} only here")
        return 1 if differ or extra else 0
    wanted = [f for rel in only for f in files(upstream, rel)] if only else listed
    for rel in only or REPLACED + REMOVED:
        target = here / rel
        if target.is_dir():
            shutil.rmtree(target)
        elif target.exists():
            target.unlink()
    for f in wanted:
        (here / f).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(upstream / f, here / f)
    # The list records upstream's bytes, whatever has changed here since.
    lines = [f"# {UPSTREAM_REPOSITORY} at {UPSTREAM_COMMIT}", "# sha256  path"]
    lines += [f"{digest(upstream / f)}  {f}" for f in listed]
    (here / "UPSTREAM-PATHS.txt").write_text("\n".join(lines) + "\n")
    print(f"imported {len(wanted)} files from {UPSTREAM_COMMIT}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
