//! Compaction and erasure: the records that remain are the same ones, in fewer blocks.
use super::{
    exchange, hex,
    query::Predicate,
    store::{
        CLASSIC_INGEST, LOSE_A_RECORD, Segment, Snapshot, Store, StoreOptions, compaction_groups,
        plan_compaction, sidecar, stage_rewrite,
    },
    wire::Batch,
};
use flate2::{Compression, read::DeflateDecoder};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

const TARGET: u64 = 256 * 1024 * 1024;

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let mut suffix = [0; 8];
        getrandom::fill(&mut suffix).unwrap();
        let path = std::env::temp_dir().join(format!("latticelog-rewrite-{}", hex(&suffix)));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn open(&self) -> Store {
        Store::open(&self.0, StoreOptions::PLAIN).unwrap()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn line(value: Value) -> String {
    value.to_string() + "\n"
}

/// `count` records that together use every field and value kind, each in a context of its own.
fn records(first: u64, count: u64) -> String {
    let mut out = line(json!({"type": "header", "format": "latticelog.jsonl", "version": 1}));
    out += &line(
        json!({"type": "schema", "ref": 1, "id": 7, "name": "order.placed", "version": 2, "severity_number": 9,
        "template": "order {order}", "fields": [{"name": "order", "kind": "Int64"}, {"name": "note", "kind": "String"}]}),
    );
    out += &line(
        json!({"type": "context", "ref": 1, "kind": "Resource", "attributes": [["service.name", "shop"]]}),
    );
    for seq in first..first + count {
        let context = seq + 1;
        out += &line(
            json!({"type": "context", "ref": context, "parent": 1, "kind": "Request", "name": "checkout",
            "attributes": [["user", format!("user-{seq}-private")]]}),
        );
        let mut record = json!({"type": "record", "seq": seq.to_string(), "severity_number": seq % 25,
            "time": format!("2026-01-01T00:{:02}:{:02}.000000007Z", seq / 60 % 60, seq % 60), "context": context,
            "observed_time": "2026-01-01T09:00:00.000000001Z", "monotonic_ns": (seq * 3).to_string(),
            "trace_id": format!("{:032x}", seq / 3 + 1), "span_id": format!("{seq:016x}"), "trace_flags": seq % 2,
            "operation_id": format!("op-{}", seq / 4), "parent_operation_id": "root",
            "correlation_id": format!("corr-{}", seq / 5), "flags": seq % 8});
        if seq.is_multiple_of(3) {
            record["schema"] = json!(1);
            record["attributes"] = json!([["order", seq], ["note", format!("note {}", seq % 4)]]);
        } else {
            record["event"] = json!(format!("event.{}", seq % 5));
            record["event_id"] = json!(40 + seq % 5);
            record["body"] = json!({"$map": [["kind", "cart"], ["items", [1, "two", {"$u64": "18446744073709551615"}]]]});
            record["attributes"] = json!([["text", format!("value {}", seq % 6)], ["big", {"$u64": "9223372036854775809"}],
                ["float", -0.0], ["nan", {"$f64bits": "7ff8000000000001"}], ["when", {"$ts": "2026-01-01T00:00:00.000000000Z"}],
                ["took", {"$dur_ns": "5"}], ["id", {"$uuid": "0f0e0d0c-0b0a-4908-8706-050403020100"}], ["price", {"$dec": "-12.340"}],
                ["raw", {"$bytes": "AAEC"}], ["wide", {"$utf16le": "ANg="}], ["none", null], ["yes", true], ["text", "again"]]);
        }
        if seq.is_multiple_of(4) {
            record["exception"] = json!({"type": "OuterError", "message": format!("failed {seq}"), "stack": "at a\nat b",
                "inner": [{"type": "InnerError", "message": "cause"}]});
        }
        out += &line(record);
    }
    out
}

fn import(store: &mut Store, first: u64, count: u64) {
    exchange::import_canonical(&mut Cursor::new(records(first, count)), store).unwrap();
}

fn snapshot(store: &Store) -> Arc<Snapshot> {
    store.catalog.read().unwrap().clone()
}

/// Every record with its definitions in place of references.
fn exported(snapshot: &Snapshot) -> Vec<Value> {
    let mut export = exchange::Export::new(&"0".repeat(32)).unwrap();
    for segment in &snapshot.segments {
        super::store::visit_blocks(segment, |block| {
            for row in &block.rows {
                export.write(block, row, segment)?;
            }
            Ok(())
        })
        .unwrap();
    }
    let mut definitions: HashMap<(String, i64), Value> = HashMap::new();
    let mut records = Vec::new();
    for line in std::str::from_utf8(&export.content).unwrap().lines() {
        let mut value: Value = serde_json::from_str(line).unwrap();
        let kind = value["type"].as_str().unwrap().to_owned();
        let object = value.as_object_mut().unwrap();
        for (field, table) in [
            ("schema", "schema"),
            ("context", "context"),
            ("parent", "context"),
        ] {
            if let Some(reference) = object.get(field).and_then(Value::as_i64) {
                let definition = definitions[&(table.to_owned(), reference)].clone();
                object.insert(field.into(), definition);
            }
        }
        match kind.as_str() {
            "header" => {}
            "record" => records.push(value),
            _ => {
                let reference = object.remove("ref").unwrap().as_i64().unwrap();
                definitions.insert((kind, reference), value);
            }
        }
    }
    records
}

fn block_rows(segment: &Segment) -> Vec<u32> {
    segment
        .blocks
        .iter()
        .filter(|entry| entry.kind == 3)
        .map(|entry| entry.count)
        .collect()
}

/// Compacts every planned group; returns how many there were.
fn compact(store: &mut Store) -> usize {
    let groups = plan_compaction(&snapshot(store), TARGET).unwrap();
    for group in &groups {
        let plan = store.reserve_rewrite(group.clone()).unwrap();
        let stage = stage_rewrite(&plan, None, Compression::default()).unwrap();
        store.commit_rewrite(&plan, stage).unwrap();
    }
    groups.len()
}

/// What a reader of the files could find: every frame, decompressed, and the footer.
fn contents(path: &Path) -> Vec<u8> {
    let bytes = fs::read(path).unwrap();
    let mut out = Vec::new();
    let mut at = 40;
    while at + 24 <= bytes.len() - 20 {
        let length = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let payload = &bytes[at + 24..at + 24 + length];
        if bytes[at + 2] == 1 {
            DeflateDecoder::new(payload).read_to_end(&mut out).unwrap();
        } else {
            out.extend_from_slice(payload);
        }
        at += 24 + length;
    }
    out
}

fn contains(bytes: &[u8], text: &str) -> bool {
    bytes
        .windows(text.len())
        .any(|part| part == text.as_bytes())
}

#[test]
fn small_blocks_of_several_segments_become_one_with_the_same_records() {
    let dir = Dir::new();
    let mut store = dir.open();
    let mut next = 1;
    for count in [1, 2, 40, 1, 7, 300, 9, 1, 1] {
        import(&mut store, next, count);
        next += count;
        if next % 2 == 0 {
            store.finish().unwrap();
        }
    }
    store.finish().unwrap();
    let before = exported(&snapshot(&store));
    assert_eq!(before.len() as u64, next - 1);
    assert_eq!(compact(&mut store), 1);
    let after = snapshot(&store);
    assert_eq!(after.segments.len(), 1);
    assert_eq!(block_rows(&after.segments[0]), [next as u32 - 1]);
    assert_eq!(exported(&after), before);
    assert_eq!(sidecar::check(&after).unwrap()["valid"], 1);
    // Frames and the footer's catalog copy are compressed: no text of a context is in the clear.
    let file = fs::read(&after.segments[0].path).unwrap();
    assert!(!contains(&file, "user-17-private"));
    drop(after);
    drop(store);
    // The same from the files, and nothing is left to compact.
    let mut store = dir.open();
    assert_eq!(exported(&snapshot(&store)), before);
    assert_eq!(compact(&mut store), 0);
}

#[test]
fn blocks_are_cut_at_the_record_limit() {
    let dir = Dir::new();
    let mut store = dir.open();
    import(&mut store, 1, 3000);
    import(&mut store, 3001, 3000);
    store.finish().unwrap();
    import(&mut store, 6001, 3000);
    store.finish().unwrap();
    let before = exported(&snapshot(&store));
    assert_eq!(compact(&mut store), 1);
    let after = snapshot(&store);
    assert_eq!(block_rows(&after.segments[0]), [4096, 4096, 808]);
    assert_eq!(exported(&after), before);
}

#[test]
fn a_single_fragmented_segment_is_compacted_once() {
    let dir = Dir::new();
    let mut store = dir.open();
    for i in 0..20 {
        import(&mut store, 1 + i * 5, 5);
    }
    store.finish().unwrap();
    let before = exported(&snapshot(&store));
    assert_eq!(compact(&mut store), 1);
    assert_eq!(block_rows(&snapshot(&store).segments[0]), [100]);
    assert_eq!(exported(&snapshot(&store)), before);
    assert_eq!(compact(&mut store), 0);
    drop(store);
    assert_eq!(compact(&mut dir.open()), 0);

    // Records too large to share a block stay apart, and that does not plan them again and again.
    let dir = Dir::new();
    let mut store = dir.open();
    for i in 0..9u64 {
        let mut text = line(json!({"type": "header", "format": "latticelog.jsonl", "version": 1}));
        text += &line(
            json!({"type": "record", "seq": (i + 1).to_string(), "time": "2026-01-01T00:00:00Z",
            "severity_number": 9, "body": "x".repeat(5 * 1024 * 1024)}),
        );
        exchange::import_canonical(&mut Cursor::new(text), &mut store).unwrap();
    }
    store.finish().unwrap();
    assert_eq!(compact(&mut store), 1);
    assert_eq!(block_rows(&snapshot(&store).segments[0]), [1; 9]);
    assert_eq!(compact(&mut store), 0);
    drop(store);
    assert_eq!(compact(&mut dir.open()), 0);
}

#[test]
fn ingest_batches_are_still_recognised_after_their_blocks_are_merged() {
    let dir = Dir::new();
    let mut store = dir.open();
    let batch = |producer: u8, first: u64| {
        let id = hex(&[producer; 16]);
        let text = line(json!({"type": "header", "format": "latticelog.jsonl", "version": 1}))
            + &line(
                json!({"type": "record", "seq": first.to_string(), "time": "2026-01-01T00:00:00Z",
                "severity_number": 9, "event": format!("{producer}:{first}")}),
            );
        let data = exchange::normalize(text.as_bytes(), &id, first, 1).unwrap();
        Batch {
            producer: id,
            first,
            last: first,
            count: 1,
            allow_gap: false,
            data,
        }
    };
    let send = |store: &mut Store, producer, first| {
        let batch = batch(producer, first);
        let ack = store.append(&batch, batch.block().unwrap(), false, 0);
        ack.unwrap()["status"].clone()
    };
    for first in 1..=15 {
        for producer in [1, 2] {
            assert_eq!(send(&mut store, producer, first), "stored");
        }
    }
    store.finish().unwrap();
    assert_eq!(compact(&mut store), 1);
    assert_eq!(block_rows(&snapshot(&store).segments[0]), [30]);
    drop(store);
    // Without the checkpoint the cursors come from the merged records alone.
    fs::remove_file(dir.0.join("INGEST-CHECKPOINT.json")).unwrap();
    let mut store = dir.open();
    for first in 1..=15 {
        for producer in [1, 2] {
            assert_eq!(send(&mut store, producer, first), "duplicate");
        }
    }
    assert_eq!(send(&mut store, 1, 16), "stored");
}

#[test]
fn erased_records_leave_no_trace_and_the_rest_is_unchanged() {
    let dir = Dir::new();
    let mut store = dir.open();
    import(&mut store, 1, 30);
    import(&mut store, 31, 30);
    store.finish().unwrap();
    let snapshot_before = snapshot(&store);
    let before = exported(&snapshot_before);
    let predicate = Predicate::parse("seq IN (7, 20, 44)").unwrap();
    let plan = store
        .reserve_rewrite(snapshot_before.segments.clone())
        .unwrap();
    let erase = |block: &super::wire::Block<'_>, row: &super::wire::Row<'_>, source: &Segment| {
        predicate.matches(block, row, &source.schemas, &source.contexts)
    };
    let stage = stage_rewrite(&plan, Some(&erase), Compression::default()).unwrap();
    store.commit_rewrite(&plan, stage).unwrap();
    drop(snapshot_before);
    let after = snapshot(&store);
    let kept: Vec<_> = before
        .iter()
        .filter(|record| !["7", "20", "44"].contains(&record["seq"].as_str().unwrap()))
        .cloned()
        .collect();
    assert_eq!(exported(&after), kept);
    let bytes = contents(&after.segments[0].path);
    assert!(contains(&bytes, "user-8-private"));
    for seq in [7, 20, 44] {
        assert!(!contains(&bytes, &format!("user-{seq}-private")), "{seq}");
    }
    // `failed 44` was only in an erased record; its block's dictionary is not copied either.
    assert!(contains(&bytes, "failed 48") && !contains(&bytes, "failed 44"));
    drop((after, plan));
    let left: Vec<_> = fs::read_dir(dir.0.join("segments")).unwrap().collect();
    assert_eq!(left.len(), 1, "the original segment is deleted");
}

#[test]
fn an_unfaithful_copy_is_refused_and_the_originals_stay() {
    let dir = Dir::new();
    let mut store = dir.open();
    import(&mut store, 1, 20);
    store.finish().unwrap();
    import(&mut store, 21, 20);
    store.finish().unwrap();
    let before = exported(&snapshot(&store));
    let plan = store
        .reserve_rewrite(snapshot(&store).segments.clone())
        .unwrap();
    LOSE_A_RECORD.set(true);
    let failure = stage_rewrite(&plan, None, Compression::default());
    assert!(failure.is_err_and(|error| error.to_string().contains("differ")));
    store.abort_rewrite(&plan).unwrap();
    assert_eq!(exported(&snapshot(&store)), before);
    drop((plan, store));
    let mut store = dir.open();
    assert_eq!(snapshot(&store).segments.len(), 2);
    // A process that stops after writing the copy and before confirming it.
    let plan = store
        .reserve_rewrite(snapshot(&store).segments.clone())
        .unwrap();
    stage_rewrite(&plan, None, Compression::default()).unwrap();
    drop((plan, store));
    let mut store = dir.open();
    assert_eq!(exported(&snapshot(&store)), before);
    assert_eq!(snapshot(&store).segments.len(), 2);
    assert_eq!(compact(&mut store), 1);
    assert_eq!(exported(&snapshot(&store)), before);
    drop(store);
    assert_eq!(exported(&snapshot(&dir.open())), before);
}

#[test]
fn every_golden_codec_is_rewritten_exactly() {
    for version in ["v0.1", "v0.2", "v0.3"] {
        for codec in ["raw", "structural", "contextual", "contextual-deflate"] {
            let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/GoldenFiles")
                .join(version)
                .join(format!("{codec}.llog"));
            let dir = Dir::new();
            drop(dir.open());
            let bytes = fs::read(golden).unwrap();
            let id = u64::from_le_bytes(bytes[20..28].try_into().unwrap());
            let path = dir.0.join("segments").join(format!("seg-{id:010}.llog"));
            fs::write(path, bytes).unwrap();
            let mut store = dir.open();
            let before = exported(&snapshot(&store));
            let plan = store
                .reserve_rewrite(snapshot(&store).segments.clone())
                .unwrap();
            let stage = stage_rewrite(&plan, None, Compression::fast()).unwrap();
            store.commit_rewrite(&plan, stage).unwrap();
            assert_eq!(exported(&snapshot(&store)), before, "{version}/{codec}");
        }
    }
}

/// The export of a snapshot as written, with references.
fn export_text(snapshot: &Snapshot) -> String {
    let mut export = exchange::Export::new(&"0".repeat(32)).unwrap();
    for segment in &snapshot.segments {
        super::store::visit_blocks(segment, |block| {
            for row in &block.rows {
                export.write(block, row, segment)?;
            }
            Ok(())
        })
        .unwrap();
    }
    String::from_utf8(export.content).unwrap()
}

/// Stored bytes of the context blocks of a snapshot.
fn context_bytes(snapshot: &Snapshot) -> u64 {
    snapshot
        .segments
        .iter()
        .flat_map(|segment| segment.blocks.iter())
        .filter(|entry| entry.kind == 2)
        .map(|entry| entry.length)
        .sum()
}

/// COMP-06: contexts `ingest` written in their compact form (format 0.4) read, export, deduplicate and compact exactly
/// as the classic ones, in a fraction of the bytes.
#[test]
fn compact_ingest_contexts_read_and_resume_as_the_classic_ones() {
    const PRODUCERS: u8 = 3;
    const ROUNDS: u64 = 200;
    // Two records per batch in two contexts: each batch adds two contexts `ingest`.
    let batch = |producer: u8, round: u64| {
        let id = hex(&[producer; 16]);
        let first = round * 2 + 1;
        let mut text = line(json!({"type": "header", "format": "latticelog.jsonl", "version": 1}))
            + &line(
                json!({"type": "context", "ref": 1, "kind": "Resource", "attributes": [["service.name", "shop"]]}),
            )
            + &line(
                json!({"type": "context", "ref": 2, "parent": 1, "kind": "Scope", "name": "http", "attributes": []}),
            );
        for (seq, context) in [(first, 1), (first + 1, 2)] {
            text += &line(
                json!({"type": "record", "seq": seq.to_string(), "time": "2026-01-01T00:00:00Z",
                "severity_number": 9, "event": format!("{producer}:{seq}"), "context": context}),
            );
        }
        let data = exchange::normalize(text.as_bytes(), &id, first, 2).unwrap();
        Batch {
            producer: id,
            first,
            last: first + 1,
            count: 2,
            allow_gap: false,
            data,
        }
    };
    let send = |store: &mut Store, producer, round| {
        let batch = batch(producer, round);
        let ack = store.append(&batch, batch.block().unwrap(), false, 0);
        ack.unwrap()["status"].clone()
    };
    let mut results = Vec::new();
    for classic in [true, false] {
        CLASSIC_INGEST.set(classic);
        let dir = Dir::new();
        let mut store = dir.open();
        for round in 0..ROUNDS {
            for producer in 1..=PRODUCERS {
                assert_eq!(send(&mut store, producer, round), "stored");
            }
        }
        let active = snapshot(&store);
        let hot = context_bytes(&active);
        let header = fs::read(&active.segments[0].path).unwrap()[8..16].to_vec();
        let written = export_text(&active);
        // A restart without the checkpoint finds the cursors in the contexts `ingest` of the unsealed segment.
        drop((active, store));
        let mut store = dir.open();
        for producer in 1..=PRODUCERS {
            assert_eq!(send(&mut store, producer, ROUNDS - 1), "duplicate");
        }
        store.finish().unwrap();
        assert_eq!(export_text(&snapshot(&store)), written);
        assert_eq!(compact(&mut store), 1);
        let compacted = snapshot(&store);
        let cold = context_bytes(&compacted);
        let header_after = fs::read(&compacted.segments[0].path).unwrap()[8..16].to_vec();
        assert_eq!(export_text(&compacted), written);
        drop((compacted, store));
        fs::remove_file(dir.0.join("INGEST-CHECKPOINT.json")).unwrap();
        let mut store = dir.open();
        for producer in 1..=PRODUCERS {
            assert_eq!(send(&mut store, producer, ROUNDS - 1), "duplicate");
            assert_eq!(send(&mut store, producer, ROUNDS), "stored");
        }
        results.push((written, hot, cold, header, header_after));
    }
    CLASSIC_INGEST.set(false);
    let (classic, compact) = (&results[0], &results[1]);
    assert_eq!(classic.0, compact.0, "the same export");
    // format_minor 3 and no required feature, or 4 and bit 0, before and after compaction.
    assert_eq!(classic.3, [0, 0, 3, 0, 0, 0, 0, 0]);
    assert_eq!(compact.3, [0, 0, 4, 0, 1, 0, 0, 0]);
    assert_eq!((&classic.4, &compact.4), (&classic.3, &compact.3));
    let batches = (ROUNDS * u64::from(PRODUCERS)) as f64;
    println!(
        "context bytes per batch: classic {:.1} written, {:.1} compacted; compact {:.1} written, {:.1} compacted",
        classic.1 as f64 / batches,
        classic.2 as f64 / batches,
        compact.1 as f64 / batches,
        compact.2 as f64 / batches,
    );
    assert!(compact.2 as f64 / batches <= 10.0, "{}", compact.2);
    // Each written batch keeps the 24-byte header of its context block; compaction then DEFLATEs the whole catalog, which
    // already makes the classic form small.
    assert!(compact.1 * 2 < classic.1 && compact.2 < classic.2);
}

/// COMP-06 measurement: bytes per event of an ingest store with small batches, with classic and compact contexts
/// `ingest`, sealed and then compacted. `cargo test --release --features server-pilot --lib ingest_context_sizes --
/// --ignored --nocapture`.
#[test]
#[ignore]
fn ingest_context_sizes() {
    let batch = |producer: u8, first: u64, size: u64| {
        let id = hex(&[producer; 16]);
        let mut text = line(json!({"type": "header", "format": "latticelog.jsonl", "version": 1}))
            + &line(
                json!({"type": "context", "ref": 1, "kind": "Resource", "attributes": [["service.name", "shop"]]}),
            );
        for seq in first..first + size {
            text += &line(
                json!({"type": "record", "seq": seq.to_string(), "time": "2026-01-01T00:00:00Z",
                "severity_number": 9, "event": "order.placed", "trace_id": format!("{seq:032x}"),
                "attributes": [["order", seq]], "context": 1}),
            );
        }
        let data = exchange::normalize(text.as_bytes(), &id, first, size as u32).unwrap();
        Batch {
            producer: id,
            first,
            last: first + size - 1,
            count: size as u32,
            allow_gap: false,
            data,
        }
    };
    let bytes = |dir: &Dir| -> u64 {
        fs::read_dir(dir.0.join("segments"))
            .unwrap()
            .map(|entry| entry.unwrap().metadata().unwrap().len())
            .sum()
    };
    for size in [1u64, 5, 20, 100] {
        let events = 8_000u64;
        let batches = events / size;
        let mut row = json!({"records_per_batch": size, "events": events});
        for classic in [true, false] {
            CLASSIC_INGEST.set(classic);
            let dir = Dir::new();
            let mut store = dir.open();
            for number in 0..batches / 4 {
                for producer in 1..=4u8 {
                    let batch = batch(producer, number * size + 1, size);
                    store
                        .append(&batch, batch.block().unwrap(), false, 0)
                        .unwrap();
                }
            }
            let hot_contexts = context_bytes(&snapshot(&store));
            store.finish().unwrap();
            let sealed = bytes(&dir);
            compact(&mut store);
            let cold_contexts = context_bytes(&snapshot(&store));
            let compacted = bytes(&dir);
            row[if classic { "classic" } else { "compact" }] = json!({
                "sealed_bytes_per_event": sealed as f64 / events as f64,
                "compacted_bytes_per_event": compacted as f64 / events as f64,
                "context_bytes_per_batch_written": hot_contexts as f64 / batches as f64,
                "context_bytes_per_batch_compacted": cold_contexts as f64 / batches as f64,
            });
        }
        CLASSIC_INGEST.set(false);
        println!("{row}");
    }
}

/// Writes `tests/GoldenFiles/v0.4` (format 0.4: compact contexts `ingest`): a sealed segment written by ingest, its
/// lossless export and two damaged copies. `LATTICELOG_GOLDEN_V04=<dir> cargo test --features server-pilot --lib
/// write_golden_v04 -- --ignored`.
#[test]
#[ignore]
fn write_golden_v04() {
    let Ok(out) = std::env::var("LATTICELOG_GOLDEN_V04") else {
        return;
    };
    let out = PathBuf::from(out);
    let batch = |producer: u8, first: u64| {
        let id = hex(&[producer * 0x11; 16]);
        let mut text = line(json!({"type": "header", "format": "latticelog.jsonl", "version": 1}))
            + &line(json!({"type": "context", "ref": 1, "kind": "Resource",
                "attributes": [["service.name", format!("golden-{producer}")]]}))
            + &line(
                json!({"type": "context", "ref": 2, "parent": 1, "kind": "Request",
                "attributes": [["http.route", "/orders"]]}),
            );
        for seq in first..first + 3 {
            text += &line(json!({"type": "record", "seq": seq.to_string(),
                "time": format!("2025-11-17T10:00:{:02}.000000123Z", seq % 60),
                "severity_number": 9 + 4 * (seq % 3), "event": "order.placed",
                "trace_id": format!("{seq:032x}"), "attributes": [["order", seq]],
                "context": 1 + seq % 2}));
        }
        let data = exchange::normalize(text.as_bytes(), &id, first, 3).unwrap();
        Batch {
            producer: id,
            first,
            last: first + 2,
            count: 3,
            allow_gap: false,
            data,
        }
    };
    let dir = Dir::new();
    let mut store = dir.open();
    for round in 0..4u64 {
        for producer in [1u8, 2] {
            let batch = batch(producer, round * 3 + 1);
            store
                .append(&batch, batch.block().unwrap(), false, 0)
                .unwrap();
        }
    }
    store.finish().unwrap();
    let snapshot = snapshot(&store);
    let segment = &snapshot.segments[0];
    let bytes = fs::read(&segment.path).unwrap();
    assert_eq!(&bytes[8..16], &[0, 0, 4, 0, 1, 0, 0, 0]);
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("contextual-deflate.llog"), &bytes).unwrap();
    fs::write(out.join("expected.llog.jsonl"), export_text(&snapshot)).unwrap();
    // Cut inside the last records block: no footer, the last records lost.
    let last = segment
        .blocks
        .iter()
        .rfind(|entry| entry.kind == 3)
        .unwrap();
    fs::write(
        out.join("corrupt-truncated.llog"),
        &bytes[..(last.offset + last.length / 2) as usize],
    )
    .unwrap();
    // A bit of the first context block flipped: its checksum fails and the footer's catalog copy takes its place.
    let context = segment.blocks.iter().find(|entry| entry.kind == 2).unwrap();
    let mut flipped = bytes.clone();
    flipped[context.offset as usize + 24 + 1] ^= 0x10;
    fs::write(out.join("corrupt-bitflip.llog"), flipped).unwrap();
}

