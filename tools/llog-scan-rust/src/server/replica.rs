use super::{Cursor, Namespace, Scope, Server, exchange::Export, ha::Role, hex, now_nanos, walk};
use crate::{Result, invalid};
use flate2::{Compression, write::GzEncoder};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{self, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone)]
pub struct Config {
    endpoint: String,
    /// `scheme://authority` of the replica, for `/v1/ha/...`.
    base: String,
    authorization: String,
    key: String,
}

impl Config {
    pub fn parse(base: &str, token: String) -> Result<Self> {
        let uri: ureq::http::Uri = base.parse().map_err(|_| invalid("invalid replica URL"))?;
        let scheme = uri
            .scheme_str()
            .filter(|scheme| matches!(*scheme, "http" | "https"))
            .ok_or_else(|| invalid("replica requires HTTP or HTTPS"))?;
        let authority = uri
            .authority()
            .filter(|address| !address.as_str().contains('@'))
            .ok_or_else(|| invalid("replica URL requires a host without user information"))?;
        if token.is_empty()
            || ureq::http::HeaderValue::from_str(&format!("Bearer {token}")).is_err()
        {
            return Err(invalid("invalid replica bearer token"));
        }
        let base = format!("{scheme}://{authority}");
        let endpoint = format!("{base}/v1/ingest");
        let key = hex(&Sha256::digest(&endpoint)[..8]);
        Ok(Self {
            endpoint,
            base,
            authorization: format!("Bearer {token}"),
            key,
        })
    }

    pub fn validate_target(&self, listener: SocketAddr) -> Result<()> {
        let uri: ureq::http::Uri = self.endpoint.parse().unwrap();
        let port = uri
            .port_u16()
            .unwrap_or(if uri.scheme_str() == Some("https") {
                443
            } else {
                80
            });
        let host = uri.host().unwrap_or_default();
        if port == listener.port()
            && (host == "localhost"
                || host
                    .trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|address| address == listener.ip()))
        {
            return Err(invalid("replica target refers to this listener"));
        }
        Ok(())
    }
}

/// What the replication worker reports: per namespace, and for the control plane. Requests acknowledged with
/// `replicated` wait here until their namespace is replicated far enough.
#[derive(Clone, Default)]
pub struct Statuses {
    namespaces: Arc<Mutex<BTreeMap<String, Value>>>,
    /// Confirmed sequence per (namespace, store id): a namespace deleted and created again starts from zero.
    through: Arc<Mutex<HashMap<(String, String), u64>>>,
    control: Arc<Mutex<Value>>,
    notify: Arc<tokio::sync::Notify>,
    worker: Arc<Mutex<Option<thread::Thread>>>,
}

impl Statuses {
    pub fn json(&self) -> Map<String, Value> {
        self.namespaces
            .lock()
            .expect("replica status")
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    }

    pub fn control_json(&self) -> Value {
        self.control.lock().expect("replica status").clone()
    }

    /// The newest control-plane revision the replica accepted (applied, or already had).
    pub fn control_applied(&self) -> Option<u64> {
        self.control.lock().expect("replica status")["revision"].as_u64()
    }

    /// True when a replication worker runs (this server was started with `--replicate-to`).
    pub fn active(&self) -> bool {
        self.worker.lock().expect("replica status").is_some()
    }

    fn update(&self, ns: &str, store: &str, checkpoint: u64, last: u64, error: Option<&str>) {
        self.namespaces.lock().expect("replica status").insert(ns.into(), json!({
            "replicated_through": checkpoint.to_string(), "lag_records": last.saturating_sub(checkpoint),
            "state": if error.is_some() { "Failed" } else { "Running" }, "last_error": error,
        }));
        self.through
            .lock()
            .expect("replica status")
            .insert((ns.into(), store.into()), checkpoint);
        self.notify.notify_waiters();
    }

    fn forget_except(&self, names: &std::collections::BTreeSet<String>) {
        self.through
            .lock()
            .expect("replica status")
            .retain(|(ns, _), _| names.contains(ns));
    }

    fn through(&self, ns: &str, store: &str) -> u64 {
        self.through
            .lock()
            .expect("replica status")
            .get(&(ns.to_owned(), store.to_owned()))
            .copied()
            .unwrap_or(0)
    }

