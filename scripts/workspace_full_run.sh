#!/usr/bin/env bash
# Run one workspace suite and write completion evidence.
#
# Invoked as: bash --noprofile --norc -e -o pipefail
#   scripts/workspace_full_run.sh <target> <log> <work-dir> [options]
#
# The unfiltered run uses the defaults. The known-failing complement run passes
# its own exit/evidence names and the extra Cargo test arguments after --:
#   ... <target> <log> <work-dir> \
#       --exit-name complement.exit --evidence-name complement.evidence \
#       --argv-json complement.argv.json --allow-cargo-failure \
#       -- --exact --skip <test> ...
#
# The caller's -e is deliberately suspended only around the cargo pipeline so
# that cargo's real status and tee's status can be captured before the marker
# and sidecar are written. With --allow-cargo-failure, a non-zero cargo status
# is recorded for the following evaluate step instead of failing this step; a
# failed tee always fails this step.
set -euo pipefail

target=${1:?target}
log=${2:?log}
work=${3:?work directory}
shift 3
exit_name=cargo.exit
evidence_name=log.evidence
argv_json=
allow_cargo_failure=0
extra=()
while [ "$#" -gt 0 ]; do
    case "$1" in
        --exit-name)
            exit_name=${2:?exit name}
            shift 2
            ;;
        --evidence-name)
            evidence_name=${2:?evidence name}
            shift 2
            ;;
        --argv-json)
            argv_json=${2:?argv json}
            shift 2
            ;;
        --allow-cargo-failure)
            allow_cargo_failure=1
            shift
            ;;
        --)
            shift
            extra=("$@")
            break
            ;;
        *)
            echo "workspace_full_run.sh: unknown argument: $1" >&2
            exit 2
            ;;
    esac
done
: "${HEAD_SHA:?HEAD_SHA}"

mkdir -p "$work"
command=(cargo test --locked --offline --profile ci --target "$target" --workspace --no-fail-fast)
if (( ${#extra[@]} > 0 )); then
    command+=("--" "${extra[@]}")
fi

# Record the exact argv from the same array that is executed, as JSON.
if [ -n "$argv_json" ]; then
    python_bin=python3
    command -v "$python_bin" >/dev/null 2>&1 || python_bin=python
    "$python_bin" -c 'import json, sys
print(json.dumps(sys.argv[1:]))' "${command[@]}" > "$argv_json"
fi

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

printf '%s\n' "$cargo_rc" > "$work/$exit_name"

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
} > "$work/$evidence_name"

if (( tee_rc != 0 )); then
    exit 1
fi
if (( cargo_rc != 0 )) && [ "$allow_cargo_failure" -ne 1 ]; then
    exit 1
fi
