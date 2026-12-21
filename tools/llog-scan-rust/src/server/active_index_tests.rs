//! INDEX-06: queries over the active segment skip blocks with the writer's block index, with the same answers as a
//! full scan.
use super::{
    Cursor, Namespace, Scope, exchange, hex, store::StoreOptions, walk_configured, wire::Batch,
};
use std::{fs, path::PathBuf, time::Duration};

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const BATCHES: u64 = 60;
const PER_BATCH: u64 = 50;

/// Batch `number`: records with trace ids and order ids of their own, so that each block holds different keys.
fn batch(number: u64) -> Batch {
    let id = hex(&[7; 16]);
    let first = number * PER_BATCH + 1;
    let mut payload =
        String::from("{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n");
    for seq in first..first + PER_BATCH {
        payload += &format!(
            "{{\"type\":\"record\",\"seq\":\"{seq}\",\"time\":\"2026-01-01T00:00:00Z\",\"severity_number\":9,\
             \"trace_id\":\"{:032x}\",\"attributes\":[[\"orderId\",{}],[\"elapsedMs\",{}.5]]}}\n",
            seq / 10 + 1,
            seq / 5,
            number
        );
    }
    let data = exchange::normalize(payload.as_bytes(), &id, first, PER_BATCH as u32).unwrap();
    Batch {
        producer: id,
        first,
        last: first + PER_BATCH - 1,
        count: PER_BATCH as u32,
        allow_gap: false,
        data,
    }
}

fn search(
    namespace: &Namespace,
    filter: &str,
    use_index: bool,
) -> (Vec<u64>, super::scan::ScanStats) {
    let snapshot = namespace.snapshot();
    let cursor = Cursor {
        scope: Scope {
            since: None,
            until: None,
            descending: false,
            filter: filter.into(),
            redact: false,
        },
        watermark: snapshot.last,
        after: 0,
        expiration: 0,
        reference_time: 0,
    };
    let mut found = Vec::new();
    let stats = walk_configured(
        &snapshot,
        &cursor,
        Duration::from_secs(60),
        use_index,
        false,
        |_, row, _| {
            found.push(row.sequence);
            Ok(true)
        },
    )
    .unwrap_or_else(|error| panic!("{filter}: {}", error.1));
    (found, stats)
}

#[test]
fn queries_over_the_active_segment_skip_blocks_with_its_index() {
    let mut suffix = [0; 8];
    getrandom::fill(&mut suffix).unwrap();
    let dir = Dir(std::env::temp_dir().join(format!("latticelog-active-{}", hex(&suffix))));
    let namespace =
        std::sync::Arc::new(Namespace::open("active", &dir.0, StoreOptions::SERVER).unwrap());
    let blocks = |namespace: &Namespace| -> u64 {
        let snapshot = namespace.snapshot();
        assert!(snapshot.segments.iter().all(|segment| !segment.sealed));
        snapshot
            .segments
            .iter()
            .flat_map(|segment| segment.blocks.iter())
            .filter(|entry| entry.kind == 3)
            .count() as u64
    };
    let filters = [
        (
            "trace_id = '000000000000000000000000000000c8'",
            "id_filter",
            10,
        ),
        ("attr.orderId = 321", "attribute_filter", 5),
        ("attr.orderId = -1", "attribute_filter", 0),
        (
            "attr.elapsedMs > 57",
            "attribute_range",
            3 * PER_BATCH as usize,
        ),
        ("attr.unknown = 1", "attribute_absent", 0),
    ];
    for round in 0..2 {
        // Queries between appends extend the index with the blocks added since the last one.
        for number in round * BATCHES / 2..(round + 1) * BATCHES / 2 {
            let batch = batch(number);
            namespace
                .append(&batch, batch.block().unwrap(), false, 0)
                .unwrap();
            if number % 7 == 0 {
                search(&namespace, filters[0].0, true);
            }
        }
        let blocks = blocks(&namespace);
        assert!(blocks >= BATCHES / 2 * (round + 1), "{blocks}");
        for (filter, reason, expected) in filters {
            let (scanned, scan) = search(&namespace, filter, false);
            let (indexed, stats) = search(&namespace, filter, true);
            assert_eq!(indexed, scanned, "{filter}");
            if round == 1 {
                assert_eq!(indexed.len(), expected, "{filter}");
            }
            assert_eq!(scan.blocks, blocks, "{filter}");
            assert_eq!(stats.active_pruned, stats.pruned, "{filter}");
            assert!(
                stats.pruned_by.get(reason).copied().unwrap_or(0) > 0,
                "{filter}: {:?}",
                stats.pruned_by
            );
            // At most two blocks per batch can hold the records asked for.
            assert!(
                stats.blocks <= 2 * (expected as u64).div_ceil(PER_BATCH).max(1) + 1,
                "{filter}: {}",
                stats.blocks
            );
            assert_eq!(stats.unindexed, 0);
        }
    }

    // Once sealed, the same queries read the index file.
    namespace.writer.lock().unwrap().finish().unwrap();
    let snapshot = namespace.snapshot();
    assert!(snapshot.segments.iter().all(|segment| segment.sealed));
    for (filter, reason, expected) in filters {
        let (indexed, stats) = search(&namespace, filter, true);
        assert_eq!(indexed.len(), expected, "{filter}");
        assert_eq!(stats.active_pruned, 0);
        assert!(
            stats.pruned_by.get(reason).copied().unwrap_or(0) > 0,
            "{filter}"
        );
    }
}

