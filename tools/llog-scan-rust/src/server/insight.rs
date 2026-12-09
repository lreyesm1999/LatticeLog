//! What the console shows about the server itself, measured in this process: ingest counters, a bounded history of
//! samples, the size of the backup, archive and trash directories, the last remote upload and when each alert was
//! first seen. Nothing here is persisted; every value restarts with the process.
//!
//! The ingest path only touches this module through atomic increments ([`Insight::accepted`] and
//! [`Rejected::count`]); sampling, directory walks and the rings run on the scheduler and on a background task.
use super::{
    ApiError, ApiResult, Server,
    auth::{ADMIN, Token},
    control, now_nanos, operations, time_text,
};
use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
};
use chrono::DateTime;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    fs, io,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::task::spawn_blocking;

/// Reasons an ingest request is refused, as keys of `overview.ingest.rejected`.
pub const REASONS: [&str; 12] = [
    "rate_limited",
    "quota_exceeded",
    "forbidden",
    "unauthorized",
    "invalid",
    "unavailable",
    "namespace_disabled",
    "namespace_deleted",
    "namespace_not_found",
    "conflict",
    "auth_rate_limited",
    "other",
];

/// Ingest requests refused since the process started, by reason (requests, not records: the record count of a refused
/// batch is often unknown because the body was never read).
pub struct Rejected([AtomicU64; REASONS.len()]);

impl Default for Rejected {
    fn default() -> Self {
        Self(std::array::from_fn(|_| AtomicU64::new(0)))
    }
}

/// The reason for an ingest refusal with this status and error code.
pub fn reason(status: StatusCode, code: &str) -> &'static str {
    match code {
        "namespace_disabled"
        | "namespace_deleted"
        | "namespace_not_found"
        | "auth_rate_limited" => REASONS.iter().find(|reason| **reason == code).unwrap(),
        _ => match status.as_u16() {
            429 => "rate_limited",
            507 => "quota_exceeded",
            401 => "unauthorized",
            403 => "forbidden",
            400 | 408 | 413 | 415 => "invalid",
            503 => "unavailable",
            409 => "conflict",
            _ => "other",
        },
    }
}

impl Rejected {
    /// One atomic increment: called for every refused ingest request.
    pub fn count(&self, status: StatusCode, code: &str) {
        let reason = reason(status, code);
        let index = REASONS.iter().position(|r| *r == reason).unwrap();
        self.0[index].fetch_add(1, Ordering::Relaxed);
    }

    pub fn total(&self) -> u64 {
        self.0.iter().map(|c| c.load(Ordering::Relaxed)).sum()
    }

    pub fn json(&self) -> Value {
        let map: serde_json::Map<String, Value> = REASONS
            .iter()
            .zip(&self.0)
            .map(|(reason, counter)| ((*reason).to_owned(), json!(counter.load(Ordering::Relaxed))))
            .collect();
        Value::Object(map)
    }
}

/// One point of the metrics history: rates and deltas over the step that ends at `t`, gauges at `t`.
#[derive(Clone, Copy)]
struct Point {
    t: i64,
    records_per_second: f64,
    accepted: u64,
    rejected: u64,
    hot_bytes: u64,
    disk_free: Option<u64>,
    failed_namespaces: u64,
    /// CPU used over the step, in percent of one core (200 is two cores busy).
    cpu_percent: Option<f64>,
    memory_bytes: Option<u64>,
}

impl Point {
    fn json(&self) -> Value {
        json!({
            "t": time_text(self.t), "records_per_second": self.records_per_second, "accepted": self.accepted,
            "rejected": self.rejected, "hot_bytes": self.hot_bytes, "disk_free": self.disk_free,
            "failed_namespaces": self.failed_namespaces, "cpu_percent": self.cpu_percent,
            "memory_bytes": self.memory_bytes,
        })
    }
}

/// One sample of the counters, taken by the scheduler loop.
#[derive(Clone, Copy)]
pub struct Sample {
    pub at: Instant,
    pub wall: i64,
    pub accepted: u64,
    pub rejected: u64,
    pub hot_bytes: u64,
    pub disk_free: Option<u64>,
    pub failed_namespaces: u64,
    pub process: super::process::Usage,
}

