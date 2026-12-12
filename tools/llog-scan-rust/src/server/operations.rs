//! LLog Operations Engine: scheduled maintenance jobs (retention, verification, backups, backup checks, restore
//! drills, compaction, trash purge).
//!
//! - Jobs and their status live in the control plane (`control.json`); the history of runs is appended to
//!   `ops/runs.jsonl` (one checksummed line per start and per end).
//! - A job is marked running in `control.json` before it starts. If the server stops during a run, the next start
//!   records that run as `interrupted` and retries it (every job kind is safe to repeat).
//! - At most `max_concurrent_jobs` run at once (1 by default), never two runs of the same job, and two jobs touching
//!   the same namespace are serialized by the namespace's administrative lock, the same one the admin API uses.
//! - Failures retry with exponential backoff (30 s, 60 s, … capped at 1 h) up to `max_retries`, then wait for the
//!   next scheduled time and count as a failure in metrics, alerts and history.
//! - Jobs run on blocking threads outside the ingest path. They do not throttle CPU or disk bandwidth themselves; the
//!   concurrency limit is the control.
use super::{
    ApiError, ApiResult, Server, backups,
    control::{self, Job, JobKind, Retention},
    hex, new_key, now_nanos, time_text,
};
use axum::http::StatusCode;
use chrono::{DateTime, Datelike, Timelike};
use flate2::Compression;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{sync::Notify, task::spawn_blocking};

const MINUTE: i64 = 60_000_000_000;

/// A five-field cron expression evaluated in UTC.
#[derive(Debug, PartialEq)]
pub struct Cron {
    minutes: u64,
    hours: u32,
    days: u32,
    months: u16,
    weekdays: u8,
    any_day: bool,
    any_weekday: bool,
}

fn field(text: &str, low: u32, high: u32) -> Option<(u64, bool)> {
    let mut mask = 0u64;
    let any = text == "*";
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => (range, step.parse::<u32>().ok().filter(|s| *s > 0)?),
            None => (part, 1),
        };
        let (from, to) = if range == "*" {
            (low, high)
        } else if let Some((a, b)) = range.split_once('-') {
            (a.parse().ok()?, b.parse().ok()?)
        } else {
            let value = range.parse().ok()?;
            (value, if part.contains('/') { high } else { value })
        };
        if from < low || to > high || from > to {
            return None;
        }
        let mut value = from;
        while value <= to {
            mask |= 1 << value;
            value += step;
        }
    }
    Some((mask, any))
}

impl Cron {
    pub fn parse(text: &str) -> Option<Self> {
        let fields: Vec<_> = text.split_whitespace().collect();
        let [minute, hour, day, month, weekday] = fields[..] else {
            return None;
        };
        let (weekdays, any_weekday) = field(weekday, 0, 7)?;
        // 7 is Sunday too.
        let weekdays = (weekdays | (weekdays >> 7)) as u8 & 0x7f;
        let (days, any_day) = field(day, 1, 31)?;
        Some(Self {
            minutes: field(minute, 0, 59)?.0,
            hours: field(hour, 0, 23)?.0 as u32,
            days: days as u32,
            months: field(month, 1, 12)?.0 as u16,
            weekdays,
            any_day,
            any_weekday,
        })
    }

    fn day_matches(&self, date: chrono::NaiveDate) -> bool {
        if self.months & (1 << date.month()) == 0 {
            return false;
        }
        let day = self.days & (1 << date.day()) != 0;
        let weekday = self.weekdays & (1 << date.weekday().num_days_from_sunday()) != 0;
        // As in cron: when both are restricted, either one matching is enough.
        match (self.any_day, self.any_weekday) {
            (true, true) => true,
            (true, false) => weekday,
            (false, true) => day,
            (false, false) => day || weekday,
        }
    }

