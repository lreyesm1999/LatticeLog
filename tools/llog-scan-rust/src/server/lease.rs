//! Automatic failover with a witness (ADR-0017, 2026-12-11).
//!
//! Three parties: a primary, a replica and a *witness*, a third server that only grants a lease. Whoever holds the
//! lease for the newest epoch is the only server that accepts writes; two of the three must agree for anything to
//! change, so a partition never leaves two writers:
//!
//! - the primary renews its lease every third of the lease time. It treats the lease as lost a fifth of the lease
//!   time before the witness would, counting from when it *sent* the renewal; from then on it refuses writes
//!   (`503 lease_lost`) until a renewal succeeds. A server that learns of a newer epoch fences itself, as before.
//! - a replica started with `--auto-failover` asks for the lease with the next epoch. The witness grants it only once
//!   the current holder's lease has run out on the witness's own clock, records the grant on disk, then answers.
//!   The replica records its promotion on disk before it accepts a write.
//! - the witness keeps the epoch and the holder in `witness.json`; after a restart it waits a full lease time before
//!   it grants the lease to anyone else, since it no longer knows when the last renewal was.
//!
//! Safety rests on bounded clock *rates* (not synchronized clocks): the holder's lease ends, on its own monotonic
//! clock, before the witness's does on the witness's clock, with a margin of a fifth of the lease time. The witness
//! is not replicated: while it is unreachable the primary stops accepting writes and no replica can be promoted
//! (availability is lost, never consistency).
use super::{
    ApiError, ApiResult, Server, auth::REPLICATE, control, ha::Role, now_nanos, time_text,
};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

// ---------------------------------------------------------------------------------------------------------------
// The witness

const FORMAT: &str = "latticelog.witness.v1";

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Record {
    #[serde(default)]
    format: String,
    /// The newest epoch granted.
    #[serde(default)]
    epoch: u64,
    /// The node that holds it.
    #[serde(default)]
    holder: Option<String>,
    /// The longest lease time ever granted, in milliseconds: how long to wait after a restart.
    #[serde(default)]
    ttl_ms: u64,
    #[serde(default)]
    granted_at: Option<i64>,
}

pub struct Witness {
    path: PathBuf,
    state: Mutex<(Record, Instant)>,
}

#[derive(Debug, PartialEq)]
pub enum Answer {
    Granted {
        epoch: u64,
        ttl: Duration,
    },
    /// A newer epoch exists: the asker was replaced.
    Stale {
        epoch: u64,
        holder: Option<String>,
    },
    /// Another node holds the lease and it has not run out.
    Held {
        epoch: u64,
        holder: Option<String>,
        remaining: Duration,
    },
}

