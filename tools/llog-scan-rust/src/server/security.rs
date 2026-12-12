//! Encryption of live data seen and handled by administrators (ADR-0015): which namespaces are encrypted and
//! under which data keys, data key rotation, rewrapping under a new key-encryption key, and the migration that
//! rewrites old segments under the namespace's current state (its active data key, or plaintext).
//!
//! Key material never leaves the process: responses carry key IDs, providers and dates only.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::task::spawn_blocking;

use super::auth::ADMIN;
use super::{ApiError, ApiResult, Server, datakeys};
use flate2::Compression;

#[derive(Deserialize)]
pub struct NamespaceQuery {
    ns: Option<String>,
    dry_run: Option<bool>,
}

/// How the segments of a namespace are stored: plaintext, or encrypted under which data key.
fn segment_states(namespace: &super::Namespace) -> (u64, BTreeMap<String, u64>) {
    let snapshot = namespace.snapshot();
    let (mut plaintext, mut by_key) = (0, BTreeMap::new());
    for segment in &snapshot.segments {
        match key_of(segment) {
            Some(id) => *by_key.entry(id).or_insert(0u64) += 1,
            None => plaintext += 1,
        }
    }
    (plaintext, by_key)
}

/// The data key of a segment's frames, `None` when it is plaintext (a remote segment's stub records it).
fn key_of(segment: &super::store::Segment) -> Option<String> {
    match &segment.remote {
        Some(remote) => remote.key_id.clone(),
        None => datakeys::segment_key(&segment.path),
    }
}

/// The key ID new segments of a namespace are written under, `None` when they are plaintext.
fn current_key(server: &Server, namespace: &super::Namespace) -> Option<String> {
    let path = server.store_path(&namespace.name);
    (server.encrypt_data && server.data_keys.is_some())
        .then(|| {
            datakeys::describe(&path)["active"]
                .as_str()
                .map(str::to_owned)
        })
        .flatten()
}

/// `GET /v1/admin/security`: the key provider, and per namespace its data keys and how its segments are stored.
pub async fn status(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    spawn_blocking(move || {
        let names = server.list(&token).map_err(ApiError::storage)?;
        let mut namespaces = Vec::new();
        for name in names {
            let path = server.store_path(&name);
            let entry = match server.open(&name, false) {
                Ok(namespace) => {
                    let (plaintext, by_key) = segment_states(&namespace);
                    let current = current_key(&server, &namespace);
                    let stale: u64 = by_key
                        .iter()
                        .filter(|(id, _)| Some(id.as_str()) != current.as_deref())
                        .map(|(_, count)| count)
                        .sum::<u64>()
                        + if current.is_some() { plaintext } else { 0 };
                    json!({
                        "namespace": name, "available": true, "encrypted": current.is_some(),
                        "data_keys": datakeys::describe(&path),
                        "segments": {"plaintext": plaintext, "by_key": by_key, "to_migrate": stale},
                    })
                }
                // a namespace whose keys cannot be unwrapped is reported, not hidden
                Err(error) => json!({
                    "namespace": name, "available": false, "error": error.message(),
                    "data_keys": datakeys::describe(&path),
                }),
            };
            namespaces.push(entry);
        }
        let global = token.global();
        Ok(Json(json!({
            "encrypt_data": server.encrypt_data,
            "provider": if global { server.data_keys.as_ref().map(|keys| keys.provider().describe()) } else { None },
            "backups_encrypted": server.keys.is_some(),
            "algorithm": "XChaCha20-Poly1305 per frame; data keys wrapped by the provider's key-encryption key",
            "namespaces": namespaces,
        })))
    })
    .await
    .map_err(ApiError::storage)?
}

fn data_keys(server: &Server) -> ApiResult<Arc<datakeys::DataKeys>> {
    match (&server.data_keys, server.encrypt_data) {
        (Some(keys), true) => Ok(keys.clone()),
        _ => Err(ApiError::new(
            StatusCode::CONFLICT,
            "encryption_off",
            "live data is not encrypted: start the server with --encrypt-data and a key provider",
        )),
    }
}

