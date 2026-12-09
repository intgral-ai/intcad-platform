#!/usr/bin/env bash
# Exercise workspace_full_run.sh under the exact GitHub bash semantics
# (--noprofile --norc -e -o pipefail) with a stand-in cargo.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
run="$here/workspace_full_run.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin"

cat > "$tmp/bin/cargo" <<'CARGO'
#!/usr/bin/env bash
printf 'stand-in cargo: %s\n' "$*"
if [ "${FAKE_EXIT:-0}" -ne 0 ]; then
    printf 'fake failure before tests\n'
    exit "${FAKE_EXIT}"
fi
cat <<'LOG'
     Running unittests src/lib.rs (/runner-target/ci/deps/fake-0123456789abcdef)
running 2 tests
test fake::one ... ok
test fake::two ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s

   Doc-tests fake
running 1 test
test src/lib.rs - example (line 1) ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
LOG
CARGO
chmod +x "$tmp/bin/cargo"

hash_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d' ' -f1
    else
        shasum -a 256 "$1" | cut -d' ' -f1
    fi
}

# check <name> <work> <log> <cargo-exit> <marker> [exit-name] [evidence-name]
check() {
    local name=$1 work=$2 log=$3 cargo_exit=$4 marker=$5
    local exit_name=${6:-cargo.exit} evidence_name=${7:-log.evidence}
    test -f "$work/$exit_name" || { echo "FAIL $name: no $exit_name"; exit 1; }
    test "$(cat "$work/$exit_name")" = "$cargo_exit" || {
        echo "FAIL $name: $exit_name $(cat "$work/$exit_name") != $cargo_exit"
        exit 1
    }
    test -f "$work/$evidence_name" || { echo "FAIL $name: no $evidence_name"; exit 1; }
    test "$(sed -n 's/^bytes=//p' "$work/$evidence_name")" = "$(wc -c < "$log" | tr -d ' ')" || {
        echo "FAIL $name: byte count differs"
        exit 1
    }
    test "$(sed -n 's/^sha256=//p' "$work/$evidence_name")" = "$(hash_of "$log")" || {
        echo "FAIL $name: sha256 differs"
        exit 1
    }
    test "$(sed -n 's/^cargo_exit=//p' "$work/$evidence_name")" = "$cargo_exit" || {
        echo "FAIL $name: evidence cargo_exit differs"
        exit 1
    }
    grep -Fxq "$marker" "$log" || { echo "FAIL $name: missing marker $marker"; exit 1; }
    test "$(tail -n 1 "$log")" = "$marker" || {
        echo "FAIL $name: marker is not the last line"
        exit 1
    }
}