/// A bounded ring of points at one resolution.
struct Ring {
    step: Duration,
    capacity: usize,
    points: VecDeque<Point>,
    /// The sample the current step started from.
    mark: Option<Sample>,
}

impl Ring {
    fn new(step: Duration, capacity: usize) -> Self {
        Self {
            step,
            capacity,
            points: VecDeque::with_capacity(capacity),
            mark: None,
        }
    }

    fn observe(&mut self, sample: Sample) {
        let Some(mark) = self.mark else {
            self.mark = Some(sample);
            return;
        };
        let elapsed = sample.at.duration_since(mark.at);
        if elapsed < self.step {
            return;
        }
        let accepted = sample.accepted.saturating_sub(mark.accepted);
        self.points.push_back(Point {
            t: sample.wall,
            records_per_second: accepted as f64 / elapsed.as_secs_f64(),
            accepted,
            rejected: sample.rejected.saturating_sub(mark.rejected),
            hot_bytes: sample.hot_bytes,
            disk_free: sample.disk_free,
            failed_namespaces: sample.failed_namespaces,
            cpu_percent: sample
                .process
                .cpu_seconds
                .zip(mark.process.cpu_seconds)
                .map(|(now, then)| (now - then).max(0.0) / elapsed.as_secs_f64() * 100.0),
            memory_bytes: sample.process.memory_bytes,
        });
        while self.points.len() > self.capacity {
            self.points.pop_front();
        }
        self.mark = Some(sample);
    }
}

/// 10 s points for an hour and 5 min points for seven days: at most 2,376 points in memory.
pub const FINE_STEP: u64 = 10;
pub const FINE_POINTS: usize = 360;
pub const COARSE_STEP: u64 = 300;
pub const COARSE_POINTS: usize = 2016;

struct History {
    since: Option<i64>,
    fine: Ring,
    coarse: Ring,
}

pub struct Insight {
    /// Records stored by ingest requests since the process started (duplicates excluded).
    pub accepted: AtomicU64,
    pub rejected: Rejected,
    history: Mutex<History>,
    /// `storage.dirs`, refreshed by [`measure_dirs`].
    dirs: Mutex<Value>,
    /// The last upload of a backup to the remote target: `{time, ok, backup, namespace, error}`.
    last_upload: Mutex<Option<Value>>,
    /// Alert id → when this process first saw it.
    alerts: Mutex<HashMap<String, i64>>,
}

impl Default for Insight {
    fn default() -> Self {
        Self {
            accepted: AtomicU64::new(0),
            rejected: Rejected::default(),
            history: Mutex::new(History {
                since: None,
                fine: Ring::new(Duration::from_secs(FINE_STEP), FINE_POINTS),
                coarse: Ring::new(Duration::from_secs(COARSE_STEP), COARSE_POINTS),
            }),
            dirs: Mutex::new(Value::Null),
            last_upload: Mutex::default(),
            alerts: Mutex::default(),
        }
    }
}

impl Insight {
    /// The CPU percentage of the newest 10 s point, if any.
    pub fn cpu_percent(&self) -> Option<f64> {
        let history = self.history.lock().expect("metrics history");
        history
            .fine
            .points
            .back()
            .and_then(|point| point.cpu_percent)
    }

    pub fn observe(&self, sample: Sample) {
        let mut history = self.history.lock().expect("metrics history");
        history.since.get_or_insert(sample.wall);
        history.fine.observe(sample);
        history.coarse.observe(sample);
    }

    /// Records the outcome of a remote upload. `error` comes from the S3 client, whose messages never hold credentials.
    pub fn uploaded(&self, ns: &str, backup: &str, error: Option<String>) {
        *self.last_upload.lock().expect("last upload") = Some(json!({
            "time": time_text(now_nanos()), "ok": error.is_none(), "backup": backup, "namespace": ns,
            "error": error,
        }));
    }

    pub fn last_upload(&self) -> Value {
        self.last_upload
            .lock()
            .expect("last upload")
            .clone()
            .unwrap_or(Value::Null)
    }

