//! The block index may only skip work. Every query here runs with the index and as an exhaustive scan, on stores whose
//! index files are fresh, compacted, missing, damaged or stale.
#![cfg(feature = "server-pilot")]

use llog_scan::server::local::{self, LocalStore, Selection};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    io::Cursor,
    path::{Path, PathBuf},
};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "latticelog-index-{name}-{}-{unique}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn indexes(&self) -> Vec<PathBuf> {
        let mut paths: Vec<_> = fs::read_dir(self.0.join("index"))
            .map(|items| items.map(|item| item.unwrap().path()).collect())
            .unwrap_or_default();
        paths.sort();
        paths
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// splitmix64
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }
}

const NAMES: [&str; 6] = ["id", "n", "mixed", "ratio", "key", "odd name"];
const TWO_53: i64 = 1 << 53;

fn uuid(n: u64) -> String {
    format!("0f0e0d0c-0b0a-4908-8706-{n:012x}")
}

/// A value of one of the stored kinds, from a small domain so that equal values and near misses are common.
fn value(random: &mut Random, kinds: &[u64]) -> Value {
    match *random.pick(kinds) {
        0 => Value::Null,
        1 => json!(random.below(2) == 0),
        2..=5 => json!(random.below(9) as i64 - 4),
        6 => json!(TWO_53 + random.below(4) as i64),
        7 => json!({"$u64": (u64::MAX - random.below(3)).to_string()}),
        8 => json!({"$u64": random.below(9).to_string()}),
        9 | 10 => json!(random.below(40) as f64 / 4.0 - 5.0),
        11 => random
            .pick(&[
                json!({"$f64": "Infinity"}),
                json!({"$f64": "-Infinity"}),
                json!({"$f64bits": "7ff8000000000000"}),
                json!(-0.0),
            ])
            .clone(),
        12 | 13 => json!(
            random
                .pick(&["alpha", "Alpha", "béta", "7", "3", "true", ""])
                .to_string()
        ),
        14 => json!({"$uuid": uuid(random.below(4))}),
        15 => json!(uuid(random.below(4))),
        16 => json!({"$dec": *random.pick(&["3", "3.0", "-1.50"])}),
        17 => json!({"$ts": "2026-01-01T00:00:00.000000000Z"}),
        18 => json!({"$dur_ns": "3"}),
        _ => json!([1, "alpha"]),
    }
}

fn records(random: &mut Random, count: u64, part: u64) -> String {
    let mut out =
        String::from("{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n");
    for (i, service) in ["api", "jobs"].iter().enumerate() {
        out += &json!({"type": "context", "ref": i + 1, "kind": "Resource",
            "attributes": [["service.name", service]]})
        .to_string();
        out.push('\n');
    }
    let kinds: Vec<Vec<u64>> = NAMES
        .iter()
        .map(|_| (0..1 + random.below(3)).map(|_| random.below(20)).collect())
        .collect();
    for seq in 1..=count {
        let mut record = json!({"type": "record", "seq": seq.to_string(), "severity_number": random.below(25),
            "time": format!("2026-01-01T00:{part:02}:{:02}Z", random.below(60))});
        if random.below(3) != 0 {
            record["context"] = json!(1 + random.below(2));
        }
        if random.below(4) != 0 {
            record["event"] = json!(format!("event.{}", random.below(3) + part % 4));
        }
        if random.below(2) == 0 {
            record["trace_id"] = json!(format!("{:032x}", 0xabc0 + part * 4 + random.below(3)));
        }
        if random.below(3) == 0 {
            record["operation_id"] = json!(format!("op-{}", part + random.below(3)));
        }
        if random.below(3) == 0 {
            record["correlation_id"] = json!(format!("corr-{}", part + random.below(3)));
        }
        if random.below(6) == 0 {
            record["exception"] = json!({"type": format!("Error{}", part % 5), "message": "boom"});
        }
        // Parts differ in the attributes they hold and in the kinds of their values, so that blocks can be ruled out.
        let mut attributes = Vec::new();
        for (i, name) in NAMES.iter().enumerate() {
            if (part + i as u64).is_multiple_of(3) || random.below(5) != 0 {
                continue;
            }
            let value = match *name {
                "id" => json!((part * 100 + random.below(50)) as i64),
                "key" => json!(format!("key-{}", part * 10 + random.below(9))),
                "ratio" => json!(part as f64 + random.below(10) as f64 / 10.0),
                _ => value(random, &kinds[i]),
            };
            attributes.push(json!([name, value]));
        }
        if random.below(40) == 0 {
            attributes.push(json!(["id", "a second value under the same name"]));
        }
        record["attributes"] = json!(attributes);
        out += &record.to_string();
        out.push('\n');
    }
    out
}

