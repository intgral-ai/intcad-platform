#!/usr/bin/env bash
# Exercise workspace_complement_run.sh, including a CRLF skip-paths fixture
# and the exact JSON argv handed to cargo.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
run="$here/workspace_complement_run.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin"

cat > "$tmp/bin/cargo" <<'CARGO'
#!/usr/bin/env bash
for argument in "$@"; do
    printf 'cargo-arg=%s\n' "$argument" >> "$ARGV_LOG"
done
exit 0
CARGO
chmod +x "$tmp/bin/cargo"

assert_argv() {
    local file=$1
    shift
    python3 - "$file" "$@" <<'PY'
import json
import sys
path = sys.argv[1]
expected = sys.argv[2:]
with open(path, encoding="utf-8") as stream:
    actual = json.load(stream)
if actual != expected:
    raise SystemExit(f"FAIL argv: {actual!r} != {expected!r}")
PY
}

# A CRLF fixture must be stripped to bare arguments, and the JSON argv must be
# the full array the runner executes, including --exact.
crlf="$tmp/crlf"
mkdir -p "$crlf/work"
printf 'alpha\r\nbeta\r\n' > "$crlf/paths.txt"
PATH="$tmp/bin:$PATH" HEAD_SHA=0123456789abcdef0123456789abcdef01234567 \
    ARGV_LOG="$crlf/cargo.args" SKIP_PATHS_FILE="$crlf/paths.txt" \
    bash --noprofile --norc -e -o pipefail "$run" \
    x86_64-unknown-linux-gnu "$crlf/work" tests/KNOWN_FAILING_TESTS "$crlf/work/complement.log"
assert_argv "$crlf/work/complement.argv.json" \
    cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu \
    --workspace --no-fail-fast -- --exact --skip alpha --skip beta
grep -Fxq 'command=cargo test --locked --offline --profile ci --target x86_64-unknown-linux-gnu --workspace --no-fail-fast -- --exact --skip alpha --skip beta' \
    "$crlf/work/complement.log" || {
    echo "FAIL crlf: complement command header differs"
    exit 1
}
grep -Fxq 'cargo-arg=alpha' "$crlf/cargo.args" || {
    echo "FAIL crlf: cargo did not receive alpha exactly"
    exit 1
}
grep -Fxq 'cargo-arg=beta' "$crlf/cargo.args" || {
    echo "FAIL crlf: cargo did not receive beta exactly"
    exit 1
}
if grep -q $'\r' "$crlf/work/complement.argv.json" "$crlf/cargo.args"; then
    echo "FAIL crlf: CR survived"
    exit 1
fi
echo "PASS crlf (full JSON argv, alpha and beta without CR)"

# The generated ledger paths must also be LF-only and produce the full argv.
generated="$tmp/generated"
mkdir -p "$generated/work"
PATH="$tmp/bin:$PATH" HEAD_SHA=0123456789abcdef0123456789abcdef01234567 \
    ARGV_LOG="$generated/cargo.args" \
    bash --noprofile --norc -e -o pipefail "$run" \
    x86_64-unknown-linux-gnu "$generated/work" tests/KNOWN_FAILING_TESTS "$generated/work/complement.log"
if grep -q $'\r' "$generated/work/skip-paths.txt"; then
    echo "FAIL generated: ledger-paths wrote CR"
    exit 1
fi
python3 - "$generated/work/complement.argv.json" "$generated/work/skip-paths.txt" <<'PY'
import json
import sys
argv_path, paths_path = sys.argv[1], sys.argv[2]
with open(argv_path, encoding="utf-8") as stream:
    actual = json.load(stream)
with open(paths_path, encoding="utf-8") as stream:
    paths = [line for line in stream.read().splitlines() if line]
expected = ["cargo", "test", "--locked", "--offline", "--profile", "ci",
            "--target", "x86_64-unknown-linux-gnu", "--workspace",
            "--no-fail-fast", "--", "--exact"]
for path in paths:
    expected.extend(["--skip", path])
if actual != expected:
    raise SystemExit(f"FAIL generated argv: {actual!r} != {expected!r}")
if len(paths) != 4:
    raise SystemExit(f"FAIL generated paths: {len(paths)}")
PY
echo "PASS generated (ledger-paths and full JSON argv are LF-only)"

echo "workspace_complement_run.sh checks passed"