    /// Waits until the replica confirmed `ns` through sequence `target` of this server's store `store`, at most
    /// `timeout`; stops early when `abandon` says so (this server was fenced).
    pub async fn wait_replicated(
        &self,
        ns: &str,
        store: &str,
        target: u64,
        timeout: Duration,
        abandon: impl Fn() -> bool,
    ) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        if let Some(worker) = self.worker.lock().expect("replica status").as_ref() {
            worker.unpark();
        }
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.through(ns, store) >= target {
                return true;
            }
            if abandon() {
                return false;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return self.through(ns, store) >= target;
            }
        }
    }
}

pub struct Worker {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Worker {
    pub fn start(server: Arc<Server>, config: Config) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let statuses = server.replication.clone();
        let thread = thread::Builder::new()
            .name("replication".into())
            .spawn(move || listen(server, config, flag))?;
        *statuses.worker.lock().expect("replica status") = Some(thread.thread().clone());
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

struct CursorState {
    store: String,
    path: PathBuf,
    through: u64,
    retry_at: Instant,
    failures: u32,
}

fn listen(server: Arc<Server>, config: Config, stop: Arc<AtomicBool>) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(3)))
        .build()
        .into();
    let mut states = HashMap::new();
    let mut control = ControlSync::default();
    while !stop.load(Ordering::Acquire) {
        if server.ha.role() != Role::Primary {
            // Fenced: nothing is sent any more.
            thread::park_timeout(Duration::from_millis(500));
            continue;
        }
        control.sync(&server, &agent, &config);
        let mut busy = false;
        if let Ok(names) = server.list_all() {
            // A namespace gone from disk (deleted, purged) forgets its cursor: if a store comes back under the
            // name, even restored from a backup with the same store id, it is sent from its own cursor file.
            states.retain(|ns, _| names.contains(ns));
            server.replication.forget_except(&names);
            for ns in names {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let Ok(namespace) = server.open(&ns, false) else {
                    continue;
                };
                if states
                    .get(&ns)
                    .is_some_and(|state: &CursorState| state.store != namespace.store_id)
                {
                    // Deleted and created again: a new store, whose cursor starts over.
                    states.remove(&ns);
                }
                let state = states.entry(ns.clone()).or_insert_with(|| {
                    let path = server
                        .store_path(&ns)
                        .join(format!("RUST-FORWARD-{}.json", config.key));
                    let through = load(&path, &namespace.store_id);
                    CursorState {
                        store: namespace.store_id.clone(),
                        path,
                        through,
                        retry_at: Instant::now(),
                        failures: 0,
                    }
                });
                if state.retry_at > Instant::now() {
                    continue;
                }
                let before = state.through;
                let (last, reply) = step(&namespace, state, &agent, &config, server.ha.epoch());
                match reply {
                    Ok(()) => {
                        state.failures = 0;
                        busy |= state.through > before && state.through < last;
                        server
                            .replication
                            .update(&ns, &state.store, state.through, last, None);
                    }
                    Err(error) => {
                        if let Some(epoch) = fenced_by(&error) {
                            fence(&server, epoch);
                        }
                        state.failures = (state.failures + 1).min(7);
                        state.retry_at =
                            Instant::now() + Duration::from_millis(200 * (1 << state.failures));
                        server.replication.update(
                            &ns,
                            &state.store,
                            state.through,
                            last,
                            Some(&error.to_string()),
                        );
                    }
                }
            }
        }
        if !busy {
            thread::park_timeout(Duration::from_millis(200));
        }
    }
}

pub(super) fn fence(server: &Server, epoch: u64) {
    let outcome = server.ha.fence(epoch);
    server.replication.notify.notify_waiters();
    match outcome {
        Ok(true) => eprintln!(
            "replication: the replica follows a newer primary (epoch {epoch}); this server is fenced and refuses ingestion"
        ),
        Ok(false) => {}
        Err(error) => eprintln!("replication: could not record the fencing: {error}"),
    }
}

/// The error text a refused epoch produces, and its parser.
fn stale_error(epoch: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("the replica follows a newer primary (epoch {epoch})"),
    )
}