    /// The first matching minute strictly after `nanos`, searching up to five years ahead.
    pub fn next_after(&self, nanos: i64) -> Option<i64> {
        let start = DateTime::from_timestamp_nanos(nanos - nanos.rem_euclid(MINUTE) + MINUTE);
        let mut date = start.date_naive();
        for day in 0..(366 * 5) {
            if self.day_matches(date) {
                let (first_hour, first_minute) = if day == 0 {
                    (start.hour(), start.minute())
                } else {
                    (0, 0)
                };
                for hour in first_hour..24 {
                    if self.hours & (1 << hour) == 0 {
                        continue;
                    }
                    let from = if hour == first_hour { first_minute } else { 0 };
                    for minute in from..60 {
                        if self.minutes & (1 << minute) != 0 {
                            let at = date.and_hms_opt(hour, minute, 0)?.and_utc();
                            return at.timestamp_nanos_opt();
                        }
                    }
                }
            }
            date = date.succ_opt()?;
        }
        None
    }
}

/// Checks a schedule and returns the next time it is due after `now` (`None` for manual-only jobs).
pub fn next_due(schedule: &control::Schedule, now: i64) -> Result<Option<i64>, String> {
    match (&schedule.every, &schedule.cron) {
        (Some(_), Some(_)) => Err("give either every or cron, not both".into()),
        (Some(every), None) => {
            let step =
                control::duration(every).ok_or("every must be a duration such as 15m, 6h or 1d")?;
            if step < MINUTE {
                return Err("every must be at least 1m".into());
            }
            Ok(Some(now + step))
        }
        (None, Some(cron)) => Cron::parse(cron)
            .ok_or_else(|| {
                "cron must have five valid fields: minute hour day month weekday (UTC)".to_owned()
            })?
            .next_after(now)
            .map(Some)
            .ok_or_else(|| "the cron expression never matches".into()),
        (None, None) => Ok(None),
    }
}

/// The next `count` times a schedule is due after `from`, each computed from the previous one with [`next_due`], as
/// the scheduler does after a run. Fewer when a cron expression stops matching within its search window.
pub fn upcoming(schedule: &control::Schedule, from: i64, count: usize) -> Result<Vec<i64>, String> {
    // Nothing is reserved from `count`: the callers bound it (the preview endpoint allows 1 to 20), and the vector
    // grows as it fills, so no caller can make it allocate up front.
    let mut out = Vec::new();
    let mut at = from;
    while out.len() < count {
        match next_due(schedule, at) {
            Ok(Some(next)) => {
                out.push(next);
                at = next;
            }
            Ok(None) => return Err("give cron or every".into()),
            Err(error) if out.is_empty() => return Err(error),
            Err(_) => break,
        }
    }
    Ok(out)
}

pub struct Engine {
    running: Mutex<HashMap<String, Arc<AtomicBool>>>,
    runs: Option<PathBuf>,
    pub wake: Notify,
    pub succeeded: AtomicU64,
    pub failed: AtomicU64,
    pub interrupted: AtomicU64,
    /// (time, records stored in all open namespaces): the ingest rate shown by the console.
    samples: Mutex<VecDeque<(Instant, u64)>>,
}

impl Engine {
    pub fn new(data: Option<&std::path::Path>) -> Self {
        Self {
            running: Mutex::default(),
            runs: data.map(|data| data.join("ops").join("runs.jsonl")),
            wake: Notify::new(),
            succeeded: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            interrupted: AtomicU64::new(0),
            samples: Mutex::default(),
        }
    }

    pub fn wake(&self) {
        self.wake.notify_one();
    }

    pub fn running(&self) -> Vec<String> {
        self.running
            .lock()
            .expect("running jobs")
            .keys()
            .cloned()
            .collect()
    }

    pub fn is_running(&self, job: &str) -> bool {
        self.running.lock().expect("running jobs").contains_key(job)
    }

    /// Asks a running job to stop before its next namespace. Returns false when it is not running.
    pub fn cancel(&self, job: &str) -> bool {
        self.running
            .lock()
            .expect("running jobs")
            .get(job)
            .inspect(|flag| flag.store(true, Ordering::Release))
            .is_some()
    }

    fn record(&self, entry: Value) {
        let Some(path) = &self.runs else { return };
        let result = (|| {
            fs::create_dir_all(path.parent().unwrap())?;
            let mut file = OpenOptions::new().create(true).append(true).open(path)?;
            let text = serde_json::to_string(&entry)?;
            writeln!(file, "{:08x} {text}", crc32fast::hash(text.as_bytes()))?;
            file.sync_data()
        })();
        if let Err(error) = result {
            eprintln!("operations history: {error}");
        }
    }

