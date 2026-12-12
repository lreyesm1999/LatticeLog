//! Administrative API: namespaces, managed tokens, settings, audit, the infrastructure overview, scheduled jobs and
//! backups. Every route needs an `admin` token, and an administrator only sees and changes what its own namespaces
//! cover: a token restricted to `acme/*`-style lists cannot create a token, job or namespace outside them, nor grant
//! scopes, producers, rates or lifetimes it does not have itself.
use super::{
    ApiError, ApiResult, Server,
    auth::{self, ADMIN, Token},
    backups,
    control::{
        self, Job, JobKind, JobStatus, ManagedToken, NamespaceConfig, NamespaceState, Quota,
        Retention, Schedule, Settings,
    },
    hex, new_key, now_nanos, operations, time_text, valid_namespace,
};
use axum::{
    Json,
    extract::{Path as UrlPath, Query, State},
    http::{HeaderMap, StatusCode},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::task::spawn_blocking;

type Shared = State<Arc<Server>>;

fn conflict(code: &str, message: impl ToString) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, code, message)
}

fn forbidden(message: &str) -> ApiError {
    ApiError::new(StatusCode::FORBIDDEN, "forbidden", message)
}

fn not_found(code: &str, message: &str) -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, code, message)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> ApiResult<T> + Send + 'static,
) -> ApiResult<T> {
    spawn_blocking(work).await.map_err(ApiError::storage)?
}

/// True when `token` can reach every namespace in `namespaces`.
fn covers(token: &Token, namespaces: &[String]) -> bool {
    namespaces.iter().all(|ns| {
        if ns == "*" {
            token.global()
        } else {
            token.allows_namespace(ns)
        }
    })
}

fn require_global(token: &Token) -> ApiResult<()> {
    if token.global() {
        Ok(())
    } else {
        Err(forbidden(
            "this operation needs an administrator token for every namespace (\"*\")",
        ))
    }
}

fn admin_namespace(
    server: &Server,
    headers: &HeaderMap,
    ns: Option<&str>,
) -> ApiResult<(Arc<Token>, String)> {
    let token = server.auth.require(headers, ADMIN)?;
    let ns = ns
        .filter(|ns| !ns.is_empty())
        .ok_or_else(|| ApiError::invalid("give ns"))?;
    let ns = token.namespace(Some(ns))?.to_owned();
    Ok((token, ns))
}

// ---------------------------------------------------------------------------------------------------------------
// Identity

pub async fn whoami(State(server): Shared, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, 0)?;
    Ok(Json(json!({
        "id": token.id, "scopes": token.scope_names(), "namespaces": token.namespaces, "producers": token.producers,
        "global": token.global(), "source": token.source, "expires": token.expires.map(time_text),
        "features": {
            "admin_api": true, "backups": server.backup_dir.is_some(), "archive": server.archive_dir.is_some(),
            "replication": !server.replication.json().is_empty(),
            "encryption_at_rest": server.encrypt_data, "encrypted_backups": server.keys.is_some(),
            "remote_backups": server.remote.is_some(),
            "ha_role": server.ha.role().name(), "witness": server.lease.configured(),
            "object_storage": server.tiers.is_some(), "cluster": false,
        },
    })))
}

// ---------------------------------------------------------------------------------------------------------------
// Ingest admission (called by /v1/ingest)

/// Refuses ingestion into a namespace that is disabled, deleted, over its rate quota, or not created when
/// `require_explicit_namespaces` is set. The storage quota is checked once the namespace is open (`over_quota`).
pub fn admit(server: &Server, ns: &str, records: u32) -> ApiResult<()> {
    let rate = {
        let state = server.control.read();
        match state.namespaces.get(ns) {
            Some(config) => {
                match config.state {
                    NamespaceState::Active => {}
                    NamespaceState::Disabled => {
                        return Err(ApiError::new(
                            StatusCode::FORBIDDEN,
                            "namespace_disabled",
                            "the namespace is disabled",
                        ));
                    }
                    NamespaceState::Deleting | NamespaceState::Deleted => {
                        return Err(ApiError::new(
                            StatusCode::GONE,
                            "namespace_deleted",
                            "the namespace was deleted",
                        ));
                    }
                }
                config.quota.records_per_second
            }
            None if state.settings.require_explicit_namespaces
                && !server.store_path(ns).join("STORE.json").is_file() =>
            {
                return Err(not_found(
                    "namespace_not_found",
                    "create the namespace before sending to it",
                ));
            }
            None => None,
        }
    };
    if let Some(rate) = rate {
        server
            .auth
            .take(&format!("ns:{ns}"), rate, records, "namespace_rate_limited")?;
    }
    Ok(())
}

pub fn over_quota(server: &Server, namespace: &super::Namespace) -> ApiResult<()> {
    let limit = server
        .control
        .read()
        .namespaces
        .get(&namespace.name)
        .and_then(|config| config.quota.max_mb);
    if let Some(limit) = limit
        && namespace.size.load(Ordering::Relaxed) >= limit.saturating_mul(1024 * 1024)
    {
        return Err(ApiError::new(
            StatusCode::INSUFFICIENT_STORAGE,
            "quota_exceeded",
            "the namespace's storage quota is used up",
        )
        .retry_after(60));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Namespaces

fn describe(server: &Server, name: &str, config: Option<&NamespaceConfig>) -> Value {
    let config = config.cloned().unwrap_or_default();
    let segments: Vec<&str> = name.split('/').collect();
    let mut out = json!({
        "name": name, "state": config.state, "explicit": config.created != 0,
        "organization": if segments.len() == 3 { Some(segments[0]) } else { None },
        "project": if segments.len() >= 2 { Some(segments[segments.len() - 2]) } else { None },
        "environment": if segments.len() >= 2 { segments.last().copied() } else { None },
        "description": config.description, "labels": config.labels, "quota": config.quota,
        "retention": config.retention, "legal_hold": config.legal_hold,
        "legal_hold_since": config.legal_hold_since.map(time_text),
        "legal_hold_by": Some(&config.legal_hold_by).filter(|by| !by.is_empty()),
        "legal_hold_reason": Some(&config.legal_hold_reason).filter(|reason| !reason.is_empty()),
        "tiering": config.tiering,
        "holds": config.holds.iter().map(|hold| json!({
            "id": hold.id, "where": hold.filter, "reason": hold.reason, "by": hold.by, "at": time_text(hold.at),
        })).collect::<Vec<_>>(),
        "created": (config.created != 0).then(|| time_text(config.created)),
        "deleted_at": config.deleted_at.map(time_text),
    });
    if matches!(
        config.state,
        NamespaceState::Deleted | NamespaceState::Deleting
    ) {
        return out;
    }
    match server.open(name, false) {
        Ok(namespace) => {
            namespace.refresh_size();
            let snapshot = namespace.snapshot();
            let mut services = BTreeSet::new();
            let mut first = i64::MAX;
            let mut last = i64::MIN;
            for segment in &snapshot.segments {
                let described = segment.describe();
                if let Some(list) = described["services"].as_array() {
                    services.extend(list.iter().filter_map(|s| s.as_str().map(str::to_owned)));
                }
                for block in segment.blocks.iter().filter(|block| block.kind == 3) {
                    first = first.min(block.min);
                    last = last.max(block.max);
                }
            }
            let bytes = namespace.size.load(Ordering::Relaxed);
            let writer = namespace.writer.lock().expect("writer lock");
            out["usage"] = json!({
                "records": snapshot.segments.iter().map(|s| s.records()).sum::<u64>(),
                "bytes": bytes, "segments": snapshot.segments.len(),
                "sealed_segments": snapshot.segments.iter().filter(|s| s.sealed).count(),
                "last_sequence": snapshot.last.to_string(),
                "producers": writer.status()["producers"], "failed": writer.failed(),
                "first_time": (first != i64::MAX).then(|| time_text(first)),
                "last_time": (last != i64::MIN).then(|| time_text(last)),
                "quota_used": config.quota.max_mb.map(|mb| bytes as f64 / (mb as f64 * 1048576.0)),
            });
            out["services"] = json!(services);
        }
        Err(error) => out["error"] = error.1,
    }
    out
}

/// Every namespace an administrator can reach: those with a store and those known to the control plane.
fn visible_namespaces(
    server: &Server,
    token: &Token,
) -> ApiResult<Vec<(String, Option<NamespaceConfig>)>> {
    let mut names: BTreeSet<String> = server
        .list_all()
        .map_err(ApiError::storage)?
        .into_iter()
        .collect();
    let state = server.control.read();
    names.extend(state.namespaces.keys().cloned());
    Ok(names
        .into_iter()
        .filter(|name| token.allows_namespace(name))
        .map(|name| {
            let config = state.namespaces.get(&name).cloned();
            (name, config)
        })
        .collect())
}

pub async fn list_namespaces(State(server): Shared, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    blocking(move || {
        let items: Vec<_> = visible_namespaces(&server, &token)?
            .into_iter()
            .map(|(name, config)| describe(&server, &name, config.as_ref()))
            .collect();
        Ok(Json(json!({"namespaces": items})))
    })
    .await
}

#[derive(Deserialize)]
pub struct NsQuery {
    ns: Option<String>,
    confirm: Option<String>,
    from: Option<String>,
    backup: Option<String>,
    /// `remote` for the remote copy of a backup (`--remote-backup`).
    source: Option<String>,
    /// Remote verification: download every object instead of checking sizes.
    deep: Option<bool>,
    /// Restore: accept a backup that is not encrypted on a server that encrypts its backups.
    allow_plaintext: Option<bool>,
}

fn remote_source(server: &Server, q: &NsQuery) -> ApiResult<Option<Arc<super::remote::Target>>> {
    match q.source.as_deref() {
        None | Some("local") => Ok(None),
        Some("remote") => server.remote.clone().map(Some).ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "remote_not_configured",
                "start the server with --remote-backup",
            )
        }),
        Some(_) => Err(ApiError::invalid("source must be local or remote")),
    }
}

fn valid_backup_name(name: &str) -> ApiResult<()> {
    // One plain name: no separators, drive prefixes (`C:`) or streams, and not hidden.
    if name.starts_with('.') || name.contains('/') || !super::remote::safe_path(name) {
        return Err(ApiError::invalid("invalid backup name"));
    }
    Ok(())
}

