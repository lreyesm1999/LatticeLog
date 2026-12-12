//! Storage tiers on S3-compatible object storage (ADR-0016): hot segments on local disk, warm segments in object
//! storage read block by block with HTTP Range requests, cold segments in an archival storage class.
//!
//! - **Lifecycle** (`run`): a sealed segment whose newest record is older than the namespace's `warm_after` is
//!   uploaded (its SHA-256 checked by the server), checked by size, described by a local stub, and only then swapped
//!   in; the local file goes when no reader holds it any more. Each step can be interrupted: a restart keeps the local
//!   file and drops the stub, and the next run starts over, reusing an upload that is already complete.
//! - **Reads** go through a bounded local cache of blocks. Concurrent reads of the same block wait for one download
//!   (single flight). Frame checksums (and, for encrypted segments, authentication) are checked by the reader.
//! - **Cold**: remote segments older than `cold_after` are copied onto themselves with the archival storage class.
//!   Queries skip them and say so; `recall` brings a segment back to local disk.
//! - **Sweep**: objects no stub refers to are deleted once older than the grace period (uploads in progress and
//!   readers of older snapshots are protected by it).
use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use axum::Json;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::task::spawn_blocking;

use super::auth::ADMIN;
use super::store::tier::{self, Remote};
use super::{ApiError, ApiResult, Server, control, now_nanos, remote, store, time_text};

/// A crash on purpose after a step of the lifecycle, for the interruption tests. Release builds keep it, because the
/// tests run on them too. Whoever sets a server's environment can stop it anyway.
fn crash_point(phase: &str) {
    if std::env::var("LATTICELOG_TIER_CRASH").as_deref() == Ok(phase) {
        // Exits at once, without unwinding or flushing anything of the server's: what a crash or a power cut
        // leaves (data written to files is kept, as the operating system keeps it). Not `abort()`: a core dump can
        // stall on systems that pipe them to a crash handler.
        eprintln!("LATTICELOG_TIER_CRASH: stopping after {phase}");
        std::process::exit(86);
    }
}

/// A download's outcome, shared with the readers that waited for it.
type Fetched = Result<Arc<Vec<u8>>, (io::ErrorKind, String)>;

#[derive(Default)]
struct Flight {
    result: Mutex<Option<Fetched>>,
    done: Condvar,
}

#[derive(Default)]
struct CacheIndex {
    /// Cached block -> (bytes, last use).
    entries: HashMap<String, (u64, u64)>,
    bytes: u64,
    tick: u64,
}

/// A bounded cache of blocks on local disk, with one download per block however many readers want it.
pub struct BlockCache {
    dir: PathBuf,
    limit: u64,
    index: Mutex<CacheIndex>,
    flights: Mutex<HashMap<String, Arc<Flight>>>,
    pub hits: AtomicU64,
    pub misses: AtomicU64,
    /// Reads that waited for another reader's download of the same block.
    pub joined: AtomicU64,
    pub fetched_bytes: AtomicU64,
    pub evictions: AtomicU64,
    pub errors: AtomicU64,
}

