//! High availability, first step (ADR-0017): one primary and one replica, with epochs, fencing and manual promotion.
//!
//! - A server is `standalone` (the default), `primary` (started with `--replicate-to`), `replica` (started with
//!   `--replica`) or `fenced`. The role and the epoch live in `data/ha.json`, written atomically; once the file exists
//!   it decides the role, not the flags.
//! - A replica accepts ingestion only from tokens with the `replicate` scope that say which epoch they write for
//!   (`LatticeLog-Epoch`). It refuses an older epoch (409 `stale_epoch`) and adopts a newer one.
//! - Promotion (`POST /v1/admin/ha/promote`) turns a replica into a primary with the next epoch. The old primary learns
//!   it was replaced the next time it reaches the promoted server (when it sends data or the control plane, and when
//!   it starts): it becomes `fenced`, refuses ingestion and administrative changes and runs no jobs. A fenced server
//!   rejoins as a replica with `latticelog-server ha rejoin`, which moves its stores aside.
//! - The primary sends its control plane (namespaces, managed tokens, settings, job definitions) to the replica, which
//!   applies it atomically, including namespace deletion, recovery and purge.
//!
//! What this does not do: elect a primary by itself (promotion is manual), or stop an old primary that cannot reach
//! the promoted server from acknowledging writes with `fsync`. Writes acknowledged with `LatticeLog-Ack: replicated`
//! are on the replica, and the replica refuses the old primary after a promotion, so those are never lost to it.
use super::{
    ApiError, ApiResult, Server, admin,
    auth::{ADMIN, INGEST, REPLICATE},
    control::{self, NamespaceState},
    now_nanos, operations, time_text,
};
use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const FORMAT: &str = "latticelog.ha.v1";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    #[default]
    Standalone,
    Primary,
    Replica,
    Fenced,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Standalone => "standalone",
            Role::Primary => "primary",
            Role::Replica => "replica",
            Role::Fenced => "fenced",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Record {
    #[serde(default)]
    format: String,
    #[serde(default)]
    role: Role,
    /// The epoch this server writes for (a primary) or follows (a replica).
    #[serde(default)]
    epoch: u64,
    /// The primary's control-plane revision last applied here, within `epoch` (a replica).
    #[serde(default)]
    applied_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    promoted_at: Option<i64>,
    /// When and by which epoch this server was replaced (a fenced server).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fenced_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fenced_by: Option<u64>,
    /// This server's name with a witness: random, chosen once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    node: Option<String>,
    /// How this server became the primary: `manual` or `automatic` (failover through the witness).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    promoted_by: Option<String>,
}

pub struct Ha {
    path: Option<PathBuf>,
    state: Mutex<Record>,
    /// One control-plane push is applied at a time.
    applying: Mutex<()>,
}

/// The largest epoch a server accepts: far beyond any number of promotions, and still exact in JSON.
pub const MAX_EPOCH: u64 = 1 << 53;

fn startup_error(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.to_owned())
}

impl Ha {
    /// A standalone server without a data directory (pilot and benchmark modes).
    pub fn memory() -> Self {
        Self {
            path: None,
            state: Mutex::new(Record::default()),
            applying: Mutex::new(()),
        }
    }

