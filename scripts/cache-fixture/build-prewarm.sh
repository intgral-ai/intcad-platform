#!/bin/bash
set -euo pipefail

# Nothing in /out (including command output and the socket) is published.
# The trusted caller captures this process's diagnostics locally.
build() {
  /tools/bin/cargo metadata --locked --offline --format-version 1 \
    --filter-platform x86_64-unknown-linux-gnu > /out/metadata.json
  "$SCCACHE_BINARY" --start-server
  trap '"$SCCACHE_BINARY" --stop-server >/dev/null 2>&1 || true' EXIT
  /tools/bin/cargo build --locked --offline --release --target x86_64-unknown-linux-gnu \
    --message-format=json > /out/artifacts.jsonl
  "$SCCACHE_BINARY" --show-stats --stats-format json > /out/stats.json
  "$SCCACHE_BINARY" --stop-server >/dev/null
  trap - EXIT
}

build