fn fenced_by(error: &io::Error) -> Option<u64> {
    (error.kind() == io::ErrorKind::PermissionDenied)
        .then(|| error.to_string())?
        .strip_prefix("the replica follows a newer primary (epoch ")?
        .strip_suffix(')')?
        .parse()
        .ok()
}

/// Sends the control plane when its revision changed, and at least every 30 s (which also checks the epoch).
#[derive(Default)]
struct ControlSync {
    sent: Option<(u64, u64)>,
    at: Option<Instant>,
    retry_at: Option<Instant>,
}

impl ControlSync {
    fn sync(&mut self, server: &Server, agent: &ureq::Agent, config: &Config) {
        let (revision, body) = {
            let state = server.control.read();
            (state.revision, state.clone())
        };
        let epoch = server.ha.epoch();
        let due = self.sent != Some((epoch, revision))
            || self
                .at
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(30));
        if !due || self.retry_at.is_some_and(|at| at > Instant::now()) {
            return;
        }
        let payload = json!({"epoch": epoch, "revision": revision, "state": body});
        let result = (|| {
            let mut response = agent
                .post(format!("{}/v1/ha/control", config.base))
                .header("Authorization", &config.authorization)
                .header("Content-Type", "application/json")
                .send(serde_json::to_vec(&payload)?.as_slice())
                .map_err(|_| io::Error::other("replica is unreachable"))?;
            let status = response.status().as_u16();
            let reply: Value = response
                .body_mut()
                .with_config()
                .limit(64 * 1024)
                .read_to_string()
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or(Value::Null);
            match (status, reply["error"].as_str()) {
                (200, _) => Ok(()),
                (409, Some("stale_epoch")) => {
                    Err(stale_error(reply["epoch"].as_u64().unwrap_or(epoch + 1)))
                }
                (_, Some(code)) => Err(io::Error::other(format!(
                    "replica refused the control plane: HTTP {status} {code}"
                ))),
                _ => Err(io::Error::other(format!(
                    "replica returned HTTP {status} for the control plane"
                ))),
            }
        })();
        let now = Instant::now();
        match result {
            Ok(()) => {
                self.sent = Some((epoch, revision));
                self.at = Some(now);
                self.retry_at = None;
                *server.replication.control.lock().expect("replica status") = json!({
                    "state": "Running", "revision": revision, "last_error": null,
                });
            }
            Err(error) => {
                if let Some(newer) = fenced_by(&error) {
                    fence(server, newer);
                }
                self.retry_at = Some(now + Duration::from_secs(2));
                *server.replication.control.lock().expect("replica status") = json!({
                    "state": "Failed", "revision": self.sent.map(|(_, r)| r), "last_error": error.to_string(),
                });
            }
        }
    }
}

/// At startup, before accepting writes, a primary asks the replica which epoch it follows. Returns the newer epoch
/// when the replica was promoted or follows another primary; `None` when it is behind or unreachable.
pub fn newer_epoch(config: &Config, epoch: u64) -> Option<u64> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(3)))
        .build()
        .into();
    let mut response = agent
        .get(format!("{}/v1/ha/status", config.base))
        .header("Authorization", &config.authorization)
        .call()
        .ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    let text = response.body_mut().read_to_string().ok()?;
    let reply: Value = serde_json::from_str(&text).ok()?;
    let theirs = reply["epoch"].as_u64()?;
    let promoted = reply["role"] == "primary" && theirs >= epoch;
    (theirs > epoch || promoted).then_some(theirs.max(epoch + 1))
}

