#!/bin/bash
set -euo pipefail
umask 077

stage=$1
fixture=scripts/cache-fixture
test -d "$stage" && test ! -L "$stage"
test "$(getconf GNU_LIBC_VERSION)" = 'glibc 2.35'
test "$(uname -m)" = x86_64
mkdir "$stage"/{fixture,cargo,cache,target,output,controls,fetch-home}

rustup toolchain install 1.99.1 --profile minimal
toolchain=$(dirname "$(dirname "$(rustup which --toolchain 1.99.1 rustc)")")
cp -a --reflink=auto "$toolchain" "$stage/tools"
cp -a "$fixture"/{Cargo.toml,Cargo.lock,src} "$stage/fixture/"
cp -a "$fixture"/{rustc-wrapper,build-prewarm.sh} "$stage/controls/"

archive="$stage/sccache.tar.gz"
curl --fail --silent --show-error --location --proto '=https' --max-time 60 \
  -o "$archive" \
  https://github.com/mozilla/sccache/releases/download/v0.18.0/sccache-v0.18.0-x86_64-unknown-linux-musl.tar.gz
echo "45f1447fbe231e3037bde351ef70677dd212216c8d62ae7ca409fecc4d6acc89  $archive" | sha256sum --strict -c
tar -xOf "$archive" sccache-v0.18.0-x86_64-unknown-linux-musl/sccache > "$stage/controls/sccache"
chmod 500 "$stage/controls/sccache"
test "$("$stage/controls/sccache" --version)" = 'sccache 0.18.0'

# Prefetch only: no compilation, runner command files, credentials, or user
# Cargo/Git configuration. The actual build uses a read-only Cargo snapshot.
cd "$stage/fixture"
env -i PATH=/usr/bin:/bin HOME="$stage/fetch-home" GIT_CONFIG_NOSYSTEM=1 \
  GIT_TERMINAL_PROMPT=0 CARGO_HOME="$stage/cargo" CARGO_NET_OFFLINE=false \
  RUSTC="$stage/tools/bin/rustc" "$stage/tools/bin/cargo" \
  fetch --locked --target x86_64-unknown-linux-gnu >"$stage/fetch.log" 2>&1
