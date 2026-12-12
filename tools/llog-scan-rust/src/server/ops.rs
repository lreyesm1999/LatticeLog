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

    /// Records an action the server took on its own (automatic failover).
    pub fn system(&self, action: &str, detail: Value) {
        self.push(json!({
            "time": super::time_text(now_nanos()), "action": action, "actor": "system",
            "target": "server", "namespace": null, "detail": detail,
        }));
    }

    /// The newest `limit` entries that pass `keep`, newest first, read from the daily files between `days` (inclusive
    /// `YYYYMMDD` bounds, oldest then newest; files outside are not read). Entries whose checksum does not match are
    /// returned as `{"tampered": true}` when `tampered` is set (they have no time or actor to filter on), otherwise
    /// only counted. Returns the entries and how many tampered lines were met.
    pub fn recent(
        &self,
        limit: usize,
        days: (Option<&str>, Option<&str>),
        tampered: bool,
        keep: impl Fn(&Value) -> bool,
    ) -> std::io::Result<(Vec<Value>, u64)> {
        let Some(root) = &self.root else {
            return Ok((Vec::new(), 0));
        };
        let mut files: Vec<_> = fs::read_dir(root)?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
            .filter(|path| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let day = name.trim_start_matches("audit-").trim_end_matches(".jsonl");
                days.0.is_none_or(|oldest| day >= oldest)
                    && days.1.is_none_or(|newest| day <= newest)
            })
            .collect();
        files.sort();
        let mut out = Vec::new();
        let mut damaged = 0;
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
                let keep = if event.get("tampered").is_some() {
                    damaged += 1;
                    tampered
                } else {
                    keep(&event)
                };
                if keep {
                    out.push(event);
                    if out.len() >= limit {
                        return Ok((out, damaged));
                    }
                }
            }
        }
        Ok((out, damaged))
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
        if uri.path() == "/v1/ingest" {
            server
                .insight
                .rejected
                .count(StatusCode::TOO_MANY_REQUESTS, "auth_rate_limited");
        }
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
/// English and Spanish text of the console, loaded before the other scripts.
pub(crate) const CONSOLE_I18N: &str = include_str!("../../ui/i18n.js");

const JS: &str = "text/javascript; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";

/// Every file of the console under `/ui/`: name, content type and body. The administration modules load only on a
/// server; the per-user service serves them too, and they stay idle there (no administrative API).
pub(crate) const CONSOLE_FILES: &[(&str, &str, &str)] = &[
    ("index.html", "text/html; charset=utf-8", CONSOLE_HTML),
    ("i18n.js", JS, CONSOLE_I18N),
    ("app.js", JS, include_str!("../../ui/app.js")),
    ("admin.js", JS, include_str!("../../ui/admin.js")),
    (
        "admin-system.js",
        JS,
        include_str!("../../ui/admin-system.js"),
    ),
    ("admin-data.js", JS, include_str!("../../ui/admin-data.js")),
    (
        "admin-protect.js",
        JS,
        include_str!("../../ui/admin-protect.js"),
    ),
    ("admin-ops.js", JS, include_str!("../../ui/admin-ops.js")),
    ("app.css", CSS, include_str!("../../ui/app.css")),
    ("admin.css", CSS, include_str!("../../ui/admin.css")),
];

/// A console file by name.
pub(crate) fn console_file(name: &str) -> Option<(&'static str, &'static str)> {
    CONSOLE_FILES
        .iter()
        .find(|(file, ..)| *file == name)
        .map(|(_, kind, body)| (*kind, *body))
}
pub(crate) const CONSOLE_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'";

pub async fn html() -> Response {
    console("index.html")
}

pub async fn ui_file(axum::extract::Path(name): axum::extract::Path<String>) -> Response {
    console(&name)
}

