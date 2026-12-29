//! Native LatticeLog server under migration.
#[cfg(test)]
mod active_index_tests;
mod admin;
pub mod admin_cli;
mod alerting;
mod auth;
mod backups;
pub mod config;
mod contextual;
mod control;
#[cfg(test)]
mod crash_tests;
mod crypt;
mod datakeys;
mod evidence;
mod exchange;
mod formats;
mod frames;
#[cfg(feature = "fuzzing")]
pub mod fuzz;
mod ha;
mod insight;
mod kms;
mod lease;
mod lines;
pub mod local;
mod local_index;
mod log;
pub mod manage;
pub mod migrate;
mod operations;
mod ops;
mod process;
mod query;
mod read;
mod remote;
mod replica;
mod reports;
mod retention;
#[cfg(test)]
mod rewrite_tests;
mod s3;
pub mod secrets;
mod security;
pub mod server_config;
pub mod setup;
mod store;
mod tiers;
pub mod tls;
mod transport;
#[cfg(windows)]
pub mod winsvc;
mod wire;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, FromRequest, Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, SecondsFormat};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{self, OpenOptions},
    io::{self, Write},
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    net::TcpListener,
    sync::{Semaphore, watch},
    task::spawn_blocking,
};

use crate::{Frame, Scanner};
use auth::{ADMIN, Auth, READ};
use store::{AppendError, Catalog, Snapshot, Store, StoreOptions};
use wire::{Batch, Block};

type Signature = Hmac<Sha256>;
type ApiResult<T> = Result<T, ApiError>;
type DurableConfirmation = watch::Receiver<bool>;

struct ApiError(StatusCode, Value, Option<u64>);

impl ApiError {
    /// The human-readable part, never a credential.
    fn message(&self) -> String {
        self.1["message"].as_str().unwrap_or_default().to_owned()
    }

    fn new(status: StatusCode, code: &str, detail: impl ToString) -> Self {
        Self(
            status,
            json!({"error": code, "message": detail.to_string()}),
            None,
        )
    }

    fn invalid(detail: impl ToString) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request", detail)
    }

    fn storage(error: impl ToString) -> Self {
        eprintln!("latticelog storage: {}", error.to_string());
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "storage_error",
            "namespace storage is unavailable",
        )
    }

    fn retry_after(mut self, seconds: u64) -> Self {
        self.2 = Some(seconds);
        self
    }

    fn persist_failed() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "persist_failed",
            "server cannot persist records",
        )
        .retry_after(30)
    }

    fn gap(committed: u64) -> Self {
        Self(
            StatusCode::CONFLICT,
            json!({
                "error": "sequence_gap", "message": "unacknowledged sequence gap",
                "committed_through": committed.to_string(),
            }),
            None,
        )
    }
}

/// An I/O failure answers `storage_error` without its details, which are only logged.
impl From<io::Error> for ApiError {
    fn from(error: io::Error) -> Self {
        Self::storage(error)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut response = (self.0, Json(self.1)).into_response();
        if let Some(seconds) = self.2 {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, seconds.to_string().parse().unwrap());
        }
        if self.0 == StatusCode::UNAUTHORIZED {
            response.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                header::HeaderValue::from_static("Bearer"),
            );
        }
        response
    }
}

struct Server {
    data: PathBuf,
    storage_options: StoreOptions,
    auth: Auth,
    stores: RwLock<HashMap<String, Arc<Namespace>>>,
    cursor_key: [u8; 32],
    readers: Arc<Semaphore>,
    ingesters: Arc<Semaphore>,
    token_readers: Mutex<HashMap<String, Arc<Semaphore>>>,
    per_token_readers: usize,
    max_readers: usize,
    audit: ops::Audit,
    brake: ops::Brake,
    backup_dir: Option<PathBuf>,
    archive_dir: Option<PathBuf>,
    /// Encrypts backups and archives when set (`--encryption-key-file`).
    keys: Option<Arc<crypt::Keyring>>,
    /// Copies backups and archives to S3-compatible storage when set (`--remote-backup`).
    remote: Option<Arc<remote::Target>>,
    /// Object storage for warm and cold segments, with its block cache (`--tier-storage`).
    tiers: Option<Arc<tiers::Tiers>>,
    /// Unwraps the data keys of encrypted namespaces, and makes them (`datakeys`).
    data_keys: Option<Arc<datakeys::DataKeys>>,
    /// New segments are encrypted (`--encrypt-data`).
    encrypt_data: bool,
    replication: replica::Statuses,
    /// Role and epoch of this server between a primary and a replica (`ha`).
    ha: ha::Ha,
    /// This server's lease with a witness (none without `--witness`).
    lease: lease::Lease,
    /// The lease this server grants as a witness (`--witness-server`).
    witness: Option<lease::Witness>,
    /// How long `LatticeLog-Ack: replicated` waits for the replica.
    replicated_ack_timeout: std::time::Duration,
    metrics_anonymous: bool,
    control: control::Control,
    operations: operations::Engine,
    /// Raised and cleared alerts, acknowledgements and silences, newest last (`ops/alerts.jsonl`).
    alert_log: alerting::AlertLog,
    /// When this process started (nanoseconds since the epoch).
    started: i64,
    /// Started with `--certificate` (HTTPS).
    tls: bool,
    /// Started with `--allow-insecure-http`.
    insecure_http_allowed: bool,
    /// Counters, history and measurements for the console (`insight`).
    insight: insight::Insight,
    /// The console's Configuration page (`server_config`): none for servers not started from `serve`.
    server_config: Option<server_config::ServerConfig>,
}

struct Namespace {
    writer: Mutex<Store>,
    pending_commit: Mutex<Option<DurableConfirmation>>,
    flushing: Mutex<()>,
    admin: Mutex<()>,
    catalog: Catalog,
    store_id: String,
    name: String,
    /// Bytes of its segments, refreshed every few seconds and after maintenance (storage quotas, console).
    size: AtomicU64,
}

impl Namespace {
    fn open(name: &str, path: &Path, options: StoreOptions) -> io::Result<Self> {
        let writer = Store::open(path, options)?;
        Ok(Self {
            name: name.into(),
            catalog: writer.catalog.clone(),
            store_id: writer.id.clone(),
            writer: Mutex::new(writer),
            pending_commit: Mutex::default(),
            flushing: Mutex::default(),
            admin: Mutex::default(),
            size: AtomicU64::new(0),
        })
        .inspect(Self::refresh_size)
    }

    fn refresh_size(&self) {
        let bytes = self
            .snapshot()
            .segments
            .iter()
            .filter_map(|segment| fs::metadata(&segment.path).ok())
            .map(|metadata| metadata.len())
            .sum();
        self.size.store(bytes, Ordering::Relaxed);
    }

    fn snapshot(&self) -> Arc<Snapshot> {
        self.catalog.read().expect("catalog lock").clone()
    }

    fn append(
        self: &Arc<Self>,
        batch: &Batch,
        decoded: wire::BatchBlock<'_>,
        fsync: bool,
        observed: i64,
    ) -> Result<(Value, Option<DurableConfirmation>), AppendError> {
        let mut writer = self.writer.lock().expect("writer lock");
        let ack = writer.append(batch, decoded, fsync, observed)?;
        let confirmation = (fsync && writer.ingest_sync_needed()).then(|| self.join_commit());
        Ok((ack, confirmation))
    }

    // Called with the writer locked, so a request can only join a group that covers its append.
    fn join_commit(self: &Arc<Self>) -> DurableConfirmation {
        let mut pending = self.pending_commit.lock().expect("pending commit lock");
        if let Some(confirmation) = pending.as_ref() {
            return confirmation.clone();
        }
        let (complete, confirmation) = watch::channel(false);
        *pending = Some(confirmation.clone());
        let namespace = self.clone();
        // Sync independently of request lifetimes. Appends that reach the writer before
        // this task starts its flush share it, with no timer on the single-writer path.
        tokio::spawn(async move {
            let result = spawn_blocking(move || {
                // One flush at a time. Appends that arrive meanwhile join the next group, which waits here.
                let _turn = namespace.flushing.lock().expect("flush lock");
                let begun = {
                    let writer = namespace.writer.lock().expect("writer lock");
                    let begun = writer.begin_flush();
                    namespace
                        .pending_commit
                        .lock()
                        .expect("pending commit lock")
                        .take();
                    begun
                };
                let result = match begun {
                    Ok(flush) => {
                        let outcome = flush.as_ref().map_or(Ok(()), store::IngestFlush::run);
                        let mut writer = namespace.writer.lock().expect("writer lock");
                        writer.end_flush(flush, outcome)
                    }
                    Err(error) => Err(error),
                };
                if result.is_ok() {
                    complete.send_replace(true);
                }
                result
            })
            .await;
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => eprintln!("ingest group persistence: {error}"),
                Err(error) => eprintln!("ingest group task: {error}"),
            }
        });
        confirmation
    }
}