fn step(
    namespace: &Namespace,
    state: &mut CursorState,
    agent: &ureq::Agent,
    config: &Config,
    epoch: u64,
) -> (u64, Result<()>) {
    let snapshot = namespace.snapshot();
    let result = (|| {
        if state.through >= snapshot.last {
            return Ok(());
        }
        let cursor = Cursor {
            scope: Scope {
                since: None,
                until: None,
                descending: false,
                filter: String::new(),
                redact: false,
            },
            watermark: snapshot.last,
            after: state.through,
            expiration: 0,
            reference_time: now_nanos(),
        };
        let mut export = Export::new(&namespace.store_id)?;
        let mut first = 0;
        let mut last = 0u64;
        let mut count = 0u32;
        let scanned = walk(
            &snapshot,
            &cursor,
            Duration::from_secs(5),
            |block, row, segment| {
                if count != 0
                    && (last.checked_add(1) != Some(row.sequence)
                        || count >= 500
                        || export.content.len() >= 1024 * 1024)
                {
                    return Ok(false);
                }
                export.write(block, row, segment)?;
                if count == 0 {
                    first = row.sequence;
                }
                last = row.sequence;
                count += 1;
                Ok(true)
            },
        )
        .map_err(|_| io::Error::other("unable to read the replication snapshot"))?;
        if count == 0 {
            return if scanned.partial.is_some() {
                Err(io::Error::other("replication scan exceeded its bounds"))
            } else {
                Ok(())
            };
        }
        let envelope = envelope(
            &namespace.store_id,
            first,
            last,
            count,
            first > state.through.saturating_add(1),
            &export.content,
        )?;
        let mut response = agent
            .post(&config.endpoint)
            .header("Authorization", &config.authorization)
            .header("Content-Type", "application/vnd.latticelog.batch")
            .header("LatticeLog-Namespace", &namespace.name)
            .header("LatticeLog-Ack", "fsync")
            .header("LatticeLog-Epoch", epoch.to_string())
            .send(&envelope[..])
            .map_err(|_| io::Error::other("replica is unreachable"))?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(32 * 1024)
            .read_to_string()
            .map_err(|_| invalid("invalid replica acknowledgement"))?;
        let body: Value =
            serde_json::from_str(&body).map_err(|_| invalid("invalid replica response"))?;
        let acknowledged = body["committed_through"]
            .as_str()
            .and_then(|text| text.parse::<u64>().ok());
        let next = if status == 200
            && body["producer"] == namespace.store_id
            && body["ack"] == "FsyncConfirmed"
        {
            acknowledged
                .filter(|&value| value >= last)
                .ok_or_else(|| invalid("replica did not acknowledge the entire batch"))?
        } else if status == 409 && body["error"] == "stale_epoch" {
            return Err(stale_error(body["epoch"].as_u64().unwrap_or(epoch + 1)));
        } else if status == 409 && body["error"] == "sequence_gap" {
            acknowledged
                .filter(|&value| value < first - 1)
                .ok_or_else(|| invalid("replica returned an invalid sequence gap"))?
        } else {
            return Err(io::Error::other(format!("replica returned HTTP {status}")));
        };
        persist(&state.path, &namespace.store_id, next)?;
        state.through = next;
        Ok(())
    })();
    (snapshot.last, result)
}

fn envelope(
    store: &str,
    first: u64,
    last: u64,
    count: u32,
    gap: bool,
    jsonl: &[u8],
) -> Result<Vec<u8>> {
    if store.len() != 32 {
        return Err(invalid("invalid replication producer ID"));
    }
    let mut output = Vec::new();
    output.extend_from_slice(b"LLIB\x01\x01\x01");
    output.push(u8::from(gap));
    for i in (0..32).step_by(2) {
        output.push(
            u8::from_str_radix(&store[i..i + 2], 16)
                .map_err(|_| invalid("invalid replication producer ID"))?,
        );
    }
    output.extend(first.to_le_bytes());
    output.extend(last.to_le_bytes());
    output.extend(count.to_le_bytes());
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(jsonl)?;
    let body = encoder.finish()?;
    output.extend(crc32fast::hash(&body).to_le_bytes());
    output.extend(body);
    if output.len() > super::wire::MAX_REQUEST {
        return Err(invalid("replica request exceeds 8 MiB"));
    }
    Ok(output)
}

fn load(path: &Path, store: &str) -> u64 {
    File::open(path)
        .ok()
        .and_then(|file| serde_json::from_reader::<_, Value>(file).ok())
        .filter(|entry| entry["producer"] == store)
        .and_then(|entry| entry["committed_through"].as_str()?.parse().ok())
        .unwrap_or(0)
}

fn persist(path: &Path, store: &str, through: u64) -> Result<()> {
    let temporary = path.with_extension("json.tmp");
    let mut output = File::create(&temporary)?;
    serde_json::to_writer(
        &mut output,
        &json!({"producer": store, "committed_through": through.to_string()}),
    )?;
    output.sync_all()?;
    drop(output);
    fs::rename(temporary, path)
}