impl Witness {
    pub fn open(data: &Path) -> io::Result<Self> {
        fs::create_dir_all(data)?;
        let path = data.join("witness.json");
        let record: Record = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("witness.json is not valid: {error}"),
                )
            })?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Record::default(),
            Err(error) => return Err(error),
        };
        // After a restart the holder may still be inside a lease granted before: it runs for a full lease time.
        let expires = Instant::now() + Duration::from_millis(record.ttl_ms);
        Ok(Self {
            path,
            state: Mutex::new((record, expires)),
        })
    }

    fn persist(&self, record: &Record) -> io::Result<()> {
        let staging = self.path.with_extension("json.tmp");
        let mut file = fs::File::create(&staging)?;
        file.write_all(&serde_json::to_vec_pretty(record)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&staging, &self.path)?;
        control::sync_parent(&self.path)
    }

    /// Decides a request for the lease: `node` asks for `epoch` for `ttl`. A `takeover` (a replica) is granted only
    /// from an earlier holder whose lease ran out, never from a witness that has none: a replica that starts before
    /// its primary must not become the primary.
    pub fn ask(
        &self,
        node: &str,
        epoch: u64,
        ttl: Duration,
        takeover: bool,
        now: Instant,
    ) -> io::Result<Answer> {
        let mut guard = self.state.lock().expect("witness state");
        let (record, expires) = &mut *guard;
        let holder = record.holder.clone();
        if epoch < record.epoch {
            return Ok(Answer::Stale {
                epoch: record.epoch,
                holder,
            });
        }
        let mine = holder.as_deref() == Some(node);
        if epoch == record.epoch && mine {
            // A renewal (also after a restart of either side).
            *expires = (*expires).max(now + ttl);
            if ttl.as_millis() as u64 > record.ttl_ms {
                let mut next = record.clone();
                next.ttl_ms = ttl.as_millis() as u64;
                self.persist(&next)?;
                *record = next;
            }
            return Ok(Answer::Granted { epoch, ttl });
        }
        if epoch == record.epoch && holder.is_some() {
            // The epoch belongs to the node that holds it: a new holder needs a new epoch.
            return Ok(Answer::Stale {
                epoch: record.epoch,
                holder,
            });
        }
        if now < *expires && holder.is_some() || takeover && holder.is_none() {
            let remaining = expires.saturating_duration_since(now);
            return Ok(Answer::Held {
                epoch: record.epoch,
                holder,
                remaining,
            });
        }
        // Taken: recorded on disk before the answer, so a restart never grants this epoch again.
        let next = Record {
            format: FORMAT.into(),
            epoch,
            holder: Some(node.to_owned()),
            ttl_ms: record.ttl_ms.max(ttl.as_millis() as u64),
            granted_at: Some(now_nanos()),
        };
        self.persist(&next)?;
        *record = next;
        *expires = now + ttl;
        Ok(Answer::Granted { epoch, ttl })
    }

    pub fn describe(&self) -> Value {
        let guard = self.state.lock().expect("witness state");
        let (record, expires) = &*guard;
        let remaining = expires.saturating_duration_since(Instant::now());
        json!({
            "epoch": record.epoch, "holder": record.holder,
            "granted_at": record.granted_at.map(time_text),
            "lease_remaining_ms": record.holder.is_some().then_some(remaining.as_millis() as u64),
        })
    }
}

#[derive(Deserialize)]
pub struct LeaseRequest {
    node: String,
    epoch: u64,
    ttl_ms: u64,
    /// Set by a replica: only an expired lease of an earlier holder may be taken over.
    #[serde(default)]
    takeover: bool,
}

fn not_witness() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "not_witness",
        "this server is not a witness (start it with --witness)",
    )
}

/// `POST /v1/ha/lease`: a primary renews, or a replica asks to take over (a `replicate` token for every namespace).
pub async fn lease(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Json(request): Json<LeaseRequest>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, REPLICATE)?;
    if !token.global() {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "the lease needs a replicate token for every namespace",
        ));
    }
    let witness = server.witness.as_ref().ok_or_else(not_witness)?;
    if request.node.is_empty()
        || request.node.len() > 128
        || request.epoch == 0
        || request.epoch > super::ha::MAX_EPOCH
    {
        return Err(ApiError::invalid(
            "node (1-128 characters) and an epoch from 1 to 2^53 are required",
        ));
    }
    if !(100..=600_000).contains(&request.ttl_ms) {
        return Err(ApiError::invalid("ttl_ms must be from 100 to 600000"));
    }
    let answer = witness
        .ask(
            &request.node,
            request.epoch,
            Duration::from_millis(request.ttl_ms),
            request.takeover,
            Instant::now(),
        )
        .map_err(ApiError::storage)?;
    Ok(Json(match answer {
        Answer::Granted { epoch, ttl } => {
            json!({"granted": true, "epoch": epoch, "ttl_ms": ttl.as_millis() as u64})
        }
        Answer::Stale { epoch, holder } => {
            json!({"granted": false, "reason": "stale_epoch", "epoch": epoch, "holder": holder})
        }
        Answer::Held {
            epoch,
            holder,
            remaining,
        } => json!({
            "granted": false, "reason": "held", "epoch": epoch, "holder": holder,
            "remaining_ms": remaining.as_millis() as u64,
        }),
    }))
}

/// `GET /v1/ha/witness`: the witness's epoch and holder (a `replicate` or `admin` token).
pub async fn witness_status(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, 0)?;
    if token.scopes & (REPLICATE | super::auth::ADMIN) == 0 {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden_scope",
            "token lacks the required scope",
        ));
    }
    Ok(Json(
        server.witness.as_ref().ok_or_else(not_witness)?.describe(),
    ))
}

