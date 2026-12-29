//! CORE-06: where the time of a durable append goes, per stage, on batches a real producer sent. A measurement, not a
//! test:
//!
//!     LATTICELOG_INGEST_BATCHES=<folder> cargo test --release --features server-pilot ingest_stages -- --ignored --nocapture
//!
//! The folder holds LLIB request bodies of one producer (`0.bin`, `1.bin`, …). Times are the best of 40 passes, on one
//! thread, without fsync.
use super::*;
use std::time::{Duration, Instant};

#[test]
#[ignore]
fn ingest_stages() {
    let Ok(folder) = std::env::var("LATTICELOG_INGEST_BATCHES") else {
        return;
    };
    let bodies: Vec<_> = (0..)
        .map_while(|i| fs::read(Path::new(&folder).join(format!("{i}.bin"))).ok())
        .collect();
    let mut best: Vec<(&str, Duration)> = Vec::new();
    let mut stored = 0;
    for _ in 0..40 {
        let mut pass: Vec<(&str, Duration)> = Vec::new();
        let mut add = |name, started: Instant| {
            let elapsed = started.elapsed();
            match pass.iter_mut().find(|(known, _)| *known == name) {
                Some((_, total)) => *total += elapsed,
                None => pass.push((name, elapsed)),
            }
        };
        stored = 0;
        let mut builder = sidecar::Builder::default();
        let dir = std::env::temp_dir().join(format!("latticelog-stages-{}", std::process::id()));
        let mut store = Store::open(&dir, StoreOptions::SERVER).unwrap();
        for body in &bodies {
            let started = Instant::now();
            let batch = wire::Batch::read(body).unwrap();
            add("envelope and JSONL", started);
            let started = Instant::now();
            let decoded = batch.block().unwrap();
            add("decode the Raw block", started);
            let contexts: Vec<_> = (0..=decoded.contexts.len()).collect();
            let schemas: Vec<_> = (0..=decoded.schemas.len()).collect();
            for rows in decoded.block.rows.chunks(4096) {
                let place = Placement {
                    contexts: &contexts,
                    schemas: &schemas,
                    observed: Some(1),
                    first: Some(1),
                };
                let started = Instant::now();
                let (codec, records) = decoded.block.place(rows, &decoded.schemas, &place).unwrap();
                add("  codec", started);
                let started = Instant::now();
                let data = frame(3, codec, rows.len() as u32, &records, None).unwrap();
                add("  DEFLATE and checksums", started);
                stored += data.len();
                let started = Instant::now();
                builder
                    .add(0, data.len() as u64, &decoded.block, rows, &decoded.schemas)
                    .unwrap();
                add("  block index", started);
            }
            let started = Instant::now();
            store.append(&batch, decoded, true, 1).unwrap();
            add("append", started);
        }
        drop(store);
        fs::remove_dir_all(&dir).unwrap();
        if best.is_empty() {
            best = pass;
        } else {
            for (kept, (_, new)) in best.iter_mut().zip(pass) {
                kept.1 = kept.1.min(new);
            }
        }
    }
    for (name, time) in best {
        println!("{name:26} {:8.3} ms", time.as_secs_f64() * 1000.0);
    }
    println!("data blocks: {stored} bytes");
}