    pub fn dirs(&self) -> Value {
        let dirs = self.dirs.lock().expect("directory sizes").clone();
        if dirs.is_null() {
            json!({"backups": null, "archive": null, "trash": null, "measured_at": null})
        } else {
            dirs
        }
    }

    /// Adds `since` to each alert (first time seen by this process) and forgets alerts that are gone. A token
    /// restricted to some namespaces only sees part of the alerts, so it only forgets those of its own namespaces.
    pub fn alerts_since(&self, token: &Token, alerts: &mut [Value], now: i64) {
        let mut seen = self.alerts.lock().expect("alert times");
        let current: Vec<String> = alerts
            .iter()
            .filter_map(|alert| alert["id"].as_str().map(str::to_owned))
            .collect();
        seen.retain(|id, _| {
            if current.contains(id) {
                return true;
            }
            let (kind, target) = id.split_once(':').unwrap_or((id, ""));
            let namespaced = matches!(
                kind,
                "namespace_failed"
                    | "quota_exceeded"
                    | "quota_near"
                    | "legal_hold"
                    | "replication_failed"
            );
            !(token.global() || namespaced && token.allows_namespace(target))
        });
        for alert in alerts {
            let id = alert["id"].as_str().unwrap_or_default().to_owned();
            let since = *seen.entry(id).or_insert(now);
            alert["since"] = json!(time_text(since));
        }
    }
}

/// The console section where an alert of this kind is resolved.
pub fn section(kind: &str) -> &'static str {
    match kind {
        "namespace_failed" | "quota_exceeded" | "quota_near" => "namespaces",
        "legal_hold" => "retention",
        "disk_low" => "storage",
        "job_failed" => "operations",
        "token_expiring" => "access",
        "fenced" | "control_replication_failed" | "replication_failed" => "availability",
        "audit_dropped" => "security",
        _ => "overview",
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Directory sizes

/// Bytes and files under `root`, without following links. On Unix a file with several hard links (backups share
/// unchanged segments that way) is counted once; elsewhere each link counts.
pub fn measure(root: &Path) -> io::Result<(u64, u64)> {
    let mut bytes = 0u64;
    let mut files = 0u64;
    #[cfg(unix)]
    let mut linked = std::collections::HashSet::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            // Removed while walking (a pruned backup, a purged namespace), or never created.
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let metadata = match fs::symlink_metadata(entry.path()) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if metadata.is_dir() {
                pending.push(entry.path());
            } else if metadata.is_file() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if metadata.nlink() > 1 && !linked.insert((metadata.dev(), metadata.ino())) {
                        continue;
                    }
                }
                bytes += metadata.len();
                files += 1;
            }
        }
    }
    Ok((bytes, files))
}

fn measured(root: Option<&Path>) -> Value {
    let Some(root) = root else {
        return Value::Null;
    };
    match measure(root) {
        Ok((bytes, files)) => json!({"bytes": bytes, "files": files}),
        Err(error) => {
            eprintln!("directory size of {}: {error}", root.display());
            json!({"bytes": null, "files": null, "error": "the directory could not be read"})
        }
    }
}

/// Measures the backup, archive and trash directories now and then every 5 minutes, off the request path.
pub async fn measure_dirs(server: Arc<Server>) {
    loop {
        let state = server.clone();
        let _ = spawn_blocking(move || {
            let value = json!({
                "backups": measured(state.backup_dir.as_deref()),
                "archive": measured(state.archive_dir.as_deref()),
                "trash": measured(Some(&state.data.join("trash"))),
                "measured_at": time_text(now_nanos()),
            });
            *state.insight.dirs.lock().expect("directory sizes") = value;
        })
        .await;
        tokio::time::sleep(Duration::from_secs(300)).await;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Handlers

type Shared = State<Arc<Server>>;

fn global_required() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "global_admin_required",
        "this needs an administrator token for every namespace (\"*\")",
    )
}

fn global_admin(server: &Server, headers: &HeaderMap) -> ApiResult<Arc<Token>> {
    let token = server.auth.require(headers, ADMIN)?;
    if !token.global() {
        return Err(global_required());
    }
    Ok(token)
}