    /// The newest `limit` history entries, newest first, optionally for one job.
    /// The newest `limit` entries, newest first; with `before` (an entry's `time`), only entries older than it.
    pub fn history(
        &self,
        job: Option<&str>,
        before: Option<&str>,
        limit: usize,
    ) -> std::io::Result<Vec<Value>> {
        let Some(path) = &self.runs else {
            return Ok(Vec::new());
        };
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        Ok(text
            .lines()
            .rev()
            .filter_map(|line| {
                let (crc, body) = line.split_once(' ')?;
                (u32::from_str_radix(crc, 16).ok() == Some(crc32fast::hash(body.as_bytes())))
                    .then(|| serde_json::from_str::<Value>(body).ok())
                    .flatten()
            })
            .filter(|entry| job.is_none_or(|job| entry["job"] == job))
            // Times are written with a fixed width (`time_text`), so they compare as text.
            .filter(|entry| {
                before.is_none_or(|before| entry["time"].as_str().is_some_and(|t| t < before))
            })
            .take(limit)
            .collect())
    }

    /// Records per second over the last minute, from the samples taken by the scheduler loop.
    pub fn ingest_rate(&self) -> Option<f64> {
        let samples = self.samples.lock().expect("ingest samples");
        let (first, last) = (samples.front()?, samples.back()?);
        let seconds = last.0.duration_since(first.0).as_secs_f64();
        (seconds >= 1.0).then(|| last.1.saturating_sub(first.1) as f64 / seconds)
    }

    fn sample(&self, total: u64) {
        let mut samples = self.samples.lock().expect("ingest samples");
        let now = Instant::now();
        samples.push_back((now, total));
        while samples.len() > 2 && now.duration_since(samples[0].0) > Duration::from_secs(60) {
            samples.pop_front();
        }
    }
}

/// Marks runs left `running` by a stopped server as interrupted and schedules their retry.
pub fn recover(server: &Server) -> std::io::Result<()> {
    let now = now_nanos();
    let mut interrupted = Vec::new();
    server.control.update(|state| {
        for job in state.jobs.values_mut() {
            if let Some(run) = job.status.running.take() {
                job.status.attempts += 1;
                job.status.last_run = Some(run.clone());
                job.status.last_outcome = Some("interrupted".into());
                job.status.last_finished = Some(now);
                job.status.next_due = if job.status.attempts <= job.max_retries {
                    Some(now)
                } else {
                    job.status.attempts = 0;
                    next_due(&job.schedule, now).ok().flatten()
                };
                interrupted.push((job.id.clone(), job.kind, run));
            }
        }
        Ok::<_, std::io::Error>(())
    })?;
    for (job, kind, run) in interrupted {
        server
            .operations
            .interrupted
            .fetch_add(1, Ordering::Relaxed);
        server.operations.record(json!({
            "time": time_text(now), "run": run, "job": job, "kind": kind.name(), "state": "interrupted",
            "message": "the server stopped during this run; it is retried",
        }));
    }
    Ok(())
}

