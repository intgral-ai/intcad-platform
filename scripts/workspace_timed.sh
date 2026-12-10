#!/usr/bin/env bash
# Run one gate phase and append its wall-clock start/end to a timing file.
#
#   scripts/workspace_timed.sh <phase> <timings-file> -- <command> [args...]
#
# The command's exit status is preserved, and the start/end are written even
# when the command fails.
set -euo pipefail

phase=${1:?phase}
timings=${2:?timings file}
shift 2
[ "${1:-}" = "--" ] && shift

start=$(date -u +%s)
set +e
"$@"
rc=$?
set -e
end=$(date -u +%s)
mkdir -p "$(dirname "$timings")"
printf 'phase=%s start=%s end=%s exit=%s\n' "$phase" "$start" "$end" "$rc" >> "$timings"
exit "$rc"
