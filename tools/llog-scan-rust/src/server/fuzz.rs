//! Entry points for `cargo fuzz` (QA-01), built only with the `fuzzing` feature. Each one takes arbitrary bytes and
//! must return without panicking, hanging or using unbounded memory, whatever they are.
use super::{exchange, local, query::Predicate, store, wire};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// A directory of this process for the files a target writes.
fn scratch() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("latticelog-fuzz-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    })
}

/// A small store with schemas, contexts, traces, exceptions and a block index, built once per process.
fn sample_store() -> &'static Path {
    static STORE: OnceLock<PathBuf> = OnceLock::new();
    STORE.get_or_init(|| {
        let dir = scratch().join("sample");
        local::initialize(&dir).unwrap();
        local::import_from(&dir, &mut SAMPLE.as_bytes()).unwrap();
        local::block_index(&dir, true, false).unwrap();
        dir
    })
}

/// The sample store's data, also the seed of the corpus.
pub const SAMPLE: &str = concat!(
    "{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n",
    "{\"type\":\"context\",\"ref\":1,\"kind\":\"Resource\",\"attributes\":[[\"service.name\",\"checkout\"]]}\n",
    "{\"type\":\"context\",\"ref\":2,\"kind\":\"Scope\",\"parent\":1,\"name\":\"http\",\"attributes\":[[\"route\",\"/pay\"]]}\n",
    "{\"type\":\"schema\",\"ref\":1,\"id\":7,\"name\":\"order.placed\",\"version\":1,\"severity_number\":9,",
    "\"fields\":[{\"name\":\"order\",\"kind\":\"Int64\"},{\"name\":\"amount\",\"kind\":\"Double\"}]}\n",
    "{\"type\":\"record\",\"seq\":\"1\",\"time\":\"2026-01-01T00:00:00Z\",\"severity_number\":9,\"context\":2,",
    "\"schema\":1,\"attributes\":[[\"order\",41],[\"amount\",9.5]],\"trace_id\":\"0123456789abcdef0123456789abcdef\"}\n",
    "{\"type\":\"record\",\"seq\":\"2\",\"time\":\"2026-01-01T00:00:01Z\",\"severity_number\":17,\"context\":1,",
    "\"event\":\"payment.failed\",\"body\":\"card declined for {order}\",\"attributes\":[[\"order\",41],",
    "[\"exception.type\",\"PaymentDeclined\"],[\"note\",{\"$bytes\":\"AAEC\"}]]}\n",
    "{\"type\":\"record\",\"seq\":\"3\",\"time\":\"2026-01-01T00:00:02Z\",\"severity_number\":13,\"event\":\"retry\",",
    "\"attributes\":[[\"attempt\",2],[\"tags\",[\"a\",\"b\"]],[\"map\",{\"k\":true}]]}\n",
);