/// The scheduler loop: samples counters, refreshes namespace sizes and starts due jobs.
pub async fn run(server: Arc<Server>) {
    let mut last_sizes = Instant::now() - Duration::from_secs(60);
    // Alerts are evaluated every 30 s (LATTICELOG_ALERT_INTERVAL seconds, for tests), starting right away.
    let alert_every = std::env::var("LATTICELOG_ALERT_INTERVAL")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|seconds| *seconds >= 1)
        .map_or(Duration::from_secs(30), Duration::from_secs);
    let mut last_alerts: Option<Instant> = None;
    // Whether each open namespace has failed, as last seen: a writer busy with a batch keeps its previous state.
    let mut failed: HashMap<String, bool> = HashMap::new();
    loop {
        let refresh_sizes = last_sizes.elapsed() >= Duration::from_secs(5);
        if refresh_sizes {
            last_sizes = Instant::now();
        }
        let state = server.clone();
        let mut seen = std::mem::take(&mut failed);
        failed = spawn_blocking(move || {
            let stores: Vec<_> = state
                .stores
                .read()
                .expect("namespace registry")
                .values()
                .cloned()
                .collect();
            let mut total = 0u64;
            let mut hot_bytes = 0u64;
            let mut current = HashMap::with_capacity(stores.len());
            for ns in &stores {
                let mut is_failed = seen.remove(&ns.name).unwrap_or(false);
                if let Ok(writer) = ns.writer.try_lock() {
                    total += writer.status()["records_stored"]
                        .as_u64()
                        .unwrap_or_default();
                    is_failed = writer.failed();
                }
                if refresh_sizes {
                    ns.refresh_size();
                }
                hot_bytes += ns.size.load(Ordering::Relaxed);
                current.insert(ns.name.clone(), is_failed);
            }
            state.operations.sample(total);
            state.insight.observe(super::insight::Sample {
                at: Instant::now(),
                wall: now_nanos(),
                accepted: state.insight.accepted.load(Ordering::Relaxed),
                rejected: state.insight.rejected.total(),
                hot_bytes,
                disk_free: fs2::available_space(&state.data).ok(),
                failed_namespaces: current.values().filter(|failed| **failed).count() as u64,
                process: super::process::usage(),
            });
            current
        })
        .await
        .unwrap_or_default();
        if last_alerts.is_none_or(|at| at.elapsed() >= alert_every) {
            last_alerts = Some(Instant::now());
            let state = server.clone();
            let _ = spawn_blocking(move || super::admin::evaluate_alerts(&state)).await;
        }
        start_due(&server);
        tokio::select! {
            () = server.operations.wake.notified() => {}
            () = tokio::time::sleep(Duration::from_secs(2)) => {}
        }
    }
}

fn start_due(server: &Arc<Server>) {
    let now = now_nanos();
    let (due, limit) = {
        let state = server.control.read();
        let due: Vec<Job> = state
            .jobs
            .values()
            .filter(|job| job.enabled && job.status.next_due.is_some_and(|at| at <= now))
            .filter(|job| super::ha::job_allowed(server, job.kind))
            .cloned()
            .collect();
        (due, state.settings.max_concurrent_jobs.max(1) as usize)
    };
    for job in due {
        let flag = {
            let mut running = server.operations.running.lock().expect("running jobs");
            if running.len() >= limit || running.contains_key(&job.id) {
                continue;
            }
            let flag = Arc::new(AtomicBool::new(false));
            running.insert(job.id.clone(), flag.clone());
            flag
        };
        let run = format!("{now}-{}", hex(&new_key().unwrap_or_default()[..4]));
        let marked = server.control.update(|state| {
            let Some(current) = state.jobs.get_mut(&job.id) else {
                return Ok(false);
            };
            current.status.running = Some(run.clone());
            Ok::<_, std::io::Error>(true)
        });
        if !matches!(marked, Ok(true)) {
            server
                .operations
                .running
                .lock()
                .expect("running jobs")
                .remove(&job.id);
            continue;
        }
        server.operations.record(json!({
            "time": time_text(now), "run": run, "job": job.id, "kind": job.kind.name(),
            "namespace": job.namespace, "state": "started", "attempt": job.status.attempts + 1,
        }));
        let server = server.clone();
        tokio::spawn(async move {
            let started = Instant::now();
            let state = server.clone();
            let task = job.clone();
            let outcome = spawn_blocking(move || execute(&state, &task, &flag))
                .await
                .unwrap_or_else(|error| {
                    Err(json!({"error": "job_panicked", "message": error.to_string()}))
                });
            finish(&server, &job, &run, started.elapsed(), outcome);
        });
    }
}

