use super::{Cursor, Namespace, Scope, Server, exchange::Export, hex, now_nanos, walk};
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

pub struct Config {
    endpoint: String,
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
        let endpoint = format!("{scheme}://{authority}/v1/ingest");
        let key = hex(&Sha256::digest(&endpoint)[..8]);
        Ok(Self {
            endpoint,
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

#[derive(Clone, Default)]
pub struct Statuses(Arc<Mutex<BTreeMap<String, Value>>>);

impl Statuses {
    pub fn json(&self) -> Map<String, Value> {
        self.0
            .lock()
            .expect("replica status")
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    }

    fn update(&self, ns: &str, checkpoint: u64, last: u64, error: Option<&str>) {
        self.0.lock().expect("replica status").insert(ns.into(), json!({
            "replicated_through": checkpoint.to_string(), "lag_records": last.saturating_sub(checkpoint),
            "state": if error.is_some() { "Failed" } else { "Running" }, "last_error": error,
        }));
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
        let thread = thread::Builder::new()
            .name("replication".into())
            .spawn(move || listen(server, config, flag))?;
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
    while !stop.load(Ordering::Acquire) {
        if let Ok(names) = server.list_all() {
            for ns in names {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let Ok(namespace) = server.open(&ns, false) else {
                    continue;
                };
                let state = states.entry(ns.clone()).or_insert_with(|| {
                    let path = server
                        .store_path(&ns)
                        .join(format!("RUST-FORWARD-{}.json", config.key));
                    let through = load(&path, &namespace.store_id);
                    CursorState {
                        path,
                        through,
                        retry_at: Instant::now(),
                        failures: 0,
                    }
                });
                if state.retry_at > Instant::now() {
                    continue;
                }
                let (last, reply) = step(&namespace, state, &agent, &config);
                match reply {
                    Ok(()) => {
                        state.failures = 0;
                        server.replication.update(&ns, state.through, last, None);
                    }
                    Err(error) => {
                        state.failures = (state.failures + 1).min(7);
                        state.retry_at =
                            Instant::now() + Duration::from_millis(200 * (1 << state.failures));
                        server.replication.update(
                            &ns,
                            state.through,
                            last,
                            Some(&error.to_string()),
                        );
                    }
                }
            }
        }
        thread::park_timeout(Duration::from_millis(200));
    }
}

fn step(
    namespace: &Namespace,
    state: &mut CursorState,
    agent: &ureq::Agent,
    config: &Config,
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