    /// Reads `ha.json` and reconciles it with the flags: `primary` (`--replicate-to`) and `replica` (`--replica`).
    pub fn open(data: &Path, primary: bool, replica: bool, witness: bool) -> io::Result<Self> {
        if primary && replica {
            return Err(startup_error(
                "--replica and --replicate-to cannot be combined (chained replication is not supported)",
            ));
        }
        let path = data.join("ha.json");
        let mut record = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<Record>(&bytes).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("ha.json is not valid: {error}"),
                )
            })?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Record::default(),
            Err(error) => return Err(error),
        };
        let before = record.clone();
        record.format = FORMAT.into();
        if record.node.is_none() {
            let mut bytes = [0u8; 8];
            getrandom::fill(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
            record.node = Some(format!("node-{}", super::hex(&bytes)));
        }
        match (record.role, primary, replica) {
            (Role::Standalone, true, _) => {
                record.role = Role::Primary;
                record.epoch = record.epoch.max(1);
            }
            (Role::Standalone, _, true) => record.role = Role::Replica,
            // With a witness, a replica promoted automatically restarts with the same flags: it stays the
            // primary, and the witness fences it at once if another server took over meanwhile.
            (Role::Primary, _, true) if witness => {}
            (Role::Primary, _, true) => {
                return Err(startup_error(
                    "this server was a primary: run `latticelog-server ha rejoin --data <dir>` before starting it with --replica",
                ));
            }
            (Role::Fenced, _, true) => {
                return Err(startup_error(
                    "this server was replaced by a newer primary: run `latticelog-server ha rejoin --data <dir>` before starting it with --replica",
                ));
            }
            (Role::Replica, true, _) => {
                return Err(startup_error(
                    "this server is a replica: promote it (`latticelog-server admin ha promote`) before it replicates to another server",
                ));
            }
            _ => {}
        }
        let ha = Self {
            path: Some(path),
            state: Mutex::new(record.clone()),
            applying: Mutex::new(()),
        };
        if record != before {
            ha.persist(&record)?;
        }
        Ok(ha)
    }

    fn persist(&self, record: &Record) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let staging = path.with_extension("json.tmp");
        let mut file = fs::File::create(&staging)?;
        file.write_all(&serde_json::to_vec_pretty(record)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&staging, path)?;
        control::sync_parent(path)
    }

    /// Applies `change` and persists the result before it takes effect in memory.
    fn change<R>(&self, change: impl FnOnce(&mut Record) -> R) -> io::Result<R> {
        let mut current = self.state.lock().expect("ha state");
        let mut next = current.clone();
        let result = change(&mut next);
        if next != *current {
            self.persist(&next)?;
            *current = next;
        }
        Ok(result)
    }

    pub fn role(&self) -> Role {
        self.state.lock().expect("ha state").role
    }

    pub fn epoch(&self) -> u64 {
        self.state.lock().expect("ha state").epoch
    }

    pub fn describe(&self) -> Value {
        let record = self.state.lock().expect("ha state").clone();
        json!({
            "role": record.role.name(), "epoch": record.epoch, "applied_revision": record.applied_revision,
            "promoted_at": record.promoted_at.map(time_text), "fenced_at": record.fenced_at.map(time_text),
            "fenced_by_epoch": record.fenced_by, "node": record.node, "promoted_by": record.promoted_by,
        })
    }

    /// This server's name for the witness.
    pub fn node(&self) -> String {
        self.state
            .lock()
            .expect("ha state")
            .node
            .clone()
            .unwrap_or_else(|| "memory".into())
    }

    /// Makes this replica the primary for `epoch`, which the witness granted it. Persisted before it takes effect.
    /// Returns false when this server is no longer a replica, or already follows `epoch` or a newer one as primary.
    pub fn promote_to(&self, epoch: u64) -> io::Result<bool> {
        self.change(|record| {
            if record.role != Role::Replica || epoch <= record.epoch {
                return false;
            }
            record.role = Role::Primary;
            record.epoch = epoch;
            record.applied_revision = 0;
            record.promoted_at = Some(now_nanos());
            record.promoted_by = Some("automatic".into());
            true
        })
    }

    /// A replica learns from the witness that `epoch` exists: it follows it (refusing older primaries).
    pub fn follow(&self, epoch: u64) -> io::Result<()> {
        self.change(|record| {
            if record.role == Role::Replica && epoch > record.epoch {
                record.epoch = epoch;
                record.applied_revision = 0;
            }
        })
    }

    /// Records that a server with epoch `by` replaced this primary. Returns true when this call fenced it.
    pub fn fence(&self, by: u64) -> io::Result<bool> {
        self.change(|record| {
            if record.role != Role::Primary || by <= record.epoch {
                return false;
            }
            record.role = Role::Fenced;
            record.fenced_by = Some(by);
            record.fenced_at = Some(now_nanos());
            true
        })
    }

    /// Checks the epoch a primary writes for. A replica refuses an older one and adopts a newer one.
    pub fn accept_epoch(&self, offered: u64) -> ApiResult<()> {
        self.change(|record| match record.role {
            Role::Replica if offered < record.epoch => Err(stale(record.epoch)),
            Role::Replica => {
                if offered > record.epoch {
                    record.epoch = offered;
                    record.applied_revision = 0;
                }
                Ok(())
            }
            Role::Primary if offered < record.epoch => Err(stale(record.epoch)),
            Role::Fenced => Err(fenced(record.fenced_by.unwrap_or(record.epoch))),
            _ => Err(ApiError::new(
                StatusCode::CONFLICT,
                "not_replica",
                "this server is not a replica (start it with --replica)",
            )),
        })
        .map_err(ApiError::storage)?
    }
}

