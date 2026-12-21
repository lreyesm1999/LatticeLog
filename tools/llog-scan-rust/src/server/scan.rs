//! The walk over a snapshot's record blocks that every query, report and export uses.
//!
//! A walk that reads many blocks shares them among a few threads: each one reads, inflates, decodes and filters whole
//! blocks ahead, then waits for its turn to hand its records to the caller. Records, errors, limits and statistics are
//! those of a walk by one thread: turns follow the order of the blocks, and blocks read ahead of the end are not counted.
use super::{
    ApiError, ApiResult, Cursor, query,
    store::{self, Segment, Snapshot},
    wire::{self, Block},
};
use crate::{Frame, Scanner, invalid};
use axum::http::StatusCode;
use std::{
    collections::BTreeMap,
    io,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};

const MAX_SCANNED: u64 = 20_000_000;
/// Records one thread decodes before a walk asks for help: starting threads costs more than a short walk takes.
const ALONE: u64 = 32_768;
/// Threads that help walks, in the whole process: concurrent queries share them, so they cannot starve ingestion.
const MAX_HELPERS: usize = 3;
static HELPERS: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Default, PartialEq)]
pub(super) struct ScanStats {
    pub records: u64,
    pub segments: u64,
    pub blocks: u64,
    pub pruned: u64,
    pub active_pruned: u64,
    pub active_indexed: u64,
    pub includes_active: bool,
    pub partial: Option<&'static str>,
    /// Blocks skipped, by the index that ruled them out.
    pub pruned_by: BTreeMap<&'static str, u64>,
    pub bytes_read: u64,
    pub bytes_decompressed: u64,
    pub index_bytes: u64,
    /// Sealed segments whose block index was wanted but is missing or stale.
    pub unindexed: u64,
    /// Segments in object storage that were read (ranged reads), and the bytes fetched for them.
    pub remote_segments: u64,
    pub remote_bytes: u64,
    /// Segments in an archival storage class that had candidate blocks and were skipped.
    pub cold_skipped: u64,
}

impl ScanStats {
    fn prune(&mut self, reason: &'static str, sealed: bool) {
        self.pruned += 1;
        self.active_pruned += u64::from(!sealed);
        *self.pruned_by.entry(reason).or_default() += 1;
    }

    /// Adds what was counted after `self`.
    fn add(&mut self, later: Self) {
        // Destructured so that a new field cannot be forgotten here.
        let Self {
            records,
            segments,
            blocks,
            pruned,
            active_pruned,
            active_indexed,
            includes_active,
            partial,
            pruned_by,
            bytes_read,
            bytes_decompressed,
            index_bytes,
            unindexed,
            remote_segments,
            remote_bytes,
            cold_skipped,
        } = later;
        self.records += records;
        self.segments += segments;
        self.blocks += blocks;
        self.pruned += pruned;
        self.active_pruned += active_pruned;
        self.active_indexed += active_indexed;
        self.includes_active |= includes_active;
        self.partial = partial.or(self.partial);
        for (reason, count) in pruned_by {
            *self.pruned_by.entry(reason).or_default() += count;
        }
        self.bytes_read += bytes_read;
        self.bytes_decompressed += bytes_decompressed;
        self.index_bytes += index_bytes;
        self.unindexed += unindexed;
        self.remote_segments += remote_segments;
        self.remote_bytes += remote_bytes;
        self.cold_skipped += cold_skipped;
    }

    fn count_block(&mut self, segment: &Segment, entry: &store::Entry, decoded: u64) {
        self.records += u64::from(entry.count);
        self.blocks += 1;
        self.bytes_read += entry.length;
        self.bytes_decompressed += decoded;
        if segment.remote.is_some() {
            self.remote_bytes += entry.length;
        }
    }
}

pub(super) fn walk(
    snapshot: &Snapshot,
    cursor: &Cursor,
    timeout: Duration,
    visit: impl for<'a> FnMut(&Block<'a>, &wire::Row<'a>, &Segment) -> io::Result<bool> + Send,
) -> ApiResult<ScanStats> {
    walk_configured(snapshot, cursor, timeout, true, false, visit)
}