fn literal(random: &mut Random) -> String {
    match random.below(16) {
        0 => "null".into(),
        1 => "true".into(),
        2..=5 => (random.below(9) as i64 - 4).to_string(),
        6 => (TWO_53 + random.below(4) as i64).to_string(),
        7 => (u64::MAX - random.below(3)).to_string(),
        8 => format!("{}.5", random.below(5)),
        9 => "'alpha'".into(),
        10 => "'7'".into(),
        11 => "3.0".into(),
        12 => format!("'{}'", uuid(random.below(5)).to_uppercase()),
        13 => "1e3".into(),
        14 => (random.below(3000)).to_string(),
        _ => format!("'key-{}'", random.below(300)),
    }
}

fn condition(random: &mut Random, depth: u8) -> String {
    let operators = ["=", "!=", "<", "<=", ">", ">="];
    match random.below(if depth == 0 { 12 } else { 16 }) {
        0..=5 => format!(
            "`{}` {} {}",
            random.pick(&NAMES),
            random.pick(&operators),
            literal(random)
        ),
        6 => format!(
            "`{}` IN ({}, {})",
            random.pick(&NAMES),
            literal(random),
            literal(random)
        ),
        7 => format!(
            "trace_id {} '{:032X}'",
            random.pick(&["=", "!="]),
            0xabc0 + random.below(140)
        ),
        8 => format!(
            "{} = '{}-{}'",
            random.pick(&["operation_id", "correlation_id"]),
            random.pick(&["op", "corr"]),
            random.below(36)
        ),
        9 => format!("exception.type = Error{}", random.below(7)),
        10 => format!("EXISTS(`{}`)", random.pick(&NAMES)),
        11 => format!(
            "{} = '{}'",
            random.pick(&["event", "service"]),
            random.pick(&["event.1", "event.9", "api", "none"])
        ),
        12 => format!("NOT ({})", condition(random, depth - 1)),
        13 => format!("`{}` CONTAINS 'a'", random.pick(&NAMES)),
        14 => format!(
            "({} OR {})",
            condition(random, depth - 1),
            condition(random, depth - 1)
        ),
        _ => format!(
            "({} AND {})",
            condition(random, depth - 1),
            condition(random, depth - 1)
        ),
    }
}

fn query(store: &LocalStore, filter: &str, descending: bool, use_index: bool) -> Value {
    let selection = Selection {
        filter: filter.into(),
        descending,
        ..Selection::default()
    };
    store
        .query(selection, None, 10_000, false, use_index)
        .unwrap_or_else(|error| panic!("{filter}: {error}"))
}

/// Runs the filters both ways; returns how many blocks the index skipped in total.
fn compare(store: &Path, filters: &[String]) -> u64 {
    let store = LocalStore::open(store).unwrap();
    let mut skipped = 0;
    for (i, filter) in filters.iter().enumerate() {
        let indexed = query(&store, filter, i % 2 == 1, true);
        let scanned = query(&store, filter, i % 2 == 1, false);
        assert_eq!(indexed["events"], scanned["events"], "{filter}");
        assert_eq!(indexed["coverage"], scanned["coverage"], "{filter}");
        skipped += indexed["stats"]["blocks_pruned"].as_u64().unwrap();
    }
    skipped
}

fn stats(store: &LocalStore, by: &str, filter: &str) -> Value {
    let selection = Selection {
        filter: filter.into(),
        ..Selection::default()
    };
    store.stats(selection, Some(by), None, 100).unwrap()
}