impl Server {
    async fn read_slots(
        &self,
        token: &auth::Token,
    ) -> ApiResult<(
        tokio::sync::OwnedSemaphorePermit,
        tokio::sync::OwnedSemaphorePermit,
    )> {
        let token_permit = {
            let mut limits = self.token_readers.lock().expect("token query slots");
            limits
                .entry(token.id.clone())
                .or_insert_with(|| Arc::new(Semaphore::new(self.per_token_readers)))
                .clone()
        }
        .try_acquire_owned()
        .map_err(|_| {
            ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "too_many_queries",
                "token query slots are occupied",
            )
        })?;
        let permit = tokio::time::timeout(
            std::time::Duration::from_millis(250),
            self.readers.clone().acquire_owned(),
        )
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "overloaded",
                "query slots are occupied",
            )
        })?
        .expect("query slots");
        Ok((permit, token_permit))
    }

    /// Scratch space on the data volume for plaintext that must not land next to encrypted backups.
    fn work_dir(&self) -> PathBuf {
        self.data.join("ops").join("work")
    }

    fn store_path(&self, namespace: &str) -> PathBuf {
        self.data.join("ns").join(namespace.replace('/', "~"))
    }

    fn open(&self, ns: &str, create: bool) -> ApiResult<Arc<Namespace>> {
        if let Some(store) = self.stores.read().expect("namespace registry").get(ns) {
            return Ok(store.clone());
        }
        let path = self.store_path(ns);
        if !create && !path.join("STORE.json").is_file() {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "namespace_not_found",
                "namespace does not exist",
            ));
        }
        let mut stores = self.stores.write().expect("namespace registry");
        if let Some(store) = stores.get(ns) {
            return Ok(store.clone());
        }
        // A deletion marks the namespace before it takes the store out of the registry: a request that admitted
        // the namespace earlier must not reopen, or create again, what is being moved to the trash.
        if self
            .control
            .read()
            .namespaces
            .get(ns)
            .is_some_and(|config| {
                matches!(
                    config.state,
                    control::NamespaceState::Deleting | control::NamespaceState::Deleted
                )
            })
        {
            return Err(ApiError::new(
                StatusCode::GONE,
                "namespace_deleted",
                "the namespace was deleted; recover it first",
            ));
        }
        let store = Arc::new(self.open_namespace(ns, &path)?);
        stores.insert(ns.into(), store.clone());
        Ok(store)
    }

    /// Opens a namespace's store with its data keys: they are unwrapped before any segment is read, and with
    /// `--encrypt-data` a store without one gets its first.
    fn open_namespace(&self, ns: &str, path: &Path) -> ApiResult<Namespace> {
        let unavailable = |message: String| {
            ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "keys_unavailable", message)
        };
        if path.join(datakeys::FILE).is_file() {
            let Some(keys) = &self.data_keys else {
                return Err(unavailable(format!(
                    "{ns} is encrypted: start the server with its key provider"
                )));
            };
            keys.load(path)
                .map_err(|error| unavailable(error.to_string()))?;
        }
        let namespace =
            Namespace::open(ns, path, self.storage_options).map_err(ApiError::storage)?;
        let sealer = match (&self.data_keys, self.encrypt_data) {
            (Some(keys), true) => Some(
                keys.ensure(path, &namespace.store_id)
                    .map_err(|error| unavailable(error.to_string()))?,
            ),
            _ => None,
        };
        namespace
            .writer
            .lock()
            .expect("writer lock")
            .set_sealer(sealer)
            .map_err(ApiError::storage)?;
        Ok(namespace)
    }

    fn list(&self, token: &auth::Token) -> io::Result<BTreeSet<String>> {
        Ok(self
            .list_all()?
            .into_iter()
            .filter(|name| token.allows_namespace(name))
            .collect())
    }

    fn list_all(&self) -> io::Result<BTreeSet<String>> {
        let mut names = BTreeSet::new();
        for entry in fs::read_dir(self.data.join("ns"))? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().replace('~', "/");
            if valid_namespace(&name) && entry.path().join("STORE.json").is_file() {
                names.insert(name);
            }
        }
        Ok(names)
    }

    fn cursor_mac(&self, namespace: &str, token: &str) -> Signature {
        let mut mac = Signature::new_from_slice(&self.cursor_key).unwrap();
        mac.update(b"latticelog-native-cursor\0");
        for part in [namespace, token] {
            mac.update(&(part.len() as u64).to_le_bytes());
            mac.update(part.as_bytes());
        }
        mac
    }

    fn sign(&self, namespace: &str, token: &str, value: &Cursor) -> String {
        let mut data = serde_json::to_vec(value).expect("cursor serialization");
        let mut mac = self.cursor_mac(namespace, token);
        mac.update(&data);
        data.extend(mac.finalize().into_bytes());
        URL_SAFE_NO_PAD.encode(data)
    }

    fn verify(&self, namespace: &str, token: &str, raw: &str) -> ApiResult<Cursor> {
        let invalid = || ApiError::invalid("invalid, expired or mismatched cursor");
        if raw.len() > 65536 {
            return Err(invalid());
        }
        let payload = URL_SAFE_NO_PAD.decode(raw).map_err(|_| invalid())?;
        let (data, signature) = payload
            .split_at_checked(payload.len().saturating_sub(32))
            .unwrap();
        let mut mac = self.cursor_mac(namespace, token);
        mac.update(data);
        mac.verify_slice(signature).map_err(|_| invalid())?;
        let cursor: Cursor = serde_json::from_slice(data).map_err(|_| invalid())?;
        if now_nanos() > cursor.expiration {
            return Err(invalid());
        }
        Ok(cursor)
    }
}

pub fn run(data: &Path, namespace: String, token: String, readers: usize) -> io::Result<()> {
    if token.is_empty() || !(1..=64).contains(&readers) || !valid_namespace(&namespace) {
        return Err(crate::invalid(
            "invalid namespace, bearer token or reader count",
        ));
    }
    let cursor_key = new_key()?;
    let auth = Auth::fixed(namespace.clone(), &token, cursor_key);
    let store = Namespace::open(
        &namespace,
        &data.join("ns").join(namespace.replace('/', "~")),
        StoreOptions::BENCHMARK,
    )?;
    serve(
        RunOptions {
            data: data.into(),
            listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            readers,
            stdin_shutdown: true,
            ..RunOptions::default()
        },
        auth,
        cursor_key,
        HashMap::from([(namespace, Arc::new(store))]),
        readers,
        ops::Audit::disabled(),
        None,
        None,
        StoreOptions::BENCHMARK,
        control::Control::memory(),
        ha::Ha::memory(),
    )
}