/// INDEX-06 measurement: a selective query over a large active segment, with and without its index, and what keeping
/// the index current costs a reader. `cargo test --release --features server-pilot active_index_latency -- --ignored
/// --nocapture`.
#[test]
#[ignore]
fn active_index_latency() {
    use std::time::Instant;
    let mut suffix = [0; 8];
    getrandom::fill(&mut suffix).unwrap();
    let dir = Dir(std::env::temp_dir().join(format!("latticelog-active-{}", hex(&suffix))));
    let namespace =
        std::sync::Arc::new(Namespace::open("active", &dir.0, StoreOptions::SERVER).unwrap());
    let batches = 20_000;
    let mut refresh = Vec::new();
    for number in 0..batches {
        let batch = batch(number);
        namespace
            .append(&batch, batch.block().unwrap(), false, 0)
            .unwrap();
        if number % 1000 == 999 {
            let start = Instant::now();
            let live = namespace.snapshot().segments.last().unwrap().block_index();
            assert!(live.is_some());
            refresh.push(start.elapsed().as_secs_f64() * 1e3);
        }
    }
    let snapshot = namespace.snapshot();
    assert_eq!(snapshot.segments.len(), 1, "the segment was sealed");
    let segment = &snapshot.segments[0];
    let blocks = segment
        .blocks
        .iter()
        .filter(|entry| entry.kind == 3)
        .count();
    let filter = format!("trace_id = '{:032x}'", 98_765);
    let time = |use_index: bool| {
        let mut best = f64::INFINITY;
        let mut result = None;
        for _ in 0..5 {
            let start = Instant::now();
            let (found, stats) = search(&namespace, &filter, use_index);
            best = best.min(start.elapsed().as_secs_f64() * 1e3);
            result = Some((found, stats.blocks, stats.bytes_decompressed));
        }
        (best, result.unwrap())
    };
    let (scan_ms, (scanned, scan_blocks, scan_bytes)) = time(false);
    let (index_ms, (indexed, index_blocks, index_bytes)) = time(true);
    assert_eq!(scanned, indexed);
    // When a reader still holds the previous copy, the next reader extends a clone of it.
    let held = segment.block_index().unwrap();
    let start = Instant::now();
    let copy = (*held).clone();
    let clone_ms = start.elapsed().as_secs_f64() * 1e3;
    drop(copy);
    println!(
        "{}",
        serde_json::json!({
            "records": batches * PER_BATCH, "blocks": blocks, "segment_bytes": fs::metadata(&segment.path).unwrap().len(),
            "matches": indexed.len(),
            "scan": {"ms": scan_ms, "blocks_read": scan_blocks, "bytes_decompressed": scan_bytes},
            "indexed": {"ms": index_ms, "blocks_read": index_blocks, "bytes_decompressed": index_bytes},
            "index_refresh_ms_per_1000_batches": refresh, "index_clone_ms": clone_ms,
        })
    );
}
