use super::{
    contextual::Placement,
    frames::Sealer,
    hex,
    log::Log,
    now_nanos, time_text,
    wire::{self, BatchBlock, Context, Contexts, Schema, Schemas, read_contexts, read_schemas},
};
use crate::{
    Frame, Index, MAX_PAYLOAD, Result, Scanner,
    index::{Members, Names, Totals},
    invalid,
    records::Bytes,
    valid_crc,
};
use flate2::{Compression, write::DeflateEncoder};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError, RwLock,
        atomic::{AtomicU8, Ordering},
    },
    time::Duration,
};

mod backup;
mod encoding;
#[cfg(test)]
mod ingest_stages;
#[cfg(test)]
mod level_curve;
mod recovery;
mod repair;
mod rewrite;
pub mod sidecar;
pub mod tier;

pub use backup::*;
use encoding::*;
use recovery::*;
pub use repair::*;
pub use rewrite::*;

#[derive(Clone, Copy)]
pub struct StoreOptions {
    bytes: u64,
    age: Duration,
    min_free_bytes: u64,
}

impl StoreOptions {
    pub const SERVER: Self = Self {
        bytes: 64 * 1024 * 1024,
        age: Duration::from_secs(3600),
        min_free_bytes: 64 * 1024 * 1024,
    };
    /// The server's limits without the free-space reserve.
    #[cfg(test)]
    pub const PLAIN: Self = Self {
        min_free_bytes: 0,
        ..Self::SERVER
    };
    /// Rotates after a few small batches.
    #[cfg(test)]
    pub const TINY: Self = Self {
        bytes: 900,
        age: Duration::from_secs(3600),
        min_free_bytes: 0,
    };
    /// Rotates after about every second small batch.
    #[cfg(test)]
    pub const TINIER: Self = Self {
        bytes: 500,
        ..Self::TINY
    };
    pub const BENCHMARK: Self = Self {
        bytes: 512 * 1024,
        age: Duration::from_secs(5),
        min_free_bytes: 0,
    };
}

/// Largest segment left open between passes: every pass reads it again, and so does every reader. With 1 and 4 MiB
/// both cost more than the segments they save (docs/next-generation/BENCHMARKS.md).
const PAUSE_BYTES: u64 = 256 * 1024;

pub type Catalog = Arc<RwLock<Arc<Snapshot>>>;

/// History of retention by record class, one CRC-checked JSON line per segment rewritten or removed.
pub const RETENTION_HISTORY: &str = "RETENTION-HISTORY.jsonl";

/// The newest `limit` entries of a store's retention history; lines that fail their checksum are skipped.
pub fn retention_history(dir: &Path, limit: usize) -> Vec<Value> {
    let Ok(text) = fs::read_to_string(dir.join(RETENTION_HISTORY)) else {
        return Vec::new();
    };
    let mut entries: Vec<Value> = text
        .lines()
        .filter_map(|line| {
            let (checksum, body) = line.split_once(' ')?;
            (u32::from_str_radix(checksum, 16).ok()? == crc32fast::hash(body.as_bytes()))
                .then(|| serde_json::from_str(body).ok())
                .flatten()
        })
        .collect();
    let skip = entries.len().saturating_sub(limit);
    entries.drain(..skip);
    entries.reverse();
    entries
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub segments: Vec<Arc<Segment>>,
    pub last: u64,
}

impl Snapshot {
    /// How well the record blocks compress, from their frame headers (24 bytes each, read in place, nothing is
    /// decompressed): original and stored payload sizes of at most `max_blocks` blocks spread evenly over the
    /// segments, and how many record blocks there are. A segment removed meanwhile is skipped.
    pub fn compression(&self, max_blocks: usize) -> Value {
        let blocks: Vec<(&Path, u64)> = self
            .segments
            .iter()
            .flat_map(|segment| {
                segment
                    .blocks
                    .iter()
                    .filter(|block| block.kind == 3)
                    .map(|block| (segment.path.as_path(), block.offset))
            })
            .collect();
        let step = blocks.len().div_ceil(max_blocks.max(1)).max(1);
        let (mut raw, mut stored, mut sampled) = (0u64, 0u64, 0u64);
        let mut open: Option<(&Path, BufReader<File>)> = None;
        for &(path, offset) in blocks.iter().step_by(step) {
            if open.as_ref().is_none_or(|(current, _)| *current != path) {
                open = File::open(path)
                    .ok()
                    .map(|file| (path, BufReader::with_capacity(64, file)));
            }
            let Some((_, file)) = open.as_mut() else {
                continue;
            };
            if file.seek(SeekFrom::Start(offset)).is_err() {
                continue;
            }
            if let Ok(frame) = Frame::read(file)
                && frame.kind == 3
            {
                raw += frame.decoded as u64;
                stored += frame.stored as u64;
                sampled += 1;
            }
        }
        json!({
            "raw_bytes": raw, "stored_bytes": stored, "blocks_sampled": sampled, "blocks": blocks.len(),
            "ratio": (stored > 0).then(|| raw as f64 / stored as f64),
        })
    }
}

fn order_snapshot(snapshot: &mut Snapshot) -> Result<()> {
    snapshot.segments.sort_by_key(|segment| {
        (
            segment
                .blocks
                .iter()
                .find(|entry| entry.kind == 3)
                .map_or(u64::MAX, |b| b.first),
            segment.id,
        )
    });
    snapshot.last = 0;
    for block in snapshot
        .segments
        .iter()
        .flat_map(|segment| segment.blocks.iter())
        .filter(|block| block.kind == 3)
    {
        if block.first <= snapshot.last {
            return Err(invalid("overlapping or out-of-order segment sequences"));
        }
        snapshot.last = block.last;
    }
    Ok(())
}

pub struct ReadSnapshot {
    pub store_id: String,
    pub snapshot: Snapshot,
    pub issues: Vec<Value>,
    pub manifest_problems: Vec<String>,
    /// Segments recorded as sealed. One of them without a footer has lost data.
    sealed: HashSet<u64>,
}

impl ReadSnapshot {
    /// The segment a writer left open between appends, which is not a problem.
    pub fn open_segment(&self) -> Option<&Segment> {
        self.snapshot
            .segments
            .iter()
            .max_by_key(|segment| segment.id)
            .filter(|newest| !newest.sealed && !newest.torn && !self.sealed.contains(&newest.id))
            .map(Arc::as_ref)
    }

    pub fn open(dir: &Path, indexed: bool) -> Result<Self> {
        let store_id = read_store_id(&dir.join("STORE.json"))?;
        let access = if indexed {
            SegmentAccess::Indexed
        } else {
            SegmentAccess::Read
        };
        let mut scanner = Scanner::default();
        for _ in 0..3 {
            let history = read_manifest(dir, false)?;
            let mut snapshot = Snapshot::default();
            let mut issues = Vec::new();
            for item in fs::read_dir(dir.join("segments"))? {
                let path = item?.path();
                // A segment in object storage, unless its local file is still there (the local file wins).
                if let Some(id) = tier::stub_id(&path) {
                    if !history.retired.contains(&id) && !tier::segment_path(&path).exists() {
                        match tier::open_remote(&path, &mut scanner) {
                            Ok(segment) => snapshot.segments.push(Arc::new(segment)),
                            Err(error) => {
                                issues.push(issue(&path, "CorruptBlock", 0, &error.to_string()))
                            }
                        }
                    }
                    continue;
                }
                if segment_id(&path).is_none_or(|id| history.retired.contains(&id)) {
                    continue;
                }
                match scan_segment(&path, access, &mut scanner, None) {
                    Ok(segment) => snapshot.segments.push(Arc::new(segment)),
                    Err(error) => issues.push(issue(&path, "CorruptBlock", 0, &error.to_string())),
                }
            }
            if history != read_manifest(dir, false)? {
                continue;
            }
            order_snapshot(&mut snapshot)?;
            let manifest_problems = if history.torn {
                vec!["incomplete manifest entry".into()]
            } else {
                Vec::new()
            };
            return Ok(Self {
                store_id,
                snapshot,
                issues,
                manifest_problems,
                sealed: history.sealed,
            });
        }
        Err(io::Error::other(
            "store manifest changed repeatedly while taking a snapshot",
        ))
    }
}

/// Adjacent sealed segments that fit the target together, and single ones whose blocks are small.
pub fn plan_compaction(snapshot: &Snapshot, target: u64) -> Result<Vec<Vec<Arc<Segment>>>> {
    let sealed: Vec<_> = snapshot
        .segments
        .iter()
        .filter(|segment| segment.sealed)
        .collect();
    let sizes = sealed
        .iter()
        .map(|segment| Ok((fs::metadata(&segment.path)?.len(), segment.fragmented())))
        .collect::<Result<Vec<_>>>()?;
    Ok(compaction_groups(&sizes, target)
        .into_iter()
        .map(|range| {
            sealed[range]
                .iter()
                .map(|segment| Arc::clone(segment))
                .collect()
        })
        .collect())
}