pub async fn get_namespace(
    State(server): Shared,
    headers: HeaderMap,
    Query(q): Query<NsQuery>,
) -> ApiResult<Json<Value>> {
    let (_, ns) = admin_namespace(&server, &headers, q.ns.as_deref())?;
    blocking(move || {
        let config = server.control.read().namespaces.get(&ns).cloned();
        if config.is_none() && !server.store_path(&ns).join("STORE.json").is_file() {
            return Err(not_found("namespace_not_found", "namespace does not exist"));
        }
        let mut out = describe(&server, &ns, config.as_ref());
        // Only for one namespace: the producers and a compression sample read the store, which the list skips.
        if out.get("usage").is_some()
            && let Ok(namespace) = server.open(&ns, false)
        {
            let producers = namespace
                .writer
                .lock()
                .expect("writer lock")
                .producers(PRODUCERS_SHOWN);
            out["producers"] = json!(
                producers
                    .into_iter()
                    .map(|mut producer| {
                        producer["last_seen"] =
                            producer["last_seen"].as_i64().map(time_text).into();
                        producer
                    })
                    .collect::<Vec<_>>()
            );
            out["compression"] = namespace.snapshot().compression(COMPRESSION_SAMPLE);
        }
        Ok(Json(out))
    })
    .await
}

/// At most this many producers are listed for a namespace (the most recently seen).
const PRODUCERS_SHOWN: usize = 500;
/// Record blocks whose headers are read to measure a namespace's compression.
const COMPRESSION_SAMPLE: usize = 512;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct NamespaceBody {
    name: Option<String>,
    description: Option<String>,
    labels: Option<BTreeMap<String, String>>,
    quota: Option<Quota>,
    retention: Option<Retention>,
    #[serde(default)]
    clear_retention: bool,
    legal_hold: Option<bool>,
    /// Why the hold is set (up to 500 characters); only with `legal_hold: true`.
    legal_hold_reason: Option<String>,
    /// Places a legal hold on the records a filter matches.
    add_hold: Option<HoldBody>,
    /// Lifts a record hold by its id (administrators of every namespace only).
    remove_hold: Option<String>,
    /// Storage tiers policy (ADR-0016).
    tiering: Option<super::control::Tiering>,
    #[serde(default)]
    clear_tiering: bool,
}

#[derive(Deserialize, Default, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct HoldBody {
    #[serde(rename = "where")]
    filter: String,
    #[serde(default)]
    reason: String,
}

fn check_quota(quota: &Quota) -> ApiResult<()> {
    if quota.max_mb == Some(0)
        || quota
            .records_per_second
            .is_some_and(|r| !r.is_finite() || r <= 0.0)
    {
        return Err(ApiError::invalid("quota values must be positive"));
    }
    Ok(())
}

pub fn check_retention(policy: &Retention) -> ApiResult<()> {
    if policy.max_age.is_none() && policy.max_mb.is_none() && policy.rules.is_empty() {
        return Err(ApiError::invalid(
            "a retention policy needs max_age, max_mb or rules",
        ));
    }
    super::retention::Classes::compile(Some(policy), &[]).map_err(ApiError::invalid)?;
    if policy
        .max_age
        .as_deref()
        .is_some_and(|age| control::duration(age).is_none())
    {
        return Err(ApiError::invalid(
            "max_age must be a duration such as 7d, 12h or 2w",
        ));
    }
    if policy.max_mb == Some(0) {
        return Err(ApiError::invalid("max_mb must be positive"));
    }
    Ok(())
}

/// True when `new` allows no more than `old` (a missing limit is no limit).
fn tighter(old: Option<f64>, new: Option<f64>) -> bool {
    match (old, new) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(old), Some(new)) => new <= old,
    }
}

/// Applies a namespace body for `actor`. An administrator of only some namespaces (not `global`) may tighten a quota or
/// set a legal hold, never loosen a quota or lift a hold, since both are limits placed over it.
fn apply_body(
    config: &mut NamespaceConfig,
    body: NamespaceBody,
    global: bool,
    actor: &str,
) -> ApiResult<()> {
    if let Some(description) = body.description {
        if description.len() > 500 {
            return Err(ApiError::invalid(
                "description is limited to 500 characters",
            ));
        }
        config.description = description;
    }
    if let Some(labels) = body.labels {
        if labels.len() > 32
            || labels
                .iter()
                .any(|(k, v)| k.is_empty() || k.len() > 64 || v.len() > 256)
        {
            return Err(ApiError::invalid(
                "at most 32 labels, keys of 1-64 and values of up to 256 characters",
            ));
        }
        config.labels = labels;
    }
    if let Some(quota) = body.quota {
        check_quota(&quota)?;
        let as_f64 = |mb: Option<u64>| mb.map(|mb| mb as f64);
        if !global
            && !(tighter(as_f64(config.quota.max_mb), as_f64(quota.max_mb))
                && tighter(config.quota.records_per_second, quota.records_per_second))
        {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "forbidden",
                "only an administrator of every namespace can raise or remove a quota",
            ));
        }
        config.quota = quota;
    }
    if body.clear_retention {
        config.retention = None;
    }
    if body.clear_tiering {
        config.tiering = None;
    }
    if let Some(tiering) = body.tiering.clone() {
        super::tiers::check_policy(&tiering)?;
        config.tiering = Some(tiering);
    }
    if let Some(retention) = body.retention {
        check_retention(&retention)?;
        config.retention = Some(retention);
    }
    if let Some(reason) = &body.legal_hold_reason {
        if body.legal_hold != Some(true) {
            return Err(ApiError::invalid(
                "legal_hold_reason goes with legal_hold: true",
            ));
        }
        if reason.chars().count() > 500 {
            return Err(ApiError::invalid(
                "legal_hold_reason is limited to 500 characters",
            ));
        }
    }
    if let Some(hold) = body.legal_hold {
        if !global && config.legal_hold && !hold {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "forbidden",
                "only an administrator of every namespace can lift a legal hold",
            ));
        }
        if hold && !config.legal_hold {
            config.legal_hold_since = Some(now_nanos());
            config.legal_hold_by = actor.to_owned();
            config.legal_hold_reason = String::new();
        } else if !hold {
            config.legal_hold_since = None;
            config.legal_hold_by = String::new();
            config.legal_hold_reason = String::new();
        }
        if let Some(reason) = body.legal_hold_reason {
            config.legal_hold_reason = reason;
        }
        config.legal_hold = hold;
    }
    if let Some(id) = body.remove_hold {
        if !global {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "forbidden",
                "only an administrator of every namespace can lift a legal hold",
            ));
        }
        let before = config.holds.len();
        config.holds.retain(|hold| hold.id != id);
        if config.holds.len() == before {
            return Err(not_found("hold_not_found", "no record hold has that id"));
        }
    }
    if let Some(hold) = body.add_hold {
        if hold.reason.chars().count() > 500 {
            return Err(ApiError::invalid(
                "a hold's reason is limited to 500 characters",
            ));
        }
        if hold.filter.len() > 8192 {
            return Err(ApiError::invalid("a hold's filter is limited to 8 KiB"));
        }
        let predicate = super::query::Predicate::parse(&hold.filter)
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, "invalid_query", error))?;
        if predicate.unfiltered() {
            return Err(ApiError::invalid(
                "a record hold needs a filter narrower than TRUE; use legal_hold for the whole namespace",
            ));
        }
        if config.holds.len() >= super::retention::MAX_RULES {
            return Err(conflict(
                "too_many_holds",
                "a namespace has at most 64 record holds",
            ));
        }
        config.holds.push(control::RecordHold {
            id: new_id("hold")?,
            filter: hold.filter,
            reason: hold.reason,
            by: actor.to_owned(),
            at: now_nanos(),
        });
    }
    Ok(())
}

pub async fn create_namespace(
    State(server): Shared,
    headers: HeaderMap,
    Json(body): Json<NamespaceBody>,
) -> ApiResult<Json<Value>> {
    let name = body.name.clone().unwrap_or_default();
    let (token, ns) = admin_namespace(&server, &headers, Some(&name))?;
    blocking(move || {
        let now = now_nanos();
        let existed = server.store_path(&ns).join("STORE.json").is_file();
        server.control.update(|state| {
            if let Some(config) = state.namespaces.get(&ns)
                && (config.created != 0 || config.state != NamespaceState::Active)
            {
                return Err(conflict("namespace_exists", "the namespace already exists"));
            }
            // A namespace configured before it was created explicitly keeps that configuration.
            let mut config = state.namespaces.get(&ns).cloned().unwrap_or_default();
            config.created = now;
            apply_body(&mut config, body, token.global(), &token.id)?;
            state.namespaces.insert(ns.clone(), config);
            Ok(())
        })?;
        server.open(&ns, true)?;
        server.audit.action(
            &token,
            "namespace.create",
            &ns,
            Some(&ns),
            json!({"adopted_existing_store": existed}),
        );
        let config = server.control.read().namespaces.get(&ns).cloned();
        Ok(Json(describe(&server, &ns, config.as_ref())))
    })
    .await
}

pub async fn update_namespace(
    State(server): Shared,
    headers: HeaderMap,
    Query(q): Query<NsQuery>,
    Json(body): Json<NamespaceBody>,
) -> ApiResult<Json<Value>> {
    let (token, ns) = admin_namespace(&server, &headers, q.ns.as_deref())?;
    if body.name.is_some() {
        return Err(ApiError::invalid("a namespace cannot be renamed"));
    }
    blocking(move || {
        if !server.store_path(&ns).join("STORE.json").is_file() && !server.control.read().namespaces.contains_key(&ns) {
            return Err(not_found("namespace_not_found", "namespace does not exist"));
        }
        let summary = json!({
            "description": body.description.is_some(), "labels": body.labels.is_some(), "quota": body.quota,
            "retention": body.retention, "clear_retention": body.clear_retention, "legal_hold": body.legal_hold,
            "legal_hold_reason": body.legal_hold_reason,
            "add_hold": body.add_hold, "remove_hold": body.remove_hold, "tiering": body.tiering, "clear_tiering": body.clear_tiering,
        });
        let global = token.global();
        server.control.update(|state| {
            let config = state.namespaces.entry(ns.clone()).or_default();
            apply_body(config, body, global, &token.id)
        })?;
        server.audit.action(&token, "namespace.update", &ns, Some(&ns), summary);
        let config = server.control.read().namespaces.get(&ns).cloned();
        Ok(Json(describe(&server, &ns, config.as_ref())))
    })
    .await
}

fn set_state(
    server: &Server,
    ns: &str,
    from: &[NamespaceState],
    to: NamespaceState,
) -> ApiResult<()> {
    server.control.update(|state| {
        let config = state.namespaces.entry(ns.to_owned()).or_default();
        if !from.contains(&config.state) {
            return Err(conflict(
                "invalid_state",
                format!("the namespace is {:?}", config.state).to_lowercase(),
            ));
        }
        config.state = to;
        Ok(())
    })
}

