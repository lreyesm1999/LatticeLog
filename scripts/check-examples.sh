#!/usr/bin/env sh
# Runs the commands the README and docs/guides/getting-started.md show, against a fresh folder, and fails if any of
# them fails or prints something other than what the docs promise. CI runs it after the build; run it locally with
#   cargo build --release --features server-pilot --manifest-path tools/llog-scan-rust/Cargo.toml
#   sh scripts/check-examples.sh [work-dir] [path/to/latticelog]
set -eu

root="$(cd "$(dirname "$0")/.." && pwd)"
work="${1:-$(mktemp -d)}"
exe="${2:-${LATTICELOG_CLI:-$root/tools/llog-scan-rust/target/release/latticelog}}"
exe="$(cd "$(dirname "$exe")" && pwd)/$(basename "$exe")"
mkdir -p "$work"
cd "$work"
echo "working in $work with $exe"

cli() { "$exe" "$@"; }
expect() { # expect <text> <file>: the docs show this text, so the command must print it
  if ! grep -q -- "$1" "$2"; then echo "expected '$1' in the output:"; cat "$2"; exit 1; fi
}

echo "== getting started: demo workload with an injected incident"
rm -rf demo-store
cli demo demo-store > demo.txt
cat demo.txt
expect "wrote 8042 records" demo.txt
expect "incident trace: " demo.txt

cli errors demo-store --top 3 --format json > errors.json
expect '"exhaustive":"yes"' errors.json
expect '"event":"order.failed"' errors.json
expect '"exception_type":"TimeoutError"' errors.json

cli query demo-store --where "level >= ERROR" --limit 3 --explain > query.txt 2>&1   # --explain writes to stderr
expect "Prune by time and sequence ranges" query.txt
expect "inventory.stock.timeout" query.txt

cli stats demo-store --by event > stats.txt 2>&1
expect "order.received  2000" stats.txt
expect "order.failed  5" stats.txt

# The first order.failed record (keys are sorted, so first_ref follows the event name inside its group).
ref="$(grep -o '"event":"order.failed"[^}]*"first_ref":"llog://[0-9a-f]*/e/[0-9]*' errors.json | grep -o 'llog://.*' | head -n 1)"
cli event demo-store "$ref" --format json > event.json
expect '"type":"TimeoutError"' event.json

trace="$(grep '^incident trace: ' demo.txt | cut -d' ' -f3)"
cli trace demo-store --trace-id "$trace" --format markdown > trace.md
expect "inventory.stock.timeout" trace.md
expect "| exhaustive | yes |" trace.md

cli context demo-store --where "level >= WARN" --budget-bytes 16000 --format json > context.json
expect '"truncated":true' context.json

cli verify demo-store

echo "== export round trip"
cli export demo-store --format llog-jsonl --output demo.jsonl
test "$(grep -c '"type":"record"' demo.jsonl)" -eq 8042

echo "all documented examples passed"