/// A group is merged only when its largest segment is at most this many times the rest together (COMP-05).
const LARGEST_TO_REST: u64 = 2;

/// Which consecutive segments to merge, given their sizes and whether each is fragmented. Segments are taken in order
/// up to `target` bytes; within that window, a segment larger than `LARGEST_TO_REST` times the others together is left
/// alone and splits the window. A merge therefore makes its largest input at least 1.5 times bigger, so a byte is
/// rewritten at most about log1.5(target / smallest segment) times, instead of once for every small segment that
/// arrives next to a large one. A fragmented segment on its own is rewritten to merge its blocks.
pub(super) fn compaction_groups(sizes: &[(u64, bool)], target: u64) -> Vec<std::ops::Range<usize>> {
    fn split(
        sizes: &[(u64, bool)],
        range: std::ops::Range<usize>,
        groups: &mut Vec<std::ops::Range<usize>>,
    ) {
        match range.len() {
            0 => {}
            1 => {
                if sizes[range.start].1 {
                    groups.push(range);
                }
            }
            _ => {
                let window = &sizes[range.clone()];
                let total: u64 = window.iter().map(|size| size.0).sum();
                let (at, largest) = window
                    .iter()
                    .enumerate()
                    .max_by_key(|(i, size)| (size.0, std::cmp::Reverse(*i)))
                    .map(|(i, size)| (range.start + i, size.0))
                    .unwrap();
                if largest <= (total - largest).saturating_mul(LARGEST_TO_REST) {
                    groups.push(range);
                } else {
                    split(sizes, range.start..at, groups);
                    if sizes[at].1 {
                        groups.push(at..at + 1);
                    }
                    split(sizes, at + 1..range.end, groups);
                }
            }
        }
    }
    let mut groups = Vec::new();
    let mut start = 0;
    let mut size = 0u64;
    for (i, &(bytes, _)) in sizes.iter().enumerate() {
        if size.saturating_add(bytes) > target {
            split(sizes, start..i, &mut groups);
            start = i;
            size = 0;
        }
        if bytes > target {
            start = i + 1;
        } else {
            size += bytes;
        }
    }
    split(sizes, start..sizes.len(), &mut groups);
    groups
}

pub fn plan_retention<'a>(
    snapshot: &'a Snapshot,
    cutoff: Option<i64>,
    age_reason: &str,
    max_bytes: Option<u64>,
) -> Result<Vec<(&'a Arc<Segment>, Value)>> {
    let mut total = 0u64;
    let mut eligible = Vec::new();
    for segment in &snapshot.segments {
        let size = fs::metadata(&segment.path)?.len();
        total = total.saturating_add(size);
        if segment.sealed {
            eligible.push((segment, size));
        }
    }
    let mut selected = HashSet::new();
    let mut plan = Vec::new();
    if let Some(cutoff) = cutoff {
        for &(segment, bytes) in &eligible {
            let newest = segment
                .blocks
                .iter()
                .filter(|b| b.kind == 3)
                .map(|b| b.max)
                .max();
            if newest.is_none_or(|time| time < cutoff) {
                selected.insert(segment.id);
                plan.push((segment, bytes, age_reason.to_owned()));
                total = total.saturating_sub(bytes);
            }
        }
    }
    if let Some(cap) = max_bytes {
        for (segment, bytes) in eligible {
            if total <= cap {
                break;
            }
            if selected.insert(segment.id) {
                plan.push((segment, bytes, format!("max_bytes {cap}")));
                total = total.saturating_sub(bytes);
            }
        }
    }
    Ok(plan.into_iter().map(|(segment, bytes, reason)| {
        let blocks = segment.blocks.iter().filter(|entry| entry.kind == 3);
        let first = blocks.clone().next().map_or(0, |b| b.first);
        let last = blocks.clone().next_back().map_or(0, |b| b.last);
        let newest = blocks.map(|b| b.max).max().unwrap_or(i64::MIN);
        let count = segment.records();
        let reason = if count == 0 && reason.starts_with("max_age") { "empty" } else { &reason };
        (segment, json!({"segment_id": segment.id.to_string(), "reason": reason,
            "records": count, "bytes": bytes, "first_seq": first.to_string(), "last_seq": last.to_string(),
            "max_time": time_text(newest)}))
    }).collect())
}

pub fn retention_document(plan: Vec<(&Arc<Segment>, Value)>, dry_run: bool) -> Value {
    let records: u64 = plan
        .iter()
        .map(|(_, detail)| detail["records"].as_u64().unwrap())
        .sum();
    let bytes: u64 = plan
        .iter()
        .map(|(_, detail)| detail["bytes"].as_u64().unwrap())
        .sum();
    json!({"dry_run": dry_run, "segments": plan.len(), "records": records, "bytes": bytes,
        "deleted": plan.into_iter().map(|(_, detail)| detail).collect::<Vec<_>>()})
}

fn issue(path: &Path, kind: &str, offset: u64, message: &str) -> Value {
    // As text: an `OsStr` would serialize as `{"Unix": [bytes]}`.
    let file = path.file_name().map(|name| name.to_string_lossy());
    json!({"kind": kind, "file": file, "offset": offset, "length": 0,
        "lost_records": null, "message": message})
}

pub fn verify_file(path: &Path) -> (usize, u64, Vec<Value>) {
    match scan_segment(path, SegmentAccess::Read, &mut Scanner::default(), None) {
        Ok(segment) => (
            1,
            segment.records(),
            segment
                .footer_issue()
                .into_iter()
                .chain(catalog_issue(path))
                .collect(),
        ),
        Err(error) => (
            0,
            0,
            vec![issue(path, "CorruptBlock", 0, &error.to_string())],
        ),
    }
}

/// A sealed segment whose catalog blocks differ from its footer's copy, or cannot be read (format §3.6).
pub fn catalog_issue(path: &Path) -> Option<Value> {
    recovery::catalog_copy_issue(path, &mut Scanner::default())
}

/// The block index file of the store's first sealed segment (QA-01).
#[cfg(feature = "fuzzing")]
pub fn fuzz_index_path(dir: &Path) -> PathBuf {
    let contents = ReadSnapshot::open(dir, true).expect("fuzzing store");
    let segment = contents
        .snapshot
        .segments
        .iter()
        .find(|segment| segment.sealed)
        .expect("a sealed segment");
    sidecar::index_path(&segment.path).expect("index path")
}

/// Writes `body` as the block index of the store's first sealed segment, under a header that matches it (QA-01).
#[cfg(feature = "fuzzing")]
pub fn fuzz_block_index(dir: &Path, body: &[u8]) {
    let contents = ReadSnapshot::open(dir, true).expect("fuzzing store");
    let segment = contents
        .snapshot
        .segments
        .iter()
        .find(|segment| segment.sealed)
        .expect("a sealed segment");
    let path = sidecar::index_path(&segment.path).expect("index path");
    fs::write(path, sidecar::wrap(segment, body.to_vec())).expect("index written");
}

pub fn inspect_file(path: &Path) -> Result<Value> {
    let segment = scan_segment(path, SegmentAccess::Read, &mut Scanner::default(), None)?;
    Ok(json!({"segments": [segment.describe()]}))
}

pub fn initialize(dir: &Path) -> Result<String> {
    fs::create_dir_all(dir.join("segments"))?;
    let _lock = lock_store(dir)?;
    load_store_id(dir)
}

#[derive(Clone)]
pub struct Segment {
    pub id: u64,
    pub path: PathBuf,
    pub sealed: bool,
    /// Unsealed, and the file does not end with a complete block.
    torn: bool,
    /// Written by a compaction, which merges its blocks.
    compacted: bool,
    pub schemas: Schemas,
    pub contexts: Contexts,
    pub blocks: Log<Entry>,
    /// Footer totals, for segments opened from their index.
    totals: Option<Arc<Totals>>,
    length: u64,
    /// Checksum of the footer payload; identifies a sealed segment's contents to its block index.
    footer_crc: u32,
    created: i64,
    lease: Arc<SegmentLease>,
    /// Required features of its header (format §2.1).
    required: u32,
    /// The block index of the active segment, kept by its writer; `None` once sealed, when the index is a file.
    live: Option<Arc<sidecar::Live>>,
    /// Where the segment lives when it was moved to object storage (`tier`); its records are read from there.
    pub remote: Option<Arc<tier::Remote>>,
}

struct SegmentLease {
    path: PathBuf,
    /// What happens to the segment's files once no reader holds it: one of the `RETIRED_*` values.
    retired: AtomicU8,
}

/// Still in use.
const LIVE: u8 = 0;
/// Deleted (retention, rewrite): its file, block index and remote stub go.
const RETIRED_DELETED: u8 = 1;
/// Moved to object storage: only the local file goes; the block index and the stub now describe it.
const RETIRED_MOVED: u8 = 2;
/// Brought back from object storage: only the stub goes.
const RETIRED_RECALLED: u8 = 3;

impl SegmentLease {
    fn new(path: &Path) -> Arc<Self> {
        Arc::new(Self {
            path: path.into(),
            retired: AtomicU8::new(LIVE),
        })
    }

