use super::{ApiError, ApiResult, Server, auth::ADMIN, now_nanos};
use axum::{
    Json,
    extract::{ConnectInfo, Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use flate2::Compression;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::{
    collections::HashMap,
    fmt::Write as _,
    fs::{self, OpenOptions},
    io::Write as _,
    net::IpAddr,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, SyncSender},
    },
    time::{Duration, Instant},
};
use tokio::task::spawn_blocking;

struct Failures {
    start: Instant,
    count: usize,
}

#[derive(Default)]
pub struct Brake(Mutex<HashMap<IpAddr, Failures>>);

impl Brake {
    fn retry_after(&self, address: IpAddr) -> Option<u64> {
        let mut held = self.0.lock().expect("authentication limiter");
        held.retain(|_, period| period.start.elapsed() < Duration::from_secs(60));
        let period = held.get(&address)?;
        (period.count >= 20).then(|| {
            60u64
                .saturating_sub(period.start.elapsed().as_secs())
                .max(1)
        })
    }

    fn failed(&self, address: IpAddr) {
        self.0
            .lock()
            .expect("authentication limiter")
            .entry(address)
            .or_insert_with(|| Failures {
                start: Instant::now(),
                count: 0,
            })
            .count += 1;
    }
}

pub struct Audit {
    root: Option<std::path::PathBuf>,
    queue: Option<SyncSender<Value>>,
    dropped: Arc<AtomicU64>,
    writer: Option<std::thread::JoinHandle<()>>,
}

impl Audit {
    pub fn disabled() -> Self {
        Self {
            root: None,
            queue: None,
            dropped: Arc::default(),
            writer: None,
        }
    }

    pub fn open(data: &Path) -> std::io::Result<Self> {
        let root = data.join("audit");
        fs::create_dir_all(&root)?;
        let reader_root = root.clone();
        let (tx, rx) = mpsc::sync_channel::<Value>(1024);
        let dropped = Arc::new(AtomicU64::new(0));
        let failures = dropped.clone();
        let writer = std::thread::Builder::new()
            .name("audit".into())
            .spawn(move || {
                for event in rx {
                    let stamp = event["time"].as_str().unwrap_or("0000-00-00");
                    let date = stamp[..10].replace('-', "");
                    let result = (|| {
                        let mut file = OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(root.join(format!("audit-{date}.jsonl")))?;
                        let json = serde_json::to_string(&event)?;
                        writeln!(file, "{:08x} {json}", crc32fast::hash(json.as_bytes()))
                    })();
                    if result.is_err() {
                        failures.fetch_add(1, Ordering::Relaxed);
                    }
                }
            })?;
        Ok(Self {
            root: Some(reader_root),
            queue: Some(tx),
            dropped,
            writer: Some(writer),
        })
    }

    /// Records an administrative action: who did what to which target. Secrets never reach this record.
    pub fn action(
        &self,
        actor: &super::auth::Token,
        action: &str,
        target: &str,
        namespace: Option<&str>,
        detail: Value,
    ) {
        self.push(json!({
            "time": super::time_text(now_nanos()), "action": action, "actor": actor.id,
            "target": target, "namespace": namespace, "detail": detail,
        }));
    }

    /// The newest `limit` entries that pass `keep`, newest first. Entries whose checksum does not match are reported
    /// as tampered instead of being shown as genuine.
    pub fn recent(
        &self,
        limit: usize,
        keep: impl Fn(&Value) -> bool,
    ) -> std::io::Result<Vec<Value>> {
        let Some(root) = &self.root else {
            return Ok(Vec::new());
        };
        let mut files: Vec<_> = fs::read_dir(root)?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
            .collect();
        files.sort();
        let mut out = Vec::new();
        for file in files.iter().rev() {
            let text = fs::read_to_string(file)?;
            for line in text.lines().rev() {
                let Some((crc, body)) = line.split_once(' ') else {
                    continue;
                };
                let event = if u32::from_str_radix(crc, 16).ok()
                    == Some(crc32fast::hash(body.as_bytes()))
                {
                    serde_json::from_str(body).unwrap_or_else(|_| json!({"tampered": true}))
                } else {
                    json!({"tampered": true, "file": file.file_name().map(|n| n.to_string_lossy().into_owned())})
                };
                if event.get("tampered").is_some() || keep(&event) {
                    out.push(event);
                    if out.len() >= limit {
                        return Ok(out);
                    }
                }
            }
        }
        Ok(out)
    }

