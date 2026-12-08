# Reproduces the tests and the golden-file checks (two independent readers: the native engine and tools/pyllog).
# The .NET lab and benchmarks that produced reports/ were removed with the .NET code; they are in the git history
# (the last commit that has them is c59fa10).
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
cargo --version
cargo test --locked --release --features server-pilot,encryption --manifest-path tools/llog-scan-rust/Cargo.toml
if ($LASTEXITCODE -ne 0) { throw 'tests failed' }
python -I tools/pyllog/llog.py verify-golden tests/GoldenFiles/v0.1 tests/GoldenFiles/v0.2 tests/GoldenFiles/v0.3
if ($LASTEXITCODE -ne 0) { throw 'independent reader failed' }
python -m unittest discover -s sdks/python/tests
if ($LASTEXITCODE -ne 0) { throw 'Python SDK tests failed' }
cargo build --locked --release --features server-pilot,encryption --bins --manifest-path tools/llog-scan-rust/Cargo.toml
if ($LASTEXITCODE -ne 0) { throw 'build failed' }
$target = if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'release' } else { 'tools/llog-scan-rust/target/release' }
python -I tests/sdk/interop.py --server (Join-Path $target 'latticelog-server.exe') --cli (Join-Path $target 'latticelog.exe')
if ($LASTEXITCODE -ne 0) { throw 'SDK interop checks failed' }