/// The plan before COMP-05: consecutive sealed segments up to the target, merged whatever their sizes.
fn greedy_groups(sizes: &[(u64, bool)], target: u64) -> Vec<std::ops::Range<usize>> {
    let mut groups = Vec::new();
    let mut start = 0;
    let mut size = 0u64;
    let close = |range: std::ops::Range<usize>, groups: &mut Vec<_>| {
        if range.len() > 1 || range.len() == 1 && sizes[range.start].1 {
            groups.push(range);
        }
    };
    for (i, &(bytes, _)) in sizes.iter().enumerate() {
        if size.saturating_add(bytes) > target {
            close(start..i, &mut groups);
            start = i;
            size = 0;
        }
        if bytes > target {
            start = i + 1;
        } else {
            size += bytes;
        }
    }
    close(start..sizes.len(), &mut groups);
    groups
}

/// Bytes written by compaction for every byte ingested, when every round seals four small segments and then compacts.
/// A merged segment is as large as its inputs.
type Plan = fn(&[(u64, bool)], u64) -> Vec<std::ops::Range<usize>>;

fn amplification(plan: Plan) -> (f64, usize) {
    const TARGET: u64 = 256 << 20;
    let mut sizes: Vec<u64> = Vec::new();
    let mut random = 0x9e37_79b9_7f4a_7c15u64;
    let (mut ingested, mut rewritten) = (0u64, 0u64);
    for _ in 0..2_000 {
        for _ in 0..4 {
            random = random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let size = (256 << 10) + (random >> 33) % (4 << 20);
            sizes.push(size);
            ingested += size;
        }
        let flags: Vec<_> = sizes.iter().map(|&size| (size, false)).collect();
        for range in plan(&flags, TARGET).into_iter().rev() {
            let total: u64 = sizes[range.clone()].iter().sum();
            rewritten += total;
            sizes.splice(range, [total]);
        }
    }
    (rewritten as f64 / ingested as f64, sizes.len())
}