impl BlockCache {
    /// A cache in `dir` (emptied first: its files are not trusted across restarts) holding at most `limit` bytes.
    pub fn new(dir: PathBuf, limit: u64) -> io::Result<Self> {
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            limit,
            index: Mutex::default(),
            flights: Mutex::default(),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            joined: AtomicU64::new(0),
            fetched_bytes: AtomicU64::new(0),
            evictions: AtomicU64::new(0),
            errors: AtomicU64::new(0),
        })
    }

    fn cached(&self, key: &str, length: u64) -> Option<Arc<Vec<u8>>> {
        {
            let mut index = self.index.lock().expect("cache index");
            index.tick += 1;
            let tick = index.tick;
            let entry = index.entries.get_mut(key)?;
            entry.1 = tick;
        }
        match fs::read(self.dir.join(key)) {
            Ok(data) if data.len() as u64 == length => Some(Arc::new(data)),
            _ => {
                self.forget(key);
                None
            }
        }
    }

    fn forget(&self, key: &str) {
        let mut index = self.index.lock().expect("cache index");
        if let Some((bytes, _)) = index.entries.remove(key) {
            index.bytes -= bytes;
        }
        let _ = fs::remove_file(self.dir.join(key));
    }

    fn keep(&self, key: &str, data: &[u8]) {
        let length = data.len() as u64;
        if length > self.limit {
            return;
        }
        let staging = self.dir.join(format!("{key}.partial"));
        if fs::write(&staging, data)
            .and_then(|()| fs::rename(&staging, self.dir.join(key)))
            .is_err()
        {
            let _ = fs::remove_file(&staging);
            return;
        }
        let mut index = self.index.lock().expect("cache index");
        index.tick += 1;
        let tick = index.tick;
        if let Some((old, _)) = index.entries.insert(key.to_owned(), (length, tick)) {
            index.bytes -= old;
        }
        index.bytes += length;
        while index.bytes > self.limit {
            let Some(oldest) = index
                .entries
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            let (bytes, _) = index.entries.remove(&oldest).expect("cached entry");
            index.bytes -= bytes;
            let _ = fs::remove_file(self.dir.join(&oldest));
            self.evictions.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The block `key` of `length` bytes: from the cache, from another reader's download in progress, or downloaded
    /// now with `download`.
    pub fn get(
        &self,
        key: &str,
        length: u64,
        download: impl FnOnce() -> io::Result<Vec<u8>>,
    ) -> io::Result<Arc<Vec<u8>>> {
        if let Some(data) = self.cached(key, length) {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return Ok(data);
        }
        let (flight, leader) = {
            let mut flights = self.flights.lock().expect("cache flights");
            match flights.get(key) {
                Some(flight) => (flight.clone(), false),
                None => {
                    let flight = Arc::new(Flight::default());
                    flights.insert(key.to_owned(), flight.clone());
                    (flight, true)
                }
            }
        };
        if !leader {
            self.joined.fetch_add(1, Ordering::Relaxed);
            let mut result = flight.result.lock().expect("flight");
            while result.is_none() {
                result = flight.done.wait(result).expect("flight");
            }
            return result
                .clone()
                .expect("finished flight")
                .map_err(|(kind, message)| io::Error::new(kind, message));
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        let result = download().and_then(|data| {
            if data.len() as u64 != length {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "short ranged read",
                ));
            }
            Ok(Arc::new(data))
        });
        match &result {
            Ok(data) => {
                self.fetched_bytes.fetch_add(length, Ordering::Relaxed);
                self.keep(key, data);
            }
            Err(_) => {
                self.errors.fetch_add(1, Ordering::Relaxed);
            }
        }
        *flight.result.lock().expect("flight") = Some(
            result
                .as_ref()
                .map(Arc::clone)
                .map_err(|error| (error.kind(), error.to_string())),
        );
        flight.done.notify_all();
        self.flights.lock().expect("cache flights").remove(key);
        result
    }

    pub fn describe(&self) -> Value {
        let index = self.index.lock().expect("cache index");
        json!({
            "limit_bytes": self.limit, "bytes": index.bytes, "blocks": index.entries.len(),
            "hits": self.hits.load(Ordering::Relaxed), "misses": self.misses.load(Ordering::Relaxed),
            "joined_downloads": self.joined.load(Ordering::Relaxed),
            "fetched_bytes": self.fetched_bytes.load(Ordering::Relaxed),
            "evictions": self.evictions.load(Ordering::Relaxed), "errors": self.errors.load(Ordering::Relaxed),
        })
    }
}

/// The object storage of the tiers and its block cache.
pub struct Tiers {
    pub target: remote::Target,
    pub cache: BlockCache,
}

/// A read refused because the object is in an archival class (the provider moved it, or a cold move was cut short).
fn archived(error: io::Error, remote: &Remote) -> io::Error {
    if error.to_string().contains("InvalidObjectState") {
        io::Error::new(
            io::ErrorKind::Unsupported,
            format!(
                "{} is in an archival storage class: recall the segment ({error})",
                remote.object
            ),
        )
    } else {
        error
    }
}

