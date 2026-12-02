#!/bin/sh
# Mutation check of the differential index tests: every mutant must make the tests fail.
#   mutants.sh <repository> <scratch>      (Linux; needs cargo)
set -eu
root="$1"; scratch="$2"
rm -rf "$scratch"; mkdir -p "$scratch/tools"
cp -r "$root/tools/llog-scan-rust" "$scratch/tools/"; cp -r "$root/tests" "$scratch/"
cd "$scratch/tools/llog-scan-rust"
mutant() { # name file old new; ONLY="a b" runs just those
  case " ${ONLY:-$1} " in *" $1 "*) ;; *) return 0 ;; esac
  cp "$2" "$scratch/original"
  python3 - "$2" "$3" "$4" <<'P'
import sys
path, old, new = sys.argv[1:]
text = open(path).read()
assert text.count(old) >= 1, old
open(path, "w").write(text.replace(old, new, 1))
P
  if cargo test --locked --release --features server-pilot --lib --test block_index --test crash >"$scratch/log" 2>&1; then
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
mutant range-off-by-one $S "Side::Above => attribute.max >= value," "Side::Above => attribute.max > value,"
mutant or-prunes-like-and $Q "reason = Some(part.rules_out(block)?);" "reason = reason.or(part.rules_out(block));"
mutant negation-prunes $Q "Self::Compare(field, op, value) => block.rules_out(field, *op, value)," "Self::Not(part) => part.rules_out(block), Self::Compare(field, op, value) => block.rules_out(field, *op, value),"
mutant trace-case $Q "let lower = value.text().to_ascii_lowercase();
                let key" "let lower = value.text().to_owned();
                let key"
mutant foreign-accepted $S "|| data[28..36] != segment.created.to_le_bytes()" ""
mutant nan-in-range $S "*kinds |= OTHER;" ""
mutant uuid-text $S "(kinds & UUID != 0" "(false"
mutant zero-sign $S "(value + 0.0)" "value"
mutant text-in-range $S "attribute.kinds & (TEXT | UUID | OTHER) == 0" "true"
M=src/server/store/mod.rs
mutant flush-forgets-later-appends $M "active.dirty = active.segment.length != flush.segment.length;" "active.dirty = false;"
mutant flush-publishes-unsynced $M "publish(&self.catalog, &flush.segment, flush.last);" "publish(&self.catalog, &active.segment, self.last);"
C=src/server/contextual.rs
mutant inherit-ignores-context $C "previous.2 == Some((context, links))" "previous.2.is_some_and(|p| p.1 == links)"
mutant shape-any-order $C "field.name() == name &&" ""
mutant dictionary-off-by-one $C "var(&mut self.out, u64::from(index) + 1);" "var(&mut self.out, u64::from(index));"
R=src/server/store/recovery.rs; L=src/server/local_index.rs
mutant index-repeats-after-kill $L ".checked_add(extra)" ".checked_add(0)"
mutant cursors-ignored-at-open $R "covered.then_some(segment)" "Some(segment)"
mutant corruption-taken-for-torn-tail $R "is_some_and(|payload| crc32fast::hash(payload) == frame.crc)" "is_some_and(|_| false)"
mutant torn-header-stops-the-store $M "&& discard_unstarted(newest)?" "&& false"
mutant torn-frame-stops-the-store $R "Err(error) if recovering && footer.is_none() => {" "Err(error) if false && recovering && footer.is_none() => {"
mutant checkpoint-cursors-dropped $M "*cursor = (*cursor).max(through);" "let _ = (cursor, through);"
mutant tail-not-preserved $R "set_aside(path, &mut input, segment.length, length)?;" ""
mutant resume-forgets-schemas-and-contexts $M "context_refs
                .entry((context.parent, context.fields.clone()))
                .or_insert(i + 1);" "let _ = (&mut context_refs, i, context);"
mutant resume-forgets-ids $M "link_keys: scanned.link_keys," "link_keys: HashSet::new(),"
mutant resume-forgets-index $M "index: scanned.index," "index: sidecar::Builder::default(),"
mutant resume-continues-lost-footer $M "&& !history.sealed.contains(&segment_id(path).unwrap()) =>" "=>"
mutant resume-writes-over-the-end $M "file.seek(SeekFrom::Start(segment.length))?;
        let mut schema_refs" "file.seek(SeekFrom::Start(segment.length - 1))?;
        let mut schema_refs"
mutant resume-keeps-torn-tail $R "|| access == SegmentAccess::Resume && segment.length < length" ""
mutant pause-never-seals $M "if active.segment.length < PAUSE_BYTES" "if active.segment.length < u64::MAX"
mutant verify-hides-lost-footer $M "!newest.sealed && !newest.torn && !self.sealed.contains(&newest.id)" "!newest.sealed && !newest.torn"
W=src/server/wire.rs; X=src/server/store/rewrite.rs
mutant copy-drops-record-flags $W "OBSERVED | MONOTONIC | EVENT_ID | EVENT_NAME | BODY | EXCEPTION | FLAGS;" "OBSERVED | MONOTONIC | EVENT_ID | EVENT_NAME | BODY | EXCEPTION;"
mutant copy-wrong-text $W "let text = dict
                .and_then(|dict| dict.get(bytes.var().ok()? as usize))" "let text = dict
                .and_then(|dict| dict.get(bytes.var().ok()? as usize).and(dict.first()))"
mutant copy-drops-inner-exceptions $W "let inner = bytes.count(2, 64)?;
    var(out, inner as u64);" "let inner = bytes.count(2, 64)?.min(0);
    var(out, inner as u64);"
mutant merge-mixes-contexts $X "moved.contexts.insert(reference, new);" "moved.contexts.insert(reference, 1);"
mutant merge-stale-reference $X "let mut moved = Moved::default();" "let mut moved = Moved::default(); moved.contexts.insert(3, 2);"
mutant merge-forgets-last-block $X "    output.flush()?;
    let Output {" "    let Output {"
mutant comparison-skipped $X "if actual.finalize() != expected.finalize() {" "if false {"
mutant compacted-forgotten $M "segment.compacted = history.compacted.contains(&segment.id);" "segment.compacted = false;"
mutant fragmented-ignored $M "!self.compacted && blocks >= 8" "false && blocks >= 8"
mutant erased-context-kept $X "    if reference == 0 {
            return 0;
        }
        if let Some(&known) = moved.contexts.get(&reference) {" "    for i in self.segment.contexts.len()..source.contexts.len() {
            let mut context = source.contexts[i].clone();
            context.parent = context.parent.min(i);
            self.segment.contexts.push(context);
        }
        if reference == 0 {
            return 0;
        }
        if let Some(&known) = moved.contexts.get(&reference) {"
E=src/server/store/encoding.rs
mutant catalog-copy-uncompressed $E "let compressed = if catalog.len() > 64 {" "let compressed = if false {"
mutant catalog-copy-wrong-marker $E "let mut catalog_meta = vec![u8::from(compressed.is_some())];" "let mut catalog_meta = vec![0];"