    fn retire(&self, how: u8) {
        self.retired.store(how, Ordering::Release);
    }
}

impl Drop for SegmentLease {
    fn drop(&mut self) {
        let how = *self.retired.get_mut();
        let mut remove = Vec::new();
        if matches!(how, RETIRED_DELETED | RETIRED_MOVED) {
            remove.push(self.path.clone());
        }
        if matches!(how, RETIRED_DELETED | RETIRED_RECALLED) {
            remove.push(tier::stub_path(&self.path));
        }
        if how == RETIRED_DELETED {
            sidecar::remove(&self.path);
        }
        for path in remove {
            if let Err(error) = fs::remove_file(&path)
                && error.kind() != io::ErrorKind::NotFound
            {
                eprintln!("retired segment cleanup deferred until restart: {error}");
            }
        }
    }
}

impl Segment {
    pub(super) fn totals(&self) -> Option<&Totals> {
        self.totals.as_deref()
    }

    /// The block index of a sealed segment, from its file, or of the active segment, from its writer. `None` when
    /// there is none: then no block is skipped by it.
    pub fn block_index(&self) -> Option<Arc<sidecar::BlockIndex>> {
        match &self.live {
            Some(live) => live.snapshot(),
            None if self.sealed => sidecar::BlockIndex::load(self).map(Arc::new),
            None => None,
        }
    }

    /// Whether [`Segment::block_index`] may find an index.
    pub fn may_have_block_index(&self) -> bool {
        self.sealed || self.live.is_some()
    }

    pub fn records(&self) -> u64 {
        self.blocks
            .iter()
            .filter(|entry| entry.kind == 3)
            .map(|entry| u64::from(entry.count))
            .sum()
    }

    /// Many small blocks that no compaction has merged yet.
    fn fragmented(&self) -> bool {
        let blocks = self.blocks.iter().filter(|entry| entry.kind == 3).count() as u64;
        !self.compacted && blocks >= 8 && self.records() / blocks < 1024
    }

    pub fn footer_issue(&self) -> Option<Value> {
        (!self.sealed).then(|| {
            issue(
                &self.path,
                "MissingFooter",
                self.length,
                "segment is unsealed",
            )
        })
    }

    pub fn describe(&self) -> Value {
        let mut value = json!({ "id": self.id.to_string(), "sealed": self.sealed });
        if let Ok(metadata) = fs::metadata(&self.path) {
            value["bytes"] = json!(metadata.len());
        }
        let blocks: Vec<_> = self.blocks.iter().filter(|b| b.kind == 3).collect();
        if let Some(first) = blocks.first() {
            let last = blocks.last().unwrap();
            let records: u64 = blocks.iter().map(|b| u64::from(b.count)).sum();
            let mut services = BTreeSet::new();
            for block in &blocks {
                block.names.collect_services(&mut services);
            }
            value["records"] = json!(records);
            value["first_seq"] = json!(first.first.to_string());
            value["last_seq"] = json!(last.last.to_string());
            value["min_time"] = json!(time_text(blocks.iter().map(|b| b.min).min().unwrap()));
            value["max_time"] = json!(time_text(blocks.iter().map(|b| b.max).max().unwrap()));
            value["services"] = json!(services);
        }
        value
    }
}

#[derive(Clone)]
pub struct Entry {
    pub offset: u64,
    pub length: u64,
    pub kind: u8,
    pub count: u32,
    pub min: i64,
    pub max: i64,
    pub first: u64,
    pub last: u64,
    /// Records per severity, or only 0/1 presence when the block comes from a footer (`exact` false).
    pub levels: [u32; 25],
    pub exact: bool,
    pub level_summary: bool,
    pub names: BlockNames,
}

/// Which events and services a block holds.
#[derive(Clone)]
pub enum BlockNames {
    /// Counted from the records.
    Counted {
        events: BTreeMap<(u32, String), u32>,
        services: BTreeSet<String>,
    },
    /// The footer's summary of the block.
    Summary {
        names: Arc<Names>,
        events: Members,
        services: Members,
    },
    /// A footer without summaries (formats 0.1 and 0.2).
    Unknown,
}

impl BlockNames {
    fn counted() -> Self {
        Self::Counted {
            events: BTreeMap::new(),
            services: BTreeSet::new(),
        }
    }

    /// `None` when the block's events are not known.
    pub fn has_event(&self, wanted: &str) -> Option<bool> {
        match self {
            Self::Counted { events, .. } => {
                Some(events.keys().any(|(_, name)| name.as_str() == wanted))
            }
            Self::Summary { names, events, .. } => Some(
                names
                    .events
                    .iter()
                    .enumerate()
                    .any(|(i, (_, name))| name == wanted && events.contains(i)),
            ),
            Self::Unknown => None,
        }
    }

    pub fn has_service(&self, wanted: &str) -> Option<bool> {
        match self {
            Self::Counted { services, .. } => Some(services.contains(wanted)),
            Self::Summary {
                names, services, ..
            } => Some(
                names
                    .services
                    .iter()
                    .enumerate()
                    .any(|(i, name)| name == wanted && services.contains(i)),
            ),
            Self::Unknown => None,
        }
    }

    fn collect_services<'a>(&'a self, out: &mut BTreeSet<&'a str>) {
        match self {
            Self::Counted { services, .. } => out.extend(services.iter().map(String::as_str)),
            Self::Summary {
                names, services, ..
            } => out.extend(
                names
                    .services
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| services.contains(*i))
                    .map(|(_, name)| name.as_str()),
            ),
            Self::Unknown => {}
        }
    }
}

impl Entry {
    fn new(offset: u64, length: u64, kind: u8, count: u32) -> Self {
        Self {
            offset,
            length,
            kind,
            count,
            min: 0,
            max: 0,
            first: 0,
            last: 0,
            levels: [0; 25],
            exact: true,
            level_summary: true,
            names: BlockNames::counted(),
        }
    }

    fn records(
        &mut self,
        rows: &[wire::Row<'_>],
        first: u64,
        schemas: &Schemas,
        contexts: &Contexts,
        remap: &[usize],
    ) {
        self.min = i64::MAX;
        self.max = i64::MIN;
        self.first = first;
        self.last = first + rows.len() as u64 - 1;
        // Intern borrowed names per block, then own only the distinct entries.
        let mut counts = BTreeMap::new();
        let mut services = BTreeSet::new();
        for row in rows {
            self.min = self.min.min(row.timestamp);
            self.max = self.max.max(row.timestamp);
            self.levels[row.severity as usize] += 1;
            let id = row.effective_id(schemas);
            if let Some(event) = row.effective_event(schemas) {
                *counts.entry((id, event)).or_insert(0) += 1;
            } else if id != 0 {
                *counts.entry((id, "")).or_insert(0) += 1;
            }
            let reference = if remap.is_empty() {
                row.context
            } else {
                remap[row.context]
            };
            if let Some(service) = service(contexts, reference)
                && !services.contains(service)
            {
                services.insert(service.to_owned());
            }
        }
        self.names = BlockNames::Counted {
            events: counts
                .into_iter()
                .map(|((id, name), n)| ((id, name.into()), n))
                .collect(),
            services,
        };
    }

    fn from_index(entry: &crate::index::Entry, names: &Arc<Names>) -> Self {
        let mut block = Self::new(entry.offset, entry.length, entry.kind, entry.records);
        block.min = entry.min;
        block.max = entry.max;
        block.first = entry.first;
        block.last = entry.last;
        block.exact = false;
        block.names = match &entry.sets {
            Some((events, services)) => BlockNames::Summary {
                names: names.clone(),
                events: events.clone(),
                services: services.clone(),
            },
            None => BlockNames::Unknown,
        };
        block.level_summary = entry.mask.is_some();
        if let Some(mask) = entry.mask {
            for (severity, count) in block.levels.iter_mut().enumerate() {
                *count = (mask >> severity) & 1;
            }
        }
        block
    }

    pub fn mask(&self) -> u32 {
        self.levels
            .iter()
            .enumerate()
            .fold(0, |mask, (i, &n)| mask | if n == 0 { 0 } else { 1 << i })
    }
}

pub fn service(contexts: &Contexts, reference: usize) -> Option<&str> {
    reference
        .checked_sub(1)
        .and_then(|i| contexts[i].service.as_deref())
}

struct Active {
    segment: Arc<Segment>,
    file: File,
    schema_refs: HashMap<Arc<[u8]>, usize>,
    context_refs: HashMap<(usize, Vec<u8>), usize>,
    link_keys: HashSet<u64>,
    /// Shared with the published snapshots of `segment`.
    index: Arc<sidecar::Live>,
    /// Writes its context entries, compact when the header allows it.
    context_writer: wire::ContextWriter,
    directory_synced: bool,
    dirty: bool,
    /// Seals the frames it writes (encrypted live data).
    sealer: Option<Arc<Sealer>>,
}

/// What an append to the active segment had added in memory when it started.
struct Undo {
    schemas: usize,
    contexts: usize,
    index: sidecar::Mark,
}

/// Why an append to the active segment failed.
enum WriteError {
    /// Undone: nothing of the append is left in memory or in the file, and the writer can go on.
    Undone(io::Error),
    /// Writing or synchronizing failed and could not be undone: what the file holds is unknown, so the writer stops.
    Fatal(io::Error),
}

impl From<io::Error> for WriteError {
    fn from(error: io::Error) -> Self {
        Self::Undone(error)
    }
}

// Tests compare stores written with classic and compact contexts `ingest`.
#[cfg(test)]
thread_local!(pub static CLASSIC_INGEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

// Writes to segments fail after this many more bytes, having written up to it: a disk that fills up mid-append.
#[cfg(test)]
thread_local!(pub static WRITE_BUDGET: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) });