/// With `plan_only`, applies every pruning rule and counts what would be read (blocks, records, stored bytes) without
/// opening a block: `visit` is never called.
pub(super) fn walk_configured(
    snapshot: &Snapshot,
    cursor: &Cursor,
    timeout: Duration,
    use_index: bool,
    plan_only: bool,
    visit: impl for<'a> FnMut(&Block<'a>, &wire::Row<'a>, &Segment) -> io::Result<bool> + Send,
) -> ApiResult<ScanStats> {
    walk_with(
        snapshot, cursor, timeout, use_index, plan_only, ALONE, None, visit,
    )
}

/// `alone` is how many records to decode before asking for help, and `helpers` how many threads to ask for instead of
/// what the machine and the other walks leave.
#[allow(clippy::too_many_arguments)] // independent inputs; only tests choose the last two
fn walk_with(
    snapshot: &Snapshot,
    cursor: &Cursor,
    timeout: Duration,
    use_index: bool,
    plan_only: bool,
    alone: u64,
    helpers: Option<usize>,
    mut visit: impl for<'a> FnMut(&Block<'a>, &wire::Row<'a>, &Segment) -> io::Result<bool> + Send,
) -> ApiResult<ScanStats> {
    let predicate = query::Predicate::parse(&cursor.scope.filter)
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, "invalid_query", e))?;
    let mut plan = Plan {
        snapshot,
        cursor,
        predicate: &predicate,
        use_index,
        plan_only,
        start: Instant::now(),
        timeout,
        records: 0,
        segments: 0,
        current: None,
        ended: false,
    };
    let mut stats = ScanStats::default();
    let mut reader = Reader::default();
    // Reads from object storage stay in one thread: reading ahead would fetch, and bill, blocks nobody asked for.
    let mut may_share = snapshot
        .segments
        .iter()
        .all(|segment| segment.remote.is_none());
    while let Some((segment, entry)) = plan.next(&mut stats) {
        if plan_only {
            stats.records += u64::from(entry.count);
            stats.blocks += 1;
            stats.bytes_read += entry.length;
            continue;
        }
        let (block, decoded) = reader.read(segment, entry).map_err(ApiError::storage)?;
        stats.count_block(segment, entry, decoded);
        for row in super::ordered(&block.rows, cursor.scope.descending) {
            if selects(cursor, &predicate, &block, row, segment).map_err(ApiError::storage)?
                && !visit(&block, row, segment).map_err(ApiError::storage)?
            {
                return Ok(stats);
            }
        }
        if may_share && stats.records >= alone {
            may_share = false;
            let slots = Slots::take(helpers);
            if slots.0 != 0 {
                return share(plan, stats, visit, reader, &slots);
            }
        }
    }
    Ok(stats)
}

/// Whether the walk visits this record.
fn selects(
    cursor: &Cursor,
    predicate: &query::Predicate<'_>,
    block: &Block<'_>,
    row: &wire::Row<'_>,
    segment: &Segment,
) -> io::Result<bool> {
    let scope = &cursor.scope;
    Ok(!(row.sequence > cursor.watermark
        || (if scope.descending {
            row.sequence >= cursor.after
        } else {
            row.sequence <= cursor.after
        })
        || scope.since.is_some_and(|since| row.timestamp < since)
        || scope.until.is_some_and(|until| row.timestamp > until))
        && predicate.matches(block, row, &segment.schemas, &segment.contexts)?)
}

/// The blocks a walk has to read, in order: applies every pruning rule, the time limit and the record limit.
struct Plan<'a> {
    snapshot: &'a Snapshot,
    cursor: &'a Cursor,
    predicate: &'a query::Predicate<'a>,
    use_index: bool,
    plan_only: bool,
    start: Instant,
    timeout: Duration,
    /// Records of the blocks handed out.
    records: u64,
    /// Segments started.
    segments: usize,
    current: Option<Position<'a>>,
    ended: bool,
}

struct Position<'a> {
    segment: &'a Segment,
    /// Entries of the segment's directory already seen.
    seen: usize,
    wants_index: bool,
    /// The segment's block index, once looked for.
    index: Option<Option<Arc<store::sidecar::BlockIndex>>>,
    opened: bool,
}

impl<'a> Plan<'a> {
    fn candidate(&self, entry: &store::Entry) -> bool {
        entry.kind == 3
            && entry.first <= self.cursor.watermark
            && if self.cursor.scope.descending {
                entry.first < self.cursor.after
            } else {
                entry.last > self.cursor.after
            }
    }