    fn push(&self, event: Value) {
        if let Some(queue) = &self.queue
            && queue.try_send(event).is_err()
        {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

impl Drop for Audit {
    fn drop(&mut self) {
        self.queue.take();
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

pub async fn middleware(
    State(server): State<Arc<Server>>,
    request: Request,
    next: Next,
) -> Response {
    let address = request
        .extensions()
        .get::<ConnectInfo<super::transport::Peer>>()
        .map(|c| c.0.0.ip());
    let uri = request.uri().clone();
    let method = request.method().clone();
    let mut response = if let Some(retry) = address.and_then(|ip| server.brake.retry_after(ip)) {
        ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "auth_rate_limited",
            "too many failed authentications",
        )
        .retry_after(retry)
        .into_response()
    } else if let Some(refused) = super::ha::admin_allowed(&server, &method, uri.path()) {
        refused.into_response()
    } else {
        next.run(request).await
    };
    if response.status() == StatusCode::UNAUTHORIZED
        && let Some(ip) = address
    {
        server.brake.failed(ip);
    }
    if server.audit.queue.is_some()
        && (response.status() == StatusCode::UNAUTHORIZED
            || uri.path().starts_with("/v1/admin/")
            || method == axum::http::Method::GET
                && uri.path().starts_with("/v1/")
                && uri.path() != "/v1/health")
    {
        server.audit.push(json!({
            "time": super::time_text(now_nanos()), "path": uri.path(), "method": method.as_str(),
            "status": response.status().as_u16(), "remote": address.map(|v| v.to_string()),
        }));
    }
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

fn asset(content_type: &'static str, body: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CONTENT_SECURITY_POLICY, CONSOLE_POLICY),
            (header::X_FRAME_OPTIONS, "DENY"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

/// The web console, shared with the native per-user service.
pub(crate) const CONSOLE_HTML: &str = include_str!("../../ui/index.html");
pub(crate) const CONSOLE_SCRIPT: &str = include_str!("../../ui/app.js");
pub(crate) const CONSOLE_ADMIN: &str = include_str!("../../ui/admin.js");
pub(crate) const CONSOLE_STYLES: &str = include_str!("../../ui/app.css");
pub(crate) const CONSOLE_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'";

pub async fn html() -> Response {
    asset("text/html; charset=utf-8", CONSOLE_HTML)
}
pub async fn script() -> Response {
    asset("text/javascript; charset=utf-8", CONSOLE_SCRIPT)
}
pub async fn admin_script() -> Response {
    asset("text/javascript; charset=utf-8", CONSOLE_ADMIN)
}
pub async fn stylesheet() -> Response {
    asset("text/css; charset=utf-8", CONSOLE_STYLES)
}

pub async fn metrics(State(server): State<Arc<Server>>, headers: HeaderMap) -> ApiResult<Response> {
    if !server.metrics_anonymous
        && !server
            .auth
            .authenticate(&headers)
            .is_some_and(|token| token.scopes & ADMIN == ADMIN)
    {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "an administrator token is required",
        ));
    }
    let stores: Vec<_> = server
        .stores
        .read()
        .expect("namespace registry")
        .values()
        .cloned()
        .collect();
    let open_queries = server.max_readers - server.readers.available_permits();
    let dropped = server.audit.dropped();
    let replication = server.replication.json();
    let operations = [
        (
            "succeeded",
            server.operations.succeeded.load(Ordering::Relaxed),
        ),
        ("failed", server.operations.failed.load(Ordering::Relaxed)),
        (
            "interrupted",
            server.operations.interrupted.load(Ordering::Relaxed),
        ),
    ];
    let body = spawn_blocking(move || {
        let mut out = format!("# TYPE latticelog_queries_running gauge\nlatticelog_queries_running {open_queries}\n# TYPE latticelog_audit_events_dropped_total counter\nlatticelog_audit_events_dropped_total {dropped}\n");
        let namespaces: Vec<_> = stores.iter().map(|ns| {
            let store = ns.writer.lock().expect("writer lock");
            (&ns.name, store.status(), store.failed())
        }).collect();
        for (metric, kind, key) in [
            ("latticelog_store_last_sequence", "gauge", "last_sequence"),
            ("latticelog_ingest_records_stored_total", "counter", "records_stored"),
            ("latticelog_ingest_batches_stored_total", "counter", "batches_stored"),
            ("latticelog_ingest_batches_duplicate_total", "counter", "batches_duplicate"),
            ("latticelog_ingest_flushes_total", "counter", "flushes"),
            ("latticelog_ingest_queue_depth", "gauge", "queue_depth"),
            ("latticelog_ingest_producers", "gauge", "producers"),
            ("latticelog_ingest_failed", "gauge", "failure"),
        ] {
            writeln!(out, "# TYPE {metric} {kind}").unwrap();
            for (ns, row, failed) in &namespaces {
                let value = if key == "failure" { u64::from(*failed) } else {
                    row[key].as_u64().or_else(|| row[key].as_str()?.parse().ok()).unwrap_or_default()
                };
                writeln!(out, "{metric}{{namespace=\"{ns}\"}} {value}").unwrap();
            }
        }
        writeln!(out, "# TYPE latticelog_operations_runs_total counter").unwrap();
        for (outcome, value) in operations {
            writeln!(out, "latticelog_operations_runs_total{{outcome=\"{outcome}\"}} {value}").unwrap();
        }
        if !replication.is_empty() {
            writeln!(out, "# TYPE latticelog_replication_lag_records gauge").unwrap();
            for (namespace, value) in replication {
                let lag = value["lag_records"].as_u64().unwrap_or_default();
                writeln!(out, "latticelog_replication_lag_records{{namespace=\"{namespace}\"}} {lag}").unwrap();
            }
        }
        out
    }).await.map_err(ApiError::storage)?;
    Ok((
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
        .into_response())
}

#[derive(Deserialize)]
pub struct AdminQuery {
    ns: Option<String>,
}

#[derive(Deserialize)]
pub struct RetentionQuery {
    ns: Option<String>,
    max_age: Option<String>,
    max_mb: Option<u64>,
    dry_run: Option<bool>,
}

pub async fn retention(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(args): Query<RetentionQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let ns = token.namespace(args.ns.as_deref())?.to_owned();
    // Without max_age or max_mb, the namespace's configured policy (or the server default) applies.
    let explicit =
        (args.max_age.is_some() || args.max_mb.is_some()).then(|| super::control::Retention {
            max_age: args.max_age.clone(),
            max_mb: args.max_mb,
            archive: false,
        });
    if let Some(policy) = &explicit {
        super::admin::check_retention(policy)?;
    }
    let dry_run = args.dry_run.unwrap_or(false);
    let actor = token.clone();
    let result = spawn_blocking(move || {
        let result = super::operations::retention(&server, &ns, explicit, dry_run);
        if !dry_run && let Ok(value) = &result {
            server.audit.action(
                &actor,
                "retention.apply",
                &ns,
                Some(&ns),
                json!({"segments": value["segments"], "records": value["records"]}),
            );
        }
        result
    })
    .await
    .map_err(ApiError::storage)??;
    Ok(Json(result))
}

#[derive(Deserialize)]
pub struct CompactQuery {
    ns: Option<String>,
    policy: Option<String>,
    target_mb: Option<u64>,
}

pub async fn compact(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(args): Query<CompactQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let ns = token.namespace(args.ns.as_deref())?.to_owned();
    spawn_blocking(move || {
        super::operations::compact(&server, &ns, args.policy.as_deref(), args.target_mb).map(Json)
    })
    .await
    .map_err(ApiError::storage)?
}

#[derive(Deserialize)]
pub struct EraseQuery {
    ns: Option<String>,
    #[serde(rename = "where", default)]
    filter: String,
    dry_run: Option<bool>,
}

pub async fn erase(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(args): Query<EraseQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let ns = token.namespace(args.ns.as_deref())?.to_owned();
    let dry_run = args.dry_run.unwrap_or(false);
    spawn_blocking(move || {
        let predicate = super::query::Predicate::parse(&args.filter)
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, "invalid_query", error))?;
        if predicate.unfiltered() { return Err(ApiError::invalid("erase requires a filter narrower than TRUE")); }
        if !dry_run && server.control.read().namespaces.get(&ns).is_some_and(|config| config.legal_hold) {
            return Err(ApiError::new(StatusCode::CONFLICT, "legal_hold", "the namespace is under legal hold; lift it before erasing"));
        }
        let namespace = server.open(&ns, false)?;
        let _admin = namespace.admin.lock().expect("admin operation");
        if !dry_run { namespace.writer.lock().expect("writer lock").finish().map_err(ApiError::storage)?; }
        let snapshot = namespace.snapshot();
        let mut affected = Vec::new();
        let mut matched = 0u64;
        let mut total = 0u64;
        for segment in snapshot.segments.iter().filter(|segment| dry_run || segment.sealed) {
            total += segment.blocks.iter().filter(|block| block.kind == 3).map(|block| u64::from(block.count)).sum::<u64>();
            let count = super::store::count_matches(segment, &predicate)
                .map_err(|error| ApiError::new(StatusCode::CONFLICT, "erase_refused", error))?;
            if count > 0 {
                affected.push(segment.clone());
                matched += count;
            }
        }
        if matched > 0 && matched == total {
            return Err(ApiError::invalid("the filter matches every record; use retention instead"));
        }
        let mut rewritten = 0;
        if !dry_run {
            for segment in affected {
                rewrite(&namespace, vec![segment], Some(&predicate), Compression::default(), "erase_refused")?;
                rewritten += 1;
            }
        }
        Ok(Json(json!({
            "namespace": ns, "dry_run": dry_run, "filter": args.filter, "records": matched,
            "segments_rewritten": rewritten, "note": "copies outside this store (producer stores, exports, backups, replicas) are not affected",
        })))
    }).await.map_err(ApiError::storage)?
}

pub(super) fn rewrite(
    namespace: &super::Namespace,
    parts: Vec<Arc<super::store::Segment>>,
    erase: Option<&super::query::Predicate<'_>>,
    compression: Compression,
    error_code: &str,
) -> ApiResult<Value> {
    let plan = namespace
        .writer
        .lock()
        .expect("writer lock")
        .reserve_rewrite(parts)
        .map_err(ApiError::storage)?;
    let staged = match super::store::stage_rewrite(&plan, erase, compression) {
        Ok(staged) => staged,
        Err(error) => {
            namespace
                .writer
                .lock()
                .expect("writer lock")
                .abort_rewrite(&plan)
                .map_err(ApiError::storage)?;
            return Err(ApiError::new(StatusCode::CONFLICT, error_code, error));
        }
    };
    namespace
        .writer
        .lock()
        .expect("writer lock")
        .commit_rewrite(&plan, staged)
        .map_err(ApiError::storage)
}

pub async fn verify(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(query): Query<AdminQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let ns = token.namespace(query.ns.as_deref())?.to_owned();
    let permit = server.readers.clone().try_acquire_owned().map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "overloaded",
            "query slots are occupied",
        )
    })?;
    spawn_blocking(move || {
        let _permit = permit;
        let namespace = server.open(&ns, false)?;
        let (records, issues) = super::store::verify_snapshot(&namespace.snapshot());
        Ok(Json(
            json!({"namespace": ns, "ok": issues.is_empty(), "records": records, "issues": issues}),
        ))
    })
    .await
    .map_err(ApiError::storage)?
}