fn finish(server: &Server, job: &Job, run: &str, took: Duration, outcome: Result<Value, Value>) {
    let now = now_nanos();
    let ok = outcome.is_ok();
    let cancelled = outcome
        .as_ref()
        .is_err_and(|error| error["error"] == "cancelled");
    let label = if ok {
        "succeeded"
    } else if cancelled {
        "cancelled"
    } else {
        "failed"
    };
    let mut retry_at = None;
    let _ = server.control.update(|state| {
        if let Some(current) = state.jobs.get_mut(&job.id) {
            current.status.running = None;
            current.status.last_run = Some(run.into());
            current.status.last_outcome = Some(label.into());
            current.status.last_finished = Some(now);
            if ok || cancelled {
                current.status.attempts = 0;
                current.status.next_due = next_due(&current.schedule, now).ok().flatten();
            } else {
                current.status.attempts += 1;
                if current.status.attempts <= current.max_retries {
                    let backoff = 30i64 << (current.status.attempts - 1).min(7);
                    let at = now + backoff.min(3600) * 1_000_000_000;
                    current.status.next_due = Some(at);
                    retry_at = Some(at);
                } else {
                    current.status.attempts = 0;
                    current.status.next_due = next_due(&current.schedule, now).ok().flatten();
                }
            }
        }
        Ok::<_, std::io::Error>(())
    });
    server
        .operations
        .running
        .lock()
        .expect("running jobs")
        .remove(&job.id);
    if ok {
        server.operations.succeeded.fetch_add(1, Ordering::Relaxed);
    } else if !cancelled {
        server.operations.failed.fetch_add(1, Ordering::Relaxed);
        eprintln!("operations: job {} ({}) failed", job.id, job.kind.name());
    }
    let (result, error) = match outcome {
        Ok(result) => (result, Value::Null),
        Err(error) => (Value::Null, error),
    };
    server.operations.record(json!({
        "time": time_text(now), "run": run, "job": job.id, "kind": job.kind.name(), "namespace": job.namespace,
        "state": label, "seconds": took.as_secs_f64(), "result": result, "error": error,
        "retry_at": retry_at.map(time_text),
    }));
}

/// The namespaces a job covers: its own, or every existing one inside the creator's scope for `*`.
fn targets(server: &Server, job: &Job) -> Result<Vec<String>, Value> {
    if job.namespace != "*" {
        return Ok(vec![job.namespace.clone()]);
    }
    let names = server
        .list_all()
        .map_err(|error| json!({"error": "storage_error", "message": error.to_string()}))?;
    Ok(names
        .into_iter()
        .filter(|name| job.scope.iter().any(|scope| scope == "*" || scope == name))
        .collect())
}

fn error_value(error: ApiError) -> Value {
    error.1
}

/// A job acts with its creator's authority. When the creator is a managed token that was revoked or expired (and
/// not rotated into a token still valid), the job stops running. Tokens of the tokens file are the operator's own.
fn creator_check(server: &Server, job: &Job) -> Result<(), Value> {
    let state = server.control.read();
    let now = super::now_nanos();
    let mut id = job.created_by.as_str();
    for _ in 0..=state.tokens.len() {
        let Some(token) = state.tokens.iter().find(|token| token.id == id) else {
            return Ok(()); // not a managed token
        };
        let ended =
            token.revoked.is_some_and(|at| at <= now) || token.expires.is_some_and(|at| at <= now);
        if !ended {
            return Ok(());
        }
        match state
            .tokens
            .iter()
            .find(|next| next.rotated_from.as_deref() == Some(id))
        {
            Some(next) => id = &next.id,
            None => break,
        }
    }
    Err(json!({
        "error": "creator_revoked",
        "message": format!("token {} that created this job was revoked or has expired; recreate the job with a valid token", job.created_by),
    }))
}

fn execute(server: &Server, job: &Job, cancel: &AtomicBool) -> Result<Value, Value> {
    creator_check(server, job)?;
    if job.kind == JobKind::PurgeTrash {
        return super::admin::purge_expired(server, &job.scope).map_err(error_value);
    }
    let mut results = Vec::new();
    let mut failures = 0;
    for ns in targets(server, job)? {
        if cancel.load(Ordering::Acquire) {
            return Err(
                json!({"error": "cancelled", "message": "cancelled before this namespace", "namespace": ns, "done": results}),
            );
        }
        let result = match job.kind {
            JobKind::Retention => retention(
                server,
                &ns,
                None,
                job.options["dry_run"].as_bool().unwrap_or(false),
            ),
            JobKind::Verify => verify(server, &ns),
            JobKind::Backup => {
                let keep = job.options["keep"].as_u64().map(|keep| keep as usize);
                with_admin_lock(server, &ns, |_| backups::create(server, &ns, keep))
            }
            JobKind::VerifyBackups => {
                verify_backups(server, &ns, job.options["deep"].as_bool().unwrap_or(false))
            }
            JobKind::RestoreTest => backups::restore_test(
                server,
                &ns,
                job.options["source"].as_str() == Some("remote"),
            ),
            JobKind::Compact => compact(
                server,
                &ns,
                job.options["policy"].as_str(),
                job.options["target_mb"].as_u64(),
            ),
            JobKind::Tiering => super::tiers::run(
                server,
                &ns,
                job.options["dry_run"].as_bool().unwrap_or(false),
            ),
            JobKind::PurgeTrash => unreachable!(),
        };
        match result {
            Ok(value) => results.push(value),
            Err(error) => {
                // "Nothing to do" is not a failure of a scheduled job.
                if matches!(
                    error.1["error"].as_str(),
                    Some("compaction_refused" | "retention_skipped" | "legal_hold" | "no_tiering")
                ) {
                    results.push(json!({"namespace": ns, "skipped": error.1["message"]}));
                } else {
                    failures += 1;
                    results.push(json!({"namespace": ns, "error": error.1}));
                }
            }
        }
    }
    if failures > 0 {
        Err(
            json!({"error": "job_failed", "message": format!("{failures} namespace(s) failed"), "namespaces": results}),
        )
    } else {
        Ok(json!({"namespaces": results}))
    }
}