pub struct RunOptions {
    pub data: PathBuf,
    /// Optional tokens file; managed tokens (control plane) work without one.
    pub tokens: Option<PathBuf>,
    pub listen: SocketAddr,
    pub readers: usize,
    pub stdin_shutdown: bool,
    pub backup_dir: Option<PathBuf>,
    /// Where retention copies segments before removing them, for policies with `archive`.
    pub archive_dir: Option<PathBuf>,
    /// Key file that encrypts backups and retention archives (`crypt`).
    pub encryption_key_file: Option<PathBuf>,
    /// Encrypt live segments with per-namespace data keys (`datakeys`, `frames`).
    pub encrypt_data: bool,
    /// Command that prints key-encryption keys (operating system secret stores).
    pub key_command: Option<String>,
    /// Key management service for the key-encryption key (`kms`).
    pub kms: Option<String>,
    /// `s3://bucket/prefix` for remote copies of backups and archives; endpoint and credentials from the environment.
    pub remote_backup: Option<String>,
    /// `s3://bucket/prefix` for warm and cold segments (storage tiers); endpoint and credentials as for backups.
    pub tier_storage: Option<String>,
    /// Bytes of blocks of remote segments kept on local disk.
    pub tier_cache_mb: u64,
    pub replica_target: Option<(String, String)>,
    /// Receives replication from a primary (`--replica`): refuses producers until promoted.
    pub replica: bool,
    /// How long `LatticeLog-Ack: replicated` waits for the replica (default 10 s).
    pub replicated_ack_timeout: std::time::Duration,
    /// URL and token of the witness this server keeps its lease with (`--witness`).
    pub witness_target: Option<(String, String)>,
    /// Lease time with the witness (default 10 s).
    pub lease_ttl: std::time::Duration,
    /// A replica takes over once the primary's lease ran out (`--auto-failover`).
    pub auto_failover: bool,
    /// Grants leases to a primary and its replica (`--witness-server`).
    pub witness_server: bool,
    pub certificate: Option<tls::Source>,
    pub allow_insecure_http: bool,
    pub metrics_anonymous: bool,
    /// The configuration file and the values this process starts with, for the console (`server_config`).
    pub config: Option<server_config::Context>,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            data: PathBuf::new(),
            tokens: None,
            listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 7400)),
            readers: 8,
            stdin_shutdown: false,
            backup_dir: None,
            archive_dir: None,
            encryption_key_file: None,
            encrypt_data: false,
            key_command: None,
            kms: None,
            remote_backup: None,
            tier_storage: None,
            tier_cache_mb: 1024,
            replica_target: None,
            replica: false,
            replicated_ack_timeout: std::time::Duration::from_secs(10),
            witness_target: None,
            lease_ttl: std::time::Duration::from_secs(10),
            auto_failover: false,
            witness_server: false,
            certificate: None,
            allow_insecure_http: false,
            metrics_anonymous: false,
            config: None,
        }
    }
}

/// `latticelog-server ha rejoin`: see `ha::rejoin`.
pub fn ha_rejoin(data: &Path) -> io::Result<Value> {
    ha::rejoin(data)
}

pub fn run_with_file(mut options: RunOptions) -> io::Result<()> {
    if !(1..=64).contains(&options.readers) {
        return Err(crate::invalid("reader count must be between 1 and 64"));
    }
    if options.certificate.is_none()
        && !options.listen.ip().is_loopback()
        && !options.allow_insecure_http
    {
        return Err(crate::invalid(
            "remote listeners require HTTPS or --allow-insecure-http",
        ));
    }
    let tls = match options.certificate.take() {
        Some(source) => Some(source.acceptor()?),
        None => None,
    };
    fs::create_dir_all(options.data.join("ns"))?;
    // Held until the server stops: a second server, or `ha rejoin`, on the same directory is refused.
    let _data_lock = lock_data(&options.data)?;
    let cursor_key = persistent_key(&options.data)?;
    let auth = match &options.tokens {
        Some(path) => Auth::from_file(path, cursor_key)?,
        None => Auth::without_file(cursor_key),
    };
    let control = control::Control::open(&options.data)?;
    auth.set_managed(&control.read().tokens);
    let audit = ops::Audit::open(&options.data)?;
    let replica = options
        .replica_target
        .take()
        .map(|(target, token)| replica::Config::parse(&target, token))
        .transpose()?;
    if options.auto_failover && (options.witness_target.is_none() || !options.replica) {
        return Err(crate::invalid(
            "--auto-failover needs --replica and --witness",
        ));
    }
    let ha = ha::Ha::open(
        &options.data,
        replica.is_some(),
        options.replica,
        options.witness_target.is_some(),
    )?;
    if let Some(config) = &replica
        && ha.role() == ha::Role::Primary
        && let Some(newer) = replica::newer_epoch(config, ha.epoch())
    {
        // The replica was promoted while this server was away: never accept a write as the old primary.
        ha.fence(newer)?;
        eprintln!(
            "the replica follows a newer primary (epoch {newer}): this server starts fenced; run `latticelog-server ha rejoin`"
        );
    }
    serve(
        options,
        auth,
        cursor_key,
        HashMap::new(),
        4,
        audit,
        replica,
        tls,
        StoreOptions::SERVER,
        control,
        ha,
    )
}

/// Locks `data/server.lock` for as long as the returned file lives; fails if another process holds it (on Unix after
/// a short wait: see [`store::try_lock_settled`]).
pub fn lock_data(data: &Path) -> io::Result<fs::File> {
    fs::create_dir_all(data)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data.join("server.lock"))?;
    #[cfg(unix)]
    let locked = store::try_lock_settled(&file);
    #[cfg(not(unix))]
    let locked = file.try_lock().map_err(io::Error::from);
    match locked {
        Ok(()) => Ok(file),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            format!(
                "{} is in use by a running server: stop it first",
                data.display()
            ),
        )),
        Err(error) => Err(error),
    }
}

fn new_key() -> io::Result<[u8; 32]> {
    let mut key = [0; 32];
    getrandom::fill(&mut key).map_err(|err| io::Error::other(err.to_string()))?;
    Ok(key)
}

