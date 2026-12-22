#!/usr/bin/env python3
"""Check that every non-code asset has a row in ATTRIBUTION.md, and every row a file.

usage: scripts/check_attribution.py

A tracked file needs a row when it is under assets/ (except Markdown), or when it is an image,
font, sound or CAD model file outside solidcore/ and tests/corpus/. Exits 1 and names what is
missing.
"""
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ASSET_EXTENSIONS = {
    "png", "jpg", "jpeg", "svg", "ico", "icns", "car", "ai", "psd", "afdesign", "fig", "sketch", "ttf", "otf",
    "woff", "woff2", "gif", "bmp", "webp", "wav", "mp3", "mp4", "stl", "step", "stp", "obj", "fcstd", "3dm",
}  # fmt: skip
SKIPPED_DIRECTORIES = {"corpus", "solidcore"}


def needs_row(path: str) -> bool:
    parts = path.split("/")
    if any(part.startswith(".") or part in SKIPPED_DIRECTORIES for part in parts[:-1]):
        return False
    if path.startswith("assets/"):
        return not path.endswith(".md")
    return "." in parts[-1] and parts[-1].rsplit(".", 1)[1].lower() in ASSET_EXTENSIONS


def main() -> int:
    tracked = subprocess.run(["git", "ls-files"], cwd=ROOT, capture_output=True, text=True, check=True).stdout.split("\n")
    assets = {path for path in tracked if path and needs_row(path)}
    rows = set()
    for line in (ROOT / "ATTRIBUTION.md").read_text(encoding="utf-8").split("\n"):
        cell = re.match(r"^\| *([^|]+?) *\|", line)
        if cell and cell.group(1) not in ("File", "---"):
            rows.add(cell.group(1).strip("`"))
    missing, stale = sorted(assets - rows), sorted(rows - set(tracked))
    for path in missing:
        print(f"no row in ATTRIBUTION.md: {path}")
    for path in stale:
        print(f"row without a file: {path}")
    print(f"attribution: {len(assets)} asset files, {len(missing)} without a row, {len(stale)} rows without a file")
    return 1 if missing or stale else 0


if __name__ == "__main__":
    sys.exit(main())