pub fn with_admin_lock<T>(
    server: &Server,
    ns: &str,
    work: impl FnOnce(&super::Namespace) -> ApiResult<T>,
) -> ApiResult<T> {
    let namespace = server.open(ns, false)?;
    let _admin = namespace.admin.lock().expect("admin operation");
    work(&namespace)
}

/// The retention policy that applies to a namespace: its own, else the server default.
pub fn effective_retention(server: &Server, ns: &str) -> (Option<Retention>, bool) {
    let state = server.control.read();
    let config = state.namespaces.get(ns);
    let hold = config.is_some_and(|config| config.legal_hold);
    let policy = config
        .and_then(|config| config.retention.clone())
        .or_else(|| state.settings.default_retention.clone());
    (policy, hold)
}

/// Applies retention to one namespace with an explicit policy or the configured one. Refused under legal hold.
pub fn retention(
    server: &Server,
    ns: &str,
    explicit: Option<Retention>,
    dry_run: bool,
) -> ApiResult<Value> {
    let (configured, hold) = effective_retention(server, ns);
    if hold {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "legal_hold",
            "the namespace is under legal hold; nothing is deleted until the hold is lifted",
        ));
    }
    let explicit_given = explicit.is_some();
    let Some(policy) = explicit.or(configured) else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "retention_skipped",
            "no retention policy applies",
        ));
    };
    let now = now_nanos();
    let holds = server
        .control
        .read()
        .namespaces
        .get(ns)
        .map(|config| config.holds.clone())
        .unwrap_or_default();
    if !policy.rules.is_empty() || !holds.is_empty() {
        if policy.max_age.is_none() && policy.max_mb.is_none() && policy.rules.is_empty() {
            return Err(ApiError::invalid(
                "a retention policy needs max_age, max_mb or rules",
            ));
        }
        return with_admin_lock(server, ns, |namespace| {
            let mut result =
                super::retention::apply(server, ns, namespace, &policy, &holds, dry_run, now)?;
            result["namespace"] = json!(ns);
            result["policy"] = json!(policy);
            result["policy_source"] = json!(if explicit_given {
                "request"
            } else {
                "configured"
            });
            result["record_holds"] = json!(holds.len());
            namespace.refresh_size();
            Ok(result)
        });
    }
    let cutoff = match &policy.max_age {
        Some(age) => Some(
            now - control::duration(age)
                .ok_or_else(|| ApiError::invalid("max_age must be a duration such as 30d"))?,
        ),
        None => None,
    };
    let max_bytes = policy
        .max_mb
        .map(|n| n.clamp(1, i32::MAX as u64) * 1024 * 1024);
    if cutoff.is_none() && max_bytes.is_none() {
        return Err(ApiError::invalid(
            "a retention policy needs max_age and/or max_mb",
        ));
    }
    let reason = policy
        .max_age
        .as_ref()
        .map_or_else(String::new, |age| format!("max_age {age}"));
    with_admin_lock(server, ns, |namespace| {
        let mut archived = None;
        if policy.archive && !dry_run {
            let archive = server.archive_dir.clone().ok_or_else(|| {
                ApiError::new(
                    StatusCode::CONFLICT,
                    "archive_not_configured",
                    "start the server with an archive directory",
                )
            })?;
            let snapshot = namespace.snapshot();
            let plan = super::store::plan_retention(&snapshot, cutoff, &reason, max_bytes)
                .map_err(ApiError::storage)?;
            let segments: Vec<_> = plan
                .into_iter()
                .map(|(segment, _)| segment.clone())
                .collect();
            archived = Some(
                backups::archive_segments(
                    &archive,
                    ns,
                    &server.store_path(ns),
                    &segments,
                    server.keys.as_deref(),
                    server.remote.as_deref(),
                )
                .map_err(ApiError::storage)?,
            );
        }
        let mut result = namespace
            .writer
            .lock()
            .expect("writer lock")
            .retention_limited(cutoff, &reason, max_bytes, dry_run, archived.as_ref())
            .map_err(ApiError::storage)?;
        result["namespace"] = json!(ns);
        result["policy"] = json!(policy);
        result["policy_source"] = json!(if explicit_given {
            "request"
        } else {
            "configured"
        });
        result["archived"] = json!(archived.map(|ids| ids.len()));
        namespace.refresh_size();
        Ok(result)
    })
}

