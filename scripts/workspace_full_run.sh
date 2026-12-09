#!/usr/bin/env bash
# Run the unfiltered workspace suite and write completion evidence.
#
# Invoked as: bash --noprofile --norc -e -o pipefail
#   scripts/workspace_full_run.sh <target> <log> <work-dir>
#
# The caller's -e is deliberately suspended only around the cargo pipeline so
# that cargo's real status and tee's status can be captured before the marker
# and sidecar are written.
set -euo pipefail

target=${1:?target}
log=${2:?log}
work=${3:?work directory}
: "${HEAD_SHA:?HEAD_SHA}"

mkdir -p "$work"
command=(cargo test --locked --offline --profile ci --target "$target" --workspace --no-fail-fast)

{
    printf 'head_sha=%s\n' "$HEAD_SHA"
    printf 'command=%s\n' "${command[*]}"
} > "$log"

set +e
"${command[@]}" 2>&1 | tee -a "$log"
statuses=("${PIPESTATUS[@]}")
cargo_rc=${statuses[0]}
tee_rc=${statuses[1]}
set -e

printf '%s\n' "$cargo_rc" > "$work/cargo.exit"

# tee has exited and closed the log; append the marker only now, then hash the
# complete log including the marker.
printf 'workspace-full-complete cargo_exit=%s tee_exit=%s\n' "$cargo_rc" "$tee_rc" >> "$log"
bytes=$(wc -c < "$log")
if command -v sha256sum >/dev/null 2>&1; then
    sha=$(sha256sum "$log" | cut -d' ' -f1)
else
    sha=$(shasum -a 256 "$log" | cut -d' ' -f1)
fi
{
    printf 'bytes=%s\n' "$bytes"
    printf 'sha256=%s\n' "$sha"
    printf 'cargo_exit=%s\n' "$cargo_rc"
    printf 'tee_exit=%s\n' "$tee_rc"
} > "$work/log.evidence"

if (( cargo_rc != 0 || tee_rc != 0 )); then
    exit 1
fi