// ---------------------------------------------------------------------------------------------------------------
// The client: a primary keeps its lease, a replica with `--auto-failover` takes over

pub struct Config {
    base: String,
    authorization: String,
    ttl: Duration,
    auto_failover: bool,
}

impl Config {
    pub fn parse(
        base: &str,
        token: String,
        ttl: Duration,
        auto_failover: bool,
    ) -> crate::Result<Self> {
        let uri: ureq::http::Uri = base
            .parse()
            .map_err(|_| crate::invalid("invalid witness URL"))?;
        let scheme = uri
            .scheme_str()
            .filter(|scheme| matches!(*scheme, "http" | "https"))
            .ok_or_else(|| crate::invalid("the witness needs an HTTP or HTTPS URL"))?;
        let authority = uri
            .authority()
            .filter(|address| !address.as_str().contains('@'))
            .ok_or_else(|| {
                crate::invalid("the witness URL needs a host without user information")
            })?;
        if token.is_empty()
            || ureq::http::HeaderValue::from_str(&format!("Bearer {token}")).is_err()
        {
            return Err(crate::invalid("invalid witness bearer token"));
        }
        if !(Duration::from_millis(500)..=Duration::from_secs(600)).contains(&ttl) {
            return Err(crate::invalid("--lease-ttl must be from 500ms to 600s"));
        }
        Ok(Self {
            base: format!("{scheme}://{authority}"),
            authorization: format!("Bearer {token}"),
            ttl,
            auto_failover,
        })
    }
}

/// What this server knows of its own lease.
#[derive(Default)]
struct LeaseState {
    /// Until when this server may accept writes (its own clock); `None` without a lease.
    valid_until: Option<Instant>,
    last_error: Option<String>,
    last_renewal: Option<i64>,
    promotions: u64,
}

/// The lease of this server: none (no witness configured), or kept with a witness.
pub struct Lease {
    config: Option<Config>,
    agent: Option<ureq::Agent>,
    state: Mutex<LeaseState>,
    /// One request to the witness at a time (the worker and a manual promotion).
    asking: Mutex<()>,
}

enum Reply {
    Granted(u64),
    Stale(u64),
    Held(u64),
}

impl Lease {
    pub fn none() -> Self {
        Self {
            config: None,
            agent: None,
            state: Mutex::default(),
            asking: Mutex::new(()),
        }
    }

