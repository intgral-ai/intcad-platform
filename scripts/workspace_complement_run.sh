#!/usr/bin/env bash
# Run the workspace suite without the ledger's known-failing tests.
#
# Invoked as:
#   scripts/workspace_complement_run.sh <target> <work-dir> <ledger> <log>
#
# It reads the ledger test paths into skip arguments, strips a trailing CR from
# every line (a Windows text redirect may deliver CRLF), and reuses
# workspace_full_run.sh for the capture, sidecar and the JSON array of the argc
# it executes.
# SKIP_PATHS_FILE overrides the generated paths file so a CRLF fixture can be
# exercised by the shell test.
set -euo pipefail

target=${1:?target}
work=${2:?work directory}
ledger=${3:?ledger}
log=${4:?log}
mkdir -p "$work"

repo_root=$(cd "$(dirname "$0")/.." && pwd)
python_bin=python3
command -v "$python_bin" >/dev/null 2>&1 || python_bin=python

paths_file=${SKIP_PATHS_FILE:-$work/skip-paths.txt}
if [ -z "${SKIP_PATHS_FILE:-}" ]; then
    case "$ledger" in
        /*) ledger_file=$ledger ;;
        *) ledger_file=$repo_root/$ledger ;;
    esac
    "$python_bin" -B "$repo_root/scripts/workspace_full.py" ledger-paths \
        --ledger "$ledger_file" > "$paths_file"
fi

skip_args=()
while IFS= read -r test_path || [ -n "$test_path" ]; do
    test_path=${test_path%$'\r'}
    test -n "$test_path" || continue
    skip_args+=(--skip "$test_path")
done < "$paths_file"

bash --noprofile --norc -e -o pipefail "$repo_root/scripts/workspace_full_run.sh" \
    "$target" "$log" "$work" \
    --exit-name complement.exit --evidence-name complement.evidence \
    --argv-json "$work/complement.argv.json" \
    -- --exact "${skip_args[@]}"