pub async fn disable_namespace(
    State(server): Shared,
    headers: HeaderMap,
    Query(q): Query<NsQuery>,
) -> ApiResult<Json<Value>> {
    let (token, ns) = admin_namespace(&server, &headers, q.ns.as_deref())?;
    blocking(move || {
        server.open(&ns, false)?;
        set_state(
            &server,
            &ns,
            &[NamespaceState::Active],
            NamespaceState::Disabled,
        )?;
        server
            .audit
            .action(&token, "namespace.disable", &ns, Some(&ns), Value::Null);
        Ok(Json(json!({"namespace": ns, "state": "disabled"})))
    })
    .await
}

pub async fn enable_namespace(
    State(server): Shared,
    headers: HeaderMap,
    Query(q): Query<NsQuery>,
) -> ApiResult<Json<Value>> {
    let (token, ns) = admin_namespace(&server, &headers, q.ns.as_deref())?;
    blocking(move || {
        set_state(
            &server,
            &ns,
            &[NamespaceState::Disabled],
            NamespaceState::Active,
        )?;
        server
            .audit
            .action(&token, "namespace.enable", &ns, Some(&ns), Value::Null);
        Ok(Json(json!({"namespace": ns, "state": "active"})))
    })
    .await
}

fn confirmed(q: &NsQuery, ns: &str) -> ApiResult<()> {
    if q.confirm.as_deref() != Some(ns) {
        return Err(ApiError::new(
            StatusCode::PRECONDITION_REQUIRED,
            "confirmation_required",
            "repeat the namespace name in confirm to proceed",
        ));
    }
    Ok(())
}

/// The directory a namespace's `trash` entry names, only when it is a direct child of the trash: plain components,
/// nothing that climbs out or is absolute, so a hand-edited or replicated value cannot move or remove other data.
fn trash_path(server: &Server, relative: &str) -> Option<std::path::PathBuf> {
    let relative = std::path::Path::new(relative);
    if !relative
        .components()
        .all(|part| matches!(part, std::path::Component::Normal(_)))
    {
        return None;
    }
    let path = server.data.join(relative);
    (path.parent() == Some(trash_root(server).as_path())).then_some(path)
}

fn trash_root(server: &Server) -> PathBuf {
    server.data.join("trash")
}

/// Renames, retrying briefly: on Windows a directory cannot move while a reader still has one of its files open.
fn rename_retrying(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Ok(()) => return control::sync_parent(to),
            Err(error) if attempt < 10 => {
                let _ = error;
                attempt += 1;
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(error) => return Err(error),
        }
    }
}

/// Moves a namespace to `trash/`, from where `recover` brings it back and `purge` (or the `purge_trash` job, after
/// `trash_days`) removes it. Backups and archives are not touched; a replica (`--replica`) follows (`ha`).
pub async fn delete_namespace(
    State(server): Shared,
    headers: HeaderMap,
    Query(q): Query<NsQuery>,
) -> ApiResult<Json<Value>> {
    let (token, ns) = admin_namespace(&server, &headers, q.ns.as_deref())?;
    confirmed(&q, &ns)?;
    blocking(move || {
        let result = delete_local(&server, &ns)?;
        server.audit.action(
            &token,
            "namespace.delete",
            &ns,
            Some(&ns),
            json!({"trash": result["trash"]}),
        );
        Ok(Json(result))
    })
    .await
}

/// Moves `ns` to the trash on this server (the API, and a replica following its primary).
pub fn delete_local(server: &Server, ns: &str) -> ApiResult<Value> {
    let namespace = server.open(ns, false)?;
    let previous = {
        let state = server.control.read();
        let config = state.namespaces.get(ns);
        if config.is_some_and(|config| config.legal_hold) {
            return Err(conflict("legal_hold", "the namespace is under legal hold"));
        }
        if config.is_some_and(|config| !config.holds.is_empty()) {
            return Err(conflict(
                "records_held",
                "some of the namespace's records are under legal hold",
            ));
        }
        config.map(|config| config.state).unwrap_or_default()
    };
    // From here ingestion is refused, before the writer is closed.
    set_state(
        server,
        ns,
        &[NamespaceState::Active, NamespaceState::Disabled],
        NamespaceState::Deleting,
    )?;
    let stamp = now_nanos();
    let target = trash_root(server).join(format!("{}~{stamp}", ns.replace('/', "~")));
    let moved = (|| {
        let admin = namespace.admin.lock().expect("admin operation");
        namespace
            .writer
            .lock()
            .expect("writer lock")
            .finish()
            .map_err(ApiError::storage)?;
        server
            .stores
            .write()
            .expect("namespace registry")
            .remove(ns);
        drop(admin);
        drop(namespace);
        fs::create_dir_all(trash_root(server)).map_err(ApiError::storage)?;
        rename_retrying(&server.store_path(ns), &target).map_err(|error| {
            conflict(
                "namespace_busy",
                format!("the namespace could not be moved to the trash: {error}"),
            )
        })
    })();
    if let Err(error) = moved {
        let _ = server.control.update(|state| {
            if let Some(config) = state.namespaces.get_mut(ns) {
                config.state = previous;
            }
            Ok::<_, std::io::Error>(())
        });
        return Err(error);
    }
    let relative = target
        .strip_prefix(&server.data)
        .unwrap_or(&target)
        .to_string_lossy()
        .into_owned();
    server.control.update(|state| {
        let config = state.namespaces.entry(ns.to_owned()).or_default();
        config.state = NamespaceState::Deleted;
        config.trash = Some(relative.clone());
        config.deleted_at = Some(stamp);
        Ok::<_, std::io::Error>(())
    })?;
    let days = server.control.read().settings.trash_days;
    Ok(json!({
        "namespace": ns, "state": "deleted", "trash": relative, "recoverable_days": days,
        "note": "backups and archives keep their copies; a replica moves its copy to its own trash",
    }))
}

pub async fn recover_namespace(
    State(server): Shared,
    headers: HeaderMap,
    Query(q): Query<NsQuery>,
) -> ApiResult<Json<Value>> {
    let (token, ns) = admin_namespace(&server, &headers, q.ns.as_deref())?;
    blocking(move || {
        recover_local(&server, &ns)?;
        server
            .audit
            .action(&token, "namespace.recover", &ns, Some(&ns), Value::Null);
        let config = server.control.read().namespaces.get(&ns).cloned();
        Ok(Json(describe(&server, &ns, config.as_ref())))
    })
    .await
}

/// Brings `ns` back from the trash on this server.
pub fn recover_local(server: &Server, ns: &str) -> ApiResult<()> {
    let trash = {
        let state = server.control.read();
        let config = state
            .namespaces
            .get(ns)
            .ok_or_else(|| not_found("namespace_not_found", "namespace is not in the trash"))?;
        if config.state != NamespaceState::Deleted {
            return Err(conflict("invalid_state", "the namespace is not deleted"));
        }
        config
            .trash
            .clone()
            .ok_or_else(|| conflict("not_recoverable", "the namespace has no copy in the trash"))?
    };
    let target = server.store_path(ns);
    if target.exists() {
        return Err(conflict(
            "namespace_exists",
            "a store already uses this name",
        ));
    }
    let source = trash_path(server, &trash).ok_or_else(|| {
        conflict(
            "not_recoverable",
            "the trash path of this namespace is not in the trash",
        )
    })?;
    rename_retrying(&source, &target).map_err(ApiError::storage)?;
    server.control.update(|state| {
        let config = state.namespaces.entry(ns.to_owned()).or_default();
        config.state = NamespaceState::Active;
        config.trash = None;
        config.deleted_at = None;
        Ok::<_, std::io::Error>(())
    })?;
    Ok(())
}

pub fn purge(server: &Server, ns: &str) -> ApiResult<Value> {
    // A primary purges only once its replica has applied the deletion. Otherwise both could reach the replica in one
    // push, and a namespace created by its first batch (absent from the control plane) would stay there.
    if server.replication.active() && server.ha.role() == super::ha::Role::Primary {
        let current = server.control.read().revision;
        if server.replication.control_applied() < Some(current) {
            return Err(conflict(
                "replica_behind",
                "the replica has not applied the latest changes yet (this deletion included): purge again in a few seconds",
            ));
        }
    }
    let trash = {
        let state = server.control.read();
        let config = state
            .namespaces
            .get(ns)
            .ok_or_else(|| not_found("namespace_not_found", "namespace is not in the trash"))?;
        if config.state != NamespaceState::Deleted {
            return Err(conflict(
                "invalid_state",
                "only a deleted namespace can be purged",
            ));
        }
        if config.legal_hold || !config.holds.is_empty() {
            return Err(conflict(
                "legal_hold",
                "the namespace or some of its records are under legal hold",
            ));
        }
        config.trash.clone()
    };
    if let Some(path) = trash.as_ref().and_then(|trash| trash_path(server, trash)) {
        match fs::remove_dir_all(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(ApiError::storage(error)),
        }
    }
    server.control.update(|state| {
        state.namespaces.remove(ns);
        Ok::<_, std::io::Error>(())
    })?;
    Ok(json!({"namespace": ns, "purged": true}))
}

pub async fn purge_namespace(
    State(server): Shared,
    headers: HeaderMap,
    Query(q): Query<NsQuery>,
) -> ApiResult<Json<Value>> {
    let (token, ns) = admin_namespace(&server, &headers, q.ns.as_deref())?;
    confirmed(&q, &ns)?;
    blocking(move || {
        let result = purge(&server, &ns)?;
        server
            .audit
            .action(&token, "namespace.purge", &ns, Some(&ns), Value::Null);
        Ok(Json(result))
    })
    .await
}

/// The `purge_trash` job: removes deleted namespaces older than `trash_days` inside `scope`.
pub fn purge_expired(server: &Server, scope: &[String]) -> ApiResult<Value> {
    let (days, candidates) = {
        let state = server.control.read();
        let days = state.settings.trash_days;
        let limit = now_nanos() - i64::from(days) * 86_400_000_000_000;
        let candidates: Vec<String> = state
            .namespaces
            .iter()
            .filter(|(name, config)| {
                config.state == NamespaceState::Deleted
                    && !config.legal_hold
                    && config.holds.is_empty()
                    && config.deleted_at.is_some_and(|at| at < limit)
                    && scope.iter().any(|s| s == "*" || s == *name)
            })
            .map(|(name, _)| name.clone())
            .collect();
        (days, candidates)
    };
    let mut purged = Vec::new();
    for ns in candidates {
        purge(server, &ns)?;
        purged.push(ns);
    }
    Ok(json!({"trash_days": days, "purged": purged}))
}

// ---------------------------------------------------------------------------------------------------------------
// Tokens