fn write_frame(file: &mut File, bytes: &[u8]) -> Result<()> {
    #[cfg(test)]
    if let Some(budget) = WRITE_BUDGET.get() {
        if bytes.len() > budget {
            file.write_all(&bytes[..budget])?;
            WRITE_BUDGET.set(Some(0));
            return Err(io::Error::from(io::ErrorKind::StorageFull));
        }
        WRITE_BUDGET.set(Some(budget - bytes.len()));
    }
    file.write_all(bytes)
}

impl Active {
    fn undo_point(&self) -> Undo {
        Undo {
            schemas: self.segment.schemas.len(),
            contexts: self.segment.contexts.len(),
            index: self.index.builder().mark(),
        }
    }

    /// Forgets an append that failed: its catalog entries and block-index entries, and its bytes in the file. Blocks
    /// are added to the segment only once written, and its length with them.
    fn undo(&mut self, undo: Undo) -> Result<()> {
        let seg = Arc::make_mut(&mut self.segment);
        seg.schemas.truncate(undo.schemas);
        seg.contexts.truncate(undo.contexts);
        // References count from 1.
        self.schema_refs
            .retain(|_, reference| *reference <= undo.schemas);
        self.context_refs
            .retain(|_, reference| *reference <= undo.contexts);
        self.index.builder().rewind(undo.index);
        self.file.set_len(seg.length)?;
        self.file.seek(SeekFrom::Start(seg.length))?;
        Ok(())
    }

    fn resume(scanned: Scanned) -> Result<Self> {
        let mut segment = scanned.segment;
        let index = sidecar::Live::new(scanned.index);
        segment.live = Some(index.clone());
        let context_writer = wire::ContextWriter::new(segment.required & COMPACT_INGEST != 0);
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&segment.path)?;
        file.seek(SeekFrom::Start(segment.length))?;
        let mut schema_refs = HashMap::new();
        for (i, schema) in segment.schemas.iter().enumerate() {
            schema_refs.entry(schema.encoded.clone()).or_insert(i + 1);
        }
        let mut context_refs = HashMap::new();
        for (i, context) in segment.contexts.iter().enumerate() {
            context_refs
                .entry((context.parent, context.fields.clone()))
                .or_insert(i + 1);
        }
        Ok(Self {
            segment: Arc::new(segment),
            file,
            schema_refs,
            context_refs,
            link_keys: scanned.link_keys,
            index,
            context_writer,
            // The process that wrote the blocks may have died before synchronizing them.
            directory_synced: false,
            dirty: true,
            sealer: None,
        })
    }

    fn sync(&mut self) -> Result<()> {
        self.file.sync_all()?;
        if !self.directory_synced {
            sync_dir(self.segment.path.parent().unwrap())?;
            self.directory_synced = true;
        }
        self.dirty = false;
        Ok(())
    }
}

/// A flush of the active segment that runs without the writer.
pub struct IngestFlush {
    file: File,
    segment: Arc<Segment>,
    last: u64,
    sync_folder: bool,
}

impl IngestFlush {
    pub fn run(&self) -> Result<()> {
        self.file.sync_data()?;
        if self.sync_folder {
            sync_dir(self.segment.path.parent().unwrap())?;
        }
        Ok(())
    }
}

pub struct Store {
    dir: PathBuf,
    options: StoreOptions,
    _lock: File,
    pub id: String,
    pub catalog: Catalog,
    active: Option<Active>,
    next_id: u64,
    last: u64,
    cursors: HashMap<String, u64>,
    /// Producer → what this process saw of it: when it last stored a batch, batches and records. Not persisted.
    seen: HashMap<String, ProducerSeen>,
    upstream: HashMap<String, (u64, u64)>,
    failed: bool,
    batches_stored: u64,
    duplicates: u64,
    records_stored: u64,
    flushes: u64,
    /// Seals new frames when live data is encrypted (`datakeys`).
    sealer: Option<Arc<Sealer>>,
}

#[derive(Clone, Copy, Default)]
struct ProducerSeen {
    /// Nanoseconds since the epoch when its last batch was stored.
    last: i64,
    batches: u64,
    records: u64,
}

#[derive(Debug)]
pub enum AppendError {
    Invalid(io::Error),
    Gap(u64),
    Persist(io::Error),
    DiskReserve,
}

struct IngestMetadata<'a> {
    producer: &'a str,
    first: u64,
    observed: i64,
}

/// Writes a block and the catalog entries it needs at the end of the active segment. On [`WriteError::Undone`], the
/// caller undoes what this added in memory and in the file.
fn append_block(
    active: &mut Active,
    decoded: BatchBlock<'_>,
    skip: usize,
    first_sequence: u64,
    fsync: bool,
    ingest: Option<IngestMetadata<'_>>,
) -> std::result::Result<(), WriteError> {
    let seg = Arc::make_mut(&mut active.segment);
    let BatchBlock {
        schemas,
        contexts,
        block,
    } = decoded;
    let schema_start = seg.schemas.len();
    let mut schema_remap = Vec::new();
    if !schemas.is_empty() {
        schema_remap.reserve(schemas.len() + 1);
        schema_remap.push(0);
        for schema in schemas.iter() {
            let reference = *active
                .schema_refs
                .entry(schema.encoded.clone())
                .or_insert_with(|| {
                    seg.schemas.push(schema.clone());
                    seg.schemas.len()
                });
            schema_remap.push(reference);
        }
    }
    let schema_count = (seg.schemas.len() - schema_start) as u32;
    let schema_frame = if schema_count == 0 {
        Vec::new()
    } else {
        let mut bytes = Vec::new();
        write_schemas(&mut bytes, seg.schemas.iter().skip(schema_start));
        frame(1, 0, schema_count, &bytes, active.sealer.as_deref())?
    };
    let catalog = &mut seg.contexts;
    let catalog_start = catalog.len();
    let mut parents = vec![0];
    for mut ctx in contexts.iter().cloned() {
        ctx.parent = parents[ctx.parent];
        let key = (ctx.parent, ctx.fields.clone());
        let reference = *active.context_refs.entry(key).or_insert_with(|| {
            catalog.push(ctx);
            catalog.len()
        });
        parents.push(reference);
    }
    let observed = ingest.as_ref().map(|input| input.observed);
    let remap = if let Some(ingest) = ingest {
        let mut remap = vec![0; parents.len()];
        for row in &block.rows[skip..] {
            let reference = &mut remap[row.context];
            if *reference == 0 {
                catalog.push(Context::wrapper(
                    parents[row.context],
                    catalog,
                    ingest.producer,
                    ingest.first,
                )?);
                *reference = catalog.len();
            }
        }
        remap
    } else {
        parents
    };
    let mut ctx_bytes = Vec::new();
    let new_contexts = catalog.len() - catalog_start;
    wire::var(&mut ctx_bytes, new_contexts as u64);
    for reference in catalog_start + 1..=catalog.len() {
        active
            .context_writer
            .write(catalog, reference, &mut ctx_bytes);
    }
    let ctx = if new_contexts == 0 {
        Vec::new()
    } else {
        frame(
            2,
            0,
            new_contexts as u32,
            &ctx_bytes,
            active.sealer.as_deref(),
        )?
    };
    let context_offset = seg.length + schema_frame.len() as u64;
    let ctx_entry = Entry::new(context_offset, ctx.len() as u64, 2, new_contexts as u32);
    let mut offset = context_offset + ctx.len() as u64;
    let mut first = first_sequence;
    let mut frames = Vec::with_capacity((block.rows.len() - skip).div_ceil(4096));
    for rows in block.rows[skip..].chunks(4096) {
        let (codec, records) = block.place(
            rows,
            &schemas,
            &Placement {
                contexts: &remap,
                schemas: &schema_remap,
                observed,
                first: Some(first),
            },
        )?;
        let data = frame(
            3,
            codec,
            rows.len() as u32,
            &records,
            active.sealer.as_deref(),
        )?;
        let mut entry = Entry::new(offset, data.len() as u64, 3, rows.len() as u32);
        entry.records(rows, first, &schemas, catalog, &remap);
        active
            .index
            .builder()
            .add(entry.offset, entry.length, &block, rows, &schemas)?;
        offset += data.len() as u64;
        first = first.wrapping_add(rows.len() as u64);
        frames.push((entry, data));
    }
    if !schema_frame.is_empty() {
        write_frame(&mut active.file, &schema_frame)?;
    }
    write_frame(&mut active.file, &ctx)?;
    for (_, data) in &frames {
        write_frame(&mut active.file, data)?;
    }
    if fsync {
        // After a failed fsync the kernel may have dropped the pages it could not write: the file can no longer be
        // trusted to hold what was written before.
        active.file.sync_all().map_err(WriteError::Fatal)?;
        if !active.directory_synced {
            sync_dir(seg.path.parent().unwrap()).map_err(WriteError::Fatal)?;
            active.directory_synced = true;
        }
    }
    block.collect_link_keys(&block.rows[skip..], &mut active.link_keys);
    active.dirty = !fsync;
    if !schema_frame.is_empty() {
        seg.blocks.push(Entry::new(
            seg.length,
            schema_frame.len() as u64,
            1,
            schema_count,
        ));
    }
    seg.length = offset;
    if !ctx.is_empty() {
        seg.blocks.push(ctx_entry);
    }
    for (entry, _) in frames {
        seg.blocks.push(entry);
    }
    Ok(())
}