pub fn verify(server: &Server, ns: &str) -> ApiResult<Value> {
    let namespace = server.open(ns, false)?;
    let (records, issues) = super::store::verify_snapshot(&namespace.snapshot());
    let ok = issues.is_empty();
    let result = json!({"namespace": ns, "ok": ok, "records": records, "issues": issues});
    if ok {
        Ok(result)
    } else {
        Err(ApiError(
            StatusCode::CONFLICT,
            json!({"error": "integrity_issues", "message": "verification found issues", "detail": result}),
            None,
        ))
    }
}

/// Verifies every local backup of `ns` and, with a remote target, every remote one (object sizes; with `deep`, a
/// download of every object to compare its SHA-256).
fn verify_backups(server: &Server, ns: &str, deep: bool) -> ApiResult<Value> {
    let root = backups::root(server)?;
    let mut checked = Vec::new();
    let mut bad = 0;
    for (name, path, _) in backups::list(&root, ns).map_err(ApiError::storage)? {
        let result = backups::verify(&path, server.keys.as_deref(), &server.work_dir())
            .map_err(ApiError::storage)?;
        bad += usize::from(!result["ok"].as_bool().unwrap_or(false));
        checked.push(json!({"backup": name, "ok": result["ok"], "records": result["records"], "issues": result["issues"]}));
    }
    let mut remote_checked = Vec::new();
    if let Some(target) = server.remote.as_deref() {
        let names = super::remote::list(target, ns).map_err(super::remote::remote_error)?;
        for name in names {
            let result = super::remote::verify(target, ns, &name, deep)
                .map_err(super::remote::remote_error)?;
            bad += usize::from(!result["ok"].as_bool().unwrap_or(false));
            remote_checked.push(result);
        }
    }
    let result = json!({"namespace": ns, "backups": checked, "remote_backups": remote_checked});
    if bad == 0 {
        Ok(result)
    } else {
        Err(ApiError(
            StatusCode::CONFLICT,
            json!({"error": "backup_invalid", "message": format!("{bad} backup(s) failed verification"), "detail": result}),
            None,
        ))
    }
}