    pub fn with_witness(config: Config) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .http_status_as_error(false)
            .max_redirects(0)
            // An answer later than this is worth little: the lease it renews would be mostly spent.
            .timeout_global(Some(config.ttl / 4))
            .build()
            .into();
        Self {
            config: Some(config),
            agent: Some(agent),
            state: Mutex::default(),
            asking: Mutex::new(()),
        }
    }

    pub fn configured(&self) -> bool {
        self.config.is_some()
    }

    /// Whether a primary may accept a write now.
    pub fn held(&self) -> bool {
        self.config.is_none()
            || self
                .state
                .lock()
                .expect("lease")
                .valid_until
                .is_some_and(|until| Instant::now() < until)
    }

    /// Refuses a write when the lease is not held.
    pub fn check(&self) -> ApiResult<()> {
        if self.held() {
            return Ok(());
        }
        Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "lease_lost",
            "this primary does not hold its lease (the witness is unreachable or another server took over); retry, or send to the new primary",
        )
        .retry_after(1))
    }

    pub fn describe(&self) -> Value {
        let Some(config) = &self.config else {
            return Value::Null;
        };
        let state = self.state.lock().expect("lease");
        let now = Instant::now();
        json!({
            "witness": config.base,
            "ttl_ms": config.ttl.as_millis() as u64,
            "automatic_failover": config.auto_failover,
            "held": state.valid_until.is_some_and(|until| now < until),
            "valid_for_ms": state.valid_until.map(|until| until.saturating_duration_since(now).as_millis() as u64),
            "last_renewal": state.last_renewal.map(time_text),
            "last_error": state.last_error,
            "automatic_promotions": state.promotions,
        })
    }

    fn ask(&self, node: &str, epoch: u64, takeover: bool) -> Result<(Instant, Reply), String> {
        let (Some(config), Some(agent)) = (&self.config, &self.agent) else {
            return Err("no witness is configured".into());
        };
        let _one = self.asking.lock().expect("lease");
        let sent = Instant::now();
        let body = json!({"node": node, "epoch": epoch, "ttl_ms": config.ttl.as_millis() as u64, "takeover": takeover});
        let mut response = agent
            .post(format!("{}/v1/ha/lease", config.base))
            .header("Authorization", &config.authorization)
            .header("Content-Type", "application/json")
            .send(body.to_string())
            .map_err(|error| format!("witness unreachable: {error}"))?;
        let status = response.status().as_u16();
        let text = response.body_mut().read_to_string().unwrap_or_default();
        let reply: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status != 200 {
            return Err(format!(
                "the witness answered {status} {}",
                reply["error"].as_str().unwrap_or("error")
            ));
        }
        let epoch = reply["epoch"]
            .as_u64()
            .ok_or("the witness answer has no epoch")?;
        Ok((
            sent,
            if reply["granted"] == true {
                Reply::Granted(epoch)
            } else if reply["reason"] == "stale_epoch" {
                Reply::Stale(epoch)
            } else {
                Reply::Held(reply["remaining_ms"].as_u64().unwrap_or_default())
            },
        ))
    }

    fn granted(&self, sent: Instant) {
        let config = self.config.as_ref().expect("a lease has a witness");
        // Counted from when the request left, and a fifth shorter than the witness's: it ends here first.
        let until = sent + config.ttl - config.ttl / 5;
        let mut state = self.state.lock().expect("lease");
        state.valid_until = Some(until);
        state.last_renewal = Some(now_nanos());
        state.last_error = None;
    }

    fn lost(&self, error: String) {
        let mut state = self.state.lock().expect("lease");
        state.valid_until = None;
        state.last_error = Some(error);
    }

    fn failed(&self, error: String) {
        // The lease keeps running until it ends on its own: one failed renewal changes nothing yet.
        self.state.lock().expect("lease").last_error = Some(error);
    }

    /// Asks the witness for the next epoch and, when granted, promotes this replica: `Ok(Ok(epoch))`; `Ok(Err(ms))` while the primary's
    /// lease still runs (with the time left).
    pub fn take_over(&self, server: &Server) -> Result<Result<u64, u64>, String> {
        let node = server.ha.node();
        let current = server.ha.epoch();
        if current == 0 {
            // This replica never heard from a primary: there is nothing to take over yet.
            return Ok(Err(0));
        }
        match self.ask(&node, current.saturating_add(1), true)? {
            (sent, Reply::Granted(epoch)) => {
                if server
                    .ha
                    .promote_to(epoch)
                    .map_err(|error| format!("could not record the promotion: {error}"))?
                {
                    self.granted(sent);
                    self.state.lock().expect("lease").promotions += 1;
                }
                Ok(Ok(epoch))
            }
            (_, Reply::Stale(newer)) => {
                // Another server holds a newer epoch: follow it; the next attempt asks for the one after.
                let _ = server.ha.follow(newer);
                Ok(Err(0))
            }
            (_, Reply::Held(remaining)) => Ok(Err(remaining)),
        }
    }
}