fn token_view(token: &ManagedToken, now: i64) -> Value {
    let state = if token.revoked.is_some() {
        "revoked"
    } else if token.expires.is_some_and(|at| at <= now) {
        "expired"
    } else {
        "active"
    };
    json!({
        "id": token.id, "source": "managed", "state": state, "scopes": token.scopes, "namespaces": token.namespaces,
        "producers": token.producers, "records_per_second": token.records_per_second,
        "created": time_text(token.created), "expires": token.expires.map(time_text),
        "revoked": token.revoked.map(time_text), "description": token.description, "created_by": token.created_by,
        "rotated_from": token.rotated_from,
    })
}

pub async fn list_tokens(State(server): Shared, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let now = now_nanos();
    let mut items: Vec<Value> = server
        .control
        .read()
        .tokens
        .iter()
        .filter(|item| covers(&token, &item.namespaces))
        .map(|item| {
            let mut view = token_view(item, now);
            view["last_used"] = json!(server.auth.last_used(&item.id).map(time_text));
            view
        })
        .collect();
    if token.global() {
        for file in server.auth.file_tokens() {
            items.push(json!({
                "id": file.id, "source": "file", "state": "active", "scopes": file.scope_names(),
                "namespaces": file.namespaces, "producers": file.producers, "records_per_second": file.rate,
                "last_used": server.auth.last_used(&file.id).map(time_text),
                "note": "defined in the tokens file; change it there",
            }));
        }
    }
    // Use is tracked in memory, to the minute, since this process started.
    Ok(Json(
        json!({"tokens": items, "last_used_since": time_text(server.started)}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenBody {
    scopes: Vec<String>,
    namespaces: Vec<String>,
    producers: Option<Vec<String>>,
    records_per_second: Option<f64>,
    /// A duration from now, such as `90d`.
    expires_in: Option<String>,
    description: Option<String>,
}

/// Checks that `caller` may hand out a token with these rights: never more than it has itself.
fn check_grant(
    caller: &Token,
    scopes: u8,
    namespaces: &[String],
    producers: &[String],
    rate: f64,
    expires: Option<i64>,
) -> ApiResult<()> {
    if scopes == 0 || namespaces.is_empty() {
        return Err(ApiError::invalid(
            "give at least one scope and one namespace",
        ));
    }
    if namespaces
        .iter()
        .any(|ns| ns != "*" && !valid_namespace(ns))
    {
        return Err(ApiError::invalid("invalid namespace"));
    }
    if producers.is_empty() || producers.iter().any(|p| p.is_empty() || p.len() > 128) {
        return Err(ApiError::invalid("invalid producer list"));
    }
    if !rate.is_finite() || rate < 0.0 {
        return Err(ApiError::invalid(
            "records_per_second must be zero (unlimited) or positive",
        ));
    }
    if scopes & !caller.scopes != 0 {
        return Err(forbidden("a token cannot grant scopes it does not have"));
    }
    if !covers(caller, namespaces) {
        return Err(forbidden(
            "a token cannot grant namespaces it does not have",
        ));
    }
    let caller_any_producer = caller.producers.iter().any(|p| p == "*");
    if !caller_any_producer
        && !producers
            .iter()
            .all(|p| caller.producers.iter().any(|c| c.eq_ignore_ascii_case(p)))
    {
        return Err(forbidden("a token cannot grant producers it does not have"));
    }
    if caller.rate > 0.0 && (rate == 0.0 || rate > caller.rate) {
        return Err(forbidden(
            "a rate-limited token can only grant a lower, non-zero rate",
        ));
    }
    if let Some(limit) = caller.expires
        && expires.is_none_or(|at| at > limit)
    {
        return Err(forbidden(
            "a token that expires cannot grant a longer lifetime",
        ));
    }
    Ok(())
}

pub(super) fn new_secret() -> ApiResult<(String, String)> {
    let secret = format!(
        "llog_{}",
        URL_SAFE_NO_PAD.encode(new_key().map_err(ApiError::storage)?)
    );
    let hash = hex(&Sha256::digest(&secret));
    Ok((secret, hash))
}

pub(super) fn new_id(prefix: &str) -> ApiResult<String> {
    Ok(format!(
        "{prefix}_{}",
        hex(&new_key().map_err(ApiError::storage)?[..6])
    ))
}

pub async fn create_token(
    State(server): Shared,
    headers: HeaderMap,
    Json(body): Json<TokenBody>,
) -> ApiResult<Json<Value>> {
    let caller = server.auth.require(&headers, ADMIN)?;
    let scopes = auth::scope_mask(&body.scopes)
        .ok_or_else(|| ApiError::invalid("scopes are read, ingest and admin"))?;
    let producers = body.producers.unwrap_or_else(|| vec!["*".into()]);
    let rate = body.records_per_second.unwrap_or(0.0);
    let now = now_nanos();
    let expires = match body.expires_in.as_deref() {
        Some(text) => Some(
            now + control::duration(text)
                .ok_or_else(|| ApiError::invalid("expires_in must be a duration such as 90d"))?,
        ),
        None => None,
    };
    check_grant(&caller, scopes, &body.namespaces, &producers, rate, expires)?;
    let description = body.description.unwrap_or_default();
    if description.len() > 200 {
        return Err(ApiError::invalid(
            "description is limited to 200 characters",
        ));
    }
    let (secret, hash) = new_secret()?;
    let id = new_id("tok")?;
    let mut scope_names: Vec<String> = body.scopes.clone();
    scope_names.sort();
    scope_names.dedup();
    let managed = ManagedToken {
        id: id.clone(),
        sha256: hash,
        scopes: scope_names,
        namespaces: body.namespaces,
        producers,
        records_per_second: rate,
        created: now,
        expires,
        revoked: None,
        description,
        created_by: caller.id.clone(),
        rotated_from: None,
    };
    let view = token_view(&managed, now);
    let server2 = server.clone();
    blocking(move || {
        server2.control.update(|state| {
            state.tokens.push(managed);
            Ok::<_, std::io::Error>(())
        })?;
        server2.auth.set_managed(&server2.control.read().tokens);
        Ok(())
    })
    .await?;
    server.audit.action(&caller, "token.create", &id, None, json!({"scopes": view["scopes"], "namespaces": view["namespaces"], "expires": view["expires"]}));
    let mut out = view;
    out["token"] = json!(secret);
    out["note"] = json!("store the token now: it is not shown again");
    Ok(Json(out))
}

fn managed_for(server: &Server, caller: &Token, id: &str) -> ApiResult<ManagedToken> {
    if server.auth.file_token_exists(id) {
        return Err(conflict(
            "token_in_file",
            "this token is defined in the tokens file; change it there",
        ));
    }
    server
        .control
        .read()
        .tokens
        .iter()
        .find(|token| token.id == id && covers(caller, &token.namespaces))
        .cloned()
        .ok_or_else(|| not_found("token_not_found", "token not found"))
}

pub async fn revoke_token(
    State(server): Shared,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
) -> ApiResult<Json<Value>> {
    let caller = server.auth.require(&headers, ADMIN)?;
    let target = managed_for(&server, &caller, &id)?;
    if target.revoked.is_some() {
        return Err(conflict("already_revoked", "the token is already revoked"));
    }
    let server2 = server.clone();
    let id2 = id.clone();
    blocking(move || {
        let now = now_nanos();
        server2.control.update(|state| {
            if let Some(token) = state.tokens.iter_mut().find(|token| token.id == id2) {
                token.revoked = Some(now);
            }
            Ok::<_, std::io::Error>(())
        })?;
        server2.auth.set_managed(&server2.control.read().tokens);
        Ok(())
    })
    .await?;
    server
        .audit
        .action(&caller, "token.revoke", &id, None, Value::Null);
    Ok(Json(json!({"id": id, "state": "revoked"})))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct RotateBody {
    /// How long the old secret keeps working, such as `1h`; immediately when absent.
    grace: Option<String>,
}

/// Issues a new secret with the same rights and ends the old one (now, or after `grace`).
pub async fn rotate_token(
    State(server): Shared,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
    body: Option<Json<RotateBody>>,
) -> ApiResult<Json<Value>> {
    let caller = server.auth.require(&headers, ADMIN)?;
    let old = managed_for(&server, &caller, &id)?;
    if old.revoked.is_some() {
        return Err(conflict(
            "already_revoked",
            "a revoked token cannot be rotated",
        ));
    }
    let now = now_nanos();
    let grace = match body.and_then(|Json(body)| body.grace) {
        Some(text) => control::duration(&text)
            .ok_or_else(|| ApiError::invalid("grace must be a duration such as 1h"))?,
        None => 0,
    };
    let scopes = auth::scope_mask(&old.scopes).unwrap_or(0);
    // The caller must be able to grant the same rights today.
    check_grant(
        &caller,
        scopes,
        &old.namespaces,
        &old.producers,
        old.records_per_second,
        old.expires,
    )?;
    let (secret, hash) = new_secret()?;
    let new_id = new_id("tok")?;
    let replacement = ManagedToken {
        id: new_id.clone(),
        sha256: hash,
        created: now,
        revoked: None,
        created_by: caller.id.clone(),
        rotated_from: Some(id.clone()),
        ..old.clone()
    };
    let view = token_view(&replacement, now);
    let server2 = server.clone();
    let id2 = id.clone();
    blocking(move || {
        server2.control.update(|state| {
            if let Some(token) = state.tokens.iter_mut().find(|token| token.id == id2) {
                if grace == 0 {
                    token.revoked = Some(now);
                } else {
                    let end = now + grace;
                    token.expires = Some(token.expires.map_or(end, |at| at.min(end)));
                }
            }
            state.tokens.push(replacement);
            Ok::<_, std::io::Error>(())
        })?;
        server2.auth.set_managed(&server2.control.read().tokens);
        Ok(())
    })
    .await?;
    server.audit.action(
        &caller,
        "token.rotate",
        &id,
        None,
        json!({"replacement": new_id, "grace_seconds": grace / 1_000_000_000}),
    );
    let mut out = view;
    out["token"] = json!(secret);
    out["previous"] = json!({"id": id, "ends": time_text(now + grace)});
    out["note"] = json!("store the token now: it is not shown again");
    Ok(Json(out))
}

// ---------------------------------------------------------------------------------------------------------------
// Settings and audit

pub async fn get_settings(State(server): Shared, headers: HeaderMap) -> ApiResult<Json<Value>> {
    server.auth.require(&headers, ADMIN)?;
    let settings = server.control.read().settings.clone();
    Ok(Json(json!(settings)))
}

pub async fn put_settings(
    State(server): Shared,
    headers: HeaderMap,
    Json(settings): Json<Settings>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    require_global(&token)?;
    if let Some(policy) = &settings.default_retention {
        check_retention(policy)?;
    }
    if !(1..=8).contains(&settings.max_concurrent_jobs) || settings.trash_days > 3650 {
        return Err(ApiError::invalid(
            "max_concurrent_jobs is 1-8 and trash_days at most 3650",
        ));
    }
    let server2 = server.clone();
    let stored = settings.clone();
    blocking(move || {
        server2.control.update(|state| {
            state.settings = stored;
            Ok::<_, std::io::Error>(())
        })?;
        Ok(())
    })
    .await?;
    server
        .audit
        .action(&token, "settings.update", "settings", None, json!(settings));
    Ok(Json(json!(settings)))
}

#[derive(Deserialize)]
pub struct LimitQuery {
    limit: Option<usize>,
    job: Option<String>,
    /// Paging: only entries older than this `time` (the `next_before` of the previous page).
    before: Option<String>,
}

#[derive(Deserialize)]
pub struct AuditQuery {
    limit: Option<usize>,
    /// `action` (administrative actions) or `request` (requests: reads, admin calls, failed authentications).
    kind: Option<String>,
    /// An action such as `token.create`, or a prefix ending with a dot such as `token.`.
    action: Option<String>,
    actor: Option<String>,
    namespace: Option<String>,
    since: Option<String>,
    until: Option<String>,
    /// Cursor: entries strictly older than this time (the previous page's `next_before`).
    before: Option<String>,
}

fn audit_time(name: &str, text: Option<&str>) -> ApiResult<Option<i64>> {
    text.filter(|text| !text.is_empty())
        .map(|text| {
            chrono::DateTime::parse_from_rfc3339(text)
                .ok()
                .and_then(|time| time.timestamp_nanos_opt())
                .ok_or_else(|| ApiError::invalid(format!("{name} must be an RFC 3339 time")))
        })
        .transpose()
}

/// The `YYYYMMDD` of a time, as in the names of the audit files.
fn audit_day(nanos: i64) -> String {
    chrono::DateTime::from_timestamp_nanos(nanos)
        .format("%Y%m%d")
        .to_string()
}

pub async fn audit(
    State(server): Shared,
    headers: HeaderMap,
    Query(q): Query<AuditQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let limit = q.limit.unwrap_or(200).clamp(1, 2000);
    let since = audit_time("since", q.since.as_deref())?;
    let until = audit_time("until", q.until.as_deref())?;
    let before = audit_time("before", q.before.as_deref())?;
    let kind = match q.kind.as_deref() {
        None | Some("") => None,
        Some(kind @ ("action" | "request")) => Some(kind == "action"),
        Some(_) => return Err(ApiError::invalid("kind must be action or request")),
    };
    let filtered = kind.is_some()
        || [&q.action, &q.actor, &q.namespace]
            .iter()
            .any(|v| v.is_some())
        || since.is_some()
        || until.is_some()
        || before.is_some();
    blocking(move || {
        let global = token.global();
        // An entry is written to the file named after the day of its own time, so other days need not be read.
        let newest = match (until, before) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let days = (since.map(audit_day), newest.map(audit_day));
        let (entries, tampered) = server
            .audit
            .recent(
                limit,
                (days.0.as_deref(), days.1.as_deref()),
                !filtered,
                |entry| {
                    let namespace = entry["namespace"].as_str();
                    // A restricted administrator sees administrative actions on its namespaces only.
                    if !global && !namespace.is_some_and(|ns| token.allows_namespace(ns)) {
                        return false;
                    }
                    if let Some(actions) = kind
                        && entry.get("action").is_some() != actions
                    {
                        return false;
                    }
                    if let Some(wanted) = &q.action {
                        let action = entry["action"].as_str().unwrap_or_default();
                        let matches = if wanted.ends_with('.') {
                            action.starts_with(wanted.as_str())
                        } else {
                            action == wanted
                        };
                        if !matches {
                            return false;
                        }
                    }
                    if q.actor
                        .as_deref()
                        .is_some_and(|actor| entry["actor"] != actor)
                        || q.namespace
                            .as_deref()
                            .is_some_and(|ns| namespace != Some(ns))
                    {
                        return false;
                    }
                    if since.is_none() && until.is_none() && before.is_none() {
                        return true;
                    }
                    let Some(at) = entry["time"]
                        .as_str()
                        .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
                        .and_then(|time| time.timestamp_nanos_opt())
                    else {
                        return false;
                    };
                    since.is_none_or(|since| at >= since)
                        && until.is_none_or(|until| at <= until)
                        && before.is_none_or(|before| at < before)
                },
            )
            .map_err(ApiError::storage)?;
        let next_before = if entries.len() >= limit {
            entries
                .iter()
                .rev()
                .find_map(|entry| entry["time"].as_str().map(str::to_owned))
        } else {
            None
        };
        Ok(Json(json!({
            "entries": entries, "dropped": server.audit.dropped(), "next_before": next_before,
            "tampered": tampered,
        })))
    })
    .await
}

// ---------------------------------------------------------------------------------------------------------------
// Overview and alerts

/// The alerts `token` may see, from the described `namespaces` it can reach and the control state. Each has an `id`
/// (`kind:target`), a `level`, a `message` and the console `section` where it is resolved.
fn compute_alerts(
    server: &Server,
    token: &Token,
    namespaces: &[Value],
    state: &control::State,
    now: i64,
) -> Vec<Value> {
    let mut alerts = Vec::new();
    let mut alert = |level: &str, kind: &str, message: String, target: Option<&str>| {
        alerts.push(json!({
            "level": level, "kind": kind, "message": message, "target": target,
            "id": format!("{kind}:{}", target.unwrap_or_default()), "section": super::insight::section(kind),
        }));
    };
    for ns in namespaces {
        let name = ns["name"].as_str().unwrap_or_default();
        if ns["usage"]["failed"] == true {
            alert(
                "critical",
                "namespace_failed",
                format!("{name} stopped accepting writes after an I/O error"),
                Some(name),
            );
        }
        if let Some(used) = ns["usage"]["quota_used"].as_f64() {
            if used >= 1.0 {
                alert(
                    "critical",
                    "quota_exceeded",
                    format!("{name} uses all of its storage quota; ingestion is refused"),
                    Some(name),
                );
            } else if used >= 0.8 {
                alert(
                    "warning",
                    "quota_near",
                    format!("{name} uses {:.0} % of its storage quota", used * 100.0),
                    Some(name),
                );
            }
        }
        if ns["legal_hold"] == true {
            alert(
                "info",
                "legal_hold",
                format!("{name} is under legal hold: retention and deletion are suspended"),
                Some(name),
            );
        }
    }
    if let (Some(free), Some(total)) = (
        fs2::available_space(&server.data).ok(),
        fs2::total_space(&server.data).ok(),
    ) {
        let floor = state.settings.min_free_mb.map(|mb| mb * 1024 * 1024);
        if floor.is_some_and(|floor| free < floor) {
            alert(
                "critical",
                "disk_low",
                format!(
                    "{} MiB free on the data disk, below the configured minimum",
                    free / 1048576
                ),
                None,
            );
        } else if total > 0 && free * 10 < total {
            alert(
                "warning",
                "disk_low",
                format!(
                    "less than 10 % free on the data disk ({} MiB)",
                    free / 1048576
                ),
                None,
            );
        }
    }
    for job in state.jobs.values().filter(|job| covers(token, &job.scope)) {
        if matches!(
            job.status.last_outcome.as_deref(),
            Some("failed" | "interrupted")
        ) {
            alert(
                "warning",
                "job_failed",
                format!(
                    "job {} ({}) {}",
                    job.id,
                    job.kind.name(),
                    job.status.last_outcome.as_deref().unwrap_or_default()
                ),
                Some(&job.id),
            );
        }
    }
    for item in state
        .tokens
        .iter()
        .filter(|item| item.revoked.is_none() && covers(token, &item.namespaces))
    {
        if let Some(at) = item.expires
            && at > now
            && at - now < 7 * 86_400_000_000_000
        {
            alert(
                "info",
                "token_expiring",
                format!("token {} expires on {}", item.id, time_text(at)),
                Some(&item.id),
            );
        }
    }
    if token.global() {
        if server.ha.role() == super::ha::Role::Fenced {
            alert("critical", "fenced", "a newer primary replaced this server: it refuses ingestion; send to the new primary and run `latticelog-server ha rejoin` here".into(), None);
        }
        let control = server.replication.control_json();
        if control["state"] == "Failed" {
            alert(
                "warning",
                "control_replication_failed",
                format!(
                    "the control plane does not reach the replica: {}",
                    control["last_error"].as_str().unwrap_or("")
                ),
                None,
            );
        }
    }
    let replication = server.replication.json();
    for (ns, status) in &replication {
        if status["state"] == "Failed" && token.allows_namespace(ns) {
            alert(
                "warning",
                "replication_failed",
                format!(
                    "replication of {ns} is failing: {}",
                    status["last_error"].as_str().unwrap_or("")
                ),
                Some(ns),
            );
        }
    }
    if server.audit.dropped() > 0 {
        alert(
            "warning",
            "audit_dropped",
            format!("{} audit events were dropped", server.audit.dropped()),
            None,
        );
    }
    alerts
}

pub async fn overview(State(server): Shared, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    blocking(move || {
        let now = now_nanos();
        let namespaces: Vec<Value> = visible_namespaces(&server, &token)?
            .into_iter()
            .map(|(name, config)| describe(&server, &name, config.as_ref()))
            .collect();
        let state = server.control.read().clone();
        let (mut bytes, mut records) = (0u64, 0u64);
        let mut by_state = BTreeMap::<String, u64>::new();
        for ns in &namespaces {
            *by_state.entry(ns["state"].as_str().unwrap_or("active").into()).or_default() += 1;
            bytes += ns["usage"]["bytes"].as_u64().unwrap_or_default();
            records += ns["usage"]["records"].as_u64().unwrap_or_default();
        }
        let free = fs2::available_space(&server.data).ok();
        let total = fs2::total_space(&server.data).ok();
        let mut alerts = compute_alerts(&server, &token, &namespaces, &state, now);
        annotate_alerts(&state, &mut alerts, now);
        let silences = visible_silences(&token, &state, now);
        let replication = server.replication.json();
        let ops = &server.operations;
        let recent: Vec<Value> = ops
            .history(None, None, 40)
            .map_err(ApiError::storage)?
            .into_iter()
            // Runs of a job that no longer exists are shown to administrators of every namespace only, as in `runs`.
            .filter(|entry| entry["state"] != "started" && match state.jobs.get(entry["job"].as_str().unwrap_or_default()) {
                Some(job) => covers(&token, &job.scope),
                None => token.global(),
            })
            .take(10)
            .collect();
        server.insight.alerts_since(&token, &mut alerts, now);
        let insight = &server.insight;
        Ok(Json(json!({
            "time": time_text(now),
            "server": {
                "version": env!("CARGO_PKG_VERSION"),
                "status": if namespaces.iter().any(|ns| ns["usage"]["failed"] == true) { "degraded" } else { "ok" },
                "started": time_text(server.started), "uptime_seconds": (now - server.started).max(0) / 1_000_000_000,
                "tls": server.tls, "insecure_http_allowed": server.insecure_http_allowed,
                "scheduler": if server.control.persistent() { "running" } else { "off" },
                // This process, as the operating system reports it: server-wide, so global administrators only.
                "process": token.global().then(|| {
                    let usage = super::process::usage();
                    json!({
                        "cpu_percent": insight.cpu_percent(), "cpu_seconds": usage.cpu_seconds,
                        "memory_bytes": usage.memory_bytes, "cores": super::process::cores(),
                    })
                }),
            },
            "ingest": {
                "records_per_second": ops.ingest_rate(),
                // Server-wide counters: administrators of some namespaces only see their own namespaces' figures.
                "accepted_records": token.global().then(|| insight.accepted.load(Ordering::Relaxed)),
                "rejected": if token.global() { insight.rejected.json() } else { Value::Null },
            },
            "namespaces": {"count": namespaces.len(), "by_state": by_state, "records": records, "bytes": bytes},
            "storage": {
                "hot": {"bytes": bytes, "disk_free": free, "disk_total": total},
                "backups": server.backup_dir.is_some(), "archive": server.archive_dir.is_some(),
                // Where backups go is server configuration: namespace administrators only learn that there is a copy.
                "remote": server.remote.as_ref().map(|target| if token.global() {
                    let mut remote = target.describe();
                    remote["last_upload"] = insight.last_upload();
                    remote
                } else {
                    json!({"configured": true})
                }),
                "dirs": if token.global() { insight.dirs() } else { Value::Null },
                "encryption": {
                    "backups_and_archives": server.keys.is_some(),
                    "key_id": server.keys.as_ref().filter(|_| token.global()).map(|keys| keys.active_id()),
                    "keys": server.keys.as_ref().map_or(0, |keys| keys.ids().len()),
                    "live_data": server.encrypt_data,
                },
                // Where tiers go is server configuration, like the remote backup target.
                "warm": match &server.tiers {
                    Some(tiers) => json!({
                        "available": true,
                        "target": token.global().then(|| tiers.target.describe()["location"].clone()),
                        "cache": tiers.cache.describe(),
                    }),
                    None => json!({"available": false, "note": "start the server with --tier-storage s3://bucket/prefix"}),
                },
            },
            "replication": if token.global() { Value::Object(replication) } else { Value::Null },
            "operations": {
                "running": ops.running(), "succeeded": ops.succeeded.load(Ordering::Relaxed),
                "failed": ops.failed.load(Ordering::Relaxed), "interrupted": ops.interrupted.load(Ordering::Relaxed),
                "recent": recent,
            },
            "alerts": alerts,
            "silences": silences,
        })))
    })
    .await
}

/// Alert kinds whose target is a namespace; the others concern the whole server, a job or a token.
const NAMESPACED_ALERTS: [&str; 5] = [
    "namespace_failed",
    "quota_exceeded",
    "quota_near",
    "legal_hold",
    "replication_failed",
];
/// Every alert kind, for silences by kind.
const ALERT_KINDS: [&str; 11] = [
    "namespace_failed",
    "quota_exceeded",
    "quota_near",
    "legal_hold",
    "replication_failed",
    "disk_low",
    "job_failed",
    "token_expiring",
    "fenced",
    "control_replication_failed",
    "audit_dropped",
];

/// The namespace an alert id concerns, when its kind is about one.
fn alert_namespace(id: &str) -> Option<&str> {
    let (kind, target) = id.split_once(':')?;
    (NAMESPACED_ALERTS.contains(&kind) && !target.is_empty()).then_some(target)
}

/// Whether `token` sees a silence or a history entry: everything for a global administrator; otherwise what concerns
/// its namespaces, and what it did itself.
fn alerting_visible(token: &Token, id: &str, by: &str) -> bool {
    token.global()
        || by == token.id
        || alert_namespace(id).is_some_and(|ns| token.allows_namespace(ns))
}

/// Marks each alert acknowledged or silenced from the control state.
fn annotate_alerts(state: &control::State, alerts: &mut [Value], now: i64) {
    for alert in alerts {
        let id = alert["id"].as_str().unwrap_or_default().to_owned();
        if let Some(ack) = state.alerting.acks.get(&id) {
            alert["acknowledged"] = json!({"by": ack.by, "at": time_text(ack.at), "note": Some(&ack.note).filter(|n| !n.is_empty())});
        }
        if let Some(silence) = state
            .alerting
            .silences
            .iter()
            .find(|s| s.until > now && s.matches(&id))
        {
            alert["silenced"] = silence_view(silence);
        }
    }
}

fn silence_view(silence: &control::Silence) -> Value {
    json!({
        "id": silence.id, "matcher": silence.matcher, "until": time_text(silence.until), "reason": silence.reason,
        "by": silence.by, "at": time_text(silence.at),
    })
}

fn visible_silences(token: &Token, state: &control::State, now: i64) -> Vec<Value> {
    state
        .alerting
        .silences
        .iter()
        .filter(|s| s.until > now && alerting_visible(token, &s.matcher, &s.by))
        .map(silence_view)
        .collect()
}

/// The alerts `token` sees now.
fn current_alerts(server: &Server, token: &Token, now: i64) -> ApiResult<Vec<Value>> {
    let namespaces: Vec<Value> = visible_namespaces(server, token)?
        .into_iter()
        .map(|(name, config)| describe(server, &name, config.as_ref()))
        .collect();
    let state = server.control.read().clone();
    Ok(compute_alerts(server, token, &namespaces, &state, now))
}

/// Evaluates the server's alerts on its own (every 30 seconds, from the scheduler loop): records raised and cleared
/// alerts in the history, forgets the acknowledgements of alerts that cleared, and removes expired silences. A
/// replica only follows its primary's control plane, so it does not evaluate.
pub fn evaluate_alerts(server: &Server) {
    if server.ha.role() == super::ha::Role::Replica {
        return;
    }
    let now = now_nanos();
    let token = Token::system();
    let alerts = match current_alerts(server, &token, now) {
        Ok(alerts) => alerts,
        Err(error) => {
            eprintln!("alert evaluation: {}", error.1);
            return;
        }
    };
    let time = time_text(now);
    if let Err(error) = server.alert_log.transitions(&alerts, &time) {
        eprintln!("alert history: {error}");
    }
    let raised: BTreeSet<&str> = alerts
        .iter()
        .filter_map(|alert| alert["id"].as_str())
        .collect();
    let (stale, expired) = {
        let state = server.control.read();
        let stale: Vec<String> = state
            .alerting
            .acks
            .keys()
            .filter(|id| !raised.contains(id.as_str()))
            .cloned()
            .collect();
        let expired: Vec<control::Silence> = state
            .alerting
            .silences
            .iter()
            .filter(|s| s.until <= now)
            .cloned()
            .collect();
        (stale, expired)
    };
    if stale.is_empty() && expired.is_empty() {
        return;
    }
    let changed = server.control.update(|state| {
        state.alerting.acks.retain(|id, _| !stale.contains(id));
        state.alerting.silences.retain(|s| s.until > now);
        Ok::<_, std::io::Error>(())
    });
    if let Err(error) = changed {
        eprintln!("alert state: {error}");
        return;
    }
    for silence in expired {
        let _ = server.alert_log.append(json!({
            "time": time, "event": "silence_expired", "id": silence.matcher, "silence": silence.id,
            "by": silence.by, "reason": silence.reason,
        }));
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AckBody {
    id: String,
    note: Option<String>,
}

fn short_text(text: Option<String>, what: &str, required: bool) -> ApiResult<String> {
    let text = text.unwrap_or_default().trim().to_owned();
    if required && text.is_empty() {
        return Err(ApiError::invalid(format!("give a {what}")));
    }
    if text.chars().count() > 500 {
        return Err(ApiError::invalid(format!(
            "the {what} is longer than 500 characters"
        )));
    }
    Ok(text)
}

/// Acknowledges an alert that is raised now: it stays listed but no longer counts as needing attention, until it
/// clears (then the acknowledgement is forgotten and the alert counts again if it comes back).
pub async fn ack_alert(
    State(server): Shared,
    headers: HeaderMap,
    Json(body): Json<AckBody>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let note = short_text(body.note, "note", false)?;
    let id = body.id;
    let server2 = server.clone();
    let caller = token.clone();
    let (alert, ack) = blocking(move || {
        let now = now_nanos();
        let alert = current_alerts(&server2, &caller, now)?
            .into_iter()
            .find(|alert| alert["id"] == id.as_str())
            .ok_or_else(|| not_found("alert_not_found", "this alert is not raised now"))?;
        let ack = control::AlertAck {
            by: caller.id.clone(),
            at: now,
            note,
        };
        server2.control.update(|state| {
            state.alerting.acks.insert(id.clone(), ack.clone());
            Ok::<_, ApiError>(())
        })?;
        Ok((alert, ack))
    })
    .await?;
    let id = alert["id"].as_str().unwrap_or_default();
    let _ = server.alert_log.append(json!({
        "time": time_text(ack.at), "event": "acknowledged", "id": id, "kind": alert["kind"], "level": alert["level"],
        "target": alert["target"], "message": alert["message"], "by": ack.by, "note": Some(&ack.note).filter(|n| !n.is_empty()),
    }));
    server.audit.action(
        &token,
        "alert.acknowledge",
        id,
        alert_namespace(id),
        json!({"note": ack.note}),
    );
    Ok(Json(
        json!({"id": id, "acknowledged": {"by": ack.by, "at": time_text(ack.at), "note": ack.note}}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertId {
    id: String,
}

pub async fn unack_alert(
    State(server): Shared,
    headers: HeaderMap,
    Json(body): Json<AlertId>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let id = body.id;
    if !alerting_visible(&token, &id, "") {
        // Acknowledgements of alerts outside its namespaces are hidden from it, so they are "not found".
        let ack = server.control.read().alerting.acks.get(&id).cloned();
        if ack.is_none_or(|ack| ack.by != token.id) {
            return Err(not_found("ack_not_found", "this alert is not acknowledged"));
        }
    }
    let server2 = server.clone();
    let id2 = id.clone();
    blocking(move || {
        server2.control.update(|state| {
            state
                .alerting
                .acks
                .remove(&id2)
                .map(drop)
                .ok_or_else(|| not_found("ack_not_found", "this alert is not acknowledged"))
        })
    })
    .await?;
    let _ = server.alert_log.append(json!({"time": time_text(now_nanos()), "event": "unacknowledged", "id": id, "by": token.id}));
    server.audit.action(
        &token,
        "alert.unacknowledge",
        &id,
        alert_namespace(&id),
        json!({}),
    );
    Ok(Json(json!({"id": id, "acknowledged": null})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SilenceBody {
    /// An alert id (`kind:target`) or a kind alone.
    matcher: String,
    /// How long, as a duration (`1h`, `3d`); from one minute to 30 days.
    #[serde(rename = "for")]
    duration: String,
    reason: Option<String>,
}

/// Silences the alerts that match for a while: they stay listed, marked silenced, and stop counting as needing
/// attention. A kind alone, or an alert of the whole server, needs an administrator of every namespace.
pub async fn silence_alerts(
    State(server): Shared,
    headers: HeaderMap,
    Json(body): Json<SilenceBody>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let reason = short_text(body.reason, "reason", true)?;
    let matcher = body.matcher.trim().to_owned();
    let kind = matcher.split(':').next().unwrap_or_default();
    if !ALERT_KINDS.contains(&kind) {
        return Err(ApiError::invalid(
            "matcher must be an alert id (kind:target) or an alert kind",
        ));
    }
    let span = control::duration(&body.duration)
        .filter(|span| (60_000_000_000..=30 * 86_400_000_000_000).contains(span))
        .ok_or_else(|| ApiError::invalid("for must be a duration from 1m to 30d"))?;
    let namespaced = alert_namespace(&matcher).map(str::to_owned);
    if !token.global()
        && namespaced
            .as_deref()
            .is_none_or(|ns| !token.allows_namespace(ns))
    {
        return Err(forbidden(
            "only an administrator of every namespace can silence this",
        ));
    }
    let now = now_nanos();
    let silence = control::Silence {
        id: hex(&new_key().map_err(ApiError::storage)?[..6]),
        matcher,
        until: now + span,
        reason,
        by: token.id.clone(),
        at: now,
    };
    let stored = silence.clone();
    let server2 = server.clone();
    blocking(move || {
        server2.control.update(|state| {
            state.alerting.silences.retain(|s| s.until > now);
            if state.alerting.silences.len() >= 200 {
                return Err(conflict(
                    "too_many_silences",
                    "200 silences are active; remove some first",
                ));
            }
            state.alerting.silences.push(stored);
            Ok(())
        })
    })
    .await?;
    let view = silence_view(&silence);
    let _ = server.alert_log.append(json!({
        "time": time_text(now), "event": "silenced", "id": silence.matcher, "silence": silence.id, "by": silence.by,
        "reason": silence.reason, "until": time_text(silence.until),
    }));
    server.audit.action(
        &token,
        "alert.silence",
        &silence.matcher,
        namespaced.as_deref(),
        json!({"silence": silence.id, "until": time_text(silence.until), "reason": silence.reason}),
    );
    Ok(Json(view))
}

pub async fn remove_silence(
    State(server): Shared,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let found = server
        .control
        .read()
        .alerting
        .silences
        .iter()
        .find(|s| s.id == id)
        .cloned();
    let silence = found
        .filter(|s| alerting_visible(&token, &s.matcher, &s.by))
        .ok_or_else(|| not_found("silence_not_found", "silence not found"))?;
    let server2 = server.clone();
    let id2 = id.clone();
    blocking(move || {
        server2.control.update(|state| {
            state.alerting.silences.retain(|s| s.id != id2);
            Ok::<_, ApiError>(())
        })
    })
    .await?;
    let _ = server.alert_log.append(json!({
        "time": time_text(now_nanos()), "event": "unsilenced", "id": silence.matcher, "silence": silence.id, "by": token.id,
    }));
    server.audit.action(
        &token,
        "alert.unsilence",
        &silence.matcher,
        alert_namespace(&silence.matcher),
        json!({"silence": silence.id}),
    );
    Ok(Json(json!({"id": id, "removed": true})))
}

#[derive(Deserialize)]
pub struct HistoryQuery {
    limit: Option<usize>,
    before: Option<String>,
}

/// Raised and cleared alerts, acknowledgements and silences, newest first, paged with `before`.
pub async fn alert_history(
    State(server): Shared,
    headers: HeaderMap,
    Query(q): Query<HistoryQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let limit = q.limit.unwrap_or(100).clamp(1, 1000);
    blocking(move || {
        let (entries, next) = server
            .alert_log
            .history(q.before.as_deref(), limit, |entry| {
                alerting_visible(
                    &token,
                    entry["id"].as_str().unwrap_or_default(),
                    entry["by"].as_str().unwrap_or_default(),
                )
            });
        Ok(Json(json!({"entries": entries, "next_before": next})))
    })
    .await
}

// ---------------------------------------------------------------------------------------------------------------
// Jobs

fn job_view(server: &Server, job: &Job) -> Value {
    let mut value = json!(job);
    value["running"] = json!(server.operations.is_running(&job.id));
    value["status"]["next_due"] = json!(job.status.next_due.map(time_text));
    value["status"]["last_finished"] = json!(job.status.last_finished.map(time_text));
    value["created"] = json!(time_text(job.created));
    value
}

pub async fn list_jobs(State(server): Shared, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let jobs: Vec<Value> = server
        .control
        .read()
        .jobs
        .values()
        .filter(|job| covers(&token, &job.scope))
        .map(|job| job_view(&server, job))
        .collect();
    Ok(Json(
        json!({"jobs": jobs, "running": server.operations.running()}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobBody {
    kind: Option<JobKind>,
    namespace: Option<String>,
    every: Option<String>,
    cron: Option<String>,
    /// On update: `true` removes the schedule, so the job runs only when started by hand.
    manual: Option<bool>,
    enabled: Option<bool>,
    max_retries: Option<u32>,
    options: Option<Value>,
}

fn check_options(kind: JobKind, options: &Value) -> ApiResult<()> {
    let allowed: &[&str] = match kind {
        JobKind::Retention => &["dry_run"],
        JobKind::Backup => &["keep"],
        JobKind::VerifyBackups => &["deep"],
        JobKind::RestoreTest => &["source"],
        JobKind::Compact => &["policy", "target_mb"],
        JobKind::Tiering => &["dry_run"],
        _ => &[],
    };
    match options {
        Value::Null => Ok(()),
        Value::Object(map) if map.keys().all(|key| allowed.contains(&key.as_str())) => Ok(()),
        _ => Err(ApiError::invalid(format!(
            "options for {} are: {}",
            kind.name(),
            allowed.join(", ")
        ))),
    }
}

pub async fn create_job(
    State(server): Shared,
    headers: HeaderMap,
    Json(body): Json<JobBody>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let kind = body.kind.ok_or_else(|| ApiError::invalid("give kind"))?;
    let namespace = body.namespace.unwrap_or_else(|| "*".into());
    // `*` means "every namespace this administrator covers" (the job keeps the creator's scope).
    if namespace != "*" {
        token.namespace(Some(&namespace))?;
    }
    if kind == JobKind::PurgeTrash && namespace != "*" {
        return Err(ApiError::invalid(
            "purge_trash covers every namespace in scope; use namespace \"*\"",
        ));
    }
    if matches!(
        kind,
        JobKind::Backup | JobKind::VerifyBackups | JobKind::RestoreTest
    ) && server.backup_dir.is_none()
    {
        return Err(conflict(
            "backup_not_configured",
            "start the server with a backup directory",
        ));
    }
    let options = body.options.unwrap_or(Value::Null);
    check_options(kind, &options)?;
    let schedule = Schedule {
        every: body.every,
        cron: body.cron,
    };
    let now = now_nanos();
    let next = operations::next_due(&schedule, now).map_err(ApiError::invalid)?;
    let job = Job {
        id: new_id("job")?,
        kind,
        namespace,
        schedule,
        enabled: body.enabled.unwrap_or(true),
        max_retries: body.max_retries.unwrap_or(3).min(10),
        options,
        created: now,
        created_by: token.id.clone(),
        scope: if token.global() {
            vec!["*".into()]
        } else {
            token.namespaces.clone()
        },
        status: JobStatus {
            next_due: next,
            ..JobStatus::default()
        },
    };
    let stored = job.clone();
    let server2 = server.clone();
    blocking(move || {
        server2.control.update(|state| {
            if state.jobs.len() >= 500 {
                return Err(conflict("too_many_jobs", "at most 500 jobs"));
            }
            state.jobs.insert(stored.id.clone(), stored);
            Ok(())
        })
    })
    .await?;
    server.audit.action(
        &token,
        "job.create",
        &job.id,
        (job.namespace != "*").then_some(job.namespace.as_str()),
        json!({"kind": kind.name(), "schedule": job.schedule}),
    );
    server.operations.wake();
    Ok(Json(job_view(&server, &job)))
}

fn job_for(server: &Server, token: &Token, id: &str) -> ApiResult<Job> {
    server
        .control
        .read()
        .jobs
        .get(id)
        .filter(|job| covers(token, &job.scope))
        .cloned()
        .ok_or_else(|| not_found("job_not_found", "job not found"))
}

pub async fn update_job(
    State(server): Shared,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<JobBody>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let mut job = job_for(&server, &token, &id)?;
    if body.kind.is_some() || body.namespace.is_some() {
        return Err(ApiError::invalid(
            "kind and namespace cannot change; create another job",
        ));
    }
    if body.manual == Some(true) {
        if body.every.is_some() || body.cron.is_some() {
            return Err(ApiError::invalid("give manual, or every or cron, not both"));
        }
        job.schedule = Schedule::default();
        job.status.next_due = None;
    } else if body.every.is_some() || body.cron.is_some() {
        job.schedule = Schedule {
            every: body.every,
            cron: body.cron,
        };
        job.status.next_due =
            operations::next_due(&job.schedule, now_nanos()).map_err(ApiError::invalid)?;
    }
    if let Some(enabled) = body.enabled {
        job.enabled = enabled;
    }
    if let Some(retries) = body.max_retries {
        job.max_retries = retries.min(10);
    }
    if let Some(options) = body.options {
        check_options(job.kind, &options)?;
        job.options = options;
    }
    let stored = job.clone();
    let server2 = server.clone();
    blocking(move || {
        server2.control.update(|state| {
            let current = state
                .jobs
                .get_mut(&stored.id)
                .ok_or_else(|| not_found("job_not_found", "job not found"))?;
            let status = current.status.clone();
            *current = stored;
            // Keep what the engine recorded meanwhile, except a new schedule's due time.
            let next = current.status.next_due;
            current.status = JobStatus {
                next_due: next,
                ..status
            };
            Ok(())
        })
    })
    .await?;
    server.audit.action(
        &token,
        "job.update",
        &id,
        None,
        json!({"enabled": job.enabled, "schedule": job.schedule}),
    );
    server.operations.wake();
    let job = job_for(&server, &token, &id)?;
    Ok(Json(job_view(&server, &job)))
}

pub async fn delete_job(
    State(server): Shared,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    job_for(&server, &token, &id)?;
    if server.operations.is_running(&id) {
        return Err(conflict(
            "job_running",
            "the job is running; cancel it or wait",
        ));
    }
    let server2 = server.clone();
    let id2 = id.clone();
    blocking(move || {
        server2.control.update(|state| {
            state.jobs.remove(&id2);
            Ok::<_, std::io::Error>(())
        })?;
        Ok(())
    })
    .await?;
    server
        .audit
        .action(&token, "job.delete", &id, None, Value::Null);
    Ok(Json(json!({"id": id, "deleted": true})))
}

pub async fn run_job(
    State(server): Shared,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    job_for(&server, &token, &id)?;
    if server.operations.is_running(&id) {
        return Err(conflict("job_running", "the job is already running"));
    }
    let server2 = server.clone();
    let id2 = id.clone();
    blocking(move || {
        server2.control.update(|state| {
            let job = state
                .jobs
                .get_mut(&id2)
                .ok_or_else(|| not_found("job_not_found", "job not found"))?;
            job.status.next_due = Some(now_nanos());
            job.status.attempts = 0;
            if !job.enabled {
                return Err(conflict("job_disabled", "enable the job before running it"));
            }
            Ok(())
        })
    })
    .await?;
    server
        .audit
        .action(&token, "job.run", &id, None, Value::Null);
    server.operations.wake();
    Ok(Json(json!({"id": id, "queued": true})))
}

pub async fn cancel_job(
    State(server): Shared,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let job = job_for(&server, &token, &id)?;
    let running = server.operations.cancel(&id);
    if !running {
        // A pending retry is dropped; the job waits for its next scheduled time.
        let server2 = server.clone();
        blocking(move || {
            server2.control.update(|state| {
                if let Some(current) = state.jobs.get_mut(&job.id) {
                    current.status.attempts = 0;
                    current.status.next_due = operations::next_due(&current.schedule, now_nanos())
                        .ok()
                        .flatten();
                }
                Ok::<_, std::io::Error>(())
            })?;
            Ok(())
        })
        .await?;
    }
    server.audit.action(
        &token,
        "job.cancel",
        &id,
        None,
        json!({"was_running": running}),
    );
    Ok(Json(json!({
        "id": id, "running": running,
        "note": if running { "the job stops before its next namespace; the current one finishes" } else { "no run in progress; pending retries were dropped" },
    })))
}

pub async fn runs(
    State(server): Shared,
    headers: HeaderMap,
    Query(q): Query<LimitQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let limit = q.limit.unwrap_or(100).clamp(1, 1000);
    blocking(move || {
        let jobs = server.control.read().jobs.clone();
        // One more than asked tells whether an older page exists.
        let mut entries: Vec<Value> = server
            .operations
            .history(q.job.as_deref(), q.before.as_deref(), usize::MAX)
            .map_err(ApiError::storage)?
            .into_iter()
            .filter(|entry| {
                // Runs of deleted jobs stay visible to global administrators only.
                jobs.get(entry["job"].as_str().unwrap_or_default())
                    .map_or(token.global(), |job| covers(&token, &job.scope))
            })
            .take(limit + 1)
            .collect();
        let more = entries.len() > limit;
        entries.truncate(limit);
        let next = more
            .then(|| entries.last().map(|entry| entry["time"].clone()))
            .flatten();
        Ok(Json(json!({"runs": entries, "next_before": next})))
    })
    .await
}

// ---------------------------------------------------------------------------------------------------------------
// Backups

pub async fn list_backups(
    State(server): Shared,
    headers: HeaderMap,
    Query(q): Query<NsQuery>,
) -> ApiResult<Json<Value>> {
    let (_, ns) = admin_namespace(&server, &headers, q.ns.as_deref())?;
    blocking(move || {
        let root = backups::root(&server)?;
        // An unreachable remote copy must not hide the local backups, the ones to restore from while it is down:
        // they are listed with "remote": null (unknown) and the reason in "remote_error".
        let (remote, remote_error): (Option<Vec<String>>, Option<String>) = match server.remote.as_deref() {
            Some(target) => match super::remote::list(target, &ns) {
                Ok(names) => (Some(names), None),
                Err(error) => (None, Some(error.to_string())),
            },
            None => (None, None),
        };
        let describe = |name: &str, manifest: &Value, local: bool| {
            json!({
                "backup": name, "created": manifest["created"], "records": manifest["records"],
                "bytes": manifest["bytes"], "reused_bytes": manifest["reused_bytes"],
                "last_sequence": manifest["last_sequence"], "segments": manifest["segments"].as_array().map(Vec::len),
                "manifest": manifest.is_object(), "key_id": manifest["encryption"]["key_id"],
                "local": local, "remote": remote.as_ref().map(|names| names.iter().any(|n| n == name)),
            })
        };
        let local = backups::list(&root, &ns).map_err(ApiError::storage)?;
        let mut items: Vec<(String, Value)> = local
            .iter()
            .map(|(name, _, manifest)| (name.clone(), describe(name, manifest, true)))
            .collect();
        if let (Some(target), Some(names)) = (server.remote.as_deref(), &remote) {
            for name in names.iter().filter(|name| !local.iter().any(|(n, ..)| n == *name)) {
                let manifest: Value = target
                    .s3
                    .get_bytes(&target.s3.key(&format!("{}/backups/{name}/BACKUP.json", ns.replace('/', "~"))))
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .unwrap_or(Value::Null);
                items.push((name.clone(), describe(name, &manifest, false)));
            }
        }
        items.sort_by(|a, b| b.0.cmp(&a.0));
        let items: Vec<Value> = items.into_iter().map(|(_, item)| item).collect();
        let mut body = json!({"namespace": ns, "backups": items, "remote": server.remote.as_ref().map(|t| t.s3.target())});
        if let Some(error) = remote_error {
            body["remote_error"] = json!(error);
        }
        Ok(Json(body))
    })
    .await
}

fn backup_path(server: &Server, ns: &str, name: &str) -> ApiResult<PathBuf> {
    valid_backup_name(name)?;
    let path = backups::namespace_dir(&backups::root(server)?, ns).join(name);
    if !backups::is_backup(&path) {
        return Err(not_found("backup_not_found", "backup not found"));
    }
    Ok(path)
}

pub async fn verify_backup(
    State(server): Shared,
    headers: HeaderMap,
    Query(q): Query<NsQuery>,
) -> ApiResult<Json<Value>> {
    let (token, ns) = admin_namespace(&server, &headers, q.ns.as_deref())?;
    let name = q.backup.clone().unwrap_or_default();
    let remote = remote_source(&server, &q)?;
    let deep = q.deep.unwrap_or(false);
    blocking(move || {
        let mut result = if let Some(target) = remote {
            valid_backup_name(&name)?;
            super::remote::verify(&target, &ns, &name, deep).map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    not_found("backup_not_found", &error.to_string())
                } else {
                    super::remote::remote_error(error)
                }
            })?
        } else {
            let path = backup_path(&server, &ns, &name)?;
            backups::verify(&path, server.keys.as_deref(), &server.work_dir())
                .map_err(ApiError::storage)?
        };
        result["namespace"] = json!(ns);
        result["backup"] = json!(name);
        server.audit.action(
            &token,
            "backup.verify",
            &name,
            Some(&ns),
            json!({"ok": result["ok"]}),
        );
        Ok(Json(result))
    })
    .await
}

/// Restores a backup of `from` (default: `ns`) as namespace `ns`, which must not exist.
pub async fn restore_backup(
    State(server): Shared,
    headers: HeaderMap,
    Query(q): Query<NsQuery>,
) -> ApiResult<Json<Value>> {
    let (token, ns) = admin_namespace(&server, &headers, q.ns.as_deref())?;
    confirmed(&q, &ns)?;
    let from = token
        .namespace(Some(q.from.as_deref().unwrap_or(&ns)))?
        .to_owned();
    let name = q.backup.clone().unwrap_or_default();
    let remote = remote_source(&server, &q)?;
    blocking(move || {
        let path = match &remote {
            Some(_) => {
                valid_backup_name(&name)?;
                PathBuf::new()
            }
            None => backup_path(&server, &from, &name)?,
        };
        if server.control.read().namespaces.get(&ns).is_some_and(|config| config.state != NamespaceState::Active) {
            return Err(conflict("invalid_state", "the namespace is deleted or disabled; purge or recover it first, or restore under another name"));
        }
        let allow_plaintext = q.allow_plaintext.unwrap_or(false);
        let restore = |path: &std::path::Path| {
            backups::restore_into(
                path,
                &server.store_path(&ns),
                server.keys.as_deref(),
                &server.work_dir(),
                backups::Expect {
                    namespace: Some(&from),
                    allow_plaintext,
                },
            )
        };
        let mut result = match &remote {
            Some(target) => super::remote::with_download(&server, target, &from, &name, restore)?,
            None => restore(&path)?,
        };
        server.open(&ns, false)?;
        server.control.update(|state| {
            let config = state.namespaces.entry(ns.clone()).or_default();
            if config.created == 0 {
                config.created = now_nanos();
            }
            Ok::<_, std::io::Error>(())
        })?;
        server.audit.action(&token, "backup.restore", &name, Some(&ns), json!({"from": from, "source": if remote.is_some() { "remote" } else { "local" }}));
        result["namespace"] = json!(ns);
        result["backup"] = json!(name);
        result["from"] = json!(from);
        Ok(Json(result))
    })
    .await
}

pub async fn backup_now(
    State(server): Shared,
    headers: HeaderMap,
    Query(q): Query<NsQuery>,
) -> ApiResult<Json<Value>> {
    let (token, ns) = admin_namespace(&server, &headers, q.ns.as_deref())?;
    let permit = server.readers.clone().try_acquire_owned().map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "overloaded",
            "query slots are occupied",
        )
    })?;
    blocking(move || {
        let _permit = permit;
        let result =
            operations::with_admin_lock(&server, &ns, |_| backups::create(&server, &ns, None))?;
        server.audit.action(
            &token,
            "backup.create",
            result["backup"].as_str().unwrap_or_default(),
            Some(&ns),
            json!({"records": result["records"]}),
        );
        Ok(Json(result))
    })
    .await
}
