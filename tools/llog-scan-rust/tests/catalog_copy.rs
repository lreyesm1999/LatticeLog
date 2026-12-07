//! Format §3.6 (QA-02): `verify` compares a sealed segment's catalog blocks with its footer's copy.
use llog_scan::server::local::{self, LocalStore, Selection};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let unique = format!(
            "{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(format!("latticelog-catalog-{unique}"));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn store() -> Dir {
    let dir = Dir::new();
    local::initialize(&dir.0).unwrap();
    let mut input =
        String::from("{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n");
    for (reference, service) in [(1, "checkout"), (2, "payments")] {
        input += &json!({"type": "context", "ref": reference, "kind": "Resource",
            "attributes": [["service.name", service]]})
        .to_string();
        input.push('\n');
    }
    for seq in 1..=50u64 {
        input += &json!({"type": "record", "seq": seq.to_string(), "severity_number": 9,
            "time": format!("2026-01-01T00:00:{:02}Z", seq), "context": 1 + seq % 2,
            "event": "step", "body": format!("event {seq}")})
        .to_string();
        input.push('\n');
    }
    local::import_from(&dir.0, &mut input.as_bytes()).unwrap();
    dir
}

fn segments(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<_> = fs::read_dir(dir.join("segments"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "llog"))
        .collect();
    files.sort();
    files
}

/// Rewrites the first uncompressed Context block that contains `from` with `to` in its place (same length). With
/// `fix_crc`, both CRCs of the frame are recomputed, so that only the comparison with the footer can tell.
fn patch_context_block(path: &Path, from: &[u8], to: &[u8], fix_crc: bool) {
    assert_eq!(from.len(), to.len());
    let mut bytes = fs::read(path).unwrap();
    let mut offset = 40;
    loop {
        let header = &bytes[offset..offset + 24];
        let kind = header[0];
        assert_ne!(kind, 15, "no Context block with {from:?}");
        let stored = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        let start = offset + 24;
        let payload = &bytes[start..start + stored];
        if kind == 2
            && header[2] == 0
            && let Some(at) = payload
                .windows(from.len())
                .position(|window| window == from)
        {
            bytes[start + at..start + at + to.len()].copy_from_slice(to);
            if fix_crc {
                let crc = crc32fast::hash(&bytes[start..start + stored]);
                bytes[offset + 16..offset + 20].copy_from_slice(&crc.to_le_bytes());
                let crc = crc32fast::hash(&bytes[offset..offset + 20]);
                bytes[offset + 20..offset + 24].copy_from_slice(&crc.to_le_bytes());
            }
            fs::write(path, bytes).unwrap();
            return;
        }
        offset = start + stored;
    }
}

fn kinds(report: &Value) -> Vec<String> {
    report["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|issue| issue["kind"].as_str().unwrap().to_owned())
        .collect()
}

fn services(dir: &Path) -> Vec<String> {
    let store = LocalStore::open(dir).unwrap();
    let found = store
        .query(Selection::default(), None, 100, false, true)
        .unwrap();
    found["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["service"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_catalog_block_that_differs_from_the_footer_copy_is_reported_and_loses_nothing() {
    let dir = store();
    let files = segments(&dir.0);
    let before = local::verify(&dir.0).unwrap();
    assert_eq!(before["ok"], true, "{before}");
    let sealed = files
        .iter()
        .find(|path| local::verify(path).unwrap()["ok"] == true)
        .expect("a sealed segment")
        .clone();
    let read_before = services(&dir.0);

    patch_context_block(&sealed, b"checkout", b"checkouT", true);
    for report in [
        local::verify(&dir.0).unwrap(),
        local::verify(&sealed).unwrap(),
    ] {
        assert_eq!(report["ok"], false, "{report}");
        assert!(
            kinds(&report).contains(&"CatalogMismatch".to_owned()),
            "{report}"
        );
        let issue = &report["issues"][0];
        assert_eq!(issue["lost_records"], 0);
        assert_eq!(issue["file"], sealed.file_name().unwrap().to_str().unwrap());
        assert_eq!(report["records"], before["records"]);
    }
    // Records are read with the footer's copy: nothing changes for a reader.
    assert_eq!(services(&dir.0), read_before);
    assert!(read_before.contains(&"checkout".to_owned()));
}

#[test]
fn an_unreadable_catalog_block_is_reported_and_loses_nothing() {
    let dir = store();
    let sealed = segments(&dir.0)
        .into_iter()
        .find(|path| local::verify(path).unwrap()["ok"] == true)
        .expect("a sealed segment");
    let read_before = services(&dir.0);
    patch_context_block(&sealed, b"payments", b"paymentz", false);
    let report = local::verify(&dir.0).unwrap();
    assert_eq!(kinds(&report), ["CorruptCatalogBlock"], "{report}");
    assert_eq!(report["issues"][0]["lost_records"], 0);
    assert_eq!(services(&dir.0), read_before);
}