/// `POST /v1/admin/keys/rotate?ns=`: a new data key for the namespace. New segments use it; older segments keep
/// opening with their keys until `keys/migrate` rewrites them.
pub async fn rotate(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(args): Query<NamespaceQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let ns = token.namespace(args.ns.as_deref())?.to_owned();
    let keys = data_keys(&server)?;
    spawn_blocking(move || {
        let namespace = server.open(&ns, false)?;
        let _admin = namespace.admin.lock().expect("admin operation");
        let path = server.store_path(&ns);
        let sealer = keys.rotate(&path, &namespace.store_id).map_err(|error| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "keys_unavailable",
                error.to_string(),
            )
        })?;
        namespace
            .writer
            .lock()
            .expect("writer lock")
            .set_sealer(Some(sealer))
            .map_err(ApiError::storage)?;
        let described = datakeys::describe(&path);
        server.audit.action(
            &token,
            "keys.rotate",
            &ns,
            Some(&ns),
            json!({"active": described["active"]}),
        );
        Ok(Json(
            json!({"namespace": ns, "active": described["active"], "data_keys": described}),
        ))
    })
    .await
    .map_err(ApiError::storage)?
}

/// `POST /v1/admin/keys/rewrap`: wraps every data key of every namespace again with the provider's current
/// key-encryption key, after it was rotated. Records are not rewritten. Global administrators only.
pub async fn rewrap(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    if !token.global() {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "rewrapping needs a global administrator",
        ));
    }
    let Some(keys) = server.data_keys.clone() else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "encryption_off",
            "no key provider is configured",
        ));
    };
    spawn_blocking(move || {
        let mut changed = BTreeMap::new();
        for name in server.list_all().map_err(ApiError::storage)? {
            let path = server.store_path(&name);
            if !path.join(datakeys::FILE).is_file() {
                continue;
            }
            let count = keys.rewrap(&path).map_err(|error| {
                ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "keys_unavailable",
                    format!("{name}: {error}"),
                )
            })?;
            changed.insert(name, count);
        }
        server.audit.action(
            &token,
            "keys.rewrap",
            "*",
            None,
            json!({"rewrapped": changed}),
        );
        Ok(Json(
            json!({"kek": keys.provider().current_kek().ok(), "rewrapped": changed}),
        ))
    })
    .await
    .map_err(ApiError::storage)?
}

/// `POST /v1/admin/keys/migrate?ns=[&dry_run=true]`: rewrites the sealed segments that are not under the
/// namespace's current state (its active data key, or plaintext when encryption is off). Sequence numbers, and so
/// event references, do not change; one segment is rewritten at a time, so an interruption leaves each segment
/// either old or new, never half-written.
pub async fn migrate(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(args): Query<NamespaceQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    let ns = token.namespace(args.ns.as_deref())?.to_owned();
    let dry_run = args.dry_run.unwrap_or(false);
    spawn_blocking(move || {
        let namespace = server.open(&ns, false)?;
        let _admin = namespace.admin.lock().expect("admin operation");
        let current = current_key(&server, &namespace);
        let pending: Vec<_> = namespace
            .snapshot()
            .segments
            .iter()
            .filter(|segment| segment.sealed && key_of(segment) != current)
            .cloned()
            .collect();
        let (mut rewritten, mut bytes) = (0u64, 0u64);
        if !dry_run {
            for segment in &pending {
                bytes += std::fs::metadata(&segment.path).map(|meta| meta.len()).unwrap_or(0);
                super::ops::rewrite(&namespace, vec![segment.clone()], None, Compression::default(), "migrate_refused")?;
                rewritten += 1;
            }
            server.audit.action(&token, "keys.migrate", &ns, Some(&ns),
                json!({"target": current, "segments": rewritten}));
        }
        let (plaintext, by_key) = segment_states(&namespace);
        Ok(Json(json!({
            "namespace": ns, "dry_run": dry_run, "target": current.as_deref().unwrap_or("plaintext"),
            "segments_pending": pending.len(), "segments_rewritten": rewritten, "bytes_rewritten": bytes,
            "segments": {"plaintext": plaintext, "by_key": by_key},
            "note": "backups, archives and replicas made before keep their own copies",
        })))
    })
    .await
    .map_err(ApiError::storage)?
}