pub(crate) fn persistent_key(data: &Path) -> io::Result<[u8; 32]> {
    let path = data.join("server.key");
    if !path.exists() {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(mut file) => {
                file.write_all(&new_key()?)?;
                file.sync_all()?;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    fs::read(path)?
        .try_into()
        .map_err(|_| crate::invalid("server.key must contain 32 bytes"))
}

#[allow(clippy::too_many_arguments)] // independent inputs; a parameter struct would only repeat their names
fn serve(
    mut options: RunOptions,
    auth: Auth,
    cursor_key: [u8; 32],
    stores: HashMap<String, Arc<Namespace>>,
    per_token_readers: usize,
    audit: ops::Audit,
    replica: Option<replica::Config>,
    tls: Option<tokio_native_tls::TlsAcceptor>,
    storage_options: StoreOptions,
    control: control::Control,
    ha: ha::Ha,
) -> io::Result<()> {
    let readers = options.readers;
    let mut keys = match &options.encryption_key_file {
        Some(path) => Some(Arc::new(crypt::Keyring::load(path).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("encryption key file {}: {error}", path.display()),
            )
        })?)),
        None => None,
    };
    let provider: Option<Arc<dyn datakeys::KeyProvider>> =
        match (&options.kms, &options.key_command, &keys) {
            (Some(uri), _, _) => Some(kms::provider(uri)?),
            (None, Some(command), _) => {
                let provider = datakeys::KeyringProvider::command(command)?;
                // The same keys encrypt backups and archives when no key file is given.
                keys = keys.or_else(|| Some(provider.keyring()));
                Some(Arc::new(provider))
            }
            (None, None, Some(keyring)) => Some(Arc::new(datakeys::KeyringProvider::file(
                keyring.clone(),
                options
                    .encryption_key_file
                    .as_deref()
                    .unwrap_or(Path::new("")),
            ))),
            (None, None, None) => None,
        };
    if options.encrypt_data {
        crypt::Keyring::available()?;
        if provider.is_none() {
            return Err(crate::invalid(
                "--encrypt-data needs a key provider: --encryption-key-file, --key-command or --kms",
            ));
        }
    }
    let data_keys = provider.map(|provider| Arc::new(datakeys::DataKeys::new(provider)));
    if let Some(keys) = &data_keys {
        datakeys::install(keys.clone());
    }
    let remote = match &options.remote_backup {
        Some(target) => {
            if options.backup_dir.is_none() {
                return Err(crate::invalid(
                    "--remote-backup needs --backup-dir (backups are made locally first)",
                ));
            }
            Some(Arc::new(remote::Target::from_env(target)?))
        }
        None => None,
    };
    let tiers = match &options.tier_storage {
        Some(target) => {
            let cache = tiers::BlockCache::new(
                options.data.join("ops").join("tier-cache"),
                options.tier_cache_mb.saturating_mul(1 << 20),
            )?;
            let tiers = Arc::new(tiers::Tiers {
                target: remote::Target::from_env(target)?,
                cache,
            });
            store::tier::install_reader(tiers.clone());
            Some(tiers)
        }
        None => None,
    };
    let lease = match options.witness_target.take() {
        Some((target, token)) => lease::Lease::with_witness(lease::Config::parse(
            &target,
            token,
            options.lease_ttl,
            options.auto_failover,
        )?),
        None => lease::Lease::none(),
    };
    let witness = if options.witness_server {
        Some(lease::Witness::open(&options.data.join("witness"))?)
    } else {
        None
    };
    let scheduled = control.persistent();
    let operations = operations::Engine::new(scheduled.then_some(options.data.as_path()));
    let alert_log = alerting::AlertLog::open(scheduled.then_some(options.data.as_path()));
    let https = tls.is_some();
    let state = Arc::new(Server {
        data: options.data,
        storage_options,
        auth,
        cursor_key,
        stores: RwLock::new(stores),
        readers: Arc::new(Semaphore::new(readers)),
        ingesters: Arc::new(Semaphore::new(32)),
        token_readers: Mutex::default(),
        per_token_readers,
        max_readers: readers,
        audit,
        brake: ops::Brake::default(),
        backup_dir: options.backup_dir,
        archive_dir: options.archive_dir,
        keys,
        remote,
        tiers,
        data_keys,
        encrypt_data: options.encrypt_data,
        replication: replica::Statuses::default(),
        ha,
        lease,
        witness,
        replicated_ack_timeout: options.replicated_ack_timeout,
        metrics_anonymous: options.metrics_anonymous,
        control,
        operations,
        alert_log,
        started: now_nanos(),
        tls: https,
        insecure_http_allowed: options.allow_insecure_http,
        insight: insight::Insight::default(),
        server_config: options.config.take().map(server_config::ServerConfig::new),
    });
    if scheduled {
        operations::recover(&state)?;
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(readers + 16)
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let listener = TcpListener::bind(options.listen).await?;
        let replicator = if let Some(replica) = replica.clone() {
            replica.validate_target(listener.local_addr()?)?;
            Some(replica::Worker::start(state.clone(), replica)?)
        } else {
            None
        };
        let leaser = if state.lease.configured() {
            Some(lease::Worker::start(state.clone(), replica.clone())?)
        } else {
            None
        };
        let scheduler = scheduled.then(|| tokio::spawn(operations::run(state.clone())));
        let measurer = scheduled.then(|| tokio::spawn(insight::measure_dirs(state.clone())));
        let app = Router::new()
            .route("/v1/ingest", post(ingest))
            .route("/v1/search", get(search))
            .route("/v1/stats", get(read::stats))
            .route("/v1/export", get(read::export))
            .route("/v1/schema", get(evidence::schema))
            .route("/v1/events/{reference}", get(evidence::event))
            .route("/v1/events/{reference}/related", get(reports::related))
            .route("/v1/traces/{id}", get(reports::trace))
            .route("/v1/overview", get(reports::overview))
            .route("/v1/error-groups", get(reports::errors))
            .route("/v1/context", get(reports::context))
            .route("/v1/catalog", get(catalog))
            .route("/v1/namespaces", get(namespaces))
            .route("/v1/health", get(health))
            .route("/v1/ha/status", get(ha::status))
            .route("/v1/ha/control", post(ha::receive_control))
            .route("/v1/ha/lease", post(lease::lease))
            .route("/v1/ha/witness", get(lease::witness_status))
            .route("/v1/admin/ha", get(ha::admin_status))
            .route("/v1/admin/ha/promote", post(ha::promote))
            .route("/v1/admin/verify", post(ops::verify))
            .route("/v1/admin/backup", post(admin::backup_now))
            .route("/v1/admin/retention", post(ops::retention))
            .route("/v1/admin/retention/history", get(ops::retention_history))
            .route("/v1/admin/compact", post(ops::compact))
            .route("/v1/admin/erase", post(ops::erase))
            .route("/v1/admin/security", get(security::status))
            .route("/v1/admin/keys/rotate", post(security::rotate))
            .route("/v1/admin/keys/rewrap", post(security::rewrap))
            .route("/v1/admin/keys/migrate", post(security::migrate))
            .route("/v1/admin/tiers", get(tiers::status))
            .route("/v1/admin/tiers/run", post(tiers::run_now))
            .route("/v1/admin/tiers/recall", post(tiers::recall_now))
            .route("/v1/whoami", get(admin::whoami))
            .route("/v1/admin/overview", get(admin::overview))
            .route("/v1/admin/alerts/history", get(admin::alert_history))
            .route("/v1/admin/alerts/ack", post(admin::ack_alert))
            .route("/v1/admin/alerts/unack", post(admin::unack_alert))
            .route("/v1/admin/alerts/silences", post(admin::silence_alerts))
            .route(
                "/v1/admin/alerts/silences/{id}/remove",
                post(admin::remove_silence),
            )
            .route(
                "/v1/admin/namespaces",
                get(admin::list_namespaces).post(admin::create_namespace),
            )
            .route(
                "/v1/admin/namespace",
                get(admin::get_namespace).patch(admin::update_namespace),
            )
            .route(
                "/v1/admin/namespace/disable",
                post(admin::disable_namespace),
            )
            .route("/v1/admin/namespace/enable", post(admin::enable_namespace))
            .route("/v1/admin/namespace/delete", post(admin::delete_namespace))
            .route(
                "/v1/admin/namespace/recover",
                post(admin::recover_namespace),
            )
            .route("/v1/admin/namespace/purge", post(admin::purge_namespace))
            .route("/v1/admin/namespace/restore", post(admin::restore_backup))
            .route(
                "/v1/admin/tokens",
                get(admin::list_tokens).post(admin::create_token),
            )
            .route("/v1/setup", get(setup::status).post(setup::complete))
            .route("/v1/admin/tokens/{id}/revoke", post(admin::revoke_token))
            .route("/v1/admin/tokens/{id}/rotate", post(admin::rotate_token))
            .route(
                "/v1/admin/server-config",
                get(server_config::get).put(server_config::put),
            )
            .route(
                "/v1/admin/server-config/restart",
                post(server_config::restart),
            )
            .route(
                "/v1/admin/settings",
                get(admin::get_settings).put(admin::put_settings),
            )
            .route("/v1/admin/audit", get(admin::audit))
            .route(
                "/v1/admin/jobs",
                get(admin::list_jobs).post(admin::create_job),
            )
            .route(
                "/v1/admin/jobs/{id}",
                axum::routing::patch(admin::update_job).delete(admin::delete_job),
            )
            .route("/v1/admin/jobs/{id}/run", post(admin::run_job))
            .route("/v1/admin/jobs/{id}/cancel", post(admin::cancel_job))
            .route("/v1/admin/runs", get(admin::runs))
            .route("/v1/admin/backups", get(admin::list_backups))
            .route("/v1/admin/backups/verify", post(admin::verify_backup))
            .route("/v1/admin/metrics/history", get(insight::metrics_history))
            .route("/v1/admin/schedule/preview", get(insight::schedule_preview))
            .route("/v1/admin/remote/check", post(insight::remote_check))
            .route("/metrics", get(ops::metrics))
            .route("/ui", get(ops::html))
            .route("/ui/{file}", get(ops::ui_file))
            .layer(DefaultBodyLimit::max(wire::MAX_REQUEST))
            .layer(axum::middleware::from_fn_with_state(
                state.clone(),
                ops::middleware,
            ))
            .with_state(state.clone());
        let scheme = if tls.is_some() { "https" } else { "http" };
        let url = format!("{scheme}://{}/", listener.local_addr()?);
        // The setup code exists before the server says it listens, so a client that waits for that line finds it.
        if state.control.persistent() && !setup::admin_exists(&state.auth, &state.control) {
            setup::announce(&state.data, &url)?;
        }
        println!("{url}");
        axum::serve(
            transport::Transport::new(listener, tls),
            app.into_make_service_with_connect_info::<transport::Peer>(),
        )
        .with_graceful_shutdown(transport::shutdown(options.stdin_shutdown))
        .await?;
        drop(replicator);
        drop(leaser);
        for task in [scheduler, measurer].into_iter().flatten() {
            task.abort();
        }
        for namespace in state.stores.read().expect("namespace registry").values() {
            namespace.writer.lock().expect("writer lock").finish()?;
        }
        Ok(())
    })
}

fn valid_namespace(value: &str) -> bool {
    let segments: Vec<_> = value.split('/').collect();
    (1..=3).contains(&segments.len())
        && !value.contains("..")
        && segments.iter().all(|part| {
            let accepted = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
            (1..=63).contains(&part.len())
                && accepted(part.as_bytes()[0])
                && part
                    .bytes()
                    .all(|b| accepted(b) || matches!(b, b'.' | b'_' | b'-'))
        })
}

