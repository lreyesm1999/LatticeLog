//! Crash states of a store, reproduced by cutting and damaging its files: what a killed process leaves (a prefix of what
//! it wrote) and what a power cut can leave (a tail of zeros or garbage). After each one the store opens, keeps every
//! record of every complete block, and producers that resend everything end up with each record exactly once.
use super::{
    Cursor, Namespace, Scope, exchange, hex, local,
    store::{self, AppendError, ReadSnapshot, Store, StoreOptions, WRITE_BUDGET, sidecar},
    walk,
    wire::{Batch, link_hash},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

const PRODUCERS: usize = 2;
const PER_BATCH: u64 = 3;

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let mut suffix = [0; 8];
        getrandom::fill(&mut suffix).unwrap();
        let path = std::env::temp_dir().join(format!("latticelog-crash-{}", hex(&suffix)));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    /// A copy of the store as it is on disk now, without its lock.
    fn snapshot(&self) -> Self {
        let copy = Self::new();
        copy_files(&self.0, &copy.0);
        copy
    }

    fn newest(&self) -> PathBuf {
        let mut paths: Vec<_> = fs::read_dir(self.0.join("segments"))
            .unwrap()
            .map(|item| item.unwrap().path())
            .collect();
        paths.sort();
        paths.pop().unwrap()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_files(from: &Path, to: &Path) {
    for item in fs::read_dir(from).unwrap() {
        let item = item.unwrap();
        let target = to.join(item.file_name());
        if item.file_type().unwrap().is_dir() {
            fs::create_dir(&target).unwrap();
            copy_files(&item.path(), &target);
        } else if item.file_name() != "LOCK" {
            fs::copy(item.path(), target).unwrap();
        }
    }
}

fn batch(producer: usize, number: u64) -> Batch {
    batch_with(producer, number, false)
}

/// With `attribute`, each record has one attribute named after its batch, so that every batch adds a schema.
fn batch_with(producer: usize, number: u64, attribute: bool) -> Batch {
    let id = hex(&[producer as u8 + 1; 16]);
    let first = number * PER_BATCH + 1;
    let mut payload =
        String::from("{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n");
    for seq in first..first + PER_BATCH {
        let attributes = if attribute {
            format!(",\"attributes\":[[\"batch_{producer}_{number}\",{seq}]]")
        } else {
            String::new()
        };
        payload += &format!(
            "{{\"type\":\"record\",\"seq\":\"{seq}\",\"time\":\"2026-01-01T00:00:00Z\",\"severity_number\":9,\
             \"event\":\"{producer}:{seq}\",\"trace_id\":\"{seq:032x}\"{attributes}}}\n"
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

fn append(store: &mut Store, producer: usize, number: u64) {
    let batch = batch(producer, number);
    store
        .append(&batch, batch.block().unwrap(), false, 0)
        .unwrap_or_else(|error| panic!("{producer}:{number}: {error:?}"));
}

/// How many times each record (named by its event) is stored.
fn stored(dir: &Path, options: StoreOptions) -> BTreeMap<String, u32> {
    let namespace = Namespace::open("crash", dir, options).unwrap();
    let snapshot = namespace.snapshot();
    let cursor = Cursor {
        scope: Scope {
            since: None,
            until: None,
            descending: false,
            filter: String::new(),
            redact: false,
        },
        watermark: snapshot.last,
        after: 0,
        expiration: 0,
        reference_time: 0,
    };
    let mut found = BTreeMap::new();
    let result = walk(
        &snapshot,
        &cursor,
        Duration::from_secs(60),
        |_, row, segment| {
            let name = row.effective_event(&segment.schemas).unwrap().to_owned();
            *found.entry(name).or_insert(0) += 1;
            Ok(true)
        },
    );
    assert!(result.is_ok_and(|stats| stats.partial.is_none()));
    found
}

/// Opens a crashed store, checks that it holds at least `kept` batches of each producer, resends all `total` and checks
/// that every record is stored once.
fn check(dir: &Dir, options: StoreOptions, kept: [u64; PRODUCERS], total: u64, state: &str) {
    let mut store =
        Store::open(&dir.0, options).unwrap_or_else(|error| panic!("{state}: open: {error}"));
    drop(store);
    let survivors = stored(&dir.0, options);
    for (producer, kept) in kept.iter().enumerate() {
        for seq in 1..=kept * PER_BATCH {
            assert!(
                survivors.contains_key(&format!("{producer}:{seq}")),
                "{state}: lost {producer}:{seq}"
            );
        }
    }
    store = Store::open(&dir.0, options).unwrap();
    for number in 0..total {
        for producer in 0..PRODUCERS {
            append(&mut store, producer, number);
        }
    }
    store.finish().unwrap();
    drop(store);
    let mut expected = BTreeMap::new();
    for producer in 0..PRODUCERS {
        for seq in 1..=total * PER_BATCH {
            expected.insert(format!("{producer}:{seq}"), 1);
        }
    }
    let after = stored(&dir.0, options);
    assert!(
        after == expected,
        "{state}: {:?}",
        after
            .iter()
            .filter(|(_, count)| **count != 1)
            .collect::<Vec<_>>()
    );
}

/// A store with one sealed segment and an active one, and the batches complete at each length of the active segment.
fn prepared(total: u64) -> (Dir, Vec<(u64, [u64; PRODUCERS])>) {
    let dir = Dir::new();
    let mut store = Store::open(&dir.0, StoreOptions::PLAIN).unwrap();
    let sealed = total / 2;
    for number in 0..sealed {
        for producer in 0..PRODUCERS {
            append(&mut store, producer, number);
        }
    }
    store.finish().unwrap();
    let mut complete = vec![(40, [sealed; PRODUCERS])];
    let mut kept = [sealed; PRODUCERS];
    for number in sealed..total {
        for (producer, kept) in kept.clone().iter_mut().enumerate() {
            append(&mut store, producer, number);
            *kept += 1;
            let length = fs::metadata(dir.newest()).unwrap().len();
            let mut now = complete.last().unwrap().1;
            now[producer] = *kept;
            complete.push((length, now));
        }
        kept = complete.last().unwrap().1;
    }
    drop(store);
    (dir, complete)
}

/// Cut positions: around every block boundary, inside the header, and spread over the rest. `LATTICELOG_TEST_EVERY_CUT`
/// tries them all.
fn interesting(complete: &[(u64, [u64; PRODUCERS])], length: usize) -> Vec<usize> {
    let every = std::env::var_os("LATTICELOG_TEST_EVERY_CUT").is_some();
    (0..=length)
        .filter(|&cut| {
            every
                || cut % 37 == 0
                || [1, 8, 39].contains(&cut)
                || complete
                    .iter()
                    .any(|(at, _)| [-1, 0, 1, 23, 24].contains(&(cut as i64 - *at as i64)))
        })
        .collect()
}

fn kept_at(complete: &[(u64, [u64; PRODUCERS])], length: u64) -> [u64; PRODUCERS] {
    complete
        .iter()
        .rev()
        .find(|(at, _)| *at <= length)
        .map_or(complete[0].1, |(_, kept)| *kept)
}

#[test]
fn a_segment_cut_at_any_byte_keeps_its_complete_blocks() {
    let (dir, complete) = prepared(6);
    let bytes = fs::read(dir.newest()).unwrap();
    for cut in interesting(&complete, bytes.len()) {
        let copy = dir.snapshot();
        fs::write(copy.newest(), &bytes[..cut]).unwrap();
        check(
            &copy,
            StoreOptions::PLAIN,
            kept_at(&complete, cut as u64),
            6,
            &format!("cut at {cut} of {}", bytes.len()),
        );
    }
}

#[test]
fn a_tail_of_zeros_or_garbage_is_set_aside() {
    let (dir, complete) = prepared(6);
    let bytes = fs::read(dir.newest()).unwrap();
    for cut in interesting(&complete, bytes.len()).into_iter().step_by(2) {
        for (name, fill) in [("zeros", 0u8), ("garbage", 0xa5)] {
            let copy = dir.snapshot();
            let mut damaged = bytes[..cut].to_vec();
            damaged.resize(bytes.len() + 64, fill);
            fs::write(copy.newest(), &damaged).unwrap();
            drop(Store::open(&copy.0, StoreOptions::PLAIN).unwrap());
            let kept: Vec<_> = fs::read_dir(copy.0.join("recovered"))
                .unwrap()
                .map(|item| fs::read(item.unwrap().path()).unwrap())
                .collect();
            // Everything from the first incomplete block on is kept, byte for byte.
            assert_eq!(kept.len(), 1, "{name} from {cut}");
            assert!(damaged.ends_with(&kept[0]), "{name} from {cut}");
            // The fill itself can complete what was cut (a header whose last CRC byte is 0, say); nothing else is kept.
            let start = damaged.len() - kept[0].len();
            assert!(
                start <= cut || damaged[cut..start].iter().all(|&byte| byte == fill),
                "{name} from {cut}"
            );
            check(
                &copy,
                StoreOptions::PLAIN,
                kept_at(&complete, cut as u64),
                6,
                &format!("{name} from {cut} of {}", bytes.len()),
            );
        }
    }
}

#[test]
fn damage_followed_by_complete_blocks_is_reported_not_dropped() {
    let (dir, complete) = prepared(6);
    let bytes = fs::read(dir.newest()).unwrap();
    let (first, _) = complete[1];
    for at in [first as usize - 5, 45, 70] {
        let copy = dir.snapshot();
        let mut damaged = bytes.clone();
        damaged[at] ^= 0x10;
        fs::write(copy.newest(), &damaged).unwrap();
        assert!(Store::open(&copy.0, StoreOptions::PLAIN).is_err(), "{at}");
        // Nothing was changed or moved: the bytes are there for whoever repairs the store.
        assert_eq!(fs::read(copy.newest()).unwrap(), damaged);
        assert!(!copy.0.join("recovered").exists());
    }
}

#[test]
fn every_step_of_sealing_can_be_interrupted() {
    let (dir, complete) = prepared(6);
    let kept = complete.last().unwrap().1;
    let path = dir.newest();
    let before = dir.snapshot();
    // Recovery seals what the crashed process left, so this is the state after a complete seal.
    let sealed = dir.snapshot();
    let mut store = Store::open(&sealed.0, StoreOptions::PLAIN).unwrap();
    store.finish().unwrap();
    drop(store);
    let name = path.file_name().unwrap();
    let full = fs::read(sealed.0.join("segments").join(name)).unwrap();
    let length = fs::metadata(&path).unwrap().len() as usize;
    for cut in (length..=full.len()).filter(|cut| cut % 29 == 0 || full.len() - cut < 24) {
        let copy = before.snapshot();
        fs::write(copy.newest(), &full[..cut]).unwrap();
        check(
            &copy,
            StoreOptions::PLAIN,
            kept,
            6,
            &format!("footer cut at {cut}"),
        );
    }
    // The journal entry of the seal, cut at every byte.
    let manifest = fs::read(before.0.join("MANIFEST.jsonl")).unwrap();
    let mut longer = manifest.clone();
    longer.extend_from_slice(&manifest);
    for cut in (manifest.len()..longer.len()).step_by(17) {
        let copy = before.snapshot();
        fs::write(copy.newest(), &full).unwrap();
        fs::write(copy.0.join("MANIFEST.jsonl"), &longer[..cut]).unwrap();
        check(
            &copy,
            StoreOptions::PLAIN,
            kept,
            6,
            &format!("manifest cut at {cut}"),
        );
    }
    // Leftovers of the index, the checkpoint and a segment that was being created.
    let copy = before.snapshot();
    fs::write(copy.newest(), &full).unwrap();
    fs::write(copy.0.join("INGEST-CHECKPOINT.json.tmp"), b"{\"store").unwrap();
    fs::write(copy.0.join("index/seg-0000000002.lidx.tmp"), b"LLIX").unwrap();
    fs::write(copy.0.join("index/seg-0000000002.lidx"), b"LLIX").unwrap();
    fs::write(copy.0.join("segments/seg-0000000003.llog.tmp"), b"LLOG").unwrap();
    check(&copy, StoreOptions::PLAIN, kept, 6, "leftovers");
}

#[test]
fn a_segment_left_open_is_continued_or_recovered() {
    let dir = Dir::new();
    let mut complete = Vec::new();
    for number in 0..6u64 {
        let mut store = Store::resume(&dir.0, StoreOptions::PLAIN).unwrap();
        for producer in 0..PRODUCERS {
            append(&mut store, producer, number);
        }
        store.pause().unwrap();
        drop(store);
        let length = fs::metadata(dir.newest()).unwrap().len();
        complete.push((length, [number + 1; PRODUCERS]));
    }
    assert_eq!(fs::read_dir(dir.0.join("segments")).unwrap().count(), 1);
    complete.insert(0, (40, [0; PRODUCERS]));
    let bytes = fs::read(dir.newest()).unwrap();
    for cut in interesting(&complete, bytes.len()) {
        for tail in [&[][..], &[0u8; 70], &[0xa5; 70]] {
            let copy = dir.snapshot();
            let mut damaged = bytes[..cut].to_vec();
            damaged.extend_from_slice(tail);
            fs::write(copy.newest(), damaged).unwrap();
            // Continue it as the next pass would, then check it as any other crash.
            let mut store = Store::resume(&copy.0, StoreOptions::PLAIN)
                .unwrap_or_else(|error| panic!("resume at {cut}: {error}"));
            for producer in 0..PRODUCERS {
                append(&mut store, producer, 0);
            }
            store.pause().unwrap();
            drop(store);
            // What did not end in a complete block was kept aside before anything was appended over it.
            if cut >= 40 && !tail.is_empty() {
                let mut aside = fs::read_dir(copy.0.join("recovered")).unwrap();
                let kept = fs::read(aside.next().unwrap().unwrap().path()).unwrap();
                // The fill can happen to complete the block that was cut.
                let whole = kept.ends_with(tail);
                assert!(
                    whole || !kept.is_empty() && tail.ends_with(&kept),
                    "resumed at {cut}"
                );
            }
            let kept = kept_at(&complete, cut as u64);
            check(
                &copy,
                StoreOptions::PLAIN,
                kept,
                6,
                &format!("resumed at {cut}, tail {}", tail.len()),
            );
        }
    }
    // The writer that continued the segment seals it with the ids and the index of every pass.
    let copy = dir.snapshot();
    let mut store = Store::resume(&copy.0, StoreOptions::PLAIN).unwrap();
    append(&mut store, 0, 6);
    store.finish().unwrap();
    drop(store);
    let reader = ReadSnapshot::open(&copy.0, true).unwrap();
    let checked = sidecar::check(&reader.snapshot).unwrap();
    assert_eq!(checked["valid"], 1, "{checked}");
    let bloom = reader.snapshot.segments[0].totals().unwrap();
    let bloom = bloom.bloom.as_ref().unwrap();
    for seq in 1..=7 * PER_BATCH {
        let key = link_hash(b't', &format!("{seq:032x}"));
        assert!(bloom.may_contain(key), "trace {seq}");
    }
    // Other uses of the store seal the segment.
    drop(Store::open(&dir.0, StoreOptions::PLAIN).unwrap());
    let found = stored(&dir.0, StoreOptions::PLAIN);
    assert_eq!(found.len() as u64, 6 * PER_BATCH * PRODUCERS as u64);
    assert!(found.values().all(|count| *count == 1));
    let sealed = fs::read(dir.newest()).unwrap();
    assert_eq!(&sealed[sealed.len() - 8..sealed.len() - 4], b"LFLT");
}

#[test]
fn rotation_and_restarts_never_repeat_or_lose_a_batch() {
    let dir = Dir::new();
    let mut accepted = 0;
    for round in 0..6u64 {
        // Dropping the store without sealing it is what a killed process leaves.
        let mut store = Store::open(&dir.0, StoreOptions::TINIER).unwrap();
        for number in (round * 4).saturating_sub(3)..round * 4 + 4 {
            for producer in 0..PRODUCERS {
                append(&mut store, producer, number);
            }
        }
        accepted = round * 4 + 4;
        drop(store);
        let copy = dir.snapshot();
        check(
            &copy,
            StoreOptions::TINIER,
            [accepted; PRODUCERS],
            accepted,
            &format!("round {round}"),
        );
    }
    let segments = fs::read_dir(dir.0.join("segments")).unwrap().count();
    assert!(segments > 6, "{segments}");
    let found = stored(&dir.0, StoreOptions::TINIER);
    assert_eq!(found.len() as u64, accepted * PER_BATCH * PRODUCERS as u64);
    assert!(found.values().all(|count| *count == 1));
}

/// The events of the batch that append `k` of `complete` added.
fn appended(complete: &[(u64, [u64; PRODUCERS])], k: usize) -> Vec<String> {
    let (before, after) = (complete[k - 1].1, complete[k].1);
    let producer = (0..PRODUCERS).find(|&p| after[p] != before[p]).unwrap();
    let number = before[producer];
    (number * PER_BATCH + 1..=(number + 1) * PER_BATCH)
        .map(|seq| format!("{producer}:{seq}"))
        .collect()
}

fn every_event(total: u64) -> BTreeSet<String> {
    (0..PRODUCERS)
        .flat_map(|producer| (1..=total * PER_BATCH).map(move |seq| format!("{producer}:{seq}")))
        .collect()
}

/// CORE-11: damage followed by complete blocks is repaired only once confirmed. The plan says what is lost and changes
/// nothing; the repair keeps every other record once, with its sequence number, and sets the original aside.
#[test]
fn repair_keeps_the_readable_blocks_after_damage_once_confirmed() {
    let (dir, complete) = prepared(6);
    let bytes = fs::read(dir.newest()).unwrap();
    let k = 4;
    // The records of the data block of append `k`, and the header of its first frame (a catalog block).
    let records = complete[k].0 as usize - 2;
    let header = complete[k - 1].0 as usize + 1;
    for at in [records, header] {
        let copy = dir.snapshot();
        let mut damaged = bytes.clone();
        damaged[at] ^= 0x10;
        fs::write(copy.newest(), &damaged).unwrap();
        let plan = local::repair_assisted(&copy.0, false).unwrap();
        assert_eq!(plan["applied"], false, "{plan}");
        assert_eq!(fs::read(copy.newest()).unwrap(), damaged);
        assert!(!copy.0.join("recovered").exists());
        let segment = &plan["damaged_segments"][0];
        let lost: BTreeSet<String> = if at == records {
            appended(&complete, k).into_iter().collect()
        } else {
            // The next blocks refer to catalog entries of the lost frame or of catalog blocks after it.
            (k..complete.len())
                .flat_map(|i| appended(&complete, i))
                .collect()
        };
        assert_eq!(segment["records_lost_at_least"], lost.len(), "{segment}");
        if at == records {
            assert_eq!(segment["records_lost"], lost.len(), "{segment}");
            assert_eq!(segment["lost"].as_array().unwrap().len(), 1, "{segment}");
            assert_eq!(segment["lost"][0]["kind"], "records");
            assert_eq!(segment["missing_sequences"].as_array().unwrap().len(), 1);
        } else {
            // Unreadable bytes after the last kept block: how many records they held is unknown.
            assert!(segment["records_lost"].is_null(), "{segment}");
            assert_eq!(segment["lost"][0]["kind"], "unreadable", "{segment}");
        }

        let applied = local::repair_assisted(&copy.0, true).unwrap();
        assert_eq!(applied["applied"], true, "{applied}");
        let originals: Vec<_> = fs::read_dir(copy.0.join("recovered"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(originals.len(), 1);
        assert_eq!(fs::read(&originals[0]).unwrap(), damaged);
        for segment in fs::read_dir(copy.0.join("segments")).unwrap() {
            let path = segment.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "llog") {
                let (_, _, issues) = store::verify_file(&path);
                assert!(issues.is_empty(), "{issues:?}");
            }
        }
        let expected: BTreeMap<String, u32> = every_event(6)
            .difference(&lost)
            .map(|event| (event.clone(), 1))
            .collect();
        assert_eq!(stored(&copy.0, StoreOptions::PLAIN), expected, "{at}");
        assert_eq!(
            local::repair_assisted(&copy.0, false).unwrap()["applied"],
            true
        );

        // Producers resend everything. A lost batch older than a kept one of the same producer stays lost: its
        // cursor is past it. Batches lost at the end come back.
        let mut store = Store::open(&copy.0, StoreOptions::PLAIN).unwrap();
        for number in 0..6 {
            for producer in 0..PRODUCERS {
                append(&mut store, producer, number);
            }
        }
        store.finish().unwrap();
        drop(store);
        let still_lost = if at == records { lost } else { BTreeSet::new() };
        let expected: BTreeMap<String, u32> = every_event(6)
            .difference(&still_lost)
            .map(|event| (event.clone(), 1))
            .collect();
        assert_eq!(stored(&copy.0, StoreOptions::PLAIN), expected, "{at}");
    }
}

/// A batch of two records of `service`, stored with its context as a local append.
fn local_batch(append: usize, service: &str) -> Batch {
    let mut payload = String::from(
        "{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n\
         {\"type\":\"context\",\"ref\":1,\"kind\":\"Resource\",\"attributes\":[[\"service.name\",\"",
    );
    payload += service;
    payload += "\"]]}\n";
    for row in 1..=2 {
        payload += &format!(
            "{{\"type\":\"record\",\"seq\":\"{row}\",\"time\":\"2026-01-01T00:00:00Z\",\"severity_number\":9,\
             \"context\":1,\"event\":\"{append}.{row}\"}}\n"
        );
    }
    let id = hex(&[9; 16]);
    let data = exchange::normalize(payload.as_bytes(), &id, 1, 2).unwrap();
    Batch {
        producer: id,
        first: 1,
        last: 2,
        count: 2,
        allow_gap: false,
        data,
    }
}

/// Catalog entries are referenced by position: after a lost catalog block, a block that refers to an entry defined
/// later would read another entry in its place. Such blocks are lost, never kept with the wrong context.
#[test]
fn repair_never_keeps_a_block_with_a_misplaced_context() {
    let dir = Dir::new();
    let mut store = Store::open(&dir.0, StoreOptions::PLAIN).unwrap();
    let services = ["a", "b", "c", "e", "c"];
    // Where each append starts in the segment.
    let mut starts = vec![40];
    for (append, service) in services.iter().enumerate() {
        let batch = local_batch(append, service);
        store
            .append_local_with(batch.block().unwrap(), false)
            .unwrap();
        starts.push(fs::metadata(dir.newest()).unwrap().len());
    }
    drop(store);
    // The header of the catalog block that defines "b".
    let mut bytes = fs::read(dir.newest()).unwrap();
    bytes[starts[1] as usize + 1] ^= 0x10;
    fs::write(dir.newest(), &bytes).unwrap();
    let plan = local::repair_assisted(&dir.0, false).unwrap();
    assert_eq!(
        plan["damaged_segments"][0]["records_lost_at_least"], 8,
        "{plan}"
    );
    local::repair_assisted(&dir.0, true).unwrap();
    let found = local::LocalStore::open(&dir.0)
        .unwrap()
        .query(local::Selection::default(), None, 100, false, true)
        .unwrap();
    let kept: Vec<(String, String)> = found["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| {
            (
                event["event"].as_str().unwrap().to_owned(),
                event["service"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        kept,
        [("0.1".into(), "a".into()), ("0.2".into(), "a".into())],
        "{found}"
    );
}

/// The attribute names of each record, named by its event.
fn attribute_names(dir: &Path) -> BTreeMap<String, Vec<String>> {
    let namespace = Namespace::open("full", dir, StoreOptions::PLAIN).unwrap();
    let snapshot = namespace.snapshot();
    let cursor = Cursor {
        scope: Scope {
            since: None,
            until: None,
            descending: false,
            filter: String::new(),
            redact: false,
        },
        watermark: snapshot.last,
        after: 0,
        expiration: 0,
        reference_time: 0,
    };
    let mut found = BTreeMap::new();
    let result = walk(
        &snapshot,
        &cursor,
        Duration::from_secs(60),
        |block, row, segment| {
            let mut names = Vec::new();
            block.attributes(row, &segment.schemas, |name, _| {
                names.push(name.to_owned());
                Ok(())
            })?;
            let event = row.effective_event(&segment.schemas).unwrap().to_owned();
            assert!(found.insert(event, names).is_none());
            Ok(true)
        },
    );
    assert!(result.is_ok_and(|stats| stats.partial.is_none()));
    found
}

/// CORE-10: an append cut short by a full disk leaves nothing behind, in memory or in the file, and the writer takes
/// the same batch again once there is room, without a restart.
#[test]
fn the_writer_goes_on_after_an_append_that_fills_the_disk() {
    let dir = Dir::new();
    let mut store = Store::open(&dir.0, StoreOptions::PLAIN).unwrap();
    let mut sent = [0u64; PRODUCERS];
    let mut send = |store: &mut Store, producer: usize, budget: Option<usize>| {
        let batch = batch_with(producer, sent[producer], true);
        WRITE_BUDGET.set(budget);
        let result = store.append(&batch, batch.block().unwrap(), false, 0);
        WRITE_BUDGET.set(None);
        if result.is_ok() {
            sent[producer] += 1;
        }
        result
    };
    for producer in 0..PRODUCERS {
        send(&mut store, producer, None).unwrap();
    }
    // Cuts inside and between the schema, context and records frames of an append of this size.
    let before = fs::metadata(dir.newest()).unwrap().len();
    send(&mut store, 0, None).unwrap();
    let size = (fs::metadata(dir.newest()).unwrap().len() - before) as usize;
    let mut failures = 0;
    for (round, budget) in [
        0,
        1,
        23,
        24,
        25,
        60,
        size / 2,
        size * 3 / 4,
        size - 1,
        0,
        1_000_000,
    ]
    .into_iter()
    .enumerate()
    {
        let producer = round % PRODUCERS;
        let length = fs::metadata(dir.newest()).unwrap().len();
        match send(&mut store, producer, Some(budget)) {
            Ok(_) => continue,
            Err(AppendError::Persist(error)) => {
                assert_eq!(error.kind(), std::io::ErrorKind::StorageFull, "{budget}")
            }
            Err(other) => panic!("{budget}: {other:?}"),
        }
        failures += 1;
        assert!(!store.failed(), "{budget}");
        assert_eq!(
            fs::metadata(dir.newest()).unwrap().len(),
            length,
            "{budget}"
        );
        // The same batch, with room: no gap, no duplicate.
        send(&mut store, producer, None).unwrap();
        send(&mut store, (producer + 1) % PRODUCERS, None).unwrap();
    }
    assert!(failures >= 8, "{failures}");
    store.finish().unwrap();
    drop(store);
    for segment in fs::read_dir(dir.0.join("segments")).unwrap() {
        let path = segment.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "llog") {
            let (_, _, issues) = store::verify_file(&path);
            assert!(issues.is_empty(), "{issues:?}");
        }
    }
    let mut expected = BTreeMap::new();
    for (producer, &batches) in sent.iter().enumerate() {
        for number in 0..batches {
            let first = number * PER_BATCH + 1;
            for seq in first..first + PER_BATCH {
                expected.insert(
                    format!("{producer}:{seq}"),
                    vec![format!("batch_{producer}_{number}")],
                );
            }
        }
    }
    assert_eq!(attribute_names(&dir.0), expected);
}
