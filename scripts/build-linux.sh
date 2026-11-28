#!/usr/bin/env sh
# Builds the Linux x64 `latticelog` for release inside Debian 12 (glibc 2.36, OpenSSL 3), so the executable runs on
# Debian 12, Ubuntu 22.04 and newer without "GLIBC_2.xx not found" errors or warnings. A build on the runner itself
# would require the runner's newer glibc. Then checks the result in a bare Debian 12 image: it must start and print
# nothing on stderr.
#   sh scripts/build-linux.sh <output-file>          (LATTICELOG_VERSION, when set, becomes the reported version)
# Needs docker. Used by the release workflow and by CI (the `native` job), so a regression shows before a release.
set -eu
out="$1"
root="$(cd "$(dirname "$0")/.." && pwd)"
image=rust:1.100-slim-bookworm

docker run --rm -v "$root:/w" -w /w -e LATTICELOG_VERSION="${LATTICELOG_VERSION:-}" \
  -e CARGO_TARGET_DIR=/w/tools/llog-scan-rust/target-linux "$image" sh -c '
    set -e
    apt-get update -qq && apt-get install -y -qq --no-install-recommends libssl-dev pkg-config >/dev/null
    [ -n "$LATTICELOG_VERSION" ] || unset LATTICELOG_VERSION
    cargo build --locked --release --features server-pilot --bin latticelog --manifest-path tools/llog-scan-rust/Cargo.toml
    chown -R '"$(id -u):$(id -g)"' tools/llog-scan-rust/target-linux'
mkdir -p "$(dirname "$out")"
cp "$root/tools/llog-scan-rust/target-linux/release/latticelog" "$out"

# The baseline check: a bare Debian 12 with only OpenSSL added. The executable's stderr must stay empty.
dir="$(cd "$(dirname "$out")" && pwd)"
name="$(basename "$out")"
docker pull -q debian:bookworm-slim >/dev/null
errors="$(mktemp)"
version="$(docker run --rm -v "$dir:/r:ro" debian:bookworm-slim sh -c   "apt-get update -qq >/dev/null 2>&1 && apt-get install -y -qq libssl3 >/dev/null 2>&1; /r/$name --version" 2>"$errors")"
if [ -s "$errors" ] || [ -z "$version" ]; then
  echo "$name does not run cleanly on Debian 12:" >&2
  cat "$errors" >&2
  rm -f "$errors"
  exit 1
fi
rm -f "$errors"
echo "$name runs cleanly on Debian 12 (glibc 2.36): $version"