fn stale(epoch: u64) -> ApiError {
    ApiError(
        StatusCode::CONFLICT,
        json!({"error": "stale_epoch", "epoch": epoch,
               "message": format!("a primary with epoch {epoch} exists; this server was replaced")}),
        None,
    )
}

fn fenced(by: u64) -> ApiError {
    ApiError(
        StatusCode::CONFLICT,
        json!({"error": "fenced", "epoch": by,
               "message": format!("this server was replaced by a primary with epoch {by}; send to the new primary, and run `latticelog-server ha rejoin` here")}),
        None,
    )
}

fn not_primary() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "not_primary",
        "this server is a replica: send to the primary, or promote this server",
    )
}

/// The epoch in a request's `LatticeLog-Epoch` header.
fn epoch_header(headers: &HeaderMap) -> ApiResult<Option<u64>> {
    headers
        .get("latticelog-epoch")
        .map(|value| {
            value
                .to_str()
                .ok()
                .and_then(|text| text.parse::<u64>().ok())
                .filter(|epoch| *epoch <= MAX_EPOCH)
                .ok_or_else(|| ApiError::invalid("LatticeLog-Epoch must be a number up to 2^53"))
        })
        .transpose()
}

/// Decides whether this server takes an ingest request; returns the scope the token must have and the epoch a
/// primary wrote for. Nothing changes here: the caller authenticates the token, then calls [`Ha::accept_epoch`].
pub fn ingest_scope(server: &Server, headers: &HeaderMap) -> ApiResult<(u8, Option<u64>)> {
    let offered = epoch_header(headers)?;
    match (server.ha.role(), offered) {
        (Role::Fenced, _) => Err(fenced(
            server.ha.describe()["fenced_by_epoch"]
                .as_u64()
                .unwrap_or_default(),
        )),
        (Role::Replica, None) => Err(not_primary()),
        (Role::Replica | Role::Primary, Some(epoch)) => Ok((REPLICATE, Some(epoch))),
        (Role::Primary, None) => {
            server.lease.check()?;
            Ok((INGEST, None))
        }
        // A standalone server keeps accepting replication from older primaries; it ignores their epoch.
        (Role::Standalone, _) => Ok((INGEST, None)),
    }
}

/// Refuses administrative changes on a replica (its control plane comes from the primary) and on a fenced server.
/// Maintenance of the server's own copy stays possible.
pub fn admin_allowed(server: &Server, method: &axum::http::Method, path: &str) -> Option<ApiError> {
    if method == axum::http::Method::GET || !path.starts_with("/v1/admin/") {
        return None;
    }
    let local = [
        "/v1/admin/ha/",
        "/v1/admin/backups/verify",
        "/v1/admin/verify",
        "/v1/admin/erase",
        "/v1/admin/retention",
        "/v1/admin/compact",
        "/v1/admin/remote/check",
    ];
    if local.iter().any(|prefix| path.starts_with(prefix)) {
        return None;
    }
    match server.ha.role() {
        Role::Replica => Some(ApiError::new(
            StatusCode::CONFLICT,
            "not_primary",
            "this server is a replica: change the configuration on the primary, which sends it here",
        )),
        Role::Fenced => Some(fenced(
            server.ha.describe()["fenced_by_epoch"]
                .as_u64()
                .unwrap_or_default(),
        )),
        Role::Primary => server.lease.check().err(),
        Role::Standalone => None,
    }
}

