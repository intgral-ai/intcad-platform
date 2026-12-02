# Intcad pinned fork of SolidCore

This repository is a fork of [tangency-labs/solidcore](https://github.com/tangency-labs/solidcore)
at commit `8ddce901671f1cebd9214a31d21895d725e886c8` (Apache-2.0).

Intgral added exactly one upstream change, taken from
`78623e16604c701a827806c3f923655f21e8d041`:

- `crates/solidcore/src/intersect/surface_intersector/p1.rs`
- `crates/solidcore/src/intersect/surface_intersector/p2.rs`

Purpose: let Intcad v0.1.3 pass the normal result checks for an overlapping
sphere/cylinder union in both operand orders. No check is disabled, relaxed or
skipped. The upstream `LICENSE` and `NOTICE` files are retained unmodified.

Changes are limited to that patch. `git diff 8ddce901671f1cebd9214a31d21895d725e886c8`
shows them.