async fn ingest(State(server): State<Arc<Server>>, request: Request) -> ApiResult<Json<Value>> {
    let result = ingest_request(&server, request).await;
    if let Err(error) = &result {
        // Refusals are counted for the console: one atomic increment, on the error path only.
        server
            .insight
            .rejected
            .count(error.0, error.1["error"].as_str().unwrap_or_default());
    }
    result
}

async fn ingest_request(server: &Arc<Server>, request: Request) -> ApiResult<Json<Value>> {
    let headers = request.headers();
    let (scope, epoch) = ha::ingest_scope(server, headers)?;
    let token = server.auth.require(headers, scope)?;
    if let Some(epoch) = epoch {
        // Only a primary's replicate token for every namespace may move this server's epoch.
        if !token.global() {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "forbidden",
                "replication needs a replicate token for every namespace",
            ));
        }
        server.ha.accept_epoch(epoch)?;
    }
    let ns = token
        .namespace(
            headers
                .get("latticelog-namespace")
                .map(|value| value.to_str().map_err(ApiError::invalid))
                .transpose()?,
        )?
        .to_owned();
    if headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_none_or(|value| {
            !value
                .split(';')
                .next()
                .unwrap()
                .trim()
                .eq_ignore_ascii_case("application/vnd.latticelog.batch")
        })
    {
        return Err(ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_encoding",
            "expected a LatticeLog ingest envelope",
        ));
    }
    let ack_mode = headers.get("latticelog-ack");
    let fsync = ack_mode.is_none_or(|value| value != "os");
    let replicated = ack_mode.is_some_and(|value| value == "replicated");
    if replicated && !server.replication.active() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "replication_not_configured",
            "LatticeLog-Ack: replicated needs a primary started with --replicate-to",
        ));
    }
    let slot = server.ingesters.clone().try_acquire_owned().map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "overloaded",
            "ingest slots are occupied",
        )
        .retry_after(1)
    })?;
    let body = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        Bytes::from_request(request, server.as_ref()),
    )
    .await
    .map_err(|_| {
        ApiError::new(
            StatusCode::REQUEST_TIMEOUT,
            "request_timeout",
            "ingest body timed out",
        )
    })?
    .map_err(|error| {
        let status = error.status();
        let code = if status == StatusCode::PAYLOAD_TOO_LARGE {
            "too_large"
        } else {
            "invalid_envelope"
        };
        ApiError::new(status, code, error.body_text())
    })?;
    if body.len() >= 48 && body[..5] == *b"LLIB\x01" {
        if !matches!(body[5], 1 | 2) || !matches!(body[6], 0 | 1) {
            return Err(ApiError::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported_encoding",
                "unsupported encoding or compression",
            ));
        }
        if crate::le32(&body[40..44]) > wire::MAX_BATCH {
            return Err(ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                "batch contains too many records",
            ));
        }
    }
    let observed = now_nanos();
    let ns_name = ns.clone();
    let waiter = server;
    let server = server.clone();
    let (mut ack, confirmation, slot, namespace) = spawn_blocking(move || {
        let batch = Batch::read(&body).map_err(ApiError::invalid)?;
        server
            .auth
            .authorize_batch(&token, &batch.producer, batch.count)?;
        admin::admit(&server, &ns, batch.count)?;
        let decoded = batch.block().map_err(ApiError::invalid)?;
        if batch.first > 1
            && !batch.allow_gap
            && !server.store_path(&ns).join("STORE.json").is_file()
        {
            return Err(ApiError::gap(0));
        }
        let namespace = server.open(&ns, true)?;
        admin::over_quota(&server, &namespace)?;
        let (ack, confirmation) =
            namespace
                .append(&batch, decoded, fsync, observed)
                .map_err(|error| match error {
                    AppendError::Invalid(error) => ApiError::invalid(error),
                    AppendError::Persist(error) => {
                        eprintln!("ingest persistence: {error}");
                        ApiError::persist_failed()
                    }
                    AppendError::DiskReserve => ApiError::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "persist_failed",
                        "free disk space is below the store reserve",
                    )
                    .retry_after(30),
                    AppendError::Gap(cursor) => ApiError::gap(cursor),
                })?;
        server.insight.accepted.fetch_add(
            ack["stored"].as_u64().unwrap_or_default(),
            Ordering::Relaxed,
        );
        Ok((ack, confirmation, slot, namespace))
    })
    .await
    .map_err(ApiError::storage)??;
    if fsync {
        if let Some(mut confirmation) = confirmation {
            confirmation
                .wait_for(|durable| *durable)
                .await
                .map_err(|_| ApiError::persist_failed())?;
        }
        ack["ack"] = json!("FsyncConfirmed");
    }
    if waiter.ha.role() == ha::Role::Primary && !waiter.lease.held() {
        // The lease ended while the batch was written: another server may be the primary by now. The batch stays
        // here unacknowledged (the producer resends it to the new primary; `ha rejoin` counts it).
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "lease_lost",
            "this primary lost its lease while the batch was written; it was not acknowledged: resend it",
        )
        .retry_after(1));
    }
    // Waiting for the replica takes no ingest slot: a slow replica must not block `fsync` producers.
    drop(slot);
    if replicated {
        // The batch's last record in this server's store; a batch made only of duplicates waits for everything
        // stored so far, which includes it.
        let target = ack["server_seq_last"]
            .as_str()
            .and_then(|text| text.parse::<u64>().ok())
            .filter(|last| *last > 0)
            .unwrap_or_else(|| namespace.snapshot().last);
        if !waiter
            .replication
            .wait_replicated(
                &ns_name,
                &namespace.store_id,
                target,
                waiter.replicated_ack_timeout,
                || waiter.ha.role() == ha::Role::Fenced,
            )
            .await
        {
            return Err(replicated_failure(waiter));
        }
        ack["ack"] = json!("ReplicatedConfirmed");
        ack["replicated_through"] = json!(target.to_string());
    }
    Ok(Json(ack))
}

fn replicated_failure(waiter: &Server) -> ApiError {
    if waiter.ha.role() == ha::Role::Fenced {
        ApiError::new(
            StatusCode::CONFLICT,
            "fenced",
            "this server was replaced by a newer primary; the batch is stored here but not on the replica",
        )
    } else {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "replication_timeout",
            "the batch is durable on this server but the replica did not confirm it in time; resend it",
        )
        .retry_after(1)
    }
}

#[derive(Deserialize)]
struct CatalogQuery {
    ns: Option<String>,
}

async fn catalog(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(query): Query<CatalogQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, READ)?;
    let ns = token.namespace(query.ns.as_deref())?.to_owned();
    spawn_blocking(move || {
        let ns = server.open(&ns, false)?;
        let snapshot = ns.snapshot();
        let segments: Vec<_> = snapshot.segments.iter().map(|s| s.describe()).collect();
        Ok(Json(json!({
            "format": "latticelog.catalog.v1", "namespace": ns.name, "store_id": ns.store_id,
            "segments": segments, "manifest_problems": [],
        })))
    })
    .await
    .map_err(ApiError::storage)?
}

async fn namespaces(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, READ)?;
    let names = spawn_blocking(move || server.list(&token))
        .await
        .map_err(ApiError::storage)?
        .map_err(ApiError::storage)?;
    Ok(Json(json!({"namespaces": names})))
}

async fn health(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
) -> (StatusCode, Json<Value>) {
    let admin = server
        .auth
        .authenticate(&headers)
        .is_some_and(|t| t.scopes & ADMIN == ADMIN);
    let stores: Vec<_> = server
        .stores
        .read()
        .expect("namespace registry")
        .values()
        .cloned()
        .collect();
    let count = stores.len();
    let (failed, details) = spawn_blocking(move || {
        let mut failed = false;
        let mut details = serde_json::Map::new();
        for ns in stores {
            let store = ns.writer.lock().expect("writer lock");
            failed |= store.failed();
            if admin {
                details.insert(ns.name.clone(), store.status());
            }
        }
        (failed, details)
    })
    .await
    .unwrap_or_else(|_| (true, serde_json::Map::new()));
    let mut response =
        json!({"status": if failed { "failed" } else { "ok" }, "open_namespaces": count});
    if admin {
        response["namespaces"] = Value::Object(details);
        response["audit_events_dropped"] = json!(server.audit.dropped());
        let replica = server.replication.json();
        if !replica.is_empty() {
            response["replication"] = Value::Object(replica);
        }
    }
    (
        if failed {
            StatusCode::SERVICE_UNAVAILABLE
        } else {
            StatusCode::OK
        },
        Json(response),
    )
}

