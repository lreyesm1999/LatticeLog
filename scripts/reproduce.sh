#!/usr/bin/env bash
# Reproduces the tests and the golden-file checks (two independent readers: the native engine and tools/pyllog).
# The .NET lab and benchmarks that produced reports/ were removed with the .NET code; they are in the git history
# (the last commit that has them is c59fa10).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo --version
cargo test --locked --release --features server-pilot,encryption --manifest-path tools/llog-scan-rust/Cargo.toml
python3 -I tools/pyllog/llog.py verify-golden tests/GoldenFiles/v0.1 tests/GoldenFiles/v0.2 tests/GoldenFiles/v0.3
python3 -m unittest discover -s sdks/python/tests
cargo build --locked --release --features server-pilot,encryption --bins --manifest-path tools/llog-scan-rust/Cargo.toml
target="${CARGO_TARGET_DIR:-tools/llog-scan-rust/target}/release"
sh scripts/check-examples.sh "$(mktemp -d)" "$target/latticelog"
python3 -I tests/sdk/interop.py --server "$target/latticelog-server" --cli "$target/latticelog"