/// Whether the scheduler may start a job of this kind here: nothing on a fenced server; on a replica, only
/// maintenance of its own copy (backups are the primary's, so two servers never write the same backup target).
pub fn job_allowed(server: &Server, kind: control::JobKind) -> bool {
    match server.ha.role() {
        Role::Fenced => false,
        // Without its lease a primary may have been replaced already: it changes nothing shared.
        Role::Primary if !server.lease.held() => false,
        Role::Replica => !matches!(
            kind,
            control::JobKind::Backup
                | control::JobKind::VerifyBackups
                | control::JobKind::RestoreTest
        ),
        _ => true,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Control plane on the replica

#[derive(Deserialize)]
pub struct ControlPush {
    epoch: u64,
    revision: u64,
    state: control::State,
}

/// `POST /v1/ha/control`: the primary's control plane. Applied when its (epoch, revision) is newer than the last one
/// applied; namespace deletions, recoveries and purges are carried out on this server's copies.
pub async fn receive_control(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Json(push): Json<ControlPush>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, REPLICATE)?;
    if !token.global() || token.source != "file" {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "the control plane is accepted only from a replicate token of the tokens file for every namespace",
        ));
    }
    if push.epoch > MAX_EPOCH {
        return Err(ApiError::invalid("epoch above 2^53"));
    }
    if let Some(name) = push
        .state
        .namespaces
        .keys()
        .find(|name| !super::valid_namespace(name))
    {
        return Err(ApiError::invalid(format!(
            "invalid namespace name in the control plane: {name:?}"
        )));
    }
    if server.ha.role() != Role::Replica {
        server.ha.accept_epoch(push.epoch)?;
    }
    tokio::task::spawn_blocking(move || apply(&server, push))
        .await
        .map_err(ApiError::storage)?
        .map(Json)
}