impl Store {
    /// Opens a store for writing. An unsealed segment is recovered and sealed.
    pub fn open(dir: &Path, options: StoreOptions) -> Result<Self> {
        Self::open_with(dir, options, false)
    }

    /// Opens a store to continue the segment that [`Store::pause`] left open, when it is undamaged.
    pub fn resume(dir: &Path, options: StoreOptions) -> Result<Self> {
        Self::open_with(dir, options, true)
    }

    fn open_with(dir: &Path, options: StoreOptions, resume: bool) -> Result<Self> {
        let segments = dir.join("segments");
        fs::create_dir_all(&segments)?;
        let lock = lock_store(dir)?;
        let id = load_store_id(dir)?;
        let history = read_manifest(dir, true)?;
        let checkpoint = load_checkpoint(dir, &id)?;
        if history.requires_checkpoint && checkpoint.is_none() {
            return Err(invalid(
                "a valid ingest checkpoint is required after retention or compaction",
            ));
        }
        let mut paths = fs::read_dir(segments)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<Vec<_>>>()?;
        // Segments in object storage (`tier`), and what an interrupted move or download left behind.
        let mut stubs = Vec::new();
        for path in &paths {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            if let Some(id) = tier::stub_id(path) {
                stubs.push((id, path.clone()));
            } else if name.starts_with(".fetch-") || name.ends_with(".partial") {
                let _ = fs::remove_file(path);
            }
        }
        paths.retain(|path| segment_id(path).is_some());
        paths.sort_unstable_by_key(|path| segment_id(path));
        let highest_id = paths
            .last()
            .and_then(|path| segment_id(path))
            .unwrap_or_default()
            .max(history.highest)
            .max(stubs.iter().map(|(id, _)| *id).max().unwrap_or_default());
        paths.retain(|path| !history.retired.contains(&segment_id(path).unwrap()));
        let mut snapshot = Snapshot::default();
        let mut cursors = HashMap::new();
        let mut upstream = checkpoint
            .as_ref()
            .map_or_else(HashMap::new, |saved| saved.upstream.clone());
        let after = checkpoint.as_ref().map_or(0, |saved| saved.sequence);
        let mut scanner = Scanner::default();
        if let Some(newest) = paths.last()
            && discard_unstarted(newest)?
        {
            paths.pop();
        }
        let mut active = None;
        for (i, path) in paths.iter().enumerate() {
            let newest = i + 1 == paths.len();
            let segment = match open_indexed(path, &mut scanner, after) {
                Some(segment) => segment,
                None if resume
                    && newest
                    && !history.sealed.contains(&segment_id(path).unwrap()) =>
                {
                    let scanned = resume_segment(
                        path,
                        &mut scanner,
                        &mut cursors,
                        Some((&mut upstream, after)),
                    )?;
                    if scanned.segment.sealed {
                        scanned.segment
                    } else {
                        let resumed = Active::resume(scanned)?;
                        snapshot.segments.push(resumed.segment.clone());
                        active = Some(resumed);
                        continue;
                    }
                }
                None => recover_segment(
                    path,
                    newest,
                    &mut scanner,
                    &mut cursors,
                    Some((&mut upstream, after)),
                )?,
            };
            let mut segment = segment;
            segment.compacted = history.compacted.contains(&segment.id);
            snapshot.segments.push(Arc::new(segment));
        }
        let local: HashSet<u64> = paths.iter().filter_map(|path| segment_id(path)).collect();
        for (id, stub) in stubs {
            // Retired, or interrupted while moving or recalling: the local file wins and the move starts over.
            if history.retired.contains(&id) || local.contains(&id) {
                let _ = fs::remove_file(&stub);
            } else {
                let mut segment = tier::open_remote(&stub, &mut scanner)?;
                segment.compacted = history.compacted.contains(&id);
                snapshot.segments.push(Arc::new(segment));
            }
        }
        order_snapshot(&mut snapshot)?;
        sidecar::remove_orphans(
            dir,
            &snapshot.segments.iter().map(|segment| segment.id).collect(),
        );
        if let Some(checkpoint) = checkpoint {
            snapshot.last = snapshot.last.max(checkpoint.sequence);
            for (producer, through) in checkpoint.producers {
                let cursor = cursors.entry(producer).or_default();
                *cursor = (*cursor).max(through);
            }
        }
        for (producer, (first, count)) in &upstream {
            let cursor = cursors.entry(producer.clone()).or_default();
            *cursor = (*cursor).max(first.saturating_add(*count - 1));
        }
        for id in history.deleted {
            let path = dir.join("segments").join(format!("seg-{id:010}.llog"));
            if let Err(error) = fs::remove_file(path)
                && error.kind() != io::ErrorKind::NotFound
            {
                eprintln!("retired segment cleanup deferred: {error}");
            }
        }
        let next_id = highest_id
            .checked_add(1)
            .ok_or_else(|| invalid("segment identifiers exhausted"))?;
        let last = snapshot.last;
        Ok(Self {
            dir: dir.into(),
            options,
            _lock: lock,
            id,
            catalog: Arc::new(RwLock::new(Arc::new(snapshot))),
            active,
            next_id,
            last,
            cursors,
            seen: HashMap::new(),
            upstream,
            failed: false,
            batches_stored: 0,
            duplicates: 0,
            records_stored: 0,
            flushes: 0,
            sealer: None,
        })
    }

    /// Encrypts what is written from now on with `sealer`, or stops encrypting. An open segment whose header says
    /// otherwise is sealed first, so a segment is either encrypted or not.
    pub fn set_sealer(&mut self, sealer: Option<Arc<Sealer>>) -> Result<()> {
        let encrypted = self
            .active
            .as_ref()
            .map(|active| active.segment.required & ENCRYPTED != 0);
        // A new data key (rotation) also starts a new segment, so each segment is under one key.
        let rotated = self.active.as_ref().is_some_and(|active| {
            matches!((&active.sealer, &sealer), (Some(old), Some(new)) if old.id() != new.id())
        });
        if rotated || encrypted.is_some_and(|encrypted| encrypted != sealer.is_some()) {
            self.finish()?;
        }
        if let Some(active) = &mut self.active {
            active.sealer = sealer.clone();
        }
        self.sealer = sealer;
        Ok(())
    }

    pub fn append(
        &mut self,
        batch: &wire::Batch,
        decoded: BatchBlock<'_>,
        durable: bool,
        observed: i64,
    ) -> std::result::Result<Value, AppendError> {
        if self.failed {
            return Err(AppendError::Persist(io::Error::other(
                "writer stopped after an I/O failure",
            )));
        }
        let committed = self.cursors.get(&batch.producer).copied().unwrap_or(0);
        let gap = batch.first.saturating_sub(committed.saturating_add(1));
        if gap > 0 && !batch.allow_gap {
            return Err(AppendError::Gap(committed));
        }
        let skip = (committed.saturating_sub(batch.first - 1)).min(u64::from(batch.count)) as usize;
        let count = batch.count as usize - skip;
        if count == 0 {
            self.duplicates += 1;
            if !durable && self.ingest_sync_needed() {
                self.publish_active();
            }
            return Ok(ack(batch, committed, 0, skip, 0, 0));
        }
        // Validate input before making storage changes.
        for row in &decoded.block.rows[skip..] {
            if row.context != 0 && decoded.contexts[row.context - 1].depth_limit_reached() {
                return Err(AppendError::Invalid(invalid(
                    "ingest context would exceed the depth limit",
                )));
            }
        }
        let last = self
            .last
            .checked_add(count as u64)
            .ok_or_else(|| AppendError::Invalid(invalid("sequence exhausted")))?;
        let first = self.last + 1;
        if self.options.min_free_bytes != 0
            && fs2::available_space(&self.dir)
                .is_ok_and(|bytes| bytes < self.options.min_free_bytes)
        {
            return Err(AppendError::DiskReserve);
        }
        let relayed: Vec<_> = if decoded
            .contexts
            .iter()
            .any(|context| context.provenance.is_some())
        {
            decoded.block.rows[skip..]
                .iter()
                .filter_map(|row| wire::provenance(&decoded.contexts, row.context).cloned())
                .collect()
        } else {
            Vec::new()
        };
        let ingest = IngestMetadata {
            producer: &batch.producer,
            first: batch.first + skip as u64,
            observed,
        };
        self.write(decoded, skip, first, false, Some(ingest))
            .map_err(AppendError::Persist)?;
        self.last = last;
        if !durable {
            self.publish_active();
        }
        self.batches_stored += 1;
        self.records_stored += count as u64;
        self.cursors.insert(batch.producer.clone(), batch.last);
        let seen = self.seen.entry(batch.producer.clone()).or_default();
        seen.last = observed;
        seen.batches += 1;
        seen.records += count as u64;
        for (producer, start) in relayed {
            track_relay(&mut self.upstream, &producer, start);
            let (first, count) = self.upstream[&producer];
            let cursor = self.cursors.entry(producer).or_default();
            *cursor = (*cursor).max(first.saturating_add(count - 1));
        }
        Ok(ack(batch, batch.last, count, skip, first, gap))
    }