#[derive(Deserialize)]
pub struct HistoryQuery {
    range: Option<String>,
}

/// `GET /v1/admin/metrics/history?range=5m|1h|24h|7d`.
pub async fn metrics_history(
    State(server): Shared,
    headers: HeaderMap,
    Query(q): Query<HistoryQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let range = q.range.unwrap_or_else(|| "1h".into());
    let (fine, count) = match range.as_str() {
        "5m" => (true, 30),
        "1h" => (true, FINE_POINTS),
        "24h" => (false, 288),
        "7d" => (false, COARSE_POINTS),
        _ => return Err(ApiError::invalid("range must be 5m, 1h, 24h or 7d")),
    };
    let step = if fine { FINE_STEP } else { COARSE_STEP };
    // Without a persistent control plane (pilot and benchmark modes) nothing is sampled, so there is nothing to hide:
    // the answer says so to any administrator, whose fixed token there covers a single namespace.
    if !server.control.persistent() {
        return Ok(Json(json!({
            "range": range, "step_seconds": step, "collecting_since": null, "points": [],
            "reason": "scheduler_off",
        })));
    }
    if !token.global() {
        return Err(global_required());
    }
    let history = server.insight.history.lock().expect("metrics history");
    let ring = if fine { &history.fine } else { &history.coarse };
    let skip = ring.points.len().saturating_sub(count);
    let points: Vec<Value> = ring.points.iter().skip(skip).map(Point::json).collect();
    Ok(Json(json!({
        "range": range, "step_seconds": step, "collecting_since": history.since.map(time_text),
        "points": points,
    })))
}

#[derive(Deserialize)]
pub struct PreviewQuery {
    cron: Option<String>,
    every: Option<String>,
    count: Option<usize>,
    from: Option<String>,
}

/// `GET /v1/admin/schedule/preview`: the next times a schedule is due, computed by the scheduler's own code.
pub async fn schedule_preview(
    State(server): Shared,
    headers: HeaderMap,
    Query(q): Query<PreviewQuery>,
) -> ApiResult<Json<Value>> {
    server.auth.require(&headers, ADMIN)?;
    let count = q.count.unwrap_or(5);
    if !(1..=20).contains(&count) {
        return Err(ApiError::invalid("count must be between 1 and 20"));
    }
    let from = match q.from.as_deref() {
        Some(text) => DateTime::parse_from_rfc3339(text)
            .ok()
            .and_then(|time| time.timestamp_nanos_opt())
            .ok_or_else(|| ApiError::invalid("from must be an RFC 3339 time"))?,
        None => now_nanos(),
    };
    let invalid =
        |message: String| ApiError::new(StatusCode::BAD_REQUEST, "invalid_schedule", message);
    let schedule = control::Schedule {
        every: q.every,
        cron: q.cron,
    };
    if schedule.every.is_none() && schedule.cron.is_none() {
        return Err(invalid("give cron or every".into()));
    }
    let next = operations::upcoming(&schedule, from, count).map_err(invalid)?;
    let normalized = match (&schedule.cron, &schedule.every) {
        (Some(cron), _) => cron.split_whitespace().collect::<Vec<_>>().join(" "),
        (None, Some(every)) => every.trim().to_owned(),
        (None, None) => unreachable!(),
    };
    Ok(Json(json!({
        "valid": true, "timezone": "UTC", "normalized": normalized,
        "next": next.into_iter().map(time_text).collect::<Vec<_>>(),
    })))
}