pub fn compact(
    server: &Server,
    ns: &str,
    policy: Option<&str>,
    target_mb: Option<u64>,
) -> ApiResult<Value> {
    let compression = match policy {
        None | Some("balanced") => Compression::default(),
        Some("fast") => Compression::fast(),
        Some("compact") => Compression::best(),
        _ => {
            return Err(ApiError::invalid(
                "policy must be fast, balanced or compact",
            ));
        }
    };
    let target = target_mb.unwrap_or(256).clamp(1, 4096) * 1024 * 1024;
    with_admin_lock(server, ns, |namespace| {
        let snapshot = namespace.snapshot();
        let pending =
            super::store::plan_compaction(&snapshot, target).map_err(ApiError::storage)?;
        if pending.is_empty() {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "compaction_refused",
                "no adjacent sealed segments fit the target",
            ));
        }
        let mut results = Vec::new();
        for parts in pending {
            results.push(super::ops::rewrite(
                namespace,
                parts,
                None,
                compression,
                "compaction_refused",
            )?);
        }
        namespace.refresh_size();
        Ok(json!({"namespace": ns, "compactions": results}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> i64 {
        DateTime::parse_from_rfc3339(text)
            .unwrap()
            .timestamp_nanos_opt()
            .unwrap()
    }

    #[test]
    fn cron_finds_the_next_minute() {
        let daily = Cron::parse("30 2 * * *").unwrap();
        assert_eq!(
            daily.next_after(at("2026-12-08T01:00:00Z")),
            Some(at("2026-12-08T02:30:00Z"))
        );
        assert_eq!(
            daily.next_after(at("2026-12-08T02:30:00Z")),
            Some(at("2026-12-09T02:30:00Z"))
        );
        let quarter = Cron::parse("*/15 * * * *").unwrap();
        assert_eq!(
            quarter.next_after(at("2026-12-08T10:07:12Z")),
            Some(at("2026-12-08T10:15:00Z"))
        );
        // Sundays at 03:00 (2026-12-13 is a Sunday), also written as 7.
        for text in ["0 3 * * 0", "0 3 * * 7", "0 3 * * sun"] {
            if let Some(cron) = Cron::parse(text) {
                assert_eq!(
                    cron.next_after(at("2026-12-08T00:00:00Z")),
                    Some(at("2026-12-13T03:00:00Z")),
                    "{text}"
                );
            } else {
                assert_eq!(text, "0 3 * * sun", "names are not supported, numbers are");
            }
        }
        // Day of month or weekday when both are restricted: the 1st or any Monday.
        let either = Cron::parse("0 0 1 * 1").unwrap();
        assert_eq!(
            either.next_after(at("2026-12-08T00:00:00Z")),
            Some(at("2026-12-14T00:00:00Z"))
        );
        let leap = Cron::parse("0 0 29 2 *").unwrap();
        assert_eq!(
            leap.next_after(at("2026-12-08T00:00:00Z")),
            Some(at("2028-02-29T00:00:00Z"))
        );
        for invalid in [
            "",
            "* * * *",
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "* * * 13 *",
            "*/0 * * * *",
            "5-1 * * * *",
        ] {
            assert!(Cron::parse(invalid).is_none(), "{invalid}");
        }
        assert!(
            Cron::parse("0 0 31 2 *").unwrap().next_after(0).is_none(),
            "February 31st never comes"
        );
    }

    #[test]
    fn schedules_are_validated() {
        let every = |text: &str| control::Schedule {
            every: Some(text.into()),
            cron: None,
        };
        assert_eq!(next_due(&every("15m"), 0), Ok(Some(15 * MINUTE)));
        assert!(next_due(&every("30s"), 0).is_err());
        assert!(
            next_due(
                &control::Schedule {
                    every: Some("1h".into()),
                    cron: Some("* * * * *".into())
                },
                0
            )
            .is_err()
        );
        assert_eq!(next_due(&control::Schedule::default(), 0), Ok(None));
    }

    #[test]
    fn previews_follow_the_scheduler() {
        let cron = control::Schedule {
            every: None,
            cron: Some("30 2 * * *".into()),
        };
        let from = at("2026-12-08T03:00:00Z");
        let next = upcoming(&cron, from, 3).unwrap();
        assert_eq!(
            next,
            vec![
                at("2026-12-09T02:30:00Z"),
                at("2026-12-10T02:30:00Z"),
                at("2026-12-11T02:30:00Z")
            ]
        );
        assert_eq!(next[0], next_due(&cron, from).unwrap().unwrap());
        let every = control::Schedule {
            every: Some("6h".into()),
            cron: None,
        };
        assert_eq!(
            upcoming(&every, from, 2).unwrap(),
            vec![at("2026-12-08T09:00:00Z"), at("2026-12-08T15:00:00Z")]
        );
        assert!(
            upcoming(
                &control::Schedule {
                    every: Some("30s".into()),
                    cron: None
                },
                from,
                1
            )
            .is_err()
        );
        assert!(upcoming(&control::Schedule::default(), from, 1).is_err());
        // February 29th: the first runs are found, then the five-year window ends without an error.
        let leap = control::Schedule {
            every: None,
            cron: Some("0 0 29 2 *".into()),
        };
        let runs = upcoming(&leap, from, 5).unwrap();
        assert_eq!(runs[0], at("2028-02-29T00:00:00Z"));
        assert!(!runs.is_empty() && runs.len() <= 5);
    }
}