    fn write(
        &mut self,
        decoded: BatchBlock<'_>,
        skip: usize,
        first_sequence: u64,
        fsync: bool,
        ingest: Option<IngestMetadata<'_>>,
    ) -> Result<()> {
        if self.active.as_ref().is_some_and(|active| {
            active.segment.length >= self.options.bytes
                || now_nanos().saturating_sub(active.segment.created)
                    >= self.options.age.as_nanos() as i64
        }) {
            self.finish()?;
        }
        if self.active.is_none() {
            let id = self.next_id;
            let path = self.dir.join("segments").join(format!("seg-{id:010}.llog"));
            let created = now_nanos();
            let staged = path.with_extension("llog.tmp");
            // Contexts `ingest` are written compact (format 0.4); a segment without them stays readable by 0.3 readers.
            #[cfg(test)]
            let classic = CLASSIC_INGEST.get();
            #[cfg(not(test))]
            let classic = false;
            let required = if ingest.is_some() && !classic {
                COMPACT_INGEST
            } else {
                0
            } | if self.sealer.is_some() { ENCRYPTED } else { 0 };
            File::create(&staged)?.write_all(&header(id, created, required))?;
            fs::rename(staged, &path)?;
            let mut file = OpenOptions::new().read(true).write(true).open(&path)?;
            file.seek(SeekFrom::Start(40))?;
            let index = sidecar::Live::new(sidecar::Builder::default());
            self.active = Some(Active {
                segment: Arc::new(Segment {
                    id,
                    lease: SegmentLease::new(&path),
                    path,
                    sealed: false,
                    torn: false,
                    compacted: false,
                    schemas: Schemas::default(),
                    contexts: Contexts::default(),
                    blocks: Log::default(),
                    totals: None,
                    footer_crc: 0,
                    length: 40,
                    created,
                    required,
                    live: Some(index.clone()),
                    remote: None,
                }),
                file,
                schema_refs: HashMap::new(),
                context_refs: HashMap::new(),
                link_keys: HashSet::new(),
                index,
                context_writer: wire::ContextWriter::new(required & COMPACT_INGEST != 0),
                directory_synced: false,
                dirty: false,
                sealer: self.sealer.clone(),
            });
            self.next_id = id
                .checked_add(1)
                .ok_or_else(|| invalid("segment identifiers exhausted"))?;
        }
        let active = self.active.as_mut().unwrap();
        let undo = active.undo_point();
        match append_block(active, decoded, skip, first_sequence, fsync, ingest) {
            Ok(()) => Ok(()),
            Err(WriteError::Undone(error)) => {
                if let Err(undo_error) = active.undo(undo) {
                    eprintln!("undoing a failed append: {undo_error}");
                    self.failed = true;
                }
                Err(error)
            }
            Err(WriteError::Fatal(error)) => {
                self.failed = true;
                Err(error)
            }
        }
    }

    fn publish_active(&self) {
        if let Some(active) = &self.active {
            publish(&self.catalog, &active.segment, self.last);
        }
    }

    /// Appends a block; `fsync` false leaves it written to the OS only (see [`Store::sync`]).
    pub fn append_local_with(&mut self, decoded: BatchBlock<'_>, fsync: bool) -> Result<()> {
        let count = decoded.block.rows.len() as u64;
        let last = self
            .last
            .checked_add(count)
            .ok_or_else(|| invalid("sequence exhausted"))?;
        if self.options.min_free_bytes != 0
            && fs2::available_space(&self.dir).is_ok_and(|size| size < self.options.min_free_bytes)
        {
            return Err(io::Error::other(
                "free disk space is below the store reserve",
            ));
        }
        self.write(decoded, 0, self.last + 1, fsync, None)?;
        self.last = last;
        self.publish_active();
        Ok(())
    }