    /// The next block to read. What is skipped to reach it is counted in `stats`; the block itself is not.
    fn next(&mut self, stats: &mut ScanStats) -> Option<(&'a Segment, &'a store::Entry)> {
        while !self.ended {
            if self.current.is_none() {
                self.current = self.open_next(stats)?;
            }
            let Some(mut position) = self.current.take() else {
                continue;
            };
            let found = self.next_in(&mut position, stats);
            if found.is_some() {
                self.current = Some(position);
                return found;
            }
        }
        None
    }

    /// Moves to the next segment: `None` after the last one, `Some(None)` when all of its blocks are skipped.
    fn open_next(&mut self, stats: &mut ScanStats) -> Option<Option<Position<'a>>> {
        let segments = &self.snapshot.segments;
        if self.segments == segments.len() {
            self.ended = true;
            return None;
        }
        let segment: &'a Segment = &segments[if self.cursor.scope.descending {
            segments.len() - self.segments - 1
        } else {
            self.segments
        }];
        self.segments += 1;
        if self.use_index
            && segment
                .totals()
                .and_then(|totals| totals.bloom.as_ref())
                .is_some_and(|bloom| self.predicate.rules_out_segment(bloom))
        {
            let blocks = segment.blocks.iter().filter(|e| self.candidate(e)).count() as u64;
            if blocks != 0 {
                stats.pruned += blocks;
                *stats.pruned_by.entry("segment_id_filter").or_default() += blocks;
            }
            return Some(None);
        }
        let any = |plan: &Self| segment.blocks.iter().any(|entry| plan.candidate(entry));
        if segment.remote.as_ref().is_some_and(|remote| remote.cold()) && any(self) {
            // Not read: its records would need a recall from the archival storage class first.
            stats.cold_skipped += 1;
            stats.partial =
                Some("segments in cold storage were skipped; recall them to include their records");
            return Some(None);
        }
        if !segment.sealed && any(self) {
            stats.includes_active = true;
            stats.active_indexed += 1;
        }
        Some(Some(Position {
            segment,
            seen: 0,
            wants_index: self.use_index
                && segment.may_have_block_index()
                && self.predicate.uses_block_index(),
            index: None,
            opened: false,
        }))
    }

    fn next_in(
        &mut self,
        position: &mut Position<'a>,
        stats: &mut ScanStats,
    ) -> Option<(&'a Segment, &'a store::Entry)> {
        let scope = &self.cursor.scope;
        let segment = position.segment;
        while position.seen < segment.blocks.len() {
            let entry = &segment.blocks[if scope.descending {
                segment.blocks.len() - position.seen - 1
            } else {
                position.seen
            }];
            position.seen += 1;
            if !self.candidate(entry) {
                continue;
            }
            if self.start.elapsed() >= self.timeout {
                stats.partial = Some("query timed out");
                self.ended = true;
                return None;
            }
            if self.use_index {
                let outside = scope.since.is_some_and(|since| entry.max < since)
                    || scope.until.is_some_and(|until| entry.min > until);
                let mut reason = if outside {
                    Some("time")
                } else {
                    self.predicate.rules_out(entry, segment.sealed, None)
                };
                if reason.is_none() && position.wants_index {
                    let index = position.index.get_or_insert_with(|| {
                        let index = segment.block_index();
                        match &index {
                            Some(index) => stats.index_bytes += index.bytes,
                            None => stats.unindexed += 1,
                        }
                        index
                    });
                    reason = index.as_ref().and_then(|index| {
                        self.predicate
                            .rules_out(entry, segment.sealed, index.block(entry).as_ref())
                    });
                }
                if let Some(reason) = reason {
                    stats.prune(reason, segment.sealed);
                    continue;
                }
            }
            if !self.plan_only && self.records + u64::from(entry.count) > MAX_SCANNED {
                stats.partial = Some("scan limit of 20000000 records reached");
                self.ended = true;
                return None;
            }
            self.records += u64::from(entry.count);
            if !position.opened {
                position.opened = true;
                stats.segments += 1;
                stats.remote_segments += u64::from(segment.remote.is_some() && !self.plan_only);
            }
            return Some((segment, entry));
        }
        None
    }
}

/// One thread's buffers and open segment.
#[derive(Default)]
struct Reader<'a> {
    scanner: Scanner,
    source: Option<(&'a Segment, store::tier::BlockSource<'a>)>,
}

