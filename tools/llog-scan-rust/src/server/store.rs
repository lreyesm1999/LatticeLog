use super::{
    hex, now_nanos, time_text,
    wire::{self, BatchBlock, Context, Schema, read_contexts, read_schemas},
};
use crate::{Frame, Index, MAX_PAYLOAD, Result, Scanner, invalid, records::Bytes, valid_crc};
use flate2::{Compression, write::DeflateEncoder};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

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
    pub const BENCHMARK: Self = Self {
        bytes: 512 * 1024,
        age: Duration::from_secs(5),
        min_free_bytes: 0,
    };
}

pub type Catalog = Arc<RwLock<Arc<Snapshot>>>;

#[derive(Clone, Default)]
pub struct Snapshot {
    pub segments: Vec<Arc<Segment>>,
    pub last: u64,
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
        .flat_map(|segment| &segment.blocks)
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
}

impl ReadSnapshot {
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
            });
        }
        Err(io::Error::other(
            "store manifest changed repeatedly while taking a snapshot",
        ))
    }
}

pub fn plan_compaction(snapshot: &Snapshot, target: u64) -> Result<Vec<Vec<Arc<Segment>>>> {
    let mut groups = Vec::new();
    let mut current = Vec::new();
    let mut size = 0u64;
    for segment in snapshot.segments.iter().filter(|segment| segment.sealed) {
        let bytes = fs::metadata(&segment.path)?.len();
        if size.saturating_add(bytes) > target {
            if current.len() > 1 {
                groups.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
            size = 0;
        }
        if bytes <= target {
            current.push(segment.clone());
            size += bytes;
        }
    }
    if current.len() > 1 {
        groups.push(current);
    }
    Ok(groups)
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
    json!({"kind": kind, "file": path.file_name(), "offset": offset, "length": 0,
        "lost_records": null, "message": message})
}

pub fn verify_file(path: &Path) -> (usize, u64, Vec<Value>) {
    match scan_segment(path, SegmentAccess::Read, &mut Scanner::default(), None) {
        Ok(segment) => (
            1,
            segment.records(),
            segment.footer_issue().into_iter().collect(),
        ),
        Err(error) => (
            0,
            0,
            vec![issue(path, "CorruptBlock", 0, &error.to_string())],
        ),
    }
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
    pub schemas: Arc<Vec<Schema>>,
    pub contexts: Arc<Vec<Context>>,
    pub blocks: Vec<Entry>,
    length: u64,
    created: i64,
    lease: Arc<SegmentLease>,
}

struct SegmentLease {
    path: PathBuf,
    retired: AtomicBool,
}

impl SegmentLease {
    fn new(path: &Path) -> Arc<Self> {
        Arc::new(Self {
            path: path.into(),
            retired: AtomicBool::new(false),
        })
    }
}

impl Drop for SegmentLease {
    fn drop(&mut self) {
        if *self.retired.get_mut() {
            if let Err(error) = fs::remove_file(&self.path)
                && error.kind() != io::ErrorKind::NotFound
            {
                eprintln!("retired segment cleanup deferred until restart: {error}");
            }
        }
    }
}

impl Segment {
    pub fn records(&self) -> u64 {
        self.blocks
            .iter()
            .filter(|entry| entry.kind == 3)
            .map(|entry| u64::from(entry.count))
            .sum()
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
        if !self.sealed {
            return value;
        }
        let blocks: Vec<_> = self.blocks.iter().filter(|b| b.kind == 3).collect();
        if let Some(first) = blocks.first() {
            let last = blocks.last().unwrap();
            let records: u64 = blocks.iter().map(|b| u64::from(b.count)).sum();
            let services: BTreeSet<_> = blocks.iter().flat_map(|b| &b.services).collect();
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
    pub levels: [u32; 25],
    pub events: BTreeMap<(u32, String), u32>,
    pub services: BTreeSet<String>,
    pub name_summaries: bool,
    pub level_summary: bool,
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
            events: BTreeMap::new(),
            services: BTreeSet::new(),
            name_summaries: true,
            level_summary: true,
        }
    }

    fn records(
        &mut self,
        rows: &[wire::Row<'_>],
        first: u64,
        schemas: &[Schema],
        contexts: &[Context],
        remap: &[usize],
    ) {
        self.min = i64::MAX;
        self.max = i64::MIN;
        self.first = first;
        self.last = first + rows.len() as u64 - 1;
        // Intern borrowed names per block, then own only the distinct entries.
        let mut counts = BTreeMap::new();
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
                && !self.services.contains(service)
            {
                self.services.insert(service.into());
            }
        }
        self.events = counts
            .into_iter()
            .map(|((id, name), n)| ((id, name.into()), n))
            .collect();
    }

    fn from_index(entry: &crate::index::Entry) -> Self {
        let mut block = Self::new(entry.offset, entry.length, entry.kind, entry.records);
        block.min = entry.min;
        block.max = entry.max;
        block.first = entry.first;
        block.last = entry.last;
        block.name_summaries = false;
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

pub fn service(contexts: &[Context], reference: usize) -> Option<&str> {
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
    directory_synced: bool,
    dirty: bool,
}

impl Active {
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
    upstream: HashMap<String, (u64, u64)>,
    failed: bool,
    batches_stored: u64,
    duplicates: u64,
    records_stored: u64,
    flushes: u64,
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

impl Store {
    pub fn open(dir: &Path, options: StoreOptions) -> Result<Self> {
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
        paths.retain(|path| segment_id(path).is_some());
        paths.sort_unstable_by_key(|path| segment_id(path));
        let highest_id = paths
            .last()
            .and_then(|path| segment_id(path))
            .unwrap_or_default()
            .max(history.highest);
        paths.retain(|path| !history.retired.contains(&segment_id(path).unwrap()));
        let mut snapshot = Snapshot::default();
        let mut cursors = HashMap::new();
        let mut upstream = checkpoint
            .as_ref()
            .map_or_else(HashMap::new, |saved| saved.upstream.clone());
        let after = checkpoint.as_ref().map_or(0, |saved| saved.sequence);
        let mut scanner = Scanner::default();
        for (i, path) in paths.iter().enumerate() {
            let segment = recover_segment(
                path,
                i + 1 == paths.len(),
                &mut scanner,
                &mut cursors,
                Some((&mut upstream, after)),
            )?;
            snapshot.segments.push(Arc::new(segment));
        }
        order_snapshot(&mut snapshot)?;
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
            active: None,
            next_id,
            last,
            cursors,
            upstream,
            failed: false,
            batches_stored: 0,
            duplicates: 0,
            records_stored: 0,
            flushes: 0,
        })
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
        if let Err(error) = self.write(decoded, skip, first, false, Some(ingest)) {
            self.failed = true;
            return Err(AppendError::Persist(error));
        }
        self.last = last;
        if !durable {
            self.publish_active();
        }
        self.batches_stored += 1;
        self.records_stored += count as u64;
        self.cursors.insert(batch.producer.clone(), batch.last);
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
            File::create(&staged)?.write_all(&header(id, created))?;
            fs::rename(staged, &path)?;
            let mut file = OpenOptions::new().read(true).write(true).open(&path)?;
            file.seek(SeekFrom::Start(40))?;
            self.active = Some(Active {
                segment: Arc::new(Segment {
                    id,
                    lease: SegmentLease::new(&path),
                    path,
                    sealed: false,
                    schemas: Arc::default(),
                    contexts: Arc::default(),
                    blocks: Vec::new(),
                    length: 40,
                    created,
                }),
                file,
                schema_refs: HashMap::new(),
                context_refs: HashMap::new(),
                link_keys: HashSet::new(),
                directory_synced: false,
                dirty: false,
            });
            self.next_id = id
                .checked_add(1)
                .ok_or_else(|| invalid("segment identifiers exhausted"))?;
        }
        let active = self.active.as_mut().unwrap();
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
            for schema in &schemas {
                let reference = *active
                    .schema_refs
                    .entry(schema.encoded.clone())
                    .or_insert_with(|| {
                        let catalog = Arc::make_mut(&mut seg.schemas);
                        catalog.push(schema.clone());
                        catalog.len()
                    });
                schema_remap.push(reference);
            }
        }
        let new_schemas = &seg.schemas[schema_start..];
        let schema_count = new_schemas.len() as u32;
        let schema_frame = if new_schemas.is_empty() {
            Vec::new()
        } else {
            let mut bytes = Vec::new();
            write_schemas(&mut bytes, new_schemas);
            frame(1, 0, schema_count, &bytes)?
        };
        let catalog = Arc::make_mut(&mut seg.contexts);
        let catalog_start = catalog.len();
        let mut parents = vec![0];
        for mut ctx in contexts {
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
        let new_contexts = &catalog[catalog_start..];
        wire::var(&mut ctx_bytes, new_contexts.len() as u64);
        for context in new_contexts {
            context.write(&mut ctx_bytes);
        }
        let ctx = if new_contexts.is_empty() {
            Vec::new()
        } else {
            frame(2, 0, new_contexts.len() as u32, &ctx_bytes)?
        };
        let context_offset = seg.length + schema_frame.len() as u64;
        let ctx_entry = Entry::new(
            context_offset,
            ctx.len() as u64,
            2,
            new_contexts.len() as u32,
        );
        let mut offset = context_offset + ctx.len() as u64;
        let mut first = first_sequence;
        let mut frames = Vec::with_capacity((block.rows.len() - skip).div_ceil(4096));
        for rows in block.rows[skip..].chunks(4096) {
            let records = block.encode(rows, first, &remap, &schema_remap, observed);
            let data = frame(3, block.output_codec(), rows.len() as u32, &records)?;
            let mut entry = Entry::new(offset, data.len() as u64, 3, rows.len() as u32);
            entry.records(rows, first, &schemas, catalog, &remap);
            offset += data.len() as u64;
            first = first.wrapping_add(rows.len() as u64);
            frames.push((entry, data));
        }
        block.collect_link_keys(&block.rows[skip..], &mut active.link_keys);
        let result = (|| {
            if !schema_frame.is_empty() {
                active.file.write_all(&schema_frame)?;
            }
            active.file.write_all(&ctx)?;
            for (_, data) in &frames {
                active.file.write_all(data)?;
            }
            if fsync {
                active.file.sync_all()?;
                if !active.directory_synced {
                    sync_dir(seg.path.parent().unwrap())?;
                    active.directory_synced = true;
                }
            }
            Ok(())
        })();
        if let Err(err) = result {
            let _ = active.file.set_len(seg.length);
            return Err(err);
        }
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
        seg.blocks
            .extend(frames.into_iter().map(|(entry, _)| entry));
        Ok(())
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
        if let Err(error) = self.write(decoded, 0, self.last + 1, fsync, None) {
            self.failed = true;
            return Err(error);
        }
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

    pub fn confirm_ingest(&mut self) -> Result<()> {
        if self.failed {
            return Err(io::Error::other("writer stopped after an I/O failure"));
        }
        if self.ingest_sync_needed() {
            self.sync()?;
            self.flushes += 1;
        }
        self.publish_active();
        Ok(())
    }

    pub fn last_sequence(&self) -> u64 {
        self.last
    }

    pub fn finish(&mut self) -> Result<()> {
        if self.failed {
            return Err(io::Error::other("writer stopped after an I/O failure"));
        }
        if let Some(mut active) = self.active.take() {
            let result = (|| {
                append_footer(
                    &mut active.file,
                    Arc::make_mut(&mut active.segment),
                    &active.link_keys,
                )?;
                append_manifest(&self.dir, &active.segment, active.file.metadata()?.len())
            })();
            if let Err(error) = result {
                self.failed = true;
                return Err(error);
            }
            publish(&self.catalog, &active.segment, self.last);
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
            store_id: self.id.clone(),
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
            .flat_map(|segment| &segment.blocks)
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
            segment.lease.retired.store(true, Ordering::Release);
        }
        Ok(json!({
            "inputs": inputs.iter().map(u64::to_string).collect::<Vec<_>>(), "output": rewrite.output.to_string(),
            "records": stage.records, "input_bytes": stage.input_bytes, "output_bytes": stage.output_bytes,
            "codec": "Raw+Deflate", "elapsed_ms": stage.elapsed.as_secs_f64() * 1000.0,
        }))
    }

    fn checkpoint(&mut self) -> Result<()> {
        if self.failed {
            return Err(io::Error::other("writer is unavailable"));
        }
        self.sync()?;
        self.publish_active();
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
        let snapshot = self.catalog.read().expect("catalog lock").clone();
        let plan = plan_retention(&snapshot, cutoff, age_reason, max_bytes)?;
        if !dry_run && !plan.is_empty() {
            self.checkpoint()?;
        }
        if !dry_run {
            for (segment, detail) in &plan {
                let mut entry = detail.clone();
                entry.as_object_mut().unwrap().remove("segment_id");
                entry["op"] = json!("segment_deleted");
                entry["id"] = json!(segment.id);
                append_history(&self.dir, entry)?;
                let mut current = self.catalog.write().expect("catalog lock");
                Arc::make_mut(&mut current)
                    .segments
                    .retain(|entry| entry.id != segment.id);
                segment.lease.retired.store(true, Ordering::Release);
            }
        }
        Ok(retention_document(plan, dry_run))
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
    highest: u64,
    requires_checkpoint: bool,
    torn: bool,
}

fn read_manifest(dir: &Path, repair: bool) -> Result<History> {
    let mut history = History {
        retired: HashSet::new(),
        deleted: HashSet::new(),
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
            Some("segment_sealed" | "segment_recovered" | "segment_quarantined") => {
                history.highest = history.highest.max(id("id")?);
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
    lock.try_lock().map_err(io::Error::from)?;
    Ok(lock)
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

fn sync_dir(_dir: &Path) -> Result<()> {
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

pub fn verify_snapshot(snapshot: &Snapshot) -> (u64, Vec<Value>) {
    let mut issues = Vec::new();
    let mut count = 0;
    let mut scanner = Scanner::default();
    for segment in &snapshot.segments {
        let result = if segment.sealed {
            recover_segment(
                &segment.path,
                false,
                &mut scanner,
                &mut HashMap::new(),
                None,
            )
            .map(|seg| {
                seg.blocks
                    .iter()
                    .filter(|entry| entry.kind == 3)
                    .map(|entry| u64::from(entry.count))
                    .sum()
            })
        } else {
            verify_active(segment, &mut scanner)
        };
        match result {
            Ok(records) => count += records,
            Err(error) => issues.push(json!({
                "kind": "CorruptBlock", "file": segment.path.file_name().and_then(|n| n.to_str()),
                "offset": 0, "lost_records": segment.blocks.iter().filter(|entry| entry.kind == 3).map(|entry| u64::from(entry.count)).sum::<u64>(),
                "message": error.to_string(),
            })),
        }
    }
    (count, issues)
}

pub fn backup_snapshot(
    source: &Path,
    destination: &Path,
    snapshot: &Snapshot,
) -> Result<(u64, u64)> {
    let checkpoint = checkpoint_file(source)?;
    copy_backup(source, destination, snapshot, checkpoint.as_deref())
}

fn checkpoint_file(source: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(source.join("INGEST-CHECKPOINT.json")) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn backup_local(source: &Path, destination: &Path) -> Result<Value> {
    for _ in 0..3 {
        let before = read_manifest(source, false)?;
        let checkpoint = checkpoint_file(source)?;
        let data = ReadSnapshot::open(source, false)?;
        if before != read_manifest(source, false)? || checkpoint != checkpoint_file(source)? {
            continue;
        }
        if !data.issues.is_empty() || !data.manifest_problems.is_empty() {
            return Err(invalid("cannot back up a store with integrity issues"));
        }
        let (records, bytes) =
            copy_backup(source, destination, &data.snapshot, checkpoint.as_deref())?;
        return Ok(
            json!({"segments": data.snapshot.segments.len(), "records": records, "bytes": bytes, "verified": true}),
        );
    }
    Err(io::Error::other(
        "store changed repeatedly while capturing backup metadata",
    ))
}

fn copy_backup(
    source: &Path,
    destination: &Path,
    snapshot: &Snapshot,
    checkpoint: Option<&[u8]>,
) -> Result<(u64, u64)> {
    let destination = std::path::absolute(destination)?;
    if destination.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "backup destination already exists",
        ));
    }
    let parent = destination
        .parent()
        .ok_or_else(|| invalid("backup destination has no parent"))?;
    let staging = parent.join(format!(
        ".latticelog-backup-{}",
        hex(&super::new_key()?[..8])
    ));
    fs::create_dir(&staging)?;
    let result = (|| {
        let segments_dir = staging.join("segments");
        fs::create_dir(&segments_dir)?;
        let mut metadata = File::create(staging.join("STORE.json"))?;
        io::copy(&mut File::open(source.join("STORE.json"))?, &mut metadata)?;
        metadata.sync_all()?;
        drop(metadata);
        if let Some(checkpoint) = checkpoint {
            let mut output = File::create(staging.join("INGEST-CHECKPOINT.json"))?;
            output.write_all(checkpoint)?;
            output.sync_all()?;
        }
        let mut bytes = 0u64;
        let mut records = 0u64;
        let mut scanner = Scanner::default();
        for segment in &snapshot.segments {
            let path = segments_dir.join(segment.path.file_name().unwrap());
            let input = File::open(&segment.path)?;
            let length = if segment.sealed {
                input.metadata()?.len()
            } else {
                segment.length
            };
            let mut output = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)?;
            if io::copy(&mut input.take(length), &mut output)? != length {
                return Err(invalid("backup source changed before copy finished"));
            }
            output.sync_all()?;
            drop(output);
            if !segment.sealed {
                recover_segment(&path, true, &mut scanner, &mut HashMap::new(), None)?;
            }
            let verified = recover_segment(&path, false, &mut scanner, &mut HashMap::new(), None)?;
            records += verified.records();
            bytes += fs::metadata(path)?.len();
        }
        sync_dir(&segments_dir)?;
        sync_dir(&staging)?;
        if destination.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "backup destination already exists",
            ));
        }
        fs::rename(&staging, &destination)?;
        sync_dir(parent)?;
        Ok((records, bytes))
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

fn verify_active(segment: &Segment, scanner: &mut Scanner) -> Result<u64> {
    let mut input = BufReader::new(File::open(&segment.path)?);
    let mut header = [0; 40];
    input.read_exact(&mut header)?;
    if &header[..8] != b"LLOG\r\n\x1a\n"
        || !valid_crc(&header, 36)
        || header[20..28] != segment.id.to_le_bytes()
    {
        return Err(invalid(
            "active segment header disagrees with the published directory",
        ));
    }
    let mut catalog = Vec::new();
    let mut contexts = Vec::new();
    let mut count = 0;
    for entry in &segment.blocks {
        let frame = Frame::read(&mut input)?;
        if frame.kind != entry.kind
            || 24 + frame.stored as u64 != entry.length
            || frame.records != entry.count
        {
            return Err(invalid(
                "active frame disagrees with the published directory",
            ));
        }
        let payload = scanner.payload(&mut input, &frame)?;
        let mut bytes = Bytes(payload);
        match frame.kind {
            1 => {
                read_schemas(&mut catalog, &mut bytes)?;
                bytes.end()?;
            }
            2 => {
                read_contexts(&mut contexts, &mut bytes)?;
                bytes.end()?;
            }
            3 => {
                wire::Block::read(
                    payload,
                    frame.codec,
                    frame.records,
                    &catalog,
                    contexts.len(),
                )?;
                count += u64::from(frame.records);
            }
            _ => return Err(invalid("unexpected active frame")),
        }
    }
    Ok(count)
}

pub struct Rewrite {
    output: u64,
    inputs: Vec<Arc<Segment>>,
    path: PathBuf,
    store_id: String,
}

impl Rewrite {
    fn ids(&self) -> Vec<u64> {
        self.inputs.iter().map(|segment| segment.id).collect()
    }
}

pub struct StagedRewrite {
    segment: Segment,
    records: u64,
    input_bytes: u64,
    output_bytes: u64,
    elapsed: Duration,
}

pub fn count_matches(segment: &Segment, predicate: &super::query::Predicate<'_>) -> Result<u64> {
    let mut count = 0;
    visit_blocks(segment, |block| {
        for row in &block.rows {
            count +=
                u64::from(predicate.matches(block, row, &segment.schemas, &segment.contexts)?);
        }
        Ok(())
    })?;
    Ok(count)
}

pub fn stage_rewrite(
    rewrite: &Rewrite,
    erase: Option<&super::query::Predicate<'_>>,
    compression: Compression,
) -> Result<StagedRewrite> {
    let started = std::time::Instant::now();
    let staging = rewrite.path.with_extension("llog.tmp");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staging)?;
    let created = now_nanos();
    file.write_all(&header(rewrite.output, created))?;
    let mut segment = Segment {
        id: rewrite.output,
        path: rewrite.path.clone(),
        lease: SegmentLease::new(&rewrite.path),
        sealed: false,
        schemas: Arc::default(),
        contexts: Arc::default(),
        blocks: Vec::new(),
        length: 40,
        created,
    };
    let mut keys = HashSet::new();
    let mut schemas = HashMap::new();
    let mut contexts = HashMap::new();
    let mut record_count = 0;
    let mut input_bytes = 0;
    for source in &rewrite.inputs {
        input_bytes += fs::metadata(&source.path)?.len();
        recover_segment(
            &source.path,
            false,
            &mut Scanner::default(),
            &mut HashMap::new(),
            None,
        )?;
        visit_blocks(source, |block| {
            for rows in block.rows.chunks(4096) {
                let mut exchange = super::exchange::Export::new(&rewrite.store_id)?;
                let mut count = 0;
                for row in rows {
                    if let Some(filter) = erase
                        && filter.matches(block, row, &source.schemas, &source.contexts)?
                    {
                        continue;
                    }
                    exchange.write(block, row, source)?;
                    count += 1;
                }
                if count == 0 {
                    continue;
                }
                let payload = super::exchange::normalize_selection(
                    &exchange.content,
                    &rewrite.store_id,
                    count,
                )?;
                let decoded = wire::decode_block(&payload, count)?;
                let mut schema_refs = vec![0];
                let schema_catalog = Arc::get_mut(&mut segment.schemas).unwrap();
                let first_schema = schema_catalog.len();
                for schema in &decoded.schemas {
                    let reference = *schemas.entry(schema.encoded.clone()).or_insert_with(|| {
                        schema_catalog.push(schema.clone());
                        schema_catalog.len()
                    });
                    schema_refs.push(reference);
                }
                let new_schemas = &schema_catalog[first_schema..];
                if !new_schemas.is_empty() {
                    let mut payload = Vec::new();
                    write_schemas(&mut payload, new_schemas);
                    let count = new_schemas.len() as u32;
                    rewrite_frame(
                        &mut segment,
                        &mut file,
                        (1, 0, count),
                        &payload,
                        compression,
                    )?;
                }
                let mut context_refs = vec![0];
                let context_catalog = Arc::get_mut(&mut segment.contexts).unwrap();
                let first_context = context_catalog.len();
                for mut context in decoded.contexts {
                    context.parent = context_refs[context.parent];
                    let reference = *contexts
                        .entry((context.parent, context.fields.clone()))
                        .or_insert_with(|| {
                            context_catalog.push(context);
                            context_catalog.len()
                        });
                    context_refs.push(reference);
                }
                let new_contexts = &context_catalog[first_context..];
                if !new_contexts.is_empty() {
                    let mut payload = Vec::new();
                    wire::var(&mut payload, new_contexts.len() as u64);
                    for context in new_contexts {
                        context.write(&mut payload);
                    }
                    let count = new_contexts.len() as u32;
                    rewrite_frame(
                        &mut segment,
                        &mut file,
                        (2, 0, count),
                        &payload,
                        compression,
                    )?;
                }
                let data = decoded.block.rewrite_raw(&schema_refs, &context_refs);
                rewrite_frame(&mut segment, &mut file, (3, 0, count), &data, compression)?;
                let entry = segment.blocks.last_mut().unwrap();
                entry.records(
                    &decoded.block.rows,
                    decoded.block.rows[0].sequence,
                    &decoded.schemas,
                    &segment.contexts,
                    &context_refs,
                );
                entry.last = decoded.block.rows.last().unwrap().sequence;
                decoded
                    .block
                    .collect_link_keys(&decoded.block.rows, &mut keys);
                record_count += u64::from(count);
            }
            Ok(())
        })?;
    }
    append_footer(&mut file, &mut segment, &keys)?;
    let output_bytes = file.metadata()?.len();
    drop(file);
    fs::rename(staging, &rewrite.path)?;
    sync_dir(rewrite.path.parent().unwrap())?;
    recover_segment(
        &rewrite.path,
        false,
        &mut Scanner::default(),
        &mut HashMap::new(),
        None,
    )?;
    Ok(StagedRewrite {
        segment,
        records: record_count,
        input_bytes,
        output_bytes,
        elapsed: started.elapsed(),
    })
}

fn visit_blocks(
    segment: &Segment,
    mut visit: impl FnMut(&wire::Block<'_>) -> Result<()>,
) -> Result<()> {
    let mut file = BufReader::new(File::open(&segment.path)?);
    let mut scanner = Scanner::default();
    for entry in segment.blocks.iter().filter(|b| b.kind == 3) {
        file.seek(SeekFrom::Start(entry.offset))?;
        let frame = Frame::read(&mut file)?;
        if frame.kind != 3
            || 24 + frame.stored as u64 != entry.length
            || frame.records != entry.count
        {
            return Err(invalid("record frame disagrees with the rewrite snapshot"));
        }
        let data = scanner.payload(&mut file, &frame)?;
        let block = wire::Block::read(
            data,
            frame.codec,
            frame.records,
            &segment.schemas,
            segment.contexts.len(),
        )?;
        visit(&block)?;
    }
    Ok(())
}

fn rewrite_frame(
    segment: &mut Segment,
    file: &mut File,
    (kind, codec, count): (u8, u8, u32),
    payload: &[u8],
    compression: Compression,
) -> Result<()> {
    let data = frame_with_level(kind, codec, count, payload, compression)?;
    file.write_all(&data)?;
    segment
        .blocks
        .push(Entry::new(segment.length, data.len() as u64, kind, count));
    segment.length += data.len() as u64;
    Ok(())
}

fn track_relay(upstream: &mut HashMap<String, (u64, u64)>, producer: &str, first: u64) {
    let entry = upstream.entry(producer.into()).or_default();
    if first == entry.0 {
        entry.1 = entry.1.saturating_add(1);
    } else if first > entry.0 {
        *entry = (first, 1);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SegmentAccess {
    Sealed,
    Recover,
    Read,
    Indexed,
}

type RelayCursors = HashMap<String, (u64, u64)>;
type RecoveryCursors<'a> = (
    &'a mut HashMap<String, u64>,
    Option<(&'a mut RelayCursors, u64)>,
);

fn recover_segment(
    path: &Path,
    newest: bool,
    scanner: &mut Scanner,
    cursors: &mut HashMap<String, u64>,
    upstream: Option<(&mut RelayCursors, u64)>,
) -> Result<Segment> {
    let access = if newest {
        SegmentAccess::Recover
    } else {
        SegmentAccess::Sealed
    };
    scan_segment(path, access, scanner, Some((cursors, upstream)))
}

fn scan_segment(
    path: &Path,
    access: SegmentAccess,
    scanner: &mut Scanner,
    mut recovery: Option<RecoveryCursors<'_>>,
) -> Result<Segment> {
    let mut input = BufReader::new(File::open(path)?);
    let length = input.get_ref().metadata()?.len();
    let mut header = [0; 40];
    input.read_exact(&mut header)?;
    let id = u64::from_le_bytes(header[20..28].try_into().unwrap());
    if &header[..8] != b"LLOG\r\n\x1a\n"
        || !valid_crc(&header, 36)
        || header[8..10] != [0, 0]
        || header[12..16] != [0; 4]
        || segment_id(path).is_some_and(|name_id| id != name_id)
    {
        return Err(invalid("invalid segment header"));
    }
    let mut segment = Segment {
        id,
        path: path.into(),
        lease: SegmentLease::new(path),
        sealed: false,
        schemas: Arc::default(),
        blocks: Vec::new(),
        contexts: Arc::default(),
        length: 40,
        created: i64::from_le_bytes(header[28..36].try_into().unwrap()),
    };
    let footer = if length >= 60 {
        input.seek(SeekFrom::End(-20))?;
        let mut trailer = [0; 20];
        input.read_exact(&mut trailer)?;
        (&trailer[12..16] == b"LFLT" && valid_crc(&trailer, 16))
            .then(|| u64::from_le_bytes(trailer[..8].try_into().unwrap()))
    } else {
        None
    };
    if footer.is_none() && access == SegmentAccess::Sealed {
        return Err(invalid("only the newest segment may need tail recovery"));
    }
    if footer.is_some_and(|offset| !(40..=length - 44).contains(&offset)) {
        return Err(invalid("invalid footer bounds"));
    }
    if access == SegmentAccess::Indexed
        && let Some(offset) = footer
    {
        let index = read_index(&mut input, scanner, offset, length)?;
        let schemas = Arc::get_mut(&mut segment.schemas).unwrap();
        let contexts = Arc::get_mut(&mut segment.contexts).unwrap();
        for entry in &index.entries {
            if entry.kind != 3 {
                input.seek(SeekFrom::Start(entry.offset))?;
                let frame = Frame::read(&mut input)?;
                if frame.kind != entry.kind || 24 + frame.stored as u64 != entry.length {
                    return Err(invalid("catalog frame disagrees with directory"));
                }
                let mut bytes = Bytes(scanner.payload(&mut input, &frame)?);
                if entry.kind == 1 {
                    read_schemas(schemas, &mut bytes)?;
                } else {
                    read_contexts(contexts, &mut bytes)?;
                }
                bytes.end()?;
            }
            segment.blocks.push(Entry::from_index(entry));
        }
        segment.length = offset;
        segment.sealed = true;
        return Ok(segment);
    }
    let mut last_sequence = 0;
    let mut received = HashMap::new();
    let mut link_keys = HashSet::new();
    let schemas = Arc::get_mut(&mut segment.schemas).unwrap();
    let contexts = Arc::get_mut(&mut segment.contexts).unwrap();
    let end = footer.unwrap_or(length);
    input.seek(SeekFrom::Start(40))?;
    while end - segment.length >= 24 {
        let frame = Frame::read(&mut input)?;
        let size = 24 + frame.stored as u64;
        if size > end - segment.length || frame.kind == 15 {
            if footer.is_some() {
                return Err(invalid("bad frame in sealed segment"));
            }
            break;
        }
        let data = scanner.payload(&mut input, &frame)?;
        let mut entry = Entry::new(segment.length, size, frame.kind, frame.records);
        match frame.kind {
            1 => {
                let mut bytes = Bytes(data);
                read_schemas(schemas, &mut bytes)?;
                bytes.end()?;
            }
            2 => {
                let mut bytes = Bytes(data);
                read_contexts(contexts, &mut bytes)?;
                bytes.end()?;
            }
            3 => {
                let block =
                    wire::Block::read(data, frame.codec, frame.records, schemas, contexts.len())?;
                let first = block.rows[0].sequence;
                if first <= last_sequence
                    || block
                        .rows
                        .windows(2)
                        .any(|rows| rows[0].sequence >= rows[1].sequence)
                {
                    return Err(invalid("invalid record sequence in store"));
                }
                entry.records(&block.rows, first, schemas, contexts, &[]);
                entry.last = block.rows.last().unwrap().sequence;
                if footer.is_none() && access == SegmentAccess::Recover {
                    block.collect_link_keys(&block.rows, &mut link_keys);
                }
                last_sequence = entry.last;
                if let Some((_, upstream)) = &mut recovery {
                    for row in &block.rows {
                        if let Some(i) = row.context.checked_sub(1)
                            && contexts[i].provenance.is_some()
                        {
                            *received.entry(i).or_insert(0u64) += 1;
                            if let Some((relays, after)) = upstream
                                && row.sequence > *after
                                && let Some((producer, first)) =
                                    wire::provenance(contexts, contexts[i].parent)
                            {
                                track_relay(relays, producer, *first);
                            }
                        }
                    }
                }
            }
            _ => unreachable!(),
        }
        segment.length += size;
        segment.blocks.push(entry);
    }
    if let Some((cursors, _)) = recovery {
        let mut batches = HashMap::new();
        for (reference, count) in received {
            let provenance = contexts[reference].provenance.as_ref().unwrap();
            *batches.entry(provenance).or_insert(0u64) += count;
        }
        for ((producer, first), count) in batches {
            let last = first
                .checked_add(count - 1)
                .ok_or_else(|| invalid("invalid stored cursor"))?;
            let saved = cursors.entry(producer.clone()).or_default();
            *saved = (*saved).max(last);
        }
    }
    if let Some(offset) = footer {
        if offset != segment.length {
            return Err(invalid("footer missing record frames"));
        }
        let index = read_index(&mut input, scanner, offset, length)?;
        if index.entries.len() != segment.blocks.len()
            || index
                .entries
                .iter()
                .zip(&segment.blocks)
                .any(|(index, block)| {
                    index.offset != block.offset
                        || index.length != block.length
                        || index.kind != block.kind
                        || (index.kind == 3
                            && (index.records != block.count
                                || index.first != block.first
                                || index.last != block.last
                                || index.min != block.min
                                || index.max != block.max))
                })
        {
            return Err(invalid("footer entries disagree with segment contents"));
        }
        segment.sealed = true;
    } else if access == SegmentAccess::Recover {
        if segment.length < length {
            let root = path
                .parent()
                .and_then(Path::parent)
                .ok_or_else(|| invalid("segment path has no store"))?;
            let recovered = root.join("recovered");
            fs::create_dir_all(&recovered)?;
            let tail = recovered.join(format!(
                "seg-{id:010}-tail-{}.bin",
                hex(&super::new_key()?[..8])
            ));
            let mut output = OpenOptions::new().write(true).create_new(true).open(tail)?;
            input.seek(SeekFrom::Start(segment.length))?;
            if io::copy(&mut (&mut input).take(length - segment.length), &mut output)?
                != length - segment.length
            {
                return Err(invalid("segment tail changed while recovering"));
            }
            output.sync_all()?;
            sync_dir(&recovered)?;
        }
        drop(input);
        let mut file = OpenOptions::new().read(true).write(true).open(path)?;
        file.set_len(segment.length)?;
        file.seek(SeekFrom::Start(segment.length))?;
        append_footer(&mut file, &mut segment, &link_keys)?;
    }
    Ok(segment)
}

fn read_index(
    input: &mut BufReader<File>,
    scanner: &mut Scanner,
    offset: u64,
    length: u64,
) -> Result<Index> {
    input.seek(SeekFrom::Start(offset))?;
    let frame = Frame::read(input)?;
    if frame.kind != 15 || offset + 24 + frame.stored as u64 != length - 20 {
        return Err(invalid("invalid footer frame"));
    }
    Index::read(scanner.payload(input, &frame)?, offset)
}

fn header(id: u64, created: i64) -> [u8; 40] {
    let mut header = [0; 40];
    header[..8].copy_from_slice(b"LLOG\r\n\x1a\n");
    header[10] = 3;
    header[16] = 3;
    header[20..28].copy_from_slice(&id.to_le_bytes());
    header[28..36].copy_from_slice(&created.to_le_bytes());
    let crc = crc32fast::hash(&header[..36]);
    header[36..].copy_from_slice(&crc.to_le_bytes());
    header
}

fn frame(kind: u8, codec: u8, count: u32, payload: &[u8]) -> Result<Vec<u8>> {
    frame_with_level(kind, codec, count, payload, Compression::fast())
}

fn frame_with_level(
    kind: u8,
    codec: u8,
    count: u32,
    payload: &[u8],
    level: Compression,
) -> Result<Vec<u8>> {
    if payload.len() > MAX_PAYLOAD {
        return Err(invalid("frame is too large"));
    }
    let compressed = if kind != 15 && payload.len() > 64 {
        let mut encoder = DeflateEncoder::new(Vec::new(), level);
        encoder.write_all(payload)?;
        encoder.finish()?
    } else {
        Vec::new()
    };
    let compress = !compressed.is_empty()
        && compressed.len() < payload.len()
        && payload.len() <= compressed.len() * 1100 + 64;
    let data = if compress { &compressed[..] } else { payload };
    let mut out = Vec::with_capacity(24 + data.len());
    out.extend([kind, codec, u8::from(compress), 0]);
    out.extend((data.len() as u32).to_le_bytes());
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(crc32fast::hash(data).to_le_bytes());
    out.extend(crc32fast::hash(&out).to_le_bytes());
    out.extend(data);
    Ok(out)
}

fn append_footer(file: &mut File, segment: &mut Segment, keys: &HashSet<u64>) -> Result<()> {
    let footer = frame(15, 0, 0, &footer(segment, keys))?;
    let mut out = Vec::with_capacity(footer.len() + 20);
    out.extend_from_slice(&footer);
    out.extend(segment.length.to_le_bytes());
    out.extend([0; 4]);
    out.extend(b"LFLT");
    out.extend(crc32fast::hash(&out[footer.len()..]).to_le_bytes());
    file.write_all(&out)?;
    file.sync_all()?;
    sync_dir(segment.path.parent().unwrap())?;
    segment.sealed = true;
    Ok(())
}

fn append_manifest(dir: &Path, segment: &Segment, length: u64) -> Result<()> {
    let blocks = segment.blocks.iter().filter(|block| block.kind == 3);
    let first = blocks.clone().next().map_or(0, |block| block.first);
    let last = blocks.rev().next().map_or(0, |block| block.last);
    let records: u64 = segment
        .blocks
        .iter()
        .filter(|block| block.kind == 3)
        .map(|block| u64::from(block.count))
        .sum();
    append_history(
        dir,
        json!({ "op": "segment_sealed", "id": segment.id,
        "first_seq": first, "last_seq": last, "records": records, "bytes": length,
        "codec": "Contextual" }),
    )
}

fn append_history(dir: &Path, mut entry: Value) -> Result<()> {
    entry["at"] = json!(time_text(now_nanos()));
    let data = serde_json::to_string(&entry)?;
    let mut manifest = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("MANIFEST.jsonl"))?;
    writeln!(manifest, "{:08x} {data}", crc32fast::hash(data.as_bytes()))?;
    manifest.sync_all()?;
    sync_dir(dir)
}

fn footer(segment: &Segment, keys: &HashSet<u64>) -> Vec<u8> {
    use wire::{signed, string, var};
    let blocks: Vec<_> = segment
        .blocks
        .iter()
        .filter(|block| block.kind == 3)
        .collect();
    let mut events = BTreeMap::new();
    let mut services = BTreeSet::new();
    let mut levels = [0u64; 25];
    for &block in &blocks {
        for (key, &count) in &block.events {
            *events.entry(key).or_insert(0u64) += u64::from(count);
        }
        services.extend(block.services.iter());
        for (total, count) in levels.iter_mut().zip(block.levels) {
            *total += u64::from(count);
        }
    }
    let mut out = Vec::new();
    var(&mut out, levels.iter().sum());
    signed(&mut out, blocks.iter().map(|b| b.min).min().unwrap_or(0));
    signed(&mut out, blocks.iter().map(|b| b.max).max().unwrap_or(0));
    var(&mut out, blocks.first().map_or(0, |b| b.first));
    var(&mut out, blocks.last().map_or(0, |b| b.last));
    var(&mut out, events.len() as u64);
    for ((id, name), &n) in &events {
        var(&mut out, u64::from(*id));
        string(&mut out, name);
        var(&mut out, n);
    }
    var(&mut out, levels.iter().filter(|&&n| n != 0).count() as u64);
    for (level, &n) in levels.iter().enumerate().filter(|(_, n)| **n != 0) {
        out.push(level as u8);
        var(&mut out, n);
    }
    var(&mut out, services.len() as u64);
    for name in &services {
        string(&mut out, name);
    }
    var(&mut out, segment.blocks.len() as u64);
    for block in &segment.blocks {
        var(&mut out, block.offset);
        var(&mut out, block.length);
        out.push(block.kind);
        var(&mut out, u64::from(block.count));
        signed(&mut out, block.min);
        signed(&mut out, block.max);
        var(&mut out, block.first);
        var(&mut out, block.last);
    }
    write_bloom(&mut out, keys);
    let mut catalog = Vec::new();
    write_schemas(&mut catalog, &segment.schemas);
    var(&mut catalog, segment.contexts.len() as u64);
    for entry in segment.contexts.iter() {
        entry.write(&mut catalog);
    }
    let mut catalog_meta = vec![0]; // uncompressed catalog section
    var(&mut catalog_meta, catalog.len() as u64);
    var(&mut out, (catalog_meta.len() + catalog.len()) as u64);
    out.extend(catalog_meta);
    out.extend(catalog);

    let mut summary = Vec::new();
    var(&mut summary, blocks.len() as u64);
    for block in blocks {
        var(&mut summary, u64::from(block.mask()));
        write_set(
            &mut summary,
            events.keys().map(|key| block.events.contains_key(*key)),
        );
        write_set(
            &mut summary,
            services.iter().map(|name| block.services.contains(*name)),
        );
    }
    var(&mut out, 1);
    var(&mut out, summary.len() as u64);
    out.extend(summary);
    out
}

fn write_bloom(out: &mut Vec<u8>, keys: &HashSet<u64>) {
    if keys.is_empty() {
        wire::var(out, 0);
        return;
    }
    let n = keys.len() as f64;
    let ln2 = std::f64::consts::LN_2;
    let bits = ((-n * 0.01f64.ln() / (ln2 * ln2)).ceil() as u32)
        .clamp(64, 64 * 1024 * 1024)
        .next_multiple_of(8);
    let count = ((f64::from(bits) / n * ln2).round() as u8).clamp(1, 16);
    wire::var(out, u64::from(bits));
    out.push(count);
    let start = out.len();
    out.resize(start + bits as usize / 8, 0);
    for &key in keys {
        let first = key as u32;
        let step = (key >> 32) as u32 | 1;
        for i in 0..u32::from(count) {
            let bit = first.wrapping_add(i.wrapping_mul(step)) % bits;
            out[start + (bit >> 3) as usize] |= 1 << (bit & 7);
        }
    }
}

fn write_set(out: &mut Vec<u8>, present: impl Iterator<Item = bool>) {
    let entries: Vec<_> = present
        .enumerate()
        .filter_map(|(i, yes)| yes.then_some(i))
        .collect();
    wire::var(out, (entries.len() as u64) << 1);
    let mut next = 0;
    for entry in entries {
        wire::var(out, (entry - next) as u64);
        next = entry + 1;
    }
}

fn write_schemas(out: &mut Vec<u8>, schemas: &[Schema]) {
    wire::var(out, schemas.len() as u64);
    for schema in schemas {
        out.extend_from_slice(&schema.encoded);
    }
}