    /// Makes everything appended so far durable (fsync of the active segment and its folder).
    pub fn sync(&mut self) -> Result<()> {
        let Some(active) = &mut self.active else {
            return Ok(());
        };
        let result = active.sync();
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    pub fn ingest_sync_needed(&self) -> bool {
        self.active.as_ref().is_some_and(|active| active.dirty)
    }

    /// What a flush that starts now has to cover. Appends may continue while [`IngestFlush::run`] works.
    pub fn begin_flush(&self) -> Result<Option<IngestFlush>> {
        if self.failed {
            return Err(io::Error::other("writer stopped after an I/O failure"));
        }
        let Some(active) = self.active.as_ref().filter(|active| active.dirty) else {
            return Ok(None);
        };
        Ok(Some(IngestFlush {
            file: active.file.try_clone()?,
            segment: active.segment.clone(),
            last: self.last,
            sync_folder: !active.directory_synced,
        }))
    }

    /// Records the outcome of a flush and publishes what it made durable.
    pub fn end_flush(&mut self, flush: Option<IngestFlush>, outcome: Result<()>) -> Result<()> {
        if let Err(error) = outcome {
            self.failed = true;
            return Err(error);
        }
        if self.failed {
            return Err(io::Error::other("writer stopped after an I/O failure"));
        }
        let Some(flush) = flush else {
            return Ok(());
        };
        self.flushes += 1;
        if let Some(active) = &mut self.active
            && active.segment.id == flush.segment.id
        {
            active.directory_synced = true;
            // Later appends wait for the next flush.
            active.dirty = active.segment.length != flush.segment.length;
            let published = self.catalog.read().expect("catalog lock").last;
            if published < flush.last {
                publish(&self.catalog, &flush.segment, flush.last);
            }
        }
        Ok(())
    }

    pub fn last_sequence(&self) -> u64 {
        self.last
    }

    /// Ends a pass of appends without sealing a small, young segment, so that the next pass continues it.
    pub fn pause(&mut self) -> Result<()> {
        if self.failed {
            return Err(io::Error::other("writer stopped after an I/O failure"));
        }
        match &self.active {
            Some(active)
                if active.segment.length < PAUSE_BYTES
                    && now_nanos().saturating_sub(active.segment.created)
                        < self.options.age.as_nanos() as i64 =>
            {
                self.sync()
            }
            _ => self.finish(),
        }
    }

    pub fn finish(&mut self) -> Result<()> {
        if self.failed {
            return Err(io::Error::other("writer stopped after an I/O failure"));
        }
        if let Some(mut active) = self.active.take() {
            let result = (|| {
                let segment = Arc::make_mut(&mut active.segment);
                append_footer(
                    &mut active.file,
                    segment,
                    &active.link_keys,
                    active.sealer.as_deref(),
                )?;
                // Sealed snapshots read the index file; they no longer keep the writer's index in memory.
                segment.live = None;
                append_manifest(&self.dir, &active.segment, active.file.metadata()?.len())
            })();
            if let Err(error) = result {
                self.failed = true;
                return Err(error);
            }
            publish(&self.catalog, &active.segment, self.last);
            // Both files only save work later: without them queries read more blocks and the next open more records.
            if let Err(error) = active
                .index
                .builder()
                .write(&active.segment, active.sealer.as_deref())
            {
                eprintln!("block index of segment {}: {error}", active.segment.id);
            }
            if !self.cursors.is_empty()
                && let Err(error) = self.write_checkpoint()
            {
                eprintln!("ingest checkpoint: {error}");
            }
        }
        Ok(())
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    pub fn reserve_rewrite(&mut self, inputs: Vec<Arc<Segment>>) -> Result<Rewrite> {
        if self.failed {
            return Err(io::Error::other("writer is unavailable"));
        }
        let output = self.next_id;
        self.next_id = output
            .checked_add(1)
            .ok_or_else(|| invalid("segment identifiers exhausted"))?;
        let path = self
            .dir
            .join("segments")
            .join(format!("seg-{output:010}.llog"));
        let rewrite = Rewrite {
            output,
            inputs,
            path,
            sealer: self.sealer.clone(),
        };
        append_history(
            &self.dir,
            json!({ "op": "compaction_started", "output": output,
            "inputs": rewrite.ids() }),
        )?;
        Ok(rewrite)
    }

    pub fn abort_rewrite(&self, rewrite: &Rewrite) -> Result<()> {
        append_history(
            &self.dir,
            json!({ "op": "compaction_aborted", "output": rewrite.output,
            "inputs": rewrite.ids() }),
        )?;
        for path in [
            rewrite.path.with_extension("llog.tmp"),
            sidecar::index_path(&rewrite.path)?,
            rewrite.path.clone(),
        ] {
            if let Err(error) = fs::remove_file(path)
                && error.kind() != io::ErrorKind::NotFound
            {
                return Err(error);
            }
        }
        Ok(())
    }

    pub fn commit_rewrite(&mut self, rewrite: &Rewrite, stage: StagedRewrite) -> Result<Value> {
        self.checkpoint()?;
        let inputs = rewrite.ids();
        let input_records: u64 = rewrite
            .inputs
            .iter()
            .flat_map(|segment| segment.blocks.iter())
            .filter(|block| block.kind == 3)
            .map(|block| u64::from(block.count))
            .sum();
        let erased = input_records.saturating_sub(stage.records);
        if let Err(error) = append_history(
            &self.dir,
            json!({ "op": "compaction_committed", "output": rewrite.output,
            "inputs": inputs, "records": stage.records, "erased": erased }),
        ) {
            // The append may have reached disk before the sync failed. Retain both generations for recovery.
            self.failed = true;
            return Err(error);
        }
        let mut held = self.catalog.write().expect("catalog lock");
        let snapshot = Arc::make_mut(&mut held);
        snapshot
            .segments
            .retain(|segment| !inputs.contains(&segment.id));
        snapshot.segments.push(Arc::new(stage.segment));
        snapshot.segments.sort_by_key(|segment| {
            // The unsealed segment must remain last, including when the output is empty.
            (
                !segment.sealed,
                segment
                    .blocks
                    .iter()
                    .find(|entry| entry.kind == 3)
                    .map_or(u64::MAX, |entry| entry.first),
                segment.id,
            )
        });
        for segment in &rewrite.inputs {
            segment.lease.retire(RETIRED_DELETED);
        }
        Ok(json!({
            "inputs": inputs.iter().map(u64::to_string).collect::<Vec<_>>(), "output": rewrite.output.to_string(),
            "records": stage.records, "input_bytes": stage.input_bytes, "output_bytes": stage.output_bytes,
            "codec": "Contextual+Deflate", "elapsed_ms": stage.elapsed.as_secs_f64() * 1000.0,
        }))
    }

    fn checkpoint(&mut self) -> Result<()> {
        if self.failed {
            return Err(io::Error::other("writer is unavailable"));
        }
        self.sync()?;
        self.publish_active();
        self.write_checkpoint()
    }

    /// Saves the ingest cursors for everything stored so far, which must already be durable.
    fn write_checkpoint(&self) -> Result<()> {
        let cursors: BTreeMap<_, _> = self
            .cursors
            .iter()
            .map(|(key, value)| (key, value.to_string()))
            .collect();
        let upstream: BTreeMap<_, _> = self
            .upstream
            .iter()
            .map(|(key, (first, count))| {
                (
                    key,
                    json!({"first": first.to_string(), "count": count.to_string()}),
                )
            })
            .collect();
        let path = self.dir.join("INGEST-CHECKPOINT.json");
        let staging = self.dir.join("INGEST-CHECKPOINT.json.tmp");
        let mut output = File::create(&staging)?;
        serde_json::to_writer(
            &mut output,
            &json!({
                "store_id": self.id, "store_seq": self.last.to_string(), "cursors": cursors, "upstream": upstream,
            }),
        )?;
        output.sync_all()?;
        drop(output);
        fs::rename(staging, path)?;
        sync_dir(&self.dir)
    }

    pub fn retention(
        &mut self,
        cutoff: Option<i64>,
        age_reason: &str,
        max_bytes: Option<u64>,
        dry_run: bool,
    ) -> Result<Value> {
        self.retention_limited(cutoff, age_reason, max_bytes, dry_run, None)
    }

    /// Retention that removes only segments in `only` (when given): the ones archived beforehand, so a segment that
    /// became eligible after the archive copy is left for the next run instead of being removed unarchived.
    pub fn retention_limited(
        &mut self,
        cutoff: Option<i64>,
        age_reason: &str,
        max_bytes: Option<u64>,
        dry_run: bool,
        only: Option<&HashSet<u64>>,
    ) -> Result<Value> {
        let snapshot = self.catalog.read().expect("catalog lock").clone();
        let mut plan = plan_retention(&snapshot, cutoff, age_reason, max_bytes)?;
        if let Some(only) = only {
            plan.retain(|(segment, _)| only.contains(&segment.id));
        }
        if !dry_run {
            self.delete_segments(&plan)?;
        }
        Ok(retention_document(plan, dry_run))
    }

    /// Removes sealed segments chosen by a retention plan, recording each in the manifest first.
    pub fn delete_segments(&mut self, plan: &[(&Arc<Segment>, Value)]) -> Result<()> {
        if !plan.is_empty() {
            self.checkpoint()?;
        }
        {
            for (segment, detail) in plan {
                let mut entry = detail.clone();
                entry.as_object_mut().unwrap().remove("segment_id");
                entry["op"] = json!("segment_deleted");
                entry["id"] = json!(segment.id);
                append_history(&self.dir, entry)?;
                let mut current = self.catalog.write().expect("catalog lock");
                Arc::make_mut(&mut current)
                    .segments
                    .retain(|entry| entry.id != segment.id);
                segment.lease.retire(RETIRED_DELETED);
            }
        }
        Ok(())
    }

    /// Appends to `RETENTION-HISTORY.jsonl`, the store's record of what retention removed by record class (kept apart
    /// from `MANIFEST.jsonl`, whose operations every release must know).
    pub fn note_retention(&self, mut entry: Value) -> Result<()> {
        entry["at"] = json!(time_text(now_nanos()));
        let data = serde_json::to_string(&entry)?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join(RETENTION_HISTORY))?;
        writeln!(file, "{:08x} {data}", crc32fast::hash(data.as_bytes()))?;
        file.sync_all()
    }

    /// Every producer this store has a cursor for: the sequence it is stored through (persisted), and what this
    /// process saw of it since it started. Most recently seen first, then by name; at most `limit`.
    pub fn producers(&self, limit: usize) -> Vec<Value> {
        let mut list: Vec<(&String, &u64, Option<&ProducerSeen>)> = self
            .cursors
            .iter()
            .map(|(producer, through)| (producer, through, self.seen.get(producer)))
            .collect();
        list.sort_by(|a, b| {
            let last = |seen: Option<&ProducerSeen>| seen.map_or(i64::MIN, |seen| seen.last);
            last(b.2).cmp(&last(a.2)).then_with(|| a.0.cmp(b.0))
        });
        list.into_iter()
            .take(limit)
            .map(|(producer, through, seen)| {
                json!({
                    "producer": producer, "through": through.to_string(),
                    "last_seen": seen.map(|seen| seen.last), "batches": seen.map(|seen| seen.batches),
                    "records": seen.map(|seen| seen.records),
                })
            })
            .collect()
    }

    pub fn status(&self) -> Value {
        json!({
            "failure": self.failed.then_some("writer stopped after an I/O failure"),
            "store_id": self.id, "last_sequence": self.last.to_string(), "producers": self.cursors.len(),
            "batches_stored": self.batches_stored, "batches_duplicate": self.duplicates,
            "records_stored": self.records_stored, "flushes": self.flushes, "queue_depth": 0,
        })
    }
}

#[derive(PartialEq, Eq)]
struct History {
    retired: HashSet<u64>,
    deleted: HashSet<u64>,
    sealed: HashSet<u64>,
    compacted: HashSet<u64>,
    highest: u64,
    requires_checkpoint: bool,
    torn: bool,
}

fn read_manifest(dir: &Path, repair: bool) -> Result<History> {
    let mut history = History {
        retired: HashSet::new(),
        deleted: HashSet::new(),
        sealed: HashSet::new(),
        compacted: HashSet::new(),
        highest: 0,
        requires_checkpoint: false,
        torn: false,
    };
    let path = dir.join("MANIFEST.jsonl");
    let manifest = match fs::read(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(history),
        Err(error) => return Err(error),
    };
    let complete = manifest
        .iter()
        .rposition(|&byte| byte == b'\n')
        .map_or(0, |at| at + 1);
    let entries =
        std::str::from_utf8(&manifest[..complete]).map_err(|_| invalid("invalid manifest text"))?;
    let mut pending = HashSet::new();
    for line in entries.lines().filter(|line| !line.is_empty()) {
        let (checksum, body) = line
            .split_once(' ')
            .ok_or_else(|| invalid("malformed manifest entry"))?;
        if checksum.len() != 8
            || u32::from_str_radix(checksum, 16).ok() != Some(crc32fast::hash(body.as_bytes()))
        {
            return Err(invalid("manifest checksum mismatch"));
        }
        let event: Value = serde_json::from_str(body)?;
        let id = |key: &str| {
            event[key]
                .as_u64()
                .ok_or_else(|| invalid("invalid manifest segment ID"))
        };
        match event["op"].as_str() {
            Some("segment_deleted") => {
                let id = id("id")?;
                history.highest = history.highest.max(id);
                history.retired.insert(id);
                history.deleted.insert(id);
                history.requires_checkpoint = true;
            }
            Some("compaction_started") => {
                let output = id("output")?;
                history.highest = history.highest.max(output);
                pending.insert(output);
            }
            Some("compaction_committed") => {
                let output = id("output")?;
                pending.remove(&output);
                history.highest = history.highest.max(output);
                history.compacted.insert(output);
                for input in event["inputs"]
                    .as_array()
                    .ok_or_else(|| invalid("compaction has no input list"))?
                {
                    let input = input
                        .as_u64()
                        .ok_or_else(|| invalid("invalid compaction input ID"))?;
                    history.highest = history.highest.max(input);
                    history.retired.insert(input);
                    history.deleted.insert(input);
                }
                history.requires_checkpoint |= event["erased"].as_u64() != Some(0);
            }
            Some("compaction_aborted") => {
                let output = id("output")?;
                pending.remove(&output);
                history.highest = history.highest.max(output);
                history.retired.insert(output);
            }
            Some(op @ ("segment_sealed" | "segment_recovered" | "segment_quarantined")) => {
                let id = id("id")?;
                history.highest = history.highest.max(id);
                if op != "segment_quarantined" {
                    history.sealed.insert(id);
                }
            }
            _ => return Err(invalid("unknown manifest operation")),
        }
    }
    history.torn = complete != manifest.len();
    if repair && history.torn {
        let file = OpenOptions::new().write(true).open(path)?;
        file.set_len(complete as u64)?;
        file.sync_all()?;
    }
    history.retired.extend(pending);
    Ok(history)
}

struct Checkpoint {
    sequence: u64,
    producers: HashMap<String, u64>,
    upstream: HashMap<String, (u64, u64)>,
}

fn load_checkpoint(dir: &Path, id: &str) -> Result<Option<Checkpoint>> {
    let file = match File::open(dir.join("INGEST-CHECKPOINT.json")) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let checkpoint: Value = serde_json::from_reader(file)?;
    if checkpoint["store_id"] != id {
        return Err(invalid("checkpoint belongs to a different store"));
    }
    let sequence = checkpoint["store_seq"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| invalid("invalid checkpoint sequence"))?;
    let mut producers = HashMap::new();
    for (producer, through) in checkpoint["cursors"]
        .as_object()
        .ok_or_else(|| invalid("invalid checkpoint cursor table"))?
    {
        let through = through
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| invalid("invalid checkpoint cursor"))?;
        producers.insert(producer.clone(), through);
    }
    let mut upstream = HashMap::new();
    if let Some(relays) = checkpoint["upstream"].as_object() {
        for (producer, value) in relays {
            let get = |key: &str| {
                value[key]
                    .as_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|&n| n != 0)
                    .ok_or_else(|| invalid("invalid upstream checkpoint"))
            };
            upstream.insert(producer.clone(), (get("first")?, get("count")?));
        }
    }
    Ok(Some(Checkpoint {
        sequence,
        producers,
        upstream,
    }))
}