/// COMP-05: the compaction plan bounds how often a byte is rewritten. Before, a large merged segment was rewritten to
/// absorb every few small segments sealed after it.
#[test]
#[allow(clippy::single_range_in_vec_init)] // one group of segments, not the elements of a range
fn compaction_rewrites_each_byte_a_bounded_number_of_times() {
    let (before, segments_before) = amplification(greedy_groups);
    let (after, segments_after) = amplification(compaction_groups);
    println!(
        "write amplification: before {before:.2} ({segments_before} segments), after {after:.2} ({segments_after} segments)"
    );
    // log1.5(256 MiB / 256 KiB) ≈ 17: the bound of the rule, far above what a steady stream needs.
    assert!(after < 8.0, "{after}");
    assert!(after * 4.0 < before, "{before} {after}");
    // Merging still happens: segments stay few and large.
    assert!(
        segments_after <= segments_before * 4,
        "{segments_before} {segments_after}"
    );

    // A large compacted segment is left alone next to small ones, which merge among themselves.
    let mib = 1 << 20;
    let sizes = [
        (200 * mib, false),
        (5 * mib, false),
        (5 * mib, false),
        (6 * mib, false),
    ];
    assert_eq!(compaction_groups(&sizes, 256 * mib), [1..4]);
    // Similar sizes merge; a fragmented segment alone is rewritten.
    assert_eq!(
        compaction_groups(&[(10 * mib, false), (9 * mib, false)], 256 * mib),
        [0..2]
    );
    assert_eq!(
        compaction_groups(&[(200 * mib, true), (mib, false)], 256 * mib),
        [0..1]
    );
}