/// A console file. A debug build started with `LATTICELOG_CONSOLE_DIR` reads it from that directory instead, so the
/// console can be changed without rebuilding; release builds always serve the copy compiled in.
fn console(name: &str) -> Response {
    let Some((kind, body)) = console_file(name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("LATTICELOG_CONSOLE_DIR")
        && let Ok(text) = std::fs::read_to_string(std::path::Path::new(&dir).join(name))
    {
        let mut response = asset(kind, "");
        *response.body_mut() = axum::body::Body::from(text);
        return response;
    }
    asset(kind, body)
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
            rules: Vec::new(),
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
pub struct HistoryQuery {
    ns: Option<String>,
    limit: Option<usize>,
}

/// What retention by record class removed from a namespace, newest first.
pub async fn retention_history(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(args): Query<HistoryQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let ns = token.namespace(args.ns.as_deref())?.to_owned();
    let limit = args.limit.unwrap_or(100).clamp(1, 1000);
    let dir = server.store_path(&ns);
    let entries = spawn_blocking(move || super::store::retention_history(&dir, limit))
        .await
        .map_err(ApiError::storage)?;
    Ok(Json(json!({"namespace": ns, "entries": entries})))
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
        let value =
            super::operations::compact(&server, &ns, args.policy.as_deref(), args.target_mb)?;
        server.audit.action(
            &token,
            "namespace.compact",
            &ns,
            Some(&ns),
            json!({"policy": args.policy, "target_mb": args.target_mb}),
        );
        Ok(Json(value))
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
        let holds = server.control.read().namespaces.get(&ns).map(|config| config.holds.clone()).unwrap_or_default();
        let held = super::retention::held_matches(&holds, &predicate, &affected).map_err(ApiError::storage)?;
        if held > 0 {
            return Err(ApiError::new(StatusCode::CONFLICT, "records_held",
                format!("{held} of the matching records are under a legal hold; lift it or narrow the filter")));
        }
        let mut rewritten = 0;
        if !dry_run {
            for segment in affected {
                let erase = |block: &super::wire::Block<'_>, row: &super::wire::Row<'_>, source: &super::store::Segment| {
                    predicate.matches(block, row, &source.schemas, &source.contexts)
                };
                rewrite(&namespace, vec![segment], Some(&erase), Compression::default(), "erase_refused")?;
                rewritten += 1;
            }
        }
        if !dry_run {
            // the filter is recorded: it says what was erased, and erasing is irreversible
            server.audit.action(&token, "namespace.erase", &ns, Some(&ns),
                json!({"filter": args.filter, "records": matched, "segments_rewritten": rewritten}));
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
    erase: Option<super::store::DropFilter<'_>>,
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

#[cfg(test)]
mod console_text {
    //! Every text of the console has its Spanish translation (in `ui/i18n.js` or in a module's `I18N.add({...})`),
    //! and the catalogs hold nothing else.
    use super::{CONSOLE_FILES, CONSOLE_HTML};
    use std::collections::BTreeSet;

    /// Shown the same in every language: names, commands and examples.
    const SAME_IN_EVERY_LANGUAGE: &[&str] = &[
        "LatticeLog",
        "llog ui",
        "\"connection refused\"",
        "Debug+",
        "Info+",
        "Warn+",
        "Esc",
        "latticelog-server setup-code",
        "docker exec latticelog latticelog-server setup-code",
        "XXXXX-XXXXX-XXXXX-XXXXX-XXXXX",
    ];

    /// The JavaScript string literal starting at `at` (a double quote): its text and the index after it.
    fn literal(source: &str, at: usize) -> Option<(String, usize)> {
        let bytes = source.as_bytes();
        if bytes.get(at) != Some(&b'"') {
            return None;
        }
        let mut text = String::new();
        let mut chars = source[at + 1..].char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => return Some((text, at + 1 + i + 1)),
                '\\' => match chars.next()?.1 {
                    'n' => text.push('\n'),
                    other => text.push(other),
                },
                other => text.push(other),
            }
        }
        None
    }

    fn skip_space(source: &str, mut at: usize) -> usize {
        while source
            .as_bytes()
            .get(at)
            .is_some_and(u8::is_ascii_whitespace)
        {
            at += 1;
        }
        at
    }

    /// The texts passed to `tx("…")` and `txn("…", "…", …)`.
    fn calls(source: &str, out: &mut BTreeSet<String>) {
        for name in ["tx(", "txn("] {
            for (at, _) in source.match_indices(name) {
                let before = source[..at].chars().next_back();
                if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '$') {
                    continue;
                }
                let Some((first, end)) = literal(source, skip_space(source, at + name.len()))
                else {
                    continue;
                };
                out.insert(first);
                if name == "txn(" {
                    let comma = skip_space(source, end);
                    assert_eq!(source.as_bytes()[comma], b',', "txn needs two texts");
                    let (second, _) =
                        literal(source, skip_space(source, comma + 1)).expect("txn plural text");
                    out.insert(second);
                }
            }
        }
    }

    /// The static text of index.html: text between tags and the title, placeholder and aria-label attributes.
    fn markup(html: &str, out: &mut BTreeSet<String>) {
        let mut rest = html.to_string();
        while let Some(start) = rest.find("<svg") {
            let end = rest[start..].find("</svg>").expect("closed svg") + start + "</svg>".len();
            rest.replace_range(start..end, "");
        }
        for attribute in ["title=\"", "placeholder=\"", "aria-label=\""] {
            for (at, _) in rest.match_indices(attribute) {
                let value = &rest[at + attribute.len()..];
                let value = &value[..value.find('"').expect("closed attribute")];
                if value.chars().any(|c| c.is_ascii_alphabetic()) {
                    out.insert(value.to_string());
                }
            }
        }
        for piece in rest.split('>').skip(1) {
            let text = piece.split('<').next().unwrap_or("").trim();
            if text.chars().any(|c| c.is_ascii_alphabetic()) {
                out.insert(text.to_string());
            }
        }
    }

    fn placeholders(text: &str) -> BTreeSet<&str> {
        text.match_indices('{')
            .filter_map(|(at, _)| text[at..].find('}').map(|end| &text[at..=at + end]))
            .collect()
    }

    #[test]
    fn every_console_text_has_its_spanish_translation() {
        let mut used = BTreeSet::new();
        let scripts: Vec<&str> = CONSOLE_FILES
            .iter()
            .filter(|(name, ..)| name.ends_with(".js"))
            .map(|(.., body)| *body)
            .collect();
        for source in &scripts {
            calls(source, &mut used);
        }
        markup(CONSOLE_HTML, &mut used);
        for same in SAME_IN_EVERY_LANGUAGE {
            used.remove(*same);
        }
        let mut catalog = BTreeSet::new();
        for source in &scripts {
            for marker in ["const ES = {", "I18N.add({"] {
                for (block, _) in source.match_indices(marker) {
                    // The entries are the lines right after the marker that start with a string.
                    let mut at = block + source[block..].find('\n').expect("catalog line") + 1;
                    loop {
                        let line_end = source[at..].find('\n').map_or(source.len(), |n| at + n);
                        let line = source[at..line_end].trim_start();
                        if line.is_empty() || line.starts_with("//") {
                            at = line_end + 1;
                            continue;
                        }
                        let indent = source[at..line_end].len() - line.len();
                        let Some((key, after)) = literal(source, at + indent) else {
                            break;
                        };
                        let value_at = skip_space(source, after + 1);
                        let (value, _) = literal(source, value_at).expect("catalog value");
                        assert_eq!(
                            placeholders(&key),
                            placeholders(&value),
                            "the same {{values}} in {key:?} and {value:?}"
                        );
                        assert!(!value.trim().is_empty(), "{key:?} has an empty translation");
                        assert!(
                            catalog.insert(key.clone()),
                            "{key:?} is in the catalogs twice"
                        );
                        at = line_end + 1;
                    }
                }
            }
        }
        let missing: Vec<_> = used.difference(&catalog).collect();
        let unused: Vec<_> = catalog.difference(&used).collect();
        assert!(
            missing.is_empty(),
            "texts without a Spanish translation: {missing:#?}"
        );
        assert!(unused.is_empty(), "translations nothing uses: {unused:#?}");
    }
}