# Command-line names the runner should have used, derived from its arguments.
runner_names() {
    exit_name=cargo.exit
    evidence_name=log.evidence
    local args=("$@")
    local index
    for ((index = 0; index < ${#args[@]}; index++)); do
        case "${args[$index]}" in
            --exit-name) exit_name=${args[$((index + 1))]} ;;
            --evidence-name) evidence_name=${args[$((index + 1))]} ;;
        esac
    done
    printf '%s %s\n' "$exit_name" "$evidence_name"
}

run_case() {
    local name=$1 fake_exit=$2 expected_rc=$3 expected_cargo=$4 expected_marker=$5
    shift 5
    local root="$tmp/$name"
    mkdir -p "$root/work"
    local names
    names=$(runner_names "$@")
    local exit_name=${names%% *} evidence_name=${names##* }
    set +e
    PATH="$tmp/bin:$PATH" HEAD_SHA=0123456789abcdef0123456789abcdef01234567 \
        FAKE_EXIT="$fake_exit" \
        bash --noprofile --norc -e -o pipefail "$run" \
        x86_64-unknown-linux-gnu "$root/workspace-full.log" "$root/work" "$@"
    local rc=$?
    set -e
    test "$rc" = "$expected_rc" || {
        echo "FAIL $name: runner exit $rc != $expected_rc"
        exit 1
    }
    check "$name" "$root/work" "$root/workspace-full.log" \
        "$expected_cargo" "$expected_marker" "$exit_name" "$evidence_name"
    echo "PASS $name (runner exit $rc)"
}

run_case success 0 0 0 "workspace-full-complete cargo_exit=0 tee_exit=0"
run_case cargo_101 101 1 101 "workspace-full-complete cargo_exit=101 tee_exit=0"
# The unfiltered step records a known-failing 101 and lets evaluate decide.
run_case cargo_101_allowed 101 0 101 "workspace-full-complete cargo_exit=101 tee_exit=0" --allow-cargo-failure
# The complement step uses its own evidence names and extra Cargo arguments.
complement_marker="workspace-full-complete cargo_exit=0 tee_exit=0"
complement_args=(--exit-name complement.exit --evidence-name complement.evidence
    --argv-json "$tmp/complement_ok/complement.argv.json"
    -- --exact --skip fake::one)
run_case complement_ok 0 0 0 "$complement_marker" "${complement_args[@]}"
grep -Fxq 'command=cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu --workspace --no-fail-fast -- --exact --skip fake::one' \
    "$tmp/complement_ok/workspace-full.log" || {
    echo "FAIL complement_ok: complement command header differs"
    exit 1
}
python3 - "$tmp/complement_ok/complement.argv.json" <<'PY'
import json
import sys
with open(sys.argv[1], encoding="utf-8") as stream:
    actual = json.load(stream)
expected = ["cargo", "test", "--locked", "--offline", "--profile", "ci",
            "--target", "x86_64-unknown-linux-gnu", "--workspace",
            "--no-fail-fast", "--", "--exact", "--skip", "fake::one"]
if actual != expected:
    raise SystemExit(f"FAIL complement_ok argv: {actual!r}")
PY

mkdir -p "$tmp/tee-bin"
cat > "$tmp/tee-bin/tee" <<'TEE'
#!/usr/bin/env bash
cat >/dev/null
exit 1
TEE
chmod +x "$tmp/tee-bin/tee"
tee_root="$tmp/tee_failed"
mkdir -p "$tee_root/work"
set +e
PATH="$tmp/tee-bin:$tmp/bin:$PATH" HEAD_SHA=0123456789abcdef0123456789abcdef01234567 \
    FAKE_EXIT=0 bash --noprofile --norc -e -o pipefail "$run" \
    x86_64-unknown-linux-gnu "$tee_root/workspace-full.log" "$tee_root/work"
tee_rc=$?
set -e
test "$tee_rc" != "0" || { echo "FAIL tee_failed: step unexpectedly succeeded"; exit 1; }
test "$(cat "$tee_root/work/cargo.exit")" = "0" || { echo "FAIL tee_failed: cargo exit not 0"; exit 1; }
test "$(sed -n 's/^tee_exit=//p' "$tee_root/work/log.evidence")" = "1" || {
    echo "FAIL tee_failed: recorded tee_exit is not 1"
    exit 1
}
grep -Fxq "workspace-full-complete cargo_exit=0 tee_exit=1" "$tee_root/workspace-full.log" || {
    echo "FAIL tee_failed: marker does not record tee_exit=1"
    exit 1
}
echo "PASS tee_failed (runner exit $tee_rc, cargo exit 0, tee exit 1)"

# A failed tee must fail the complement step even with --allow-cargo-failure.
tee_complement="$tmp/tee_complement"
mkdir -p "$tee_complement/work"
set +e
PATH="$tmp/tee-bin:$tmp/bin:$PATH" HEAD_SHA=0123456789abcdef0123456789abcdef01234567 \
    FAKE_EXIT=0 bash --noprofile --norc -e -o pipefail "$run" \
    x86_64-unknown-linux-gnu "$tee_complement/complement.log" "$tee_complement/work" \
    --exit-name complement.exit --evidence-name complement.evidence \
    --allow-cargo-failure -- --exact --skip fake::one
tee_complement_rc=$?
set -e
test "$tee_complement_rc" != "0" || {
    echo "FAIL tee_complement: step unexpectedly succeeded"
    exit 1
}
test "$(cat "$tee_complement/work/complement.exit")" = "0" || {
    echo "FAIL tee_complement: complement.exit differs"
    exit 1
}
test "$(sed -n 's/^tee_exit=//p' "$tee_complement/work/complement.evidence")" = "1" || {
    echo "FAIL tee_complement: recorded tee_exit is not 1"
    exit 1
}
grep -Fxq "workspace-full-complete cargo_exit=0 tee_exit=1" "$tee_complement/complement.log" || {
    echo "FAIL tee_complement: marker does not record tee_exit=1"
    exit 1
}
echo "PASS tee_complement (runner exit $tee_complement_rc, tee exit 1)"

evidence_root="$tmp/evidence_failed"
mkdir -p "$evidence_root/work/log.evidence"
set +e
PATH="$tmp/bin:$PATH" HEAD_SHA=0123456789abcdef0123456789abcdef01234567 \
    FAKE_EXIT=0 bash --noprofile --norc -e -o pipefail "$run" \
    x86_64-unknown-linux-gnu "$evidence_root/workspace-full.log" "$evidence_root/work"
evidence_rc=$?
set -e
test "$evidence_rc" != "0" || { echo "FAIL evidence_failed: step unexpectedly succeeded"; exit 1; }
test "$(cat "$evidence_root/work/cargo.exit")" = "0" || { echo "FAIL evidence_failed: cargo.exit differs"; exit 1; }
test "$(tail -n 1 "$evidence_root/workspace-full.log")" = "workspace-full-complete cargo_exit=0 tee_exit=0" || {
    echo "FAIL evidence_failed: marker is missing"
    exit 1
}
echo "PASS evidence_failed (runner exit $evidence_rc, marker and cargo.exit persisted)"

evidence_complement="$tmp/evidence_complement"
mkdir -p "$evidence_complement/work/complement.evidence"
set +e
PATH="$tmp/bin:$PATH" HEAD_SHA=0123456789abcdef0123456789abcdef01234567 \
    FAKE_EXIT=0 bash --noprofile --norc -e -o pipefail "$run" \
    x86_64-unknown-linux-gnu "$evidence_complement/complement.log" "$evidence_complement/work" \
    --exit-name complement.exit --evidence-name complement.evidence \
    -- --exact --skip fake::one
evidence_complement_rc=$?
set -e
test "$evidence_complement_rc" != "0" || {
    echo "FAIL evidence_complement: step unexpectedly succeeded"
    exit 1
}
test "$(cat "$evidence_complement/work/complement.exit")" = "0" || {
    echo "FAIL evidence_complement: complement.exit differs"
    exit 1
}
echo "PASS evidence_complement (runner exit $evidence_complement_rc, marker and complement.exit persisted)"

echo "workspace_full_run.sh checks passed"