impl<'a> Reader<'a> {
    /// The decoded block and the length of its payload.
    fn read(&mut self, segment: &'a Segment, entry: &store::Entry) -> io::Result<(Block<'_>, u64)> {
        if self
            .source
            .as_ref()
            .is_none_or(|(open, _)| !std::ptr::eq(*open, segment))
        {
            self.source = Some((segment, store::tier::BlockSource::new(segment)));
        }
        let (_, source) = self.source.as_mut().expect("open segment");
        let mut input = source.block(entry.offset, entry.length)?;
        let frame = Frame::read(&mut input)?;
        if frame.kind != 3
            || 24 + frame.stored as u64 != entry.length
            || frame.records != entry.count
        {
            return Err(invalid("record frame disagrees with directory"));
        }
        let data = self.scanner.payload(&mut input, &frame)?;
        let block = Block::read(
            data,
            frame.codec,
            frame.records,
            &segment.schemas,
            segment.contexts.len(),
        )?;
        Ok((block, frame.decoded as u64))
    }
}

/// Helper threads reserved for one walk.
struct Slots(usize);

impl Slots {
    fn take(wanted: Option<usize>) -> Self {
        let Some(wanted) = wanted else {
            let wanted =
                thread::available_parallelism().map_or(0, |cpus| (cpus.get() - 1).min(MAX_HELPERS));
            let mut used = HELPERS.load(Relaxed);
            loop {
                let taken = wanted.min(MAX_HELPERS.saturating_sub(used));
                match HELPERS.compare_exchange_weak(used, used + taken, Relaxed, Relaxed) {
                    Ok(_) => return Self(taken),
                    Err(actual) => used = actual,
                }
            }
        };
        HELPERS.fetch_add(wanted, Relaxed);
        Self(wanted)
    }
}

impl Drop for Slots {
    fn drop(&mut self) {
        HELPERS.fetch_sub(self.0, Relaxed);
    }
}

struct Delivery<F> {
    /// The turn: how many blocks were handed to the caller.
    next: usize,
    ended: bool,
    stats: ScanStats,
    error: Option<ApiError>,
    visit: F,
}

struct Shared<'a, F> {
    cursor: &'a Cursor,
    predicate: &'a query::Predicate<'a>,
    /// The blocks left, and how many were taken.
    plan: Mutex<(Plan<'a>, usize)>,
    delivery: Mutex<Delivery<F>>,
    turn: Condvar,
    /// Copy of `Delivery::ended`, to stop reading ahead without waiting for the lock.
    ended: AtomicBool,
}

/// Wakes the other threads if this one panics: its turn would never pass.
struct Wake<'s, 'a, F>(&'s Shared<'a, F>);

impl<F> Drop for Wake<'_, '_, F> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.end(&mut lock(&self.0.delivery));
        }
    }
}

/// A panic elsewhere is reported by the scope that joins the thread, not by the lock it held.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Walks the rest of `plan` with this thread and `slots` helpers.
fn share<'a, F>(
    plan: Plan<'a>,
    stats: ScanStats,
    visit: F,
    reader: Reader<'a>,
    slots: &Slots,
) -> ApiResult<ScanStats>
where
    F: for<'b> FnMut(&Block<'b>, &wire::Row<'b>, &Segment) -> io::Result<bool> + Send,
{
    let shared = Shared {
        cursor: plan.cursor,
        predicate: plan.predicate,
        plan: Mutex::new((plan, 0)),
        delivery: Mutex::new(Delivery {
            next: 0,
            ended: false,
            stats,
            error: None,
            visit,
        }),
        turn: Condvar::new(),
        ended: AtomicBool::new(false),
    };
    thread::scope(|scope| {
        for _ in 0..slots.0 {
            // Without the thread, the others do its part.
            let _ = thread::Builder::new()
                .name("llog-scan".into())
                .spawn_scoped(scope, || shared.work(Reader::default()));
        }
        shared.work(reader);
    });
    let delivery = shared
        .delivery
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    match delivery.error {
        Some(error) => Err(error),
        None => Ok(delivery.stats),
    }
}

impl<'a, F> Shared<'a, F> {
    fn end(&self, delivery: &mut Delivery<F>) {
        delivery.ended = true;
        self.ended.store(true, Relaxed);
        self.turn.notify_all();
    }
}

