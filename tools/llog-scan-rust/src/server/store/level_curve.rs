//! COMP-03: size and compression time of each DEFLATE level on the blocks of real segments. A measurement, not a test:
//!
//!     LATTICELOG_LEVEL_CURVE=<store>[,<store>…] cargo test --release --features server-pilot level_curve -- --ignored --nocapture
//!
//! Every data and catalog block of every segment is decoded and compressed again at each level, as `frame` does
//! (kept only when smaller). Times are the best of three passes, on one thread.
use super::*;
use std::time::Instant;

fn payloads(store: &Path, scanner: &mut Scanner) -> Vec<(u8, Vec<u8>)> {
    let mut found = Vec::new();
    let mut paths: Vec<_> = fs::read_dir(store.join("segments"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| segment_id(path).is_some())
        .collect();
    paths.sort();
    for path in paths {
        let mut input = BufReader::new(File::open(&path).unwrap());
        input.seek(SeekFrom::Start(40)).unwrap();
        while let Ok(frame) = Frame::read(&mut input) {
            if frame.kind == 15 {
                break;
            }
            let data = scanner.payload(&mut input, &frame).unwrap();
            found.push((frame.kind, data.to_vec()));
        }
    }
    found
}

#[test]
#[ignore]
fn level_curve() {
    let Ok(stores) = std::env::var("LATTICELOG_LEVEL_CURVE") else {
        return;
    };
    let mut scanner = Scanner::default();
    for store in stores.split(',') {
        let blocks = payloads(Path::new(store), &mut scanner);
        let plain: usize = blocks.iter().map(|(_, data)| data.len()).sum();
        let records = blocks.iter().filter(|(kind, _)| *kind == 3).count();
        let mut base = None;
        for level in [1, 2, 3, 4, 5, 6, 9] {
            let mut best = f64::MAX;
            let mut stored = 0;
            for _ in 0..3 {
                let started = Instant::now();
                stored = 0;
                for (kind, data) in &blocks {
                    let frame =
                        frame_with_level(*kind, 0, 1, data, Compression::new(level), None).unwrap();
                    stored += frame.len();
                }
                best = best.min(started.elapsed().as_secs_f64());
            }
            let base = *base.get_or_insert(stored);
            println!(
                "{}",
                json!({"store": store, "level": level, "blocks": blocks.len(), "data_blocks": records,
                    "plain_bytes": plain, "stored_bytes": stored,
                    "vs_level_1": format!("{:+.1} %", (stored as f64 / base as f64 - 1.0) * 100.0),
                    "seconds": (best * 1000.0).round() / 1000.0,
                    "mb_per_s": (plain as f64 / best / 1e6).round()})
            );
        }
    }
}
