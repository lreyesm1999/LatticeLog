#!/bin/sh
# Mutation check of the differential index tests: every mutant must make tests/block_index.rs fail.
#   mutants.sh <repository> <scratch>      (Linux; needs cargo)
set -eu
root="$1"; scratch="$2"
rm -rf "$scratch"; mkdir -p "$scratch/tools"
cp -r "$root/tools/llog-scan-rust" "$scratch/tools/"; cp -r "$root/tests" "$scratch/"
cd "$scratch/tools/llog-scan-rust"
mutant() { # name file python-expression
  cp "$2" "$scratch/original"
  python3 - "$2" "$3" "$4" <<'P'
import sys
path, old, new = sys.argv[1:]
text = open(path).read()
assert text.count(old) >= 1, old
open(path, "w").write(text.replace(old, new, 1))
P
  if cargo test --locked --release --features server-pilot --test block_index >"$scratch/log" 2>&1; then
    echo "SURVIVED $1"
  elif grep -q "test result: FAILED" "$scratch/log"; then
    echo "killed   $1"
  else
    echo "BUILD?   $1"; tail -5 "$scratch/log"
  fi
  cp "$scratch/original" "$2"
}
S=src/server/store/sidecar.rs; Q=src/server/query.rs
mutant number-against-text $S "number || text(written)" "number"
mutant ignore-opaque-kinds $S "if kinds & OTHER != 0 {" "if false {"
mutant no-widening $S "value.abs() < 9_007_199_254_740_992.0" "true"
mutant or-prunes-like-and $Q "reason = Some(part.rules_out(block)?);" "reason = reason.or(part.rules_out(block));"
mutant negation-prunes $Q "Self::Compare(field, op, value) => block.rules_out(field, *op, value)," "Self::Not(part) => part.rules_out(block), Self::Compare(field, op, value) => block.rules_out(field, *op, value),"
mutant trace-case $Q "let lower = value.text().to_ascii_lowercase();
                let key" "let lower = value.text().to_owned();
                let key"
mutant stale-accepted $S "|| data[28..32] != segment.footer_crc.to_le_bytes()" ""
mutant nan-in-range $S "*kinds |= OTHER;" ""
mutant uuid-text $S "kinds & UUID != 0" "false"
