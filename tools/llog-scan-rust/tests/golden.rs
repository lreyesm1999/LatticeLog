use llog_scan::{Event, Filter, Scanner};
use std::path::{Path, PathBuf};

fn golden(version: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/GoldenFiles")
        .join(version)
}

fn fixture_time(time: &str) -> i64 {
    assert!(time.starts_with("2025-11-17T") && time.ends_with('Z'));
    let numeric = |part: &str| part.parse::<i64>().unwrap();
    let midnight = 1_763_337_600;
    let seconds =
        numeric(&time[11..13]) * 3600 + numeric(&time[14..16]) * 60 + numeric(&time[17..19]);
    (midnight + seconds) * 1_000_000_000 + numeric(&time[20..29])
}

fn read_expected(dir: &Path) -> Vec<Event> {
    std::fs::read_to_string(dir.join("expected.llog.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|entry| entry["type"] == "record")
        .map(|entry| Event {
            sequence: entry["seq"].as_str().unwrap().parse().unwrap(),
            timestamp: fixture_time(entry["time"].as_str().unwrap()),
            severity: entry["severity_number"].as_u64().unwrap() as u8,
        })
        .collect()
}

#[test]
fn matches_reference_projections_for_all_versions_codecs_and_compressions() {
    let mut scanner = Scanner::default();
    for version in ["v0.1", "v0.2", "v0.3"] {
        let dir = golden(version);
        let expected = read_expected(&dir);
        for codec in ["raw", "structural", "contextual"] {
            for compression in ["", "-deflate"] {
                let path = dir.join(format!("{codec}{compression}.llog"));
                let mut actual = Vec::new();
                let count = scanner
                    .scan(&path, Filter::default(), |event| actual.push(event))
                    .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                assert_eq!(count, expected.len() as u64, "{}", path.display());
                assert_eq!(actual, expected, "{}", path.display());
            }
        }
    }
}

#[test]
fn filters_inclusively_and_keeps_file_order() {
    let dir = golden("v0.3");
    let expected = read_expected(&dir);
    let mut actual = Vec::new();
    let filter = Filter {
        min_severity: 17,
        since: Some(expected[2].timestamp),
        until: Some(expected[4].timestamp),
    };
    let scanned = Scanner::default()
        .scan(dir.join("contextual-deflate.llog"), filter, |event| {
            actual.push(event)
        })
        .unwrap();
    assert_eq!(scanned, expected.len() as u64);
    assert_eq!(actual, expected[2..5]);
}

/// Format 0.4: an ingest segment with compact contexts `ingest` (required feature bit 0).
#[test]
fn reads_compact_ingest_contexts_and_refuses_unknown_required_features() {
    let mut scanner = Scanner::default();
    let dir = golden("v0.4");
    let expected = read_expected(&dir);
    let path = dir.join("contextual-deflate.llog");
    let mut actual = Vec::new();
    scanner
        .scan(&path, Filter::default(), |event| actual.push(event))
        .unwrap();
    assert_eq!(actual, expected);
    let mut indexed = Vec::new();
    scanner
        .scan_indexed(&path, Filter::default(), |event| indexed.push(event))
        .unwrap();
    assert_eq!(indexed, expected);

    // The same file with required feature bit 1, which no reader knows yet, and a valid header checksum.
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[12] |= 2;
    let crc = crc32fast::hash(&bytes[..36]);
    bytes[36..40].copy_from_slice(&crc.to_le_bytes());
    let unknown =
        std::env::temp_dir().join(format!("latticelog-required-{}.llog", std::process::id()));
    std::fs::write(&unknown, bytes).unwrap();
    let result = scanner.scan(&unknown, Filter::default(), |_| {});
    std::fs::remove_file(&unknown).unwrap();
    assert!(result.is_err());
}

#[test]
fn refuses_corrupt_or_truncated_segments() {
    let mut scanner = Scanner::default();
    for version in ["v0.1", "v0.2", "v0.3", "v0.4"] {
        for file in ["corrupt-bitflip.llog", "corrupt-truncated.llog"] {
            let path = golden(version).join(file);
            assert!(
                scanner.scan(&path, Filter::default(), |_| {}).is_err(),
                "{}",
                path.display()
            );
            assert!(
                scanner
                    .scan_indexed(&path, Filter::default(), |_| {})
                    .is_err(),
                "{}",
                path.display()
            );
        }
    }
}

#[test]
fn indexed_scan_matches_full_scan_across_formats_and_filters() {
    let mut scanner = Scanner::default();
    for version in ["v0.1", "v0.2", "v0.3"] {
        let dir = golden(version);
        let events = read_expected(&dir);
        for codec in ["raw", "structural", "contextual"] {
            for compression in ["", "-deflate"] {
                let path = dir.join(format!("{codec}{compression}.llog"));
                let filters = [
                    Filter::default(),
                    Filter {
                        since: Some(events[12].timestamp),
                        until: Some(events[13].timestamp),
                        ..Filter::default()
                    },
                    Filter {
                        min_severity: 21,
                        ..Filter::default()
                    },
                    Filter {
                        min_severity: 22,
                        ..Filter::default()
                    },
                ];
                for filter in filters {
                    let mut expected = Vec::new();
                    scanner
                        .scan(&path, filter, |event| expected.push(event))
                        .unwrap();
                    let mut actual = Vec::new();
                    let stats = scanner
                        .scan_indexed(&path, filter, |event| actual.push(event))
                        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                    assert_eq!(actual, expected, "{} {filter:?}", path.display());
                    if filter.min_severity == 22 {
                        assert!(stats.segment_pruned);
                        assert_eq!(stats.records, 0);
                    } else if filter.since.is_some()
                        || (filter.min_severity == 21 && version == "v0.3")
                    {
                        assert!(stats.blocks_pruned > 0);
                        assert!(stats.records < events.len() as u64);
                    } else {
                        assert_eq!(stats.records, events.len() as u64);
                    }
                }
            }
        }
    }
}