impl tier::ObjectReader for Tiers {
    fn range(&self, remote: &Remote, offset: u64, length: u64) -> io::Result<Arc<Vec<u8>>> {
        let key = format!(
            "{}-{offset}-{length}",
            &remote.sha256[..32.min(remote.sha256.len())]
        );
        self.cache.get(&key, length, || {
            self.target
                .s3
                .get_range(&remote.object, offset, length)
                .map_err(|error| archived(error, remote))
        })
    }

    fn fetch(&self, remote: &Remote, to: &Path) -> io::Result<()> {
        let mut file = fs::File::create(to)?;
        let (bytes, sha256) = self
            .target
            .s3
            .get_to(&remote.object, &mut file, remote.bytes)
            .map_err(|error| archived(error, remote))?;
        if bytes != remote.bytes || sha256 != remote.sha256 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{}: the downloaded object differs from the segment it stands for",
                    remote.object
                ),
            ));
        }
        file.sync_all()
    }

    fn check(&self, remote: &Remote) -> io::Result<()> {
        match self.target.s3.head(&remote.object)? {
            Some(bytes) if bytes == remote.bytes => Ok(()),
            Some(bytes) => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{}: {bytes} bytes, the segment has {}",
                    remote.object, remote.bytes
                ),
            )),
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} is missing", remote.object),
            )),
        }
    }
}

fn segments_prefix(target: &remote::Target, ns: &str) -> String {
    target
        .s3
        .key(&format!("{}/segments/", ns.replace('/', "~")))
}

fn object_key(
    target: &remote::Target,
    ns: &str,
    store_id: &str,
    segment: &store::Segment,
) -> String {
    format!(
        "{}{store_id}/seg-{:010}-{:08x}.llog",
        segments_prefix(target, ns),
        segment.id,
        segment.footer_crc()
    )
}

fn tiers(server: &Server) -> ApiResult<&Tiers> {
    server.tiers.as_deref().ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "tiers_off",
            "no storage tier is configured: start the server with --tier-storage s3://bucket/prefix",
        )
    })
}

fn age(text: &str) -> ApiResult<i64> {
    control::duration(text).ok_or_else(|| ApiError::invalid(format!("invalid duration {text:?}")))
}

pub fn check_policy(policy: &control::Tiering) -> ApiResult<()> {
    let warm = age(&policy.warm_after)?;
    if let Some(cold) = &policy.cold_after
        && age(cold)? < warm
    {
        return Err(ApiError::invalid(
            "cold_after must not be shorter than warm_after",
        ));
    }
    if !policy
        .cold_storage_class
        .bytes()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        return Err(ApiError::invalid(
            "cold_storage_class is an S3 storage class such as GLACIER",
        ));
    }
    Ok(())
}

fn tier_name(segment: &store::Segment) -> &'static str {
    match &segment.remote {
        None => "hot",
        Some(remote) if remote.cold() => "cold",
        Some(_) => "warm",
    }
}