fn apply(server: &Server, push: ControlPush) -> ApiResult<Value> {
    let _one_at_a_time = server.ha.applying.lock().expect("control apply");
    server.ha.accept_epoch(push.epoch)?;
    let applied = server.ha.state.lock().expect("ha state").applied_revision;
    if push.epoch == server.ha.epoch() && push.revision <= applied {
        return Ok(json!({"applied": false, "epoch": server.ha.epoch(), "revision": applied}));
    }
    let incoming = push.state;
    let mut actions = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    // The primary already checked legal holds: take its values before acting on them.
    server.control.update(|state| {
        for (name, config) in state.namespaces.iter_mut() {
            // A namespace the primary no longer has was purged there, which needs its hold lifted.
            config.legal_hold = incoming
                .namespaces
                .get(name)
                .is_some_and(|theirs| theirs.legal_hold);
        }
        Ok::<_, io::Error>(())
    })?;
    // Namespace lifecycle, with the same operations the primary ran. A step that fails here is retried with the
    // next push; it never holds back the rest of the control plane (tokens, revocations, settings, jobs).
    let local = server.control.read().namespaces.clone();
    for (name, config) in &incoming.namespaces {
        let here = local.get(name);
        let deleted_there = matches!(
            config.state,
            NamespaceState::Deleted | NamespaceState::Deleting
        );
        let step = if deleted_there && here.map(|c| c.state) != Some(NamespaceState::Deleted) {
            if server.store_path(name).join("STORE.json").is_file() {
                admin::delete_local(server, name).map(|_| "deleted")
            } else {
                Ok("")
            }
        } else if !deleted_there && here.map(|c| c.state) == Some(NamespaceState::Deleted) {
            if here.is_some_and(|c| c.trash.is_none()) || server.store_path(name).exists() {
                // Nothing of it reached this server before the deletion, or it is back already.
                Ok("")
            } else {
                admin::recover_local(server, name).map(|()| "recovered")
            }
        } else {
            Ok("")
        };
        match step {
            Ok("") => {}
            Ok(action) => actions.push(json!({"namespace": name, "action": action})),
            Err(error) => {
                actions
                    .push(json!({"namespace": name, "action": "failed", "error": error.message()}));
                failed.push(name.clone());
            }
        }
    }
    for (name, config) in &local {
        if incoming.namespaces.contains_key(name) {
            continue;
        }
        // Purged on the primary. When the deletion and the purge both happened between two pushes, this server
        // never saw the namespace deleted: it deletes its copy first.
        let removed = if config.state == NamespaceState::Deleted {
            Ok(())
        } else if server.store_path(name).join("STORE.json").is_file() {
            admin::delete_local(server, name).map(|_| ())
        } else {
            continue;
        };
        {
            match removed.and_then(|()| admin::purge(server, name)) {
                Ok(_) => actions.push(json!({"namespace": name, "action": "purged"})),
                Err(error) => {
                    actions.push(
                        json!({"namespace": name, "action": "failed", "error": error.message()}),
                    );
                    failed.push(name.clone());
                }
            }
        }
    }
    let now = now_nanos();
    server.control.update(|state| {
        let previous = std::mem::take(state);
        let mut next = incoming.clone();
        next.revision = previous.revision;
        // A namespace whose lifecycle step failed keeps this server's state until the step succeeds.
        for name in &failed {
            match previous.namespaces.get(name) {
                Some(mine) => {
                    next.namespaces.insert(name.clone(), mine.clone());
                }
                None => {
                    next.namespaces.remove(name);
                }
            }
        }
        // Paths in the trash are this server's own.
        for (name, config) in next.namespaces.iter_mut() {
            if failed.contains(name) {
                continue;
            }
            match previous.namespaces.get(name) {
                Some(mine) if config.state == NamespaceState::Deleted => {
                    config.trash = mine.trash.clone();
                    config.deleted_at = mine.deleted_at;
                }
                _ if config.state == NamespaceState::Deleting => {
                    config.state = NamespaceState::Deleted;
                    config.trash = None;
                }
                _ => {
                    config.trash = None;
                    config.deleted_at = None;
                }
            }
        }
        // Job definitions come from the primary; their schedule state is this server's.
        for (id, job) in next.jobs.iter_mut() {
            job.status = match previous.jobs.get(id) {
                Some(mine) => mine.status.clone(),
                None => control::JobStatus {
                    next_due: operations::next_due(&job.schedule, now).ok().flatten(),
                    ..control::JobStatus::default()
                },
            };
            if previous
                .jobs
                .get(id)
                .is_some_and(|mine| mine.schedule != job.schedule)
            {
                job.status.next_due = operations::next_due(&job.schedule, now).ok().flatten();
            }
        }
        *state = next;
        Ok::<_, io::Error>(())
    })?;
    server.auth.set_managed(&server.control.read().tokens);
    if !failed.is_empty() {
        // Not recorded as applied: the primary keeps pushing, and its console shows this error.
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "control_partially_applied",
            format!(
                "applied except the lifecycle of {}: {}",
                failed.join(", "),
                actions
                    .iter()
                    .filter(|a| a["action"] == "failed")
                    .map(|a| format!(
                        "{} ({})",
                        a["namespace"].as_str().unwrap_or_default(),
                        a["error"].as_str().unwrap_or_default()
                    ))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        ));
    }
    server
        .ha
        .change(|record| record.applied_revision = push.revision)
        .map_err(ApiError::storage)?;
    Ok(
        json!({"applied": true, "epoch": server.ha.epoch(), "revision": push.revision, "actions": actions}),
    )
}

// ---------------------------------------------------------------------------------------------------------------
// Status and promotion

/// `GET /v1/ha/status`: role and epoch, for the primary's checks (a `replicate` or `admin` token).
pub async fn status(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, 0)?;
    if token.scopes & (REPLICATE | ADMIN) == 0 {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden_scope",
            "token lacks the required scope",
        ));
    }
    Ok(Json(server.ha.describe()))
}