#[derive(Deserialize)]
struct SearchQuery {
    ns: Option<String>,
    since: Option<String>,
    until: Option<String>,
    order: Option<String>,
    limit: Option<usize>,
    #[serde(rename = "where", default)]
    filter: String,
    cursor: Option<String>,
    redact: Option<bool>,
    explain: Option<bool>,
    timeout_ms: Option<u64>,
}

#[derive(Clone, Serialize, Deserialize, Eq, PartialEq)]
struct Scope {
    since: Option<i64>,
    until: Option<i64>,
    descending: bool,
    filter: String,
    redact: bool,
}

#[derive(Serialize, Deserialize)]
struct Cursor {
    scope: Scope,
    watermark: u64,
    after: u64,
    expiration: i64,
    reference_time: i64,
}

async fn search(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(query): Query<SearchQuery>,
) -> ApiResult<impl IntoResponse> {
    let token = server.auth.require(&headers, READ)?;
    let ns = token.namespace(query.ns.as_deref())?.to_owned();
    let limit = query.limit.unwrap_or(100).clamp(1, 1000);
    let descending = match query.order.as_deref() {
        None | Some("asc") => false,
        Some("desc") => true,
        _ => return Err(ApiError::invalid("invalid search order")),
    };
    let previous = query
        .cursor
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|raw| server.verify(&ns, &token.id, raw))
        .transpose()?;
    let reference_time = previous
        .as_ref()
        .map_or_else(now_nanos, |c| c.reference_time);
    let scope = Scope {
        since: parse_time(query.since.as_deref(), reference_time)?,
        until: parse_time(query.until.as_deref(), reference_time)?,
        descending,
        filter: query.filter,
        redact: query.redact.unwrap_or(true),
    };
    if scope
        .since
        .zip(scope.until)
        .is_some_and(|(since, until)| since > until)
    {
        return Err(ApiError::invalid("search time window is reversed"));
    }
    if previous
        .as_ref()
        .is_some_and(|cursor| cursor.scope != scope)
    {
        return Err(ApiError::invalid("cursor does not match this query"));
    }
    let permits = server.read_slots(&token).await?;
    let timeout =
        std::time::Duration::from_millis(query.timeout_ms.unwrap_or(10_000).clamp(1, 60_000));
    let response = spawn_blocking(move || {
        let _permits = permits;
        let namespace = server.open(&ns, false)?;
        let snapshot = namespace.snapshot();
        let cursor = previous.unwrap_or_else(|| Cursor {
            scope,
            watermark: snapshot.last,
            after: if descending { u64::MAX } else { 0 },
            expiration: now_nanos().saturating_add(3_600_000_000_000),
            reference_time,
        });
        let mut reply = search_document(
            &snapshot,
            &namespace.store_id,
            cursor,
            SearchDisplay {
                limit,
                timeout,
                explain: query.explain.unwrap_or(false),
                use_index: true,
            },
            |next| server.sign(&namespace.name, &token.id, next),
        )?;
        reply["namespace"] = json!(namespace.name);
        Ok::<_, ApiError>(reply)
    })
    .await
    .map_err(ApiError::storage)??;
    Ok((
        [(
            header::HeaderName::from_static("latticelog-search-backend"),
            "rust",
        )],
        Json(response),
    ))
}

struct SearchDisplay {
    limit: usize,
    timeout: std::time::Duration,
    explain: bool,
    use_index: bool,
}

fn search_document(
    snapshot: &Snapshot,
    store_id: &str,
    cursor: Cursor,
    display: SearchDisplay,
    encode_cursor: impl FnOnce(&Cursor) -> String,
) -> ApiResult<Value> {
    let start = Instant::now();
    let scope = &cursor.scope;
    let mut events = Vec::with_capacity(display.limit);
    let mut last = 0;
    let mut truncated = false;
    let stats = walk_configured(
        snapshot,
        &cursor,
        display.timeout,
        display.use_index,
        false,
        |block, row, segment| {
            if events.len() == display.limit {
                truncated = true;
                return Ok(false);
            }
            events.push(block.friendly(
                row,
                store_id,
                &segment.schemas,
                &segment.contexts,
                scope.redact,
            )?);
            last = row.sequence;
            Ok(true)
        },
    )?;
    let mut coverage = json!({ "returned": events.len(), "truncated": truncated, "partial_results": stats.partial.is_some(),
        "includes_unsealed_segments": stats.includes_active, "storage_issues": 0 });
    if let Some(reason) = stats.partial {
        coverage["partial_reason"] = json!(reason);
    }
    let filter = scope.filter.clone();
    let range = scope.since.is_some() || scope.until.is_some();
    if truncated {
        coverage["next_cursor"] = json!(encode_cursor(&Cursor {
            after: last,
            ..cursor
        }));
    }
    let mut reply = json!({
        "format": "latticelog.query.v1", "store_id": store_id, "filter": filter,
        "coverage": coverage, "events": events,
        "stats": {
            "records_decoded": stats.records, "segments_total": snapshot.segments.len(), "segments_scanned": stats.segments,
            "blocks_scanned": stats.blocks, "blocks_pruned": stats.pruned,
            "active_blocks_pruned": stats.active_pruned, "active_segments_indexed": stats.active_indexed,
            "pruned_by": stats.pruned_by, "bytes_read": stats.bytes_read,
            "bytes_decompressed": stats.bytes_decompressed, "index_bytes_read": stats.index_bytes,
            "segments_without_block_index": stats.unindexed,
            "remote_segments_read": stats.remote_segments, "remote_bytes_read": stats.remote_bytes,
            "cold_segments_skipped": stats.cold_skipped,
            "elapsed_ms": start.elapsed().as_secs_f64() * 1000.0,
        }
    });
    if display.explain {
        reply["plan"] = json!(
            "Prune by time and sequence ranges. Use sealed block severity, event, and service summaries, the segment id filter and the block index when the predicate permits. Evaluate the complete predicate on candidate records."
        );
        reply["explain"] =
            json!({"index_used": display.use_index, "conditions": conditions(&filter, range)?});
    }
    Ok(reply)
}

fn conditions(filter: &str, range: bool) -> ApiResult<Vec<Value>> {
    let mut conditions: Vec<_> = query::Predicate::parse(filter)
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, "invalid_query", e))?
        .explain()
        .into_iter()
        .map(|(condition, index)| json!({"condition": condition, "index": index}))
        .collect();
    if range {
        conditions.push(json!({"condition": "since/until", "index": "time range of each block"}));
    }
    Ok(conditions)
}

/// What a query would read, from directories, footers and block indexes only: no record block is opened.
fn cost_document(
    snapshot: &Snapshot,
    store_id: &str,
    cursor: Cursor,
    timeout: std::time::Duration,
) -> ApiResult<Value> {
    let stats = walk_configured(snapshot, &cursor, timeout, true, true, |_, _, _| Ok(true))?;
    let scope = &cursor.scope;
    let blocks_total: u64 = snapshot
        .segments
        .iter()
        .map(|segment| {
            ordered_blocks(&segment.blocks, false)
                .filter(|entry| entry.kind == 3)
                .count() as u64
        })
        .sum();
    let mut estimate = json!({
        "segments_total": snapshot.segments.len(), "segments_to_open": stats.segments,
        "blocks_total": blocks_total, "blocks_to_read": stats.blocks, "blocks_pruned": stats.pruned,
        "pruned_by": stats.pruned_by, "records_to_decode_at_most": stats.records,
        "bytes_to_read": stats.bytes_read, "index_bytes_read": stats.index_bytes,
        "segments_without_block_index": stats.unindexed, "includes_unsealed_segments": stats.includes_active,
    });
    if let Some(reason) = stats.partial {
        estimate["partial_reason"] = json!(reason);
    }
    Ok(json!({
        "format": "latticelog.cost.v1", "store_id": store_id, "filter": scope.filter,
        "estimate": estimate,
        "conditions": conditions(&scope.filter, scope.since.is_some() || scope.until.is_some())?,
        "note": "Counted from block directories, footers and block indexes; no record was read. Records to decode is an upper bound: every candidate block is decoded whole and the predicate is evaluated on each of its records.",
    }))
}