/// Applies the namespace's tiering policy: moves segments to object storage and to the cold class, then sweeps
/// objects no segment refers to. With `dry_run`, only says what it would move.
pub fn run(server: &Server, ns: &str, dry_run: bool) -> ApiResult<Value> {
    let tiers = tiers(server)?;
    let policy = server
        .control
        .read()
        .namespaces
        .get(ns)
        .and_then(|config| config.tiering.clone())
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "no_tiering",
                "the namespace has no tiering policy",
            )
        })?;
    let warm_after = age(&policy.warm_after)?;
    let cold_after = policy.cold_after.as_deref().map(age).transpose()?;
    let namespace = server.open(ns, false)?;
    let _admin = namespace.admin.lock().expect("admin operation");
    let now = now_nanos();
    let (mut warmed, mut cooled, mut skipped) = (Vec::new(), Vec::new(), Vec::new());
    let mut uploaded_bytes = 0u64;
    for segment in namespace.snapshot().segments.iter() {
        let Some(newest) = segment.newest_time() else {
            continue;
        };
        let old = |after: i64| newest <= now.saturating_sub(after);
        match &segment.remote {
            None if segment.sealed && old(warm_after) => {
                if dry_run {
                    warmed.push(json!({"segment": segment.id, "records": segment.records()}));
                    continue;
                }
                match move_out(tiers, &namespace, ns, segment) {
                    Ok(bytes) => {
                        uploaded_bytes += bytes;
                        warmed.push(json!({"segment": segment.id, "records": segment.records(), "bytes": bytes}));
                    }
                    Err(error) => {
                        skipped.push(json!({"segment": segment.id, "error": error.to_string()}))
                    }
                }
            }
            Some(remote) if !remote.cold() && cold_after.is_some_and(old) => {
                if dry_run {
                    cooled.push(json!({"segment": segment.id}));
                    continue;
                }
                let mut next = (**remote).clone();
                next.tier = "cold".into();
                next.storage_class = policy.cold_storage_class.clone();
                let result = tiers
                    .target
                    .s3
                    .set_storage_class(&remote.object, &next.storage_class)
                    .and_then(|()| {
                        namespace
                            .writer
                            .lock()
                            .expect("writer lock")
                            .retier(segment.id, next)
                    });
                match result {
                    Ok(()) => cooled.push(
                        json!({"segment": segment.id, "storage_class": policy.cold_storage_class}),
                    ),
                    Err(error) => {
                        skipped.push(json!({"segment": segment.id, "error": error.to_string()}))
                    }
                }
            }
            _ => {}
        }
    }
    let swept = if dry_run {
        json!(null)
    } else {
        sweep(tiers, server, ns)?
    };
    Ok(json!({
        "namespace": ns, "dry_run": dry_run, "moved_to_warm": warmed, "moved_to_cold": cooled,
        "uploaded_bytes": uploaded_bytes, "skipped": skipped, "sweep": swept,
    }))
}

/// Uploads one local sealed segment, checks it, writes its stub and swaps it in. Returns the bytes uploaded.
fn move_out(
    tiers: &Tiers,
    namespace: &super::Namespace,
    ns: &str,
    segment: &store::Segment,
) -> io::Result<u64> {
    let bytes = fs::metadata(&segment.path)?.len();
    let sha256 = store::sha256_file(&segment.path)?;
    let key = object_key(&tiers.target, ns, &namespace.store_id, segment);
    // An earlier, interrupted run may have uploaded it already (same key: same segment and footer).
    if tiers.target.s3.head(&key)? != Some(bytes) {
        tiers.target.s3.put_file_with(
            &key,
            &segment.path,
            &sha256,
            &[("x-amz-meta-sha256", sha256.as_str())],
        )?;
    }
    crash_point("uploaded");
    match tiers.target.s3.head(&key)? {
        Some(size) if size == bytes => {}
        other => {
            return Err(io::Error::other(format!(
                "{key}: {other:?} bytes after the upload, the segment has {bytes}"
            )));
        }
    }
    let remote = Remote {
        object: key,
        bytes,
        sha256,
        tier: "warm".into(),
        storage_class: "STANDARD".into(),
        uploaded: now_nanos(),
        key_id: super::datakeys::segment_key(&segment.path),
    };
    let stub = tier::write_stub(segment, &remote)?;
    crash_point("stubbed");
    let swapped = namespace
        .writer
        .lock()
        .expect("writer lock")
        .tier_swap(segment.id, &stub);
    if let Err(error) = swapped {
        let _ = fs::remove_file(&stub);
        return Err(error);
    }
    crash_point("swapped");
    Ok(bytes)
}