fn publish(catalog: &Catalog, segment: &Arc<Segment>, last: u64) {
    let mut held = catalog.write().expect("catalog lock");
    let snapshot = Arc::make_mut(&mut held);
    if snapshot
        .segments
        .last()
        .is_some_and(|previous| previous.id == segment.id)
    {
        *snapshot.segments.last_mut().unwrap() = segment.clone();
    } else {
        snapshot.segments.push(segment.clone());
    }
    snapshot.last = last;
}

fn ack(
    batch: &wire::Batch,
    committed: u64,
    count: usize,
    skip: usize,
    first: u64,
    gap: u64,
) -> Value {
    json!({
        "status": if count == 0 { "duplicate" } else if skip == 0 { "stored" } else { "partial_duplicate" },
        "producer": batch.producer, "committed_through": committed.to_string(), "stored": count,
        "skipped_duplicates": skip, "ack": "WrittenToOs",
        "server_seq_first": first.to_string(),
        "server_seq_last": if count == 0 { 0 } else { first + count as u64 - 1 }.to_string(),
        "gap_before": gap.to_string(),
    })
}

fn lock_store(dir: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    let lock = options.open(dir.join("LOCK"))?;
    #[cfg(unix)]
    try_lock_settled(&lock)?;
    Ok(lock)
}

/// How long a store or data folder lock that looks held is tried again before it is reported in use.
#[cfg(unix)]
const LOCK_SETTLE: Duration = Duration::from_secs(2);

/// Locks `file`, waiting [`LOCK_SETTLE`] for a lock that only a starting child process holds. The descriptor is
/// close-on-exec, but a child spawned by another thread of this process has a copy of every descriptor until its
/// program is loaded (milliseconds on macOS), and that copy keeps a `flock` this process dropped a moment ago held.
/// A process that really holds the lock keeps it longer and is still reported as `WouldBlock`.
#[cfg(unix)]
pub(super) fn try_lock_settled(file: &File) -> io::Result<()> {
    let deadline = std::time::Instant::now() + LOCK_SETTLE;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn load_store_id(dir: &Path) -> Result<String> {
    let path = dir.join("STORE.json");
    if path.exists() {
        return read_store_id(&path);
    }
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|err| io::Error::other(err.to_string()))?;
    let id = hex(&random);
    let temporary = dir.join("STORE.json.tmp");
    let file = File::create(&temporary)?;
    serde_json::to_writer(
        &file,
        &json!({ "format": "latticelog.store", "version": 1,
        "store_id": id, "created": time_text(now_nanos()) }),
    )?;
    file.sync_all()?;
    drop(file);
    fs::rename(temporary, path)?;
    sync_dir(dir)?;
    Ok(id)
}

fn read_store_id(path: &Path) -> Result<String> {
    let metadata: Value = serde_json::from_reader(File::open(path)?)?;
    if metadata["format"] != "latticelog.store" || metadata["version"] != 1 {
        return Err(invalid("invalid store metadata"));
    }
    metadata["store_id"]
        .as_str()
        .filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_owned)
        .ok_or_else(|| invalid("invalid store identifier"))
}

pub(crate) fn sync_dir(_dir: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(_dir)?.sync_all()?;
    Ok(())
}

fn segment_id(path: &Path) -> Option<u64> {
    path.file_name()?
        .to_str()?
        .strip_prefix("seg-")?
        .strip_suffix(".llog")?
        .parse()
        .ok()
}

#[cfg(all(test, unix))]
mod lock_tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    /// Children spawned by another thread hold copies of every descriptor until their program loads: locking,
    /// unlocking and locking a store again meanwhile must not report it in use.
    fn relocks_while_children_start(name: &str, lock: impl Fn(&Path) -> io::Result<File>) {
        let dir = std::env::temp_dir().join(format!("latticelog-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let spawners: Vec<_> = (0..2)
            .map(|_| {
                let stop = Arc::clone(&stop);
                std::thread::spawn(move || {
                    // This test binary, asked for a test that does not exist: a large program that exits at once.
                    let exe = std::env::current_exe().unwrap();
                    while !stop.load(Ordering::Relaxed) {
                        let _ = std::process::Command::new(&exe)
                            .args(["--exact", "no-such-test"])
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .status();
                    }
                })
            })
            .collect();
        let started = std::time::Instant::now();
        let mut result = Ok(());
        while result.is_ok() && started.elapsed() < Duration::from_secs(3) {
            result = lock(&dir).and_then(|first| {
                drop(first);
                lock(&dir).map(drop)
            });
        }
        stop.store(true, Ordering::Relaxed);
        for spawner in spawners {
            spawner.join().unwrap();
        }
        let _ = fs::remove_dir_all(&dir);
        result.unwrap();
    }

    #[test]
    fn a_store_lock_survives_children_spawned_meanwhile() {
        relocks_while_children_start("lockspawn", lock_store);
    }

    #[test]
    fn a_data_lock_survives_children_spawned_meanwhile() {
        relocks_while_children_start("datalockspawn", crate::server::lock_data);
    }

    /// A lock another open file really holds is still refused, after the settle time.
    fn refuses_a_held_lock(name: &str, lock: impl Fn(&Path) -> io::Result<File>) {
        let dir = std::env::temp_dir().join(format!("latticelog-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let held = lock(&dir).unwrap();
        let started = std::time::Instant::now();
        let error = lock(&dir).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(started.elapsed() >= LOCK_SETTLE, "{error}");
        drop(held);
        lock(&dir).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_held_store_lock_is_still_refused() {
        refuses_a_held_lock("lockheld", lock_store);
    }

    #[test]
    fn a_held_data_lock_is_still_refused() {
        refuses_a_held_lock("datalockheld", crate::server::lock_data);
    }
}