#[derive(Default)]
struct ScanStats {
    records: u64,
    segments: u64,
    blocks: u64,
    pruned: u64,
    active_pruned: u64,
    active_indexed: u64,
    includes_active: bool,
    partial: Option<&'static str>,
    /// Blocks skipped, by the index that ruled them out.
    pruned_by: BTreeMap<&'static str, u64>,
    bytes_read: u64,
    bytes_decompressed: u64,
    index_bytes: u64,
    /// Sealed segments whose block index was wanted but is missing or stale.
    unindexed: u64,
    /// Segments in object storage that were read (ranged reads), and the bytes fetched for them.
    remote_segments: u64,
    remote_bytes: u64,
    /// Segments in an archival storage class that had candidate blocks and were skipped.
    cold_skipped: u64,
}

impl ScanStats {
    fn prune(&mut self, reason: &'static str, sealed: bool) {
        self.pruned += 1;
        self.active_pruned += u64::from(!sealed);
        *self.pruned_by.entry(reason).or_default() += 1;
    }
}

fn walk(
    snapshot: &Snapshot,
    cursor: &Cursor,
    timeout: std::time::Duration,
    visit: impl for<'a> FnMut(&Block<'a>, &wire::Row<'a>, &store::Segment) -> io::Result<bool>,
) -> ApiResult<ScanStats> {
    walk_configured(snapshot, cursor, timeout, true, false, visit)
}

/// With `plan_only`, applies every pruning rule and counts what would be read (blocks, records, stored bytes) without
/// opening a block: `visit` is never called.
fn walk_configured(
    snapshot: &Snapshot,
    cursor: &Cursor,
    timeout: std::time::Duration,
    use_index: bool,
    plan_only: bool,
    mut visit: impl for<'a> FnMut(&Block<'a>, &wire::Row<'a>, &store::Segment) -> io::Result<bool>,
) -> ApiResult<ScanStats> {
    let start = Instant::now();
    let scope = &cursor.scope;
    let predicate = query::Predicate::parse(&scope.filter)
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, "invalid_query", e))?;
    const MAX_SCANNED: u64 = 20_000_000;
    let mut scanner = Scanner::default();
    let mut stats = ScanStats::default();
    'segments: for segment in ordered(&snapshot.segments, scope.descending) {
        let candidate = |entry: &&store::Entry| {
            entry.kind == 3
                && entry.first <= cursor.watermark
                && if scope.descending {
                    entry.first < cursor.after
                } else {
                    entry.last > cursor.after
                }
        };
        let mut input = None;
        let mut planned = false;
        if use_index
            && segment
                .totals()
                .and_then(|totals| totals.bloom.as_ref())
                .is_some_and(|bloom| predicate.rules_out_segment(bloom))
        {
            let blocks = segment.blocks.iter().filter(candidate).count() as u64;
            if blocks != 0 {
                stats.pruned += blocks;
                *stats.pruned_by.entry("segment_id_filter").or_default() += blocks;
            }
            continue;
        }
        if segment.remote.as_ref().is_some_and(|remote| remote.cold())
            && segment.blocks.iter().any(|entry| candidate(&entry))
        {
            // Not read: its records would need a recall from the archival storage class first.
            stats.cold_skipped += 1;
            stats.partial =
                Some("segments in cold storage were skipped; recall them to include their records");
            continue;
        }
        let wants_index =
            use_index && segment.may_have_block_index() && predicate.uses_block_index();
        let mut block_index = None;
        if !segment.sealed && segment.blocks.iter().any(|entry| candidate(&entry)) {
            stats.includes_active = true;
            stats.active_indexed += 1;
        }
        for entry in ordered_blocks(&segment.blocks, scope.descending).filter(candidate) {
            if start.elapsed() >= timeout {
                stats.partial = Some("query timed out");
                break 'segments;
            }
            if use_index {
                let outside = scope.since.is_some_and(|since| entry.max < since)
                    || scope.until.is_some_and(|until| entry.min > until);
                let mut reason = if outside {
                    Some("time")
                } else {
                    predicate.rules_out(entry, segment.sealed, None)
                };
                if reason.is_none() && wants_index {
                    let index = block_index.get_or_insert_with(|| {
                        let index = segment.block_index();
                        match &index {
                            Some(index) => stats.index_bytes += index.bytes,
                            None => stats.unindexed += 1,
                        }
                        index
                    });
                    reason = index.as_ref().and_then(|index| {
                        predicate.rules_out(entry, segment.sealed, index.block(entry).as_ref())
                    });
                }
                if let Some(reason) = reason {
                    stats.prune(reason, segment.sealed);
                    continue;
                }
            }
            if plan_only {
                stats.segments += u64::from(!planned);
                planned = true;
                stats.blocks += 1;
                stats.records += u64::from(entry.count);
                stats.bytes_read += entry.length;
                continue;
            }
            if stats.records + u64::from(entry.count) > MAX_SCANNED {
                stats.partial = Some("scan limit of 20000000 records reached");
                break 'segments;
            }
            if input.is_none() {
                input = Some(store::tier::BlockSource::new(segment));
                stats.segments += 1;
                stats.remote_segments += u64::from(segment.remote.is_some());
            }
            let source = input.as_mut().unwrap();
            let mut input = source
                .block(entry.offset, entry.length)
                .map_err(ApiError::storage)?;
            if segment.remote.is_some() {
                stats.remote_bytes += entry.length;
            }
            let input = &mut input;
            let frame = Frame::read(input).map_err(ApiError::storage)?;
            if frame.kind != 3
                || 24 + frame.stored as u64 != entry.length
                || frame.records != entry.count
            {
                return Err(ApiError::storage(crate::invalid(
                    "record frame disagrees with directory",
                )));
            }
            let data = scanner.payload(input, &frame).map_err(ApiError::storage)?;
            let block = Block::read(
                data,
                frame.codec,
                frame.records,
                &segment.schemas,
                segment.contexts.len(),
            )
            .map_err(ApiError::storage)?;
            stats.records += u64::from(frame.records);
            stats.blocks += 1;
            stats.bytes_read += entry.length;
            stats.bytes_decompressed += frame.decoded as u64;
            for row in ordered(&block.rows, scope.descending) {
                if row.sequence > cursor.watermark
                    || (if scope.descending {
                        row.sequence >= cursor.after
                    } else {
                        row.sequence <= cursor.after
                    })
                    || scope.since.is_some_and(|since| row.timestamp < since)
                    || scope.until.is_some_and(|until| row.timestamp > until)
                    || !predicate
                        .matches(&block, row, &segment.schemas, &segment.contexts)
                        .map_err(ApiError::storage)?
                {
                    continue;
                }
                if !visit(&block, row, segment).map_err(ApiError::storage)? {
                    break 'segments;
                }
            }
        }
    }
    Ok(stats)
}

fn ordered_blocks(
    blocks: &log::Log<store::Entry>,
    reverse: bool,
) -> impl Iterator<Item = &store::Entry> {
    (0..blocks.len()).map(move |i| &blocks[if reverse { blocks.len() - i - 1 } else { i }])
}

fn ordered<T>(items: &[T], reverse: bool) -> impl Iterator<Item = &T> {
    (0..items.len()).map(move |i| &items[if reverse { items.len() - i - 1 } else { i }])
}

fn parse_time(text: Option<&str>, reference_time: i64) -> ApiResult<Option<i64>> {
    let Some(text) = text.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if let Some(timestamp) = DateTime::parse_from_rfc3339(text)
        .ok()
        .and_then(|time| time.timestamp_nanos_opt())
    {
        return Ok(Some(timestamp));
    }
    if let Some((value, unit)) = text.split_at_checked(text.len() - 1) {
        let multiplier = match unit {
            "s" => 1e9,
            "m" => 60e9,
            "h" => 3600e9,
            "d" => 86400e9,
            _ => f64::NAN,
        };
        if let Ok(value) = value.parse::<f64>() {
            let nanos = value * multiplier;
            if nanos >= 0.0
                && nanos < i64::MAX as f64
                && let Some(timestamp) = reference_time.checked_sub(nanos as i64)
            {
                return Ok(Some(timestamp));
            }
        }
    }
    Err(ApiError::invalid(
        "expected RFC 3339 or a relative duration",
    ))
}