/// Deletes objects under the namespace's prefix that no segment of the store refers to, once older than the grace.
fn sweep(tiers: &Tiers, server: &Server, ns: &str) -> ApiResult<Value> {
    let namespace = server.open(ns, false)?;
    let referenced: std::collections::HashSet<String> = namespace
        .snapshot()
        .segments
        .iter()
        .filter_map(|segment| segment.remote.as_ref().map(|remote| remote.object.clone()))
        .collect();
    let objects = tiers
        .target
        .s3
        .list(&segments_prefix(&tiers.target, ns))
        .map_err(remote::remote_error)?;
    let now = now_nanos() / 1_000_000_000;
    let (mut deleted, mut kept) = (0u64, 0u64);
    for object in objects {
        if referenced.contains(&object.key) {
            continue;
        }
        if object
            .modified
            .is_some_and(|modified| now - modified >= tiers.target.sweep_grace)
        {
            tiers
                .target
                .s3
                .delete(&object.key)
                .map_err(remote::remote_error)?;
            deleted += 1;
        } else {
            kept += 1;
        }
    }
    Ok(json!({"deleted": deleted, "unreferenced_within_grace": kept}))
}

/// Brings a remote segment back to local disk (downloaded, size and SHA-256 checked, then swapped in).
pub fn recall(server: &Server, ns: &str, id: u64) -> ApiResult<Value> {
    let tiers = tiers(server)?;
    let namespace = server.open(ns, false)?;
    let _admin = namespace.admin.lock().expect("admin operation");
    let segment = namespace
        .snapshot()
        .segments
        .iter()
        .find(|segment| segment.id == id && segment.remote.is_some())
        .cloned()
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "not_remote",
                "no segment with that id is in object storage",
            )
        })?;
    let remote = segment.remote.clone().expect("remote segment");
    if remote.cold() {
        // Back to the standard class first; a provider whose archival class needs a restore request refuses this
        // until that restore has finished.
        tiers
            .target
            .s3
            .set_storage_class(&remote.object, "STANDARD")
            .map_err(remote::remote_error)?;
    }
    let partial = segment.path.with_extension("llog.partial");
    let downloaded = tier::ObjectReader::fetch(tiers, &remote, &partial).and_then(|()| {
        fs::rename(&partial, &segment.path)?;
        store::sync_dir(segment.path.parent().expect("segments directory"))
    });
    if let Err(error) = downloaded {
        let _ = fs::remove_file(&partial);
        return Err(remote::remote_error(error));
    }
    crash_point("recalled");
    let swapped = namespace
        .writer
        .lock()
        .expect("writer lock")
        .recall_swap(id);
    if let Err(error) = swapped {
        let _ = fs::remove_file(&segment.path);
        return Err(ApiError::storage(error));
    }
    Ok(json!({"namespace": ns, "segment": id, "bytes": remote.bytes, "tier": "hot"}))
}

/// Where each segment of a namespace lives, with totals per tier.
pub fn describe(server: &Server, ns: &str) -> ApiResult<Value> {
    let namespace = server.open(ns, false)?;
    let mut totals: BTreeMap<&str, (u64, u64, u64)> = BTreeMap::new();
    let mut segments = Vec::new();
    for segment in namespace.snapshot().segments.iter() {
        let tier = tier_name(segment);
        let bytes = match &segment.remote {
            Some(remote) => remote.bytes,
            None => fs::metadata(&segment.path)
                .map(|meta| meta.len())
                .unwrap_or(0),
        };
        let total = totals.entry(tier).or_default();
        total.0 += 1;
        total.1 += segment.records();
        total.2 += bytes;
        segments.push(json!({
            "segment": segment.id, "tier": tier, "sealed": segment.sealed, "records": segment.records(),
            "bytes": bytes, "newest": segment.newest_time().map(time_text),
            "object": segment.remote.as_ref().map(|remote| remote.object.clone()),
            "storage_class": segment.remote.as_ref().map(|remote| remote.storage_class.clone()),
        }));
    }
    let config = server
        .control
        .read()
        .namespaces
        .get(ns)
        .and_then(|config| config.tiering.clone());
    Ok(json!({
        "namespace": ns,
        "configured": server.tiers.is_some(),
        "target": server.tiers.as_ref().map(|tiers| tiers.target.describe()),
        "policy": config,
        "cache": server.tiers.as_ref().map(|tiers| tiers.cache.describe()),
        "totals": totals.iter().map(|(tier, (count, records, bytes))| (tier.to_string(), json!({
            "segments": count, "records": records, "bytes": bytes,
        }))).collect::<serde_json::Map<_, _>>(),
        "segments": segments,
    }))
}