/// `POST /v1/admin/remote/check`: writes, reads back and deletes a probe object on the remote backup target.
pub async fn remote_check(State(server): Shared, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let token = global_admin(&server, &headers)?;
    let target = server.remote.clone().ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "remote_not_configured",
            "start the server with --remote-backup",
        )
    })?;
    let result = spawn_blocking(move || {
        super::remote::check(&target)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(ApiError::storage)?;
    let remote = server.remote.as_ref().expect("remote target");
    let out = json!({
        "ok": result.is_ok(), "target": remote.s3.target(), "location": remote.s3.describe(),
        "checked_at": time_text(now_nanos()), "error": result.err(),
    });
    server.audit.action(
        &token,
        "remote.check",
        out["target"].as_str().unwrap_or_default(),
        None,
        json!({"ok": out["ok"]}),
    );
    Ok(Json(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(seconds: u64, accepted: u64, base: Instant) -> Sample {
        Sample {
            at: base + Duration::from_secs(seconds),
            wall: seconds as i64 * 1_000_000_000,
            accepted,
            rejected: accepted / 10,
            hot_bytes: accepted * 100,
            disk_free: Some(1),
            failed_namespaces: 0,
            process: crate::server::process::Usage {
                cpu_seconds: Some(seconds as f64 / 2.0),
                memory_bytes: Some(1 << 20),
            },
        }
    }

    #[test]
    fn rings_keep_rates_per_step_and_stay_bounded() {
        let base = Instant::now();
        let mut ring = Ring::new(Duration::from_secs(10), 3);
        ring.observe(sample(0, 0, base));
        ring.observe(sample(4, 400, base));
        assert!(ring.points.is_empty(), "no point before a whole step");
        ring.observe(sample(12, 1200, base));
        let point = ring.points[0];
        assert_eq!(point.accepted, 1200);
        // 6 s of CPU over a 12 s step: half a core.
        assert!(
            point
                .cpu_percent
                .is_some_and(|cpu| (cpu - 50.0).abs() < 1e-9),
            "{:?}",
            point.cpu_percent
        );
        assert_eq!(point.memory_bytes, Some(1 << 20));
        assert_eq!(point.rejected, 120);
        assert!((point.records_per_second - 100.0).abs() < 1e-9);
        for step in 1..10 {
            ring.observe(sample(12 + step * 10, 1200 + step * 50, base));
        }
        assert_eq!(ring.points.len(), 3, "the oldest points are dropped");
        assert_eq!(ring.points.back().unwrap().accepted, 50);
        assert!((ring.points.back().unwrap().records_per_second - 5.0).abs() < 1e-9);
    }

    #[test]
    fn refusals_are_classified_by_status_and_code() {
        assert_eq!(
            reason(StatusCode::TOO_MANY_REQUESTS, "namespace_rate_limited"),
            "rate_limited"
        );
        assert_eq!(
            reason(StatusCode::INSUFFICIENT_STORAGE, "quota_exceeded"),
            "quota_exceeded"
        );
        assert_eq!(
            reason(StatusCode::FORBIDDEN, "namespace_disabled"),
            "namespace_disabled"
        );
        assert_eq!(
            reason(StatusCode::FORBIDDEN, "forbidden_producer"),
            "forbidden"
        );
        assert_eq!(
            reason(StatusCode::PAYLOAD_TOO_LARGE, "too_large"),
            "invalid"
        );
        assert_eq!(
            reason(StatusCode::GONE, "namespace_deleted"),
            "namespace_deleted"
        );
        assert_eq!(
            reason(StatusCode::SERVICE_UNAVAILABLE, "overloaded"),
            "unavailable"
        );
        let rejected = Rejected::default();
        rejected.count(StatusCode::BAD_REQUEST, "invalid_request");
        rejected.count(StatusCode::IM_A_TEAPOT, "x");
        assert_eq!(rejected.total(), 2);
        assert_eq!(rejected.json()["invalid"], 1);
        assert_eq!(rejected.json()["other"], 1);
    }

    #[test]
    fn directory_sizes_count_files_and_bytes() {
        let dir = std::env::temp_dir().join(format!("llog-insight-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a/b")).unwrap();
        fs::write(dir.join("a/one"), b"12345").unwrap();
        fs::write(dir.join("a/b/two"), b"123").unwrap();
        assert_eq!(measure(&dir).unwrap(), (8, 2));
        #[cfg(unix)]
        {
            fs::hard_link(dir.join("a/one"), dir.join("linked")).unwrap();
            assert_eq!(
                measure(&dir).unwrap(),
                (8, 2),
                "a hard link is counted once"
            );
        }
        assert_eq!(measure(&dir.join("missing")).unwrap(), (0, 0));
        fs::remove_dir_all(&dir).unwrap();
    }
}