fn now_nanos() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time")
        .as_nanos() as i64
}

fn time_text(nanos: i64) -> String {
    DateTime::from_timestamp_nanos(nanos).to_rfc3339_opts(SecondsFormat::Nanos, true)
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        text.push(DIGITS[(byte >> 4) as usize] as char);
        text.push(DIGITS[(byte & 15) as usize] as char);
    }
    text
}

#[cfg(test)]
mod ingest_commit_tests {
    use super::*;
    use std::time::Duration;

    struct Fixture(PathBuf);

    impl Fixture {
        fn open() -> (Self, Arc<Namespace>) {
            let mut suffix = [0u8; 8];
            getrandom::fill(&mut suffix).unwrap();
            let path = std::env::temp_dir().join(format!("latticelog-ingest-{}", hex(&suffix)));
            let namespace =
                Arc::new(Namespace::open("ingest", &path, StoreOptions::SERVER).unwrap());
            (Self(path), namespace)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn batch(id: u8) -> Batch {
        let producer = hex(&[id; 16]);
        let payload = concat!(
            "{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n",
            "{\"type\":\"record\",\"seq\":\"1\",\"time\":\"2026-01-01T00:00:00Z\",\"severity_number\":9}\n",
        );
        let data = exchange::normalize(payload.as_bytes(), &producer, 1, 1).unwrap();
        Batch {
            producer,
            first: 1,
            last: 1,
            count: 1,
            allow_gap: false,
            data,
        }
    }

    async fn confirmed(mut confirmation: DurableConfirmation) -> bool {
        tokio::time::timeout(
            Duration::from_secs(10),
            confirmation.wait_for(|durable| *durable),
        )
        .await
        .expect("durability group did not resolve")
        .is_ok()
    }

    #[tokio::test]
    async fn independent_appends_share_a_flush_and_an_os_ack_can_be_upgraded() {
        let (_fixture, namespace) = Fixture::open();
        let b1 = batch(1);
        let b2 = batch(2);
        let (_, first) = namespace.append(&b1, b1.block().unwrap(), true, 0).unwrap();
        let (_, second) = namespace.append(&b2, b2.block().unwrap(), true, 0).unwrap();
        let (first, second) = (first.unwrap(), second.unwrap());
        assert!(!*first.borrow());
        assert!(!*second.borrow());
        assert_eq!(namespace.snapshot().last, 0);
        // Leaving the first request cannot cancel a flush that covers other requests.
        drop(first);
        assert!(confirmed(second).await);
        assert_eq!(namespace.snapshot().last, 2);
        let status = namespace.writer.lock().unwrap().status();
        assert_eq!(status["records_stored"], 2);
        assert_eq!(status["flushes"], 1);

        let b3 = batch(3);
        let (os, pending) = namespace
            .append(&b3, b3.block().unwrap(), false, 0)
            .unwrap();
        assert!(pending.is_none());
        assert_eq!(os["ack"], "WrittenToOs");
        assert_eq!(namespace.snapshot().last, 3);
        let (retry, pending) = namespace.append(&b3, b3.block().unwrap(), true, 0).unwrap();
        assert_eq!(retry["status"], "duplicate");
        assert!(confirmed(pending.unwrap()).await);
        let (_, pending) = namespace.append(&b3, b3.block().unwrap(), true, 0).unwrap();
        assert!(pending.is_none());
        let status = namespace.writer.lock().unwrap().status();
        assert_eq!(status["records_stored"], 3);
        assert_eq!(status["flushes"], 2);
    }

    #[test]
    fn a_flush_confirms_and_publishes_only_what_it_started_with() {
        let (_fixture, namespace) = Fixture::open();
        let mut writer = namespace.writer.lock().unwrap();
        let append = |writer: &mut Store, id: u8| {
            let batch = batch(id);
            let ack = writer.append(&batch, batch.block().unwrap(), true, 0);
            assert_eq!(ack.unwrap()["status"], "stored");
        };
        append(&mut writer, 1);
        let flush = writer.begin_flush().unwrap().unwrap();
        // Another durable append reaches the writer while the first one is being flushed.
        append(&mut writer, 2);
        flush.run().unwrap();
        writer.end_flush(Some(flush), Ok(())).unwrap();
        assert_eq!(namespace.snapshot().last, 1);
        assert!(writer.ingest_sync_needed());
        let flush = writer.begin_flush().unwrap().unwrap();
        writer.end_flush(Some(flush), Ok(())).unwrap();
        assert_eq!(namespace.snapshot().last, 2);
        assert!(!writer.ingest_sync_needed());
        assert!(writer.begin_flush().unwrap().is_none());

        // A segment sealed during a flush stays published as sealed.
        append(&mut writer, 3);
        let flush = writer.begin_flush().unwrap().unwrap();
        writer.finish().unwrap();
        writer.end_flush(Some(flush), Ok(())).unwrap();
        let snapshot = namespace.snapshot();
        assert_eq!(snapshot.last, 3);
        assert!(snapshot.segments.iter().all(|segment| segment.sealed));

        // A failed flush stops the writer.
        append(&mut writer, 4);
        let flush = writer.begin_flush().unwrap();
        let failure = writer.end_flush(flush, Err(io::Error::other("disk")));
        assert!(failure.is_err() && writer.failed());
        assert_eq!(namespace.snapshot().last, 3);
    }

    #[test]
    fn cursors_survive_a_restart_with_and_without_the_checkpoint() {
        for checkpoint in [true, false] {
            let (fixture, namespace) = Fixture::open();
            let store = |id: u8| {
                let batch = batch(id);
                let mut writer = namespace.writer.lock().unwrap();
                writer.append(&batch, batch.block().unwrap(), false, 0)
            };
            assert_eq!(store(1).unwrap()["status"], "stored");
            namespace.writer.lock().unwrap().finish().unwrap();
            // Producer 2 is only in the active segment when the process stops without sealing it.
            assert_eq!(store(2).unwrap()["status"], "stored");
            drop(namespace);
            let saved = fixture.0.join("INGEST-CHECKPOINT.json");
            assert!(saved.is_file());
            if !checkpoint {
                fs::remove_file(saved).unwrap();
            }
            let reopened = Namespace::open("ingest", &fixture.0, StoreOptions::SERVER).unwrap();
            assert_eq!(reopened.snapshot().last, 2);
            let mut writer = reopened.writer.lock().unwrap();
            for id in [1, 2] {
                let batch = batch(id);
                let ack = writer
                    .append(&batch, batch.block().unwrap(), false, 0)
                    .unwrap();
                assert_eq!(ack["status"], "duplicate", "checkpoint {checkpoint}");
            }
            let batch = batch(3);
            let ack = writer
                .append(&batch, batch.block().unwrap(), false, 0)
                .unwrap();
            assert_eq!(ack["server_seq_first"], "3");
        }
    }

    #[tokio::test]
    async fn sealing_can_cover_a_pending_group_and_failure_rejects_it() {
        let (fixture, namespace) = Fixture::open();
        let b1 = batch(4);
        let (_, first) = namespace.append(&b1, b1.block().unwrap(), true, 0).unwrap();
        namespace.writer.lock().unwrap().finish().unwrap();
        assert!(confirmed(first.unwrap()).await);
        assert_eq!(namespace.writer.lock().unwrap().status()["flushes"], 0);

        let b2 = batch(5);
        let b3 = batch(6);
        let (_, second) = namespace.append(&b2, b2.block().unwrap(), true, 0).unwrap();
        let (_, third) = namespace.append(&b3, b3.block().unwrap(), true, 0).unwrap();
        // Frustrate the manifest update after sealing, leaving the writer unable to confirm a group.
        let manifest = fixture.0.join("MANIFEST.jsonl");
        fs::remove_file(&manifest).unwrap();
        fs::create_dir(manifest).unwrap();
        assert!(namespace.writer.lock().unwrap().finish().is_err());
        let (second, third) = tokio::join!(confirmed(second.unwrap()), confirmed(third.unwrap()));
        assert!(!second && !third);
        assert!(namespace.writer.lock().unwrap().failed());
    }
}