/// `GET /v1/admin/ha`: role, epoch and the state of replication (global administrators).
pub async fn admin_status(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    if !token.global() {
        return Err(global_needed());
    }
    let mut result = server.ha.describe();
    result["replication"] = Value::Object(server.replication.json());
    result["control"] = server.replication.control_json();
    result["replicated_ack_timeout_seconds"] = json!(server.replicated_ack_timeout.as_secs_f64());
    result["lease"] = server.lease.describe();
    if let Some(witness) = &server.witness {
        result["witness"] = witness.describe();
    }
    Ok(Json(result))
}

fn global_needed() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "forbidden",
        "this operation needs an administrator token for every namespace (\"*\")",
    )
}

#[derive(Deserialize)]
pub struct PromoteQuery {
    confirm: Option<String>,
}

/// `POST /v1/admin/ha/promote?confirm=promote`: makes this replica the primary, with the next epoch. From then on it
/// accepts producers and refuses the old primary.
pub async fn promote(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(q): Query<PromoteQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, ADMIN)?;
    if !token.global() {
        return Err(global_needed());
    }
    if q.confirm.as_deref() != Some("promote") {
        return Err(ApiError::new(
            StatusCode::PRECONDITION_REQUIRED,
            "confirmation_required",
            "add confirm=promote: the old primary is refused from now on",
        ));
    }
    if server.lease.configured() {
        // With a witness, promotion goes through it: it refuses while the primary's lease runs, so a manual
        // promotion can never create a second writer.
        let worker = server.clone();
        let outcome = tokio::task::spawn_blocking(move || worker.lease.take_over(&worker))
            .await
            .map_err(ApiError::storage)?;
        return match outcome {
            Ok(Ok(epoch)) => {
                server.audit.action(
                    &token,
                    "ha.promote",
                    "server",
                    None,
                    json!({"epoch": epoch, "witness": true}),
                );
                server.operations.wake.notify_one();
                Ok(Json(
                    json!({"role": "primary", "epoch": epoch, "witness": true}),
                ))
            }
            Ok(Err(remaining)) => Err(ApiError(
                StatusCode::CONFLICT,
                json!({"error": "lease_held", "remaining_ms": remaining,
                       "message": "the primary still holds its lease at the witness; promotion is possible once it runs out"}),
                None,
            )),
            Err(error) => Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "witness_unavailable",
                &error,
            )),
        };
    }
    let promoted = server
        .ha
        .change(|record| {
            if record.role != Role::Replica {
                return None;
            }
            // Checked before anything changes: a refused promotion leaves the record as it was.
            let next = record.epoch.checked_add(1).filter(|e| *e <= MAX_EPOCH)?;
            record.role = Role::Primary;
            record.epoch = next;
            record.applied_revision = 0;
            record.promoted_at = Some(now_nanos());
            record.promoted_by = Some("manual".into());
            Some(record.epoch)
        })
        .map_err(ApiError::storage)?;
    let Some(epoch) = promoted else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "not_replica",
            "only a replica can be promoted, and only while its epoch stays below 2^53",
        ));
    };
    server.audit.action(
        &token,
        "ha.promote",
        "server",
        None,
        json!({"epoch": epoch}),
    );
    server.operations.wake.notify_one();
    Ok(Json(json!({
        "role": "primary", "epoch": epoch,
        "note": "point producers here; the old primary is refused when it reaches this server and must rejoin as a replica",
    })))
}

// ---------------------------------------------------------------------------------------------------------------
// Rejoin (offline)