#[derive(Deserialize)]
pub struct TierQuery {
    ns: Option<String>,
    dry_run: Option<bool>,
    segment: Option<String>,
}

/// `GET /v1/admin/tiers?ns=`
pub async fn status(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(args): Query<TierQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let ns = token.namespace(args.ns.as_deref())?.to_owned();
    spawn_blocking(move || describe(&server, &ns).map(Json))
        .await
        .map_err(ApiError::storage)?
}

/// `POST /v1/admin/tiers/run?ns=[&dry_run=true]`
pub async fn run_now(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(args): Query<TierQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let ns = token.namespace(args.ns.as_deref())?.to_owned();
    let dry_run = args.dry_run.unwrap_or(false);
    spawn_blocking(move || {
        let result = run(&server, &ns, dry_run)?;
        if !dry_run {
            server.audit.action(
                &token,
                "tiers.run",
                &ns,
                Some(&ns),
                json!({
                    "warm": result["moved_to_warm"].as_array().map_or(0, Vec::len),
                    "cold": result["moved_to_cold"].as_array().map_or(0, Vec::len),
                }),
            );
        }
        Ok(Json(result))
    })
    .await
    .map_err(ApiError::storage)?
}

/// `POST /v1/admin/tiers/recall?ns=&segment=<id>`
pub async fn recall_now(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(args): Query<TierQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let ns = token.namespace(args.ns.as_deref())?.to_owned();
    let id: u64 = args
        .segment
        .as_deref()
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| ApiError::invalid("segment=<id> is required"))?;
    spawn_blocking(move || {
        let result = recall(&server, &ns, id)?;
        server.audit.action(
            &token,
            "tiers.recall",
            &ns,
            Some(&ns),
            json!({"segment": id}),
        );
        Ok(Json(result))
    })
    .await
    .map_err(ApiError::storage)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn concurrent_reads_of_a_block_download_it_once_and_the_cache_stays_bounded() {
        let dir =
            std::env::temp_dir().join(format!("latticelog-tier-cache-{}", std::process::id()));
        let cache = Arc::new(BlockCache::new(dir.clone(), 3000).unwrap());
        let downloads = Arc::new(AtomicUsize::new(0));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let (cache, downloads) = (cache.clone(), downloads.clone());
                std::thread::spawn(move || {
                    cache
                        .get("block-a", 1000, || {
                            downloads.fetch_add(1, Ordering::SeqCst);
                            std::thread::sleep(std::time::Duration::from_millis(200));
                            Ok(vec![7; 1000])
                        })
                        .unwrap()
                })
            })
            .collect();
        for thread in threads {
            assert_eq!(*thread.join().unwrap(), vec![7; 1000]);
        }
        assert_eq!(
            downloads.load(Ordering::SeqCst),
            1,
            "one download for eight readers"
        );
        assert_eq!(
            cache.hits.load(Ordering::SeqCst) + cache.joined.load(Ordering::SeqCst),
            7
        );
        // A failed download is reported to every waiter and not cached.
        let failed = cache.get("block-b", 10, || Err(io::Error::other("unreachable")));
        assert!(failed.is_err());
        assert!(cache.get("block-b", 10, || Ok(vec![1; 10])).is_ok());
        // Bounded: the least recently used blocks go first.
        for name in ["c", "d", "e", "f"] {
            cache.get(name, 1000, || Ok(vec![0; 1000])).unwrap();
        }
        let described = cache.describe();
        assert!(described["bytes"].as_u64().unwrap() <= 3000, "{described}");
        assert!(described["evictions"].as_u64().unwrap() >= 2, "{described}");
        // A short read is an error, not a cached block.
        assert!(cache.get("short", 100, || Ok(vec![0; 99])).is_err());
        let _ = fs::remove_dir_all(dir);
    }
}