fn segment_paths(store: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(store.join("segments"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    paths
}

/// A segment file: header, frames, footer, footer index and catalog copy. The bytes replace the sample store's only
/// segment, which is then verified, inspected and queried.
pub fn segment(data: &[u8]) {
    // The first byte chooses whether checksums are fixed first, so that the fuzzer also reaches what is behind them.
    let Some((&mode, data)) = data.split_first() else {
        return;
    };
    let mut data = data.to_vec();
    if mode & 1 != 0 {
        fix_checksums(&mut data);
    }
    let dir = scratch().join("segment");
    if !dir.exists() {
        local::initialize(&dir).unwrap();
        local::import_from(&dir, &mut SAMPLE.as_bytes()).unwrap();
    }
    for path in segment_paths(&dir) {
        fs::remove_file(path).unwrap();
    }
    let _ = fs::remove_dir_all(dir.join("index"));
    let path = dir.join("segments").join("seg-0000000001.llog");
    fs::write(&path, &data).unwrap();
    let _ = store::verify_file(&path);
    let _ = store::inspect_file(&path);
    let _ = local::verify(&dir);
    if let Ok(found) = local::LocalStore::open(&dir) {
        let _ = found.query(local::Selection::default(), None, 100, false, true);
    }
}

/// Recomputes the checksums of the segment header, of every frame that fits and of the footer trailer.
fn fix_checksums(bytes: &mut [u8]) {
    let crc = |bytes: &mut [u8], at: usize| {
        let value = crc32fast::hash(&bytes[..at]);
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    };
    if bytes.len() < 40 {
        return;
    }
    crc(&mut bytes[..40], 36);
    let mut at = 40;
    while at + 24 <= bytes.len() {
        let stored = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let Some(end) = (at + 24)
            .checked_add(stored)
            .filter(|&end| end <= bytes.len())
        else {
            break;
        };
        let payload = crc32fast::hash(&bytes[at + 24..end]);
        bytes[at + 16..at + 20].copy_from_slice(&payload.to_le_bytes());
        crc(&mut bytes[at..at + 24], 20);
        at = end;
    }
    let length = bytes.len();
    if length >= 60 && &bytes[length - 8..length - 4] == b"LFLT" {
        crc(&mut bytes[length - 20..], 16);
    }
}

/// A record block: one byte of codec, four of record count, then the payload, decoded against the sample's catalog
/// sizes and read field by field.
pub fn block(data: &[u8]) {
    if data.len() < 5 {
        return;
    }
    let codec = data[0] % 3;
    let count = u32::from_le_bytes(data[1..5].try_into().unwrap()) % 4096;
    let schemas = wire::Schemas::default();
    let Ok(block) = wire::Block::read(&data[5..], codec, count, &schemas, 2) else {
        return;
    };
    for row in &block.rows {
        let _ = row.effective_event(&schemas);
        let _ = block.body(row).map(|value| value.message());
        let _ = block.trace_id(row);
        for field in 0..3 {
            let _ = block.operation(row, field);
        }
        let _ = block.exception_type(row);
        let _ = block.attributes(row, &schemas, |_, _| Ok(()));
    }
}

/// The body of a block index (`.lidx`) of the sample store's sealed segment, wrapped in a valid header, then used to
/// plan queries.
pub fn index(data: &[u8]) {
    let dir = sample_store();
    store::fuzz_block_index(dir, data);
    if let Ok(found) = local::LocalStore::open(dir) {
        for filter in [
            "order = 41",
            "trace_id = '0123456789abcdef0123456789abcdef'",
            "exception.type = 'X'",
        ] {
            let _ = found.query(
                local::Selection {
                    filter: filter.into(),
                    ..local::Selection::default()
                },
                None,
                10,
                false,
                true,
            );
        }
    }
}

/// An ingest request body (LLIB v1 envelope), decoded as the server decodes it. With the high bit of the first byte
/// clear, the envelope is built around the rest with a valid checksum: its flags from the first byte, its record count
/// from the next two.
pub fn batch(data: &[u8]) {
    let request = match data {
        [flags, low, high, body @ ..] if flags & 0x80 == 0 => {
            let count = u32::from(u16::from_le_bytes([*low, *high])).max(1);
            let mut request = b"LLIB\x01".to_vec();
            request.push(if flags & 1 == 0 { 1 } else { 2 });
            request.push((flags >> 1) & 1);
            request.push((flags >> 2) & 1);
            request.extend([7; 16]);
            request.extend(1u64.to_le_bytes());
            request.extend(u64::from(count).to_le_bytes());
            request.extend(count.to_le_bytes());
            request.extend(crc32fast::hash(body).to_le_bytes());
            request.extend(body);
            request
        }
        _ => data.to_vec(),
    };
    if let Ok(batch) = wire::Batch::read(&request) {
        let _ = batch.block();
    }
}

/// A latticelog.jsonl document, normalized as ingest and import do.
pub fn jsonl(data: &[u8]) {
    // The envelope states how many records the document has.
    let count = data
        .split(|&byte| byte == b'\n')
        .filter(|line| line.windows(8).any(|window| window == b"\"record\""))
        .count() as u32;
    let [direct, general] = [true, false].map(|direct| {
        let producer = "00000000000000000000000000000001";
        exchange::normalize_with(data, producer, 1, count.max(1), direct)
            .map_err(|error| error.to_string())
    });
    assert_eq!(direct, general, "the two readers of records disagree");
    if let Ok(normalized) = direct {
        let _ = wire::decode_block(&normalized, count.max(1));
    }
}

/// A query, parsed and run against the sample store.
pub fn query(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    if Predicate::parse(text).is_err() {
        return;
    }
    if let Ok(found) = local::LocalStore::open(sample_store()) {
        let _ = found.query(
            local::Selection {
                filter: text.into(),
                ..local::Selection::default()
            },
            None,
            10,
            false,
            true,
        );
    }
}

/// Writes a seed corpus for every target under `out/<target>/`.
pub fn write_seeds(out: &Path) {
    let write = |target: &str, name: &str, bytes: &[u8]| {
        let dir = out.join(target);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(name), bytes).unwrap();
    };
    let store = sample_store();
    let segment = fs::read(&segment_paths(store)[0]).unwrap();
    // The v0.4 golden segment, written by ingest with compact contexts `ingest`, under the sample segment's id.
    let mut ingest = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/GoldenFiles/v0.4/contextual-deflate.llog"),
    )
    .unwrap();
    ingest[20..28].copy_from_slice(&segment[20..28]);
    let crc = crc32fast::hash(&ingest[..36]);
    ingest[36..40].copy_from_slice(&crc.to_le_bytes());
    for mode in [0u8, 1] {
        write(
            "segment",
            &format!("sample-{mode}"),
            &[&[mode][..], &segment].concat(),
        );
        write(
            "segment",
            &format!("ingest-v04-{mode}"),
            &[&[mode][..], &ingest].concat(),
        );
    }
    let index = fs::read(store::fuzz_index_path(store)).unwrap();
    write("index", "sample", &index[52..]);
    let mut at = 40;
    while at + 24 <= segment.len() {
        let header = &segment[at..at + 24];
        let stored = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        if header[0] == 15 {
            break;
        }
        if header[0] == 3 {
            let payload = &segment[at + 24..at + 24 + stored];
            let plain = if header[2] == 1 {
                let mut plain = Vec::new();
                std::io::Read::read_to_end(
                    &mut flate2::read::DeflateDecoder::new(payload),
                    &mut plain,
                )
                .unwrap();
                plain
            } else {
                payload.to_vec()
            };
            write(
                "block",
                &format!("at-{at}"),
                &[&[header[1]][..], &header[12..16], &plain].concat(),
            );
        }
        at += 24 + stored;
    }
    write(
        "batch",
        "jsonl",
        &[&[0u8, 3, 0][..], SAMPLE.as_bytes()].concat(),
    );
    let normalized =
        exchange::normalize(SAMPLE.as_bytes(), "07070707070707070707070707070707", 1, 3).unwrap();
    write("batch", "binary", &[&[1u8, 3, 0][..], &normalized].concat());
    write("jsonl", "sample", SAMPLE.as_bytes());
    for (i, query) in [
        "order = 41",
        "severity >= 13 and service = 'checkout'",
        "trace_id = '0123456789abcdef0123456789abcdef' or event = 'retry'",
        "not (exception.type = 'PaymentDeclined') and amount > 1.5",
        "body ~ 'declined' and attempt in (1, 2, 3)",
        "time >= '2026-01-01T00:00:01Z'",
    ]
    .iter()
    .enumerate()
    {
        write("query", &format!("q{i}"), query.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    /// Writes the seed corpus: `LATTICELOG_FUZZ_SEEDS=<dir> cargo test --features fuzzing fuzz::tests -- --ignored`.
    #[test]
    #[ignore]
    fn seeds() {
        if let Some(out) = std::env::var_os("LATTICELOG_FUZZ_SEEDS") {
            super::write_seeds(std::path::Path::new(&out));
        }
    }

    /// Every target takes its seeds and some damaged copies of them without panicking.
    #[test]
    fn targets_take_their_seeds_and_damaged_copies() {
        let out = super::scratch().join("seeds");
        super::write_seeds(&out);
        // The v0.4 seed reaches the compact contexts `ingest`: the whole segment reads without issues.
        let ingest = std::fs::read(out.join("segment").join("ingest-v04-0")).unwrap();
        let path = out.join("seg-0000000001.llog");
        std::fs::write(&path, &ingest[1..]).unwrap();
        let (segments, records, issues) = super::store::verify_file(&path);
        assert_eq!((segments, issues), (1, Vec::new()));
        assert!(records > 0);
        for (target, run) in [
            ("segment", super::segment as fn(&[u8])),
            ("block", super::block),
            ("index", super::index),
            ("batch", super::batch),
            ("jsonl", super::jsonl),
            ("query", super::query),
        ] {
            for entry in std::fs::read_dir(out.join(target)).unwrap() {
                let seed = std::fs::read(entry.unwrap().path()).unwrap();
                run(&seed);
                for at in (0..seed.len()).step_by(seed.len() / 64 + 1) {
                    let mut damaged = seed.clone();
                    damaged[at] ^= 0x5a;
                    run(&damaged);
                    run(&seed[..at]);
                }
            }
        }
    }
}