impl<'a, F> Shared<'a, F>
where
    F: for<'b> FnMut(&Block<'b>, &wire::Row<'b>, &Segment) -> io::Result<bool> + Send,
{
    fn work(&self, mut reader: Reader<'a>) {
        let _wake = Wake(self);
        let mut selected = Vec::new();
        while !self.ended.load(Relaxed) {
            // What was skipped to reach the block; it counts when the block's turn comes.
            let mut stats = ScanStats::default();
            let (turn, next) = {
                let mut plan = lock(&self.plan);
                let next = plan.0.next(&mut stats);
                plan.1 += 1;
                (plan.1 - 1, next)
            };
            let Some((segment, entry)) = next else {
                if let Some(mut delivery) = self.wait(turn) {
                    delivery.stats.add(stats);
                    self.end(&mut delivery);
                }
                return;
            };
            selected.clear();
            let read = reader.read(segment, entry).map(|(block, decoded)| {
                stats.count_block(segment, entry, decoded);
                // Records before one that cannot be read are still visited, as they would be by one thread.
                let failed = self.select(&block, segment, &mut selected).err();
                (block, failed)
            });
            let Some(mut delivery) = self.wait(turn) else {
                return;
            };
            let delivered = &mut *delivery;
            delivered.stats.add(stats);
            let result = read.and_then(|(block, failed)| {
                for &row in &selected {
                    if !(delivered.visit)(&block, &block.rows[row], segment)? {
                        return Ok(false);
                    }
                }
                failed.map_or(Ok(true), Err)
            });
            match result {
                Ok(true) => {
                    delivered.next += 1;
                    self.turn.notify_all();
                }
                Ok(false) => self.end(delivered),
                Err(error) => {
                    delivered.error = Some(ApiError::storage(error));
                    self.end(delivered);
                }
            }
        }
    }

    fn select(
        &self,
        block: &Block<'_>,
        segment: &Segment,
        selected: &mut Vec<usize>,
    ) -> io::Result<()> {
        let count = block.rows.len();
        for i in 0..count {
            let row = if self.cursor.scope.descending {
                count - i - 1
            } else {
                i
            };
            if selects(
                self.cursor,
                self.predicate,
                block,
                &block.rows[row],
                segment,
            )? {
                selected.push(row);
            }
        }
        Ok(())
    }

    /// Waits until every earlier block was handed over; `None` if the walk ended before this one.
    fn wait(&self, turn: usize) -> Option<MutexGuard<'_, Delivery<F>>> {
        let delivery = self
            .turn
            .wait_while(lock(&self.delivery), |delivery| {
                !delivery.ended && delivery.next != turn
            })
            .unwrap_or_else(PoisonError::into_inner);
        (!delivery.ended).then_some(delivery)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Namespace, Scope, exchange, hex, store::StoreOptions, wire::Batch};
    use super::*;
    use std::{fs, path::PathBuf};

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const BATCHES: u64 = 40;
    const PER_BATCH: u64 = 25;

    /// A store of many small segments; severities and services vary so that filters leave some blocks out.
    fn store() -> (Dir, Arc<Namespace>) {
        let mut suffix = [0; 8];
        getrandom::fill(&mut suffix).unwrap();
        let dir = Dir(std::env::temp_dir().join(format!("latticelog-scan-{}", hex(&suffix))));
        let namespace = Arc::new(Namespace::open("scan", &dir.0, StoreOptions::TINY).unwrap());
        for number in 0..BATCHES {
            let producer = hex(&[3; 16]);
            let first = number * PER_BATCH + 1;
            let mut payload = String::from(
                "{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n",
            );
            for seq in first..first + PER_BATCH {
                payload += &format!(
                    "{{\"type\":\"record\",\"seq\":\"{seq}\",\"time\":\"2026-01-01T00:{:02}:00Z\",\
                     \"severity_number\":{},\"event\":\"e{}\",\"attributes\":[[\"n\",{seq}]]}}\n",
                    number,
                    if number % 5 == 0 { 17 } else { 9 },
                    seq % 7,
                );
            }
            let data = exchange::normalize(payload.as_bytes(), &producer, first, PER_BATCH as u32)
                .unwrap();
            let batch = Batch {
                producer,
                first,
                last: first + PER_BATCH - 1,
                count: PER_BATCH as u32,
                allow_gap: false,
                data,
            };
            namespace
                .append(&batch, batch.block().unwrap(), false, 0)
                .unwrap();
        }
        (dir, namespace)
    }

    fn cursor(snapshot: &Snapshot, filter: &str, descending: bool) -> Cursor {
        Cursor {
            scope: Scope {
                since: None,
                until: None,
                descending,
                filter: filter.into(),
                redact: false,
            },
            watermark: snapshot.last,
            after: if descending { u64::MAX } else { 0 },
            expiration: 0,
            reference_time: 0,
        }
    }

    type Outcome = (Vec<u64>, Result<ScanStats, String>);

    /// The records visited, at most `limit`, and how the walk ended.
    fn run(
        snapshot: &Snapshot,
        cursor: &Cursor,
        limit: usize,
        timeout: Duration,
        use_index: bool,
        helpers: usize,
    ) -> Outcome {
        let mut found = Vec::new();
        let result = walk_with(
            snapshot,
            cursor,
            timeout,
            use_index,
            false,
            0,
            Some(helpers),
            |_, row, _| {
                if found.len() == limit {
                    return Ok(false);
                }
                found.push(row.sequence);
                Ok(true)
            },
        );
        (found, result.map_err(|error| error.1.to_string()))
    }

    const LONG: Duration = Duration::from_secs(60);

    #[test]
    fn helpers_change_neither_records_nor_order_nor_statistics() {
        let (_dir, namespace) = store();
        let snapshot = namespace.snapshot();
        assert!(snapshot.segments.len() >= 8, "{}", snapshot.segments.len());
        for filter in [
            "",
            "level >= ERROR",
            "event = 'e3'",
            "attr.n > 400 AND attr.n < 777",
            "event = 'none'",
        ] {
            for descending in [false, true] {
                for limit in [0, 1, 30, 199, usize::MAX] {
                    for use_index in [false, true] {
                        let cursor = cursor(&snapshot, filter, descending);
                        let one = run(&snapshot, &cursor, limit, LONG, use_index, 0);
                        assert!(one.1.is_ok());
                        for helpers in [1, 3, 7] {
                            let many = run(&snapshot, &cursor, limit, LONG, use_index, helpers);
                            assert_eq!(
                                many, one,
                                "{filter:?} descending {descending} limit {limit} index {use_index} helpers {helpers}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_damaged_block_fails_the_walk_after_the_records_before_it() {
        let (_dir, namespace) = store();
        namespace.writer.lock().unwrap().finish().unwrap();
        let snapshot = namespace.snapshot();
        let segment = &snapshot.segments[snapshot.segments.len() / 2];
        let entry = segment.blocks.iter().find(|entry| entry.kind == 3).unwrap();
        let mut bytes = fs::read(&segment.path).unwrap();
        bytes[(entry.offset + entry.length - 1) as usize] ^= 1;
        fs::write(&segment.path, bytes).unwrap();
        let cursor = cursor(&snapshot, "", false);
        let one = run(&snapshot, &cursor, usize::MAX, LONG, true, 0);
        assert!(one.1.is_err());
        assert_eq!(one.0.last(), Some(&(entry.first - 1)));
        // A walk that stops before the damaged block does not see it, even if a helper read it ahead.
        let before = run(&snapshot, &cursor, one.0.len() - 1, LONG, true, 0);
        assert!(before.1.is_ok());
        for _ in 0..20 {
            assert_eq!(run(&snapshot, &cursor, usize::MAX, LONG, true, 3), one);
            assert_eq!(
                run(&snapshot, &cursor, one.0.len() - 1, LONG, true, 3),
                before
            );
        }
    }

    #[test]
    fn an_expired_walk_says_so() {
        let (_dir, namespace) = store();
        let snapshot = namespace.snapshot();
        let cursor = cursor(&snapshot, "", false);
        for helpers in [0, 3] {
            let (found, stats) = run(
                &snapshot,
                &cursor,
                usize::MAX,
                Duration::ZERO,
                true,
                helpers,
            );
            assert!(found.is_empty());
            assert_eq!(stats.unwrap().partial, Some("query timed out"));
        }
    }

    #[test]
    fn a_panic_of_the_caller_ends_every_thread() {
        let (_dir, namespace) = store();
        let snapshot = namespace.snapshot();
        let cursor = cursor(&snapshot, "", false);
        let mut seen = 0;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            walk_with(
                &snapshot,
                &cursor,
                LONG,
                true,
                false,
                0,
                Some(3),
                |_, _, _| {
                    seen += 1;
                    assert!(seen < 300, "expected by the test");
                    Ok(true)
                },
            )
            .is_ok()
        }));
        assert!(result.is_err());
        assert_eq!(seen, 300);
    }
}