/// Keeps the lease of a primary, and on a replica with `--auto-failover` takes it over once the primary's lease ran
/// out. Stops when dropped.
pub struct Worker {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Worker {
    /// `replica` is this primary's replica, asked for its epoch while the witness cannot be reached.
    pub fn start(server: Arc<Server>, replica: Option<super::replica::Config>) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = thread::Builder::new()
            .name("latticelog-lease".into())
            .spawn(move || run(&server, replica.as_ref(), &flag))?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.thread.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

fn run(server: &Arc<Server>, replica: Option<&super::replica::Config>, stop: &AtomicBool) {
    let lease = &server.lease;
    let Some(config) = &lease.config else {
        return;
    };
    let every = config.ttl / 3;
    while !stop.load(Ordering::Acquire) {
        match server.ha.role() {
            Role::Primary => match lease.ask(&server.ha.node(), server.ha.epoch(), false) {
                Ok((sent, Reply::Granted(_))) => lease.granted(sent),
                Ok((_, Reply::Stale(newer))) => {
                    lease.lost(format!(
                        "the witness granted epoch {newer} to another server"
                    ));
                    super::replica::fence(server, newer);
                }
                Ok((_, Reply::Held(_))) => {
                    lease.lost("the witness says another server holds the lease".into())
                }
                Err(error) => {
                    lease.failed(error);
                    // Cut off from the witness: the replica may have taken over. Learning it fences this server
                    // now rather than at its next replication request.
                    if !lease.held()
                        && let Some(newer) = replica.and_then(|config| {
                            super::replica::newer_epoch(config, server.ha.epoch())
                        })
                    {
                        super::replica::fence(server, newer);
                    }
                }
            },
            Role::Replica if config.auto_failover => match lease.take_over(server) {
                Ok(Ok(epoch)) => {
                    eprintln!(
                        "failover: the primary's lease ran out; this server is now the primary (epoch {epoch})"
                    );
                    server.audit.system("ha.failover", json!({"epoch": epoch}));
                    server.operations.wake.notify_one();
                    continue;
                }
                Ok(Err(_)) => {}
                Err(error) => lease.failed(error),
            },
            _ => {}
        }
        thread::park_timeout(every);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("llog-witness-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        path
    }

    #[test]
    fn the_witness_grants_one_holder_per_epoch_and_waits_out_leases() {
        let path = dir("rules");
        let witness = Witness::open(&path).unwrap();
        let ttl = Duration::from_secs(10);
        let t0 = Instant::now();
        // A replica cannot take over from nobody.
        assert!(matches!(
            witness.ask("b", 1, ttl, true, t0).unwrap(),
            Answer::Held {
                epoch: 0,
                holder: None,
                ..
            }
        ));
        assert_eq!(
            witness.ask("a", 1, ttl, false, t0).unwrap(),
            Answer::Granted { epoch: 1, ttl }
        );
        // The holder renews; another node can neither reuse the epoch nor take the next one while the lease runs.
        assert_eq!(
            witness
                .ask("a", 1, ttl, false, t0 + Duration::from_secs(5))
                .unwrap(),
            Answer::Granted { epoch: 1, ttl }
        );
        assert!(matches!(
            witness
                .ask("b", 2, ttl, true, t0 + Duration::from_secs(14))
                .unwrap(),
            Answer::Held { epoch: 1, .. }
        ));
        assert!(matches!(
            witness
                .ask("b", 1, ttl, true, t0 + Duration::from_secs(16))
                .unwrap(),
            Answer::Stale { epoch: 1, .. }
        ));
        // Once it ran out, the next epoch goes to the other node, and the old holder is told it was replaced.
        assert_eq!(
            witness
                .ask("b", 2, ttl, true, t0 + Duration::from_secs(16))
                .unwrap(),
            Answer::Granted { epoch: 2, ttl }
        );
        assert!(matches!(
            witness
                .ask("a", 1, ttl, false, t0 + Duration::from_secs(17))
                .unwrap(),
            Answer::Stale { epoch: 2, .. }
        ));
        // A restart keeps the epoch and the holder, and gives the holder a full lease time before anyone else.
        drop(witness);
        let witness = Witness::open(&path).unwrap();
        let t1 = Instant::now();
        assert!(matches!(
            witness
                .ask("a", 3, ttl, false, t1 + Duration::from_secs(5))
                .unwrap(),
            Answer::Held { epoch: 2, .. }
        ));
        assert!(matches!(
            witness.ask("a", 2, ttl, false, t1).unwrap(),
            Answer::Stale { epoch: 2, .. }
        ));
        assert_eq!(
            witness.ask("b", 2, ttl, true, t1).unwrap(),
            Answer::Granted { epoch: 2, ttl }
        );
        let _ = fs::remove_dir_all(&path);
    }
}