/// `latticelog-server ha rejoin --data <dir>`, with the server stopped: moves the stores of a fenced (or old primary)
/// server to `data/rejoined-<time>/`, reports how many records of each namespace never reached the replica, and makes
/// the server a replica that starts empty.
pub fn rejoin(data: &Path) -> io::Result<Value> {
    let _stopped = super::lock_data(data)?;
    let path = data.join("ha.json");
    let mut record: Record = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Record::default(),
        Err(error) => return Err(error),
    };
    if record.role == Role::Replica {
        return Err(startup_error("this server is already a replica"));
    }
    let stamp = now_nanos();
    let aside = data.join(format!("rejoined-{stamp}"));
    let mut namespaces = Vec::new();
    let stores = data.join("ns");
    if stores.is_dir() {
        for entry in fs::read_dir(&stores)? {
            let entry = entry?;
            let dir = entry.path();
            // None when the store cannot be read: what it holds is unknown, not zero.
            let last = super::store::ReadSnapshot::open(&dir, false)
                .ok()
                .map(|read| read.snapshot.last);
            let mut replicated = None;
            for file in fs::read_dir(&dir)? {
                let file = file?;
                let name = file.file_name().to_string_lossy().into_owned();
                if name.starts_with("RUST-FORWARD-") && name.ends_with(".json") {
                    let cursor: Value =
                        serde_json::from_slice(&fs::read(file.path())?).unwrap_or(Value::Null);
                    replicated = cursor["committed_through"]
                        .as_str()
                        .and_then(|text| text.parse::<u64>().ok());
                }
            }
            // No cursor: the replica never confirmed anything of this namespace.
            let replicated = replicated.unwrap_or(0);
            namespaces.push(json!({
                "store": entry.file_name().to_string_lossy(),
                "last_sequence": last.map(|last| last.to_string()), "readable": last.is_some(),
                "replicated_through": replicated,
                "not_replicated": last.map(|last| last.saturating_sub(replicated)),
            }));
        }
        // The report is kept next to the moved stores, so a crash before the end does not lose it.
        fs::create_dir_all(&aside)?;
        fs::write(
            aside.join("REJOIN.json"),
            serde_json::to_vec_pretty(&json!({"namespaces": namespaces}))?,
        )?;
        fs::rename(&stores, aside.join("ns"))?;
    }
    // Managed tokens come back with the new primary's first push; until then none of the old ones work here.
    let control = super::control::Control::open(data)?;
    control.update(|state| {
        state.tokens.clear();
        Ok::<_, io::Error>(())
    })?;
    fs::create_dir_all(&stores)?;
    let previous = record.role;
    record.format = FORMAT.into();
    record.role = Role::Replica;
    record.applied_revision = 0;
    record.fenced_at = None;
    record.fenced_by = None;
    record.promoted_at = None;
    let ha = Ha {
        path: Some(path),
        state: Mutex::new(record.clone()),
        applying: Mutex::new(()),
    };
    ha.persist(&record)?;
    Ok(json!({
        "role": "replica", "previous_role": previous.name(), "moved_to": aside.to_string_lossy(),
        "namespaces": namespaces,
        "note": "records counted in not_replicated exist only in the moved stores (and in producers' queues); start this server with --replica and point the new primary's --replicate-to here",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("latticelog-ha-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn roles_follow_the_file_once_it_exists() {
        let data = dir("roles");
        assert_eq!(
            Ha::open(&data, false, false, false).unwrap().role(),
            Role::Standalone
        );
        let primary = Ha::open(&data, true, false, false).unwrap();
        assert_eq!((primary.role(), primary.epoch()), (Role::Primary, 1));
        assert!(
            Ha::open(&data, false, true, false).is_err(),
            "a primary cannot restart as a replica"
        );
        assert!(
            primary.fence(1).is_ok_and(|fenced| !fenced),
            "the same epoch does not fence"
        );
        assert!(primary.fence(2).unwrap());
        let again = Ha::open(&data, true, false, false).unwrap();
        assert_eq!(
            again.role(),
            Role::Fenced,
            "a fenced server stays fenced across restarts"
        );
        let report = rejoin(&data).unwrap();
        assert_eq!(report["previous_role"], "fenced");
        let replica = Ha::open(&data, false, true, false).unwrap();
        assert_eq!(replica.role(), Role::Replica);
        assert!(replica.accept_epoch(2).is_ok());
        assert!(
            replica.accept_epoch(1).is_err(),
            "an older epoch is refused"
        );
        assert_eq!(
            Ha::open(&data, false, true, false).unwrap().epoch(),
            2,
            "the adopted epoch persists"
        );
        let _ = fs::remove_dir_all(&data);
    }
}