#[test]
fn every_indexed_answer_equals_the_exhaustive_scan() {
    let dir = Dir::new("differential");
    let mut random = Random(42);
    for part in 0..30 {
        let text = records(&mut random, 60, part);
        local::import_from(&dir.0, &mut Cursor::new(text)).unwrap();
    }
    let mut filters: Vec<_> = (0..500).map(|_| condition(&mut random, 3)).collect();
    // Plain comparisons prune the most, and they cover the kinds of the literals against the kinds of the values.
    filters.extend((0..1000).map(|_| condition(&mut random, 0)));
    assert_eq!(dir.indexes().len(), 30);
    let checked = local::block_index(&dir.0, false, true).unwrap();
    assert_eq!(checked["valid"], 30, "{checked}");
    let fresh = compare(&dir.0, &filters);
    assert!(fresh > 1000, "the index skipped only {fresh} blocks");

    // Counts taken from the index equal the counts of a scan (a filter that is true for all records forces one).
    let store = LocalStore::open(&dir.0).unwrap();
    for by in ["event", "level", "service"] {
        let (quick, scanned) = (stats(&store, by, ""), stats(&store, by, "seq >= 1"));
        assert_eq!(quick["groups"], scanned["groups"], "{by}");
        assert_eq!(quick["total"], 1800);
        assert_eq!(quick["from_index_only"], by != "service");
        assert_eq!(scanned["from_index_only"], false);
    }
    drop(store);

    // Compaction replaces the segments and their indexes.
    assert_eq!(local::compact(&dir.0, "fast", 256).unwrap().len(), 1);
    local::repair(&dir.0).unwrap();
    assert_eq!(dir.indexes().len(), 1);
    assert_eq!(local::block_index(&dir.0, false, true).unwrap()["valid"], 1);
    let compacted = compare(&dir.0, &filters);
    assert!(compacted > 100, "{compacted}"); // one block now, so only whole-store answers are skipped

    // Without the file nothing but speed changes; it can be rebuilt, and the bytes are the same.
    let path = dir.indexes().remove(0);
    let original = fs::read(&path).unwrap();
    fs::remove_file(&path).unwrap();
    let without = compare(&dir.0, &filters[..300]);
    assert!(without < compacted);
    assert_eq!(
        local::block_index(&dir.0, false, false).unwrap()["segments_built"],
        1
    );
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn damaged_or_foreign_index_files_are_ignored() {
    let dir = Dir::new("damaged");
    let mut random = Random(7);
    for part in 0..2 {
        let text = records(&mut random, 300, part);
        local::import_from(&dir.0, &mut Cursor::new(text)).unwrap();
    }
    let filters: Vec<_> = (0..60).map(|_| condition(&mut random, 2)).collect();
    let paths = dir.indexes();
    let originals: Vec<_> = paths.iter().map(|path| fs::read(path).unwrap()).collect();
    for step in 0..60 {
        let mut bytes = originals[0].clone();
        match step % 3 {
            0 => {
                let at = random.below(bytes.len() as u64) as usize;
                bytes[at] ^= 1 << random.below(8);
            }
            1 => bytes.truncate(random.below(bytes.len() as u64) as usize),
            _ => bytes.extend([0; 9]),
        }
        fs::write(&paths[0], bytes).unwrap();
        compare(&dir.0, &filters[..6]);
    }
    // The index of another segment.
    fs::write(&paths[0], &originals[1]).unwrap();
    compare(&dir.0, &filters);
    let checked = local::block_index(&dir.0, false, true).unwrap();
    assert_eq!(checked["different"].as_array().unwrap().len(), 1);
    // The same segment id with other contents (a restored copy next to an old index).
    let other = Dir::new("other");
    let text = records(&mut random, 300, 9);
    local::import_from(&other.0, &mut Cursor::new(text)).unwrap();
    fs::copy(&other.indexes()[0], &paths[0]).unwrap();
    compare(&dir.0, &filters);
    let repaired = local::block_index(&dir.0, false, false).unwrap();
    assert_eq!(repaired["segments_built"], 1);
    assert_eq!(fs::read(&paths[0]).unwrap(), originals[0]);
}

#[test]
fn an_index_of_equally_long_contents_is_still_foreign() {
    // Small enough to be stored uncompressed, so both segments have the same id, offsets and lengths.
    let store = |name: &str, value: &str| {
        let dir = Dir::new(name);
        let text = format!(
            "{}\n{}\n",
            json!({"type": "header", "format": "latticelog.jsonl", "version": 1}),
            json!({"type": "record", "seq": "1", "time": "2026-01-01T00:00:00Z", "severity_number": 9,
                "attributes": [["key", value]]})
        );
        local::import_from(&dir.0, &mut Cursor::new(text)).unwrap();
        dir
    };
    let (first, second) = (store("same-a", "aaaa"), store("same-b", "bbbb"));
    let length = |dir: &Dir| {
        let path = dir.0.join("segments/seg-0000000001.llog");
        fs::metadata(path).unwrap().len()
    };
    assert_eq!(length(&first), length(&second));
    fs::copy(&second.indexes()[0], &first.indexes()[0]).unwrap();
    let opened = LocalStore::open(&first.0).unwrap();
    let reply = query(&opened, "key = 'aaaa'", false, true);
    assert_eq!(reply["events"].as_array().unwrap().len(), 1);
    assert_eq!(reply["stats"]["segments_without_block_index"], 1);
}

#[test]
fn values_that_compare_unusually_are_not_ruled_out() {
    let dir = Dir::new("edges");
    let nan = json!({"$f64bits": "7ff8000000000000"});
    let mut text = String::from(
        "{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}
",
    );
    for (i, attributes) in [
        json!([
            ["ratio", nan],
            ["zero", 0],
            ["big", TWO_53 + 1],
            ["mixed", 5]
        ]),
        json!([
            ["ratio", 100.5],
            ["zero", 0],
            ["big", TWO_53 + 1],
            ["mixed", "900"]
        ]),
    ]
    .iter()
    .enumerate()
    {
        text +=
            &json!({"type": "record", "seq": (i + 1).to_string(), "time": "2026-01-01T00:00:00Z",
            "severity_number": 9, "attributes": attributes})
            .to_string();
        text.push('\n');
    }
    local::import_from(&dir.0, &mut Cursor::new(text)).unwrap();
    let store = LocalStore::open(&dir.0).unwrap();
    for (filter, expected) in [
        ("ratio < 5", 1), // NaN orders below every number
        ("ratio > 5", 1),
        ("zero = -0.0", 2),
        ("zero >= -0.0", 2),
        ("big = 9007199254740993", 2),
        ("big > 9007199254740992", 2),
        ("big < 9007199254740992", 0),
        ("mixed = 900", 1), // compared as text
        ("mixed > 6", 1),
        ("mixed = '5'", 0),
    ] {
        for use_index in [true, false] {
            let reply = query(&store, filter, false, use_index);
            let events = reply["events"].as_array().unwrap().len();
            assert_eq!(events, expected, "{filter} (index: {use_index})");
        }
    }
}

#[test]
fn selective_lookups_report_what_ruled_blocks_out() {
    let dir = Dir::new("explain");
    let mut text =
        String::from("{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n");
    for seq in 1..=20_000u64 {
        text += &json!({"type": "record", "seq": seq.to_string(), "time": "2026-01-01T00:00:00Z",
            "severity_number": 9, "trace_id": format!("{:032x}", seq / 8 + 1),
            "attributes": [["orderId", seq / 8], ["elapsedMs", (seq % 100) as f64 + 0.5]]})
        .to_string();
        text.push('\n');
    }
    local::import_from(&dir.0, &mut Cursor::new(text)).unwrap();
    let store = LocalStore::open(&dir.0).unwrap();
    for (filter, reason, expected) in [
        ("attr.orderId = 1234", "attribute_filter", 8),
        ("attr.orderId = -1", "attribute_filter", 0),
        ("attr.orderId > 2490", "attribute_range", 73),
        ("attr.elapsedMs > 1000", "attribute_range", 0),
        ("attr.unknown != 1", "attribute_absent", 0),
        (
            "trace_id = '000000000000000000000000000004d3'",
            "id_filter",
            8,
        ),
        (
            "trace_id = 'ffffffffffffffffffffffffffffffff'",
            "segment_id_filter",
            0,
        ),
    ] {
        let reply = query(&store, filter, false, true);
        let events = reply["events"].as_array().unwrap().len();
        assert_eq!(events, expected, "{filter}");
        assert!(
            reply["stats"]["pruned_by"][reason].as_u64().unwrap_or(0) > 0,
            "{filter}: {}",
            reply["stats"]
        );
        assert_eq!(reply["stats"]["segments_without_block_index"], 0);
    }
    let reply = store
        .query(
            Selection {
                filter: "attr.orderId = 1 AND NOT text CONTAINS 'x'".into(),
                ..Selection::default()
            },
            None,
            10,
            true,
            true,
        )
        .unwrap();
    let conditions = reply["explain"]["conditions"].as_array().unwrap();
    assert_eq!(conditions.len(), 2);
    assert!(conditions[1]["index"].as_str().unwrap().starts_with("none"));
}

#[test]
fn golden_segments_of_every_codec_can_be_indexed() {
    for file in ["raw", "structural", "contextual", "contextual-deflate"] {
        for version in ["v0.1", "v0.2", "v0.3"] {
            let dir = Dir::new("golden");
            local::initialize(&dir.0).unwrap();
            let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/GoldenFiles")
                .join(version)
                .join(format!("{file}.llog"));
            let bytes = fs::read(golden).unwrap();
            let id = u64::from_le_bytes(bytes[20..28].try_into().unwrap());
            fs::create_dir_all(dir.0.join("segments")).unwrap();
            fs::write(
                dir.0.join("segments").join(format!("seg-{id:010}.llog")),
                bytes,
            )
            .unwrap();
            let built = local::block_index(&dir.0, false, false).unwrap();
            assert_eq!(built["segments_built"], 1, "{version}/{file}");
            let store = LocalStore::open(&dir.0).unwrap();
            let all = query(&store, "", false, false);
            let mut filters = BTreeSet::new();
            for event in all["events"].as_array().unwrap() {
                for field in [
                    "trace_id",
                    "operation_id",
                    "correlation_id",
                    "event",
                    "service",
                ] {
                    if let Some(text) = event[field].as_str() {
                        filters.insert(format!("{field} = '{text}'"));
                    }
                }
                for (name, value) in event["attributes"].as_object().into_iter().flatten() {
                    match value {
                        Value::String(text) => {
                            filters.insert(format!("`{name}` = '{}'", text.replace('\'', "''")))
                        }
                        Value::Number(number) => filters.insert(format!("`{name}` = {number}")),
                        _ => filters.insert(format!("EXISTS(`{name}`)")),
                    };
                }
            }
            assert!(!filters.is_empty());
            drop(store);
            compare(&dir.0, &filters.into_iter().collect::<Vec<_>>());
        }
    }
}

#[test]
fn a_pass_without_new_lines_leaves_the_store_untouched() {
    let dir = Dir::new("refresh");
    let store = dir.0.join("store");
    let checkpoint = dir.0.join("checkpoint.json");
    let log = dir.0.join("latticelog-00000000000000000001.jsonl");
    let line = |seq: u64| {
        json!({"type": "record", "seq": seq.to_string(), "time": "2026-01-01T00:00:00Z", "severity_number": 9})
            .to_string()
            + "\n"
    };
    let mut text =
        String::from("{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n");
    text += &line(1);
    fs::write(&log, &text).unwrap();
    let files = [log.clone()];
    let refresh = || local::index_sdk_files(&store, &checkpoint, &files).unwrap();
    let segments = || -> Vec<Vec<u8>> {
        let mut paths: Vec<_> = fs::read_dir(store.join("segments"))
            .unwrap()
            .map(|item| item.unwrap().path())
            .collect();
        paths.sort();
        paths.iter().map(|path| fs::read(path).unwrap()).collect()
    };
    assert_eq!(refresh(), 1);
    let before = segments();
    assert_eq!(refresh(), 0);
    // An incomplete last line is not new data.
    fs::write(&log, text.clone() + "{\"type\":\"rec").unwrap();
    assert_eq!(refresh(), 0);
    assert_eq!(segments(), before);
    // Complete lines are, and so is a file that replaced the indexed one.
    text += &line(2);
    fs::write(&log, &text).unwrap();
    assert_eq!(refresh(), 1);
    let rotated = "{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n"
        .to_owned()
        + &line(3)
        + &line(4);
    fs::write(&log, rotated).unwrap();
    assert_eq!(refresh(), 2);
    assert_eq!(refresh(), 0);
    let opened = LocalStore::open(&store).unwrap();
    assert_eq!(opened.last_sequence(), 4);
    assert_eq!(segments().len(), 1);
}

#[test]
fn small_passes_continue_one_segment_and_its_index_is_the_same() {
    let dir = Dir::new("passes");
    let store = dir.0.join("store");
    let checkpoint = dir.0.join("checkpoint.json");
    let log = dir.0.join("latticelog-00000000000000000001.jsonl");
    let mut random = Random(5);
    // The same records in many passes and in one.
    let text = records(&mut random, 400, 2);
    let lines: Vec<_> = text.lines().collect();
    let (head, rows) = lines.split_at(3);
    fs::write(&log, head.join("\n") + "\n").unwrap();
    for pass in rows.chunks(9) {
        let mut log = fs::OpenOptions::new().append(true).open(&log).unwrap();
        std::io::Write::write_all(&mut log, (pass.join("\n") + "\n").as_bytes()).unwrap();
        drop(log);
        let indexed = local::index_sdk_files(
            &store,
            &checkpoint,
            std::slice::from_ref(&dir.0.join("latticelog-00000000000000000001.jsonl")),
        );
        assert_eq!(indexed.unwrap(), pass.len() as u64);
        // A store with a segment left open is whole: it is counted, verified and queried.
        let verified = local::verify(&store).unwrap();
        assert_eq!(verified["ok"], true, "{verified}");
        assert_eq!(verified["open_segments"], 1);
    }
    let catalog = LocalStore::open(&store).unwrap().catalog();
    assert_eq!(catalog["segments"].as_array().unwrap().len(), 1);
    assert_eq!(catalog["segments"][0]["records"], 400);
    assert!(catalog["segments"][0]["max_time"].is_string());
    let once = Dir::new("once");
    local::import_from(&once.0, &mut Cursor::new(&text)).unwrap();
    let open = exported(&store);
    assert_eq!(open, exported(&once.0));
    // Sealing it later writes the footer and the index of all the passes.
    local::repair(&store).unwrap();
    assert_eq!(exported(&store), open);
    assert_eq!(local::block_index(&store, false, true).unwrap()["valid"], 1);
    assert_eq!(local::verify(&store).unwrap()["open_segments"], 0);
    let filters: Vec<_> = (0..300).map(|_| condition(&mut random, 2)).collect();
    compare(&store, &filters);
    let contexts = |store: &Path| {
        let mut output = Vec::new();
        let opened = LocalStore::open(store).unwrap();
        opened.export(Selection::default(), &mut output).unwrap();
        String::from_utf8(output)
            .unwrap()
            .matches("\"type\":\"context\"")
            .count()
    };
    assert_eq!(contexts(&store), contexts(&once.0));

    // A segment recorded as sealed that has no footer lost data: it is reported, and it is not continued.
    let path = store.join("segments/seg-0000000001.llog");
    let bytes = fs::read(&path).unwrap();
    let footer = u64::from_le_bytes(
        bytes[bytes.len() - 20..bytes.len() - 12]
            .try_into()
            .unwrap(),
    );
    let manifest = fs::read_to_string(store.join("MANIFEST.jsonl")).unwrap_or_default();
    let entry = json!({"op": "segment_sealed", "id": 1, "at": "2026-01-01T00:00:00Z"}).to_string();
    let line = format!("{:08x} {entry}\n", crc32fast::hash(entry.as_bytes()));
    fs::write(store.join("MANIFEST.jsonl"), manifest + &line).unwrap();
    fs::write(&path, &bytes[..footer as usize]).unwrap();
    let verified = local::verify(&store).unwrap();
    assert_eq!(verified["issues"][0]["kind"], "MissingFooter");
    assert_eq!(verified["open_segments"], 0);
    let mut log = fs::OpenOptions::new().append(true).open(&log).unwrap();
    std::io::Write::write_all(
        &mut log,
        (rows[0].replacen("\"seq\":\"1\"", "\"seq\":\"401\"", 1) + "\n").as_bytes(),
    )
    .unwrap();
    drop(log);
    let files = [dir.0.join("latticelog-00000000000000000001.jsonl")];
    assert_eq!(
        local::index_sdk_files(&store, &checkpoint, &files).unwrap(),
        1
    );
    assert_eq!(fs::read_dir(store.join("segments")).unwrap().count(), 2);
    assert_eq!(exported(&store).len(), 401);
}

#[test]
fn a_large_pass_seals_its_segment() {
    let dir = Dir::new("large-pass");
    let store = dir.0.join("store");
    let log = dir.0.join("latticelog-00000000000000000001.jsonl");
    let mut random = Random(6);
    let mut text =
        String::from("{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n");
    for seq in 1..=60_000u64 {
        text += &json!({"type": "record", "seq": seq.to_string(), "time": "2026-01-01T00:00:00Z",
            "severity_number": 9, "body": format!("{:016x}{:016x}{:016x}", random.next(), random.next(), random.next())})
        .to_string();
        text.push('\n');
    }
    fs::write(&log, text).unwrap();
    let files = [log];
    let checkpoint = dir.0.join("checkpoint.json");
    local::index_sdk_files(&store, &checkpoint, &files).unwrap();
    assert_eq!(local::verify(&store).unwrap()["open_segments"], 0);
}

/// Exported records with their schema and context definitions in place of segment-local references.
fn exported(store: &Path) -> Vec<Value> {
    // In this process: starting another one briefly duplicates the lock files that tests on other threads hold.
    let mut output = Vec::new();
    let partial = LocalStore::open(store)
        .unwrap()
        .export(Selection::default(), &mut output)
        .unwrap();
    assert!(!partial);
    resolved(&String::from_utf8(output).unwrap())
}

fn resolved(text: &str) -> Vec<Value> {
    let mut definitions = std::collections::HashMap::new();
    let mut records = Vec::new();
    for line in text.lines() {
        let mut value: Value = serde_json::from_str(line).unwrap();
        let kind = value["type"].as_str().unwrap().to_owned();
        let object = value.as_object_mut().unwrap();
        for (field, table) in [
            ("schema", "schema"),
            ("context", "context"),
            ("parent", "context"),
        ] {
            if let Some(reference) = object.get(field).and_then(Value::as_i64) {
                let definition: &Value = &definitions[&(table.to_owned(), reference)];
                object.insert(field.into(), definition.clone());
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

/// Codecs of the records blocks in a store's segments.
fn codecs(store: &Path) -> BTreeSet<u8> {
    let mut found = BTreeSet::new();
    for item in fs::read_dir(store.join("segments")).unwrap() {
        let bytes = fs::read(item.unwrap().path()).unwrap();
        let mut at = 40;
        while at + 24 < bytes.len() - 20 {
            if bytes[at] == 3 {
                found.insert(bytes[at + 1]);
            }
            at += 24 + u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        }
    }
    found
}

#[test]
fn records_written_in_the_contextual_codec_read_back_exactly() {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/GoldenFiles/v0.3");
    let raw = Dir::new("codec-raw");
    local::initialize(&raw.0).unwrap();
    let bytes = fs::read(golden.join("raw.llog")).unwrap();
    let id = u64::from_le_bytes(bytes[20..28].try_into().unwrap());
    fs::write(
        raw.0.join("segments").join(format!("seg-{id:010}.llog")),
        bytes,
    )
    .unwrap();
    let reference = exported(&raw.0);
    // Enough copies of the golden records for the codec to apply. Between them they hold every value kind, nested
    // values, exceptions, shaped attributes, a UTF-16 string and all link fields.
    let expected = fs::read_to_string(golden.join("expected.llog.jsonl")).unwrap();
    let (heads, rows): (Vec<_>, Vec<_>) = expected
        .lines()
        .partition(|line| !line.contains("\"type\":\"record\""));
    let mut text = heads.join("\n") + "\n";
    for _ in 0..3 {
        text += &(rows.join("\n") + "\n");
    }
    let dir = Dir::new("codec");
    local::import_from(&dir.0, &mut Cursor::new(text)).unwrap();
    assert_eq!(codecs(&dir.0), BTreeSet::from([2]));
    let check = |store: &Path, reference: &[Value], times: usize| {
        let mut actual = exported(store);
        assert_eq!(actual.len(), reference.len() * times);
        for (i, record) in actual.iter_mut().enumerate() {
            assert_eq!(record["seq"], (i + 1).to_string());
            record["seq"] = reference[i % reference.len()]["seq"].clone();
            assert_eq!(*record, reference[i % reference.len()], "record {i}");
        }
    };
    check(&dir.0, &reference, 3);

    // Attributes are only stored by position when they are the schema's fields, in its order.
    let shapes = Dir::new("codec-shapes");
    let mut text = format!(
        "{}\n{}\n",
        json!({"type": "header", "format": "latticelog.jsonl", "version": 1}),
        json!({"type": "schema", "ref": 1, "id": 7, "name": "order", "version": 1, "severity_number": 9, "fields": [
            {"name": "a", "kind": "Int64"}, {"name": "b", "kind": "String"}, {"name": "c", "kind": "Bool"}]})
    );
    let variants = [
        json!([["a", 1], ["b", "x"], ["c", true]]),
        json!([["b", "x"], ["a", 1], ["c", true]]),
        json!([["a", 1], ["b", "x"], ["d", true]]),
        json!([["a", "text"], ["b", null], ["c", 2.5]]),
        json!([["a", 1], ["b", "x"]]),
        json!([["a", 1], ["b", "x"], ["c", false], ["c", true]]),
    ];
    for seq in 1..=60usize {
        text += &json!({"type": "record", "seq": seq.to_string(), "time": "2026-01-01T00:00:00.000000000Z",
            "severity_number": 9, "schema": 1, "attributes": variants[seq % variants.len()]})
        .to_string();
        text.push('\n');
    }
    local::import_from(&shapes.0, &mut Cursor::new(text)).unwrap();
    assert_eq!(codecs(&shapes.0), BTreeSet::from([2]));
    for (i, record) in exported(&shapes.0).iter().enumerate() {
        assert_eq!(record["attributes"], variants[(i + 1) % variants.len()]);
    }

    // Random values of every kind, then compaction, which decodes and encodes everything again.
    let mut random = Random(99);
    let store = Dir::new("codec-random");
    let mut written = Vec::new();
    for part in 0..12 {
        let text = records(&mut random, 500, part);
        written.extend(resolved(&text));
        local::import_from(&store.0, &mut Cursor::new(text)).unwrap();
    }
    let before = exported(&store.0);
    for (record, original) in before.iter().zip(&written) {
        for field in [
            "severity_number",
            "event",
            "trace_id",
            "operation_id",
            "correlation_id",
            "exception",
            "context",
        ] {
            assert_eq!(record[field], original[field]);
        }
        let empty = json!([]);
        assert_eq!(
            record.get("attributes").unwrap_or(&empty),
            &original["attributes"]
        );
    }
    assert_eq!(local::compact(&store.0, "balanced", 256).unwrap().len(), 1);
    assert_eq!(codecs(&store.0), BTreeSet::from([2]));
    assert_eq!(exported(&store.0), before);
    let verified = local::verify(&store.0).unwrap();
    assert_eq!(verified["ok"], true, "{verified}");
}
