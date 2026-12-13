//! The per-user background service, wire-compatible with `LatticeLog.Service` (specs/local-sources.md,
//! "Background service").
//!
//! One process per user and data folder listens on 127.0.0.1. It owns the source catalogs (the per-user one and
//! one per project file that clients ask for) and is the only process that writes LatticeLog's own stores (SDK
//! indexes), so several editors running MCP at once never contend for an index's writer lock. A client opens a TCP
//! connection and sends one JSON line, `{"latticelog":"service/1","token":"…","op":"…"}`; the service answers one
//! line. For `mcp` the connection then carries MCP JSON-RPC lines both ways. The endpoint file, the lock and the
//! token are those of the managed service, so managed and native clients reach either implementation.
//!
//! Remote access (`access.rs`): while the allowlist has entries the service listens on every interface. Other
//! machines must be on the allowlist, speak TLS (detected on the same port by its first byte) and present an access
//! key; they get the console, the read API and MCP over HTTP (`POST /mcp`), read-only.
use crate::{
    access::{Access, Caller},
    catalog::{self, Catalog, Layout, Source},
    mcp_stdio,
};
use chrono::{DateTime, SecondsFormat};
use llog_scan::server::local::{self, Error, LocalStore, Selection};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Cursor, Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const PROTOCOL: &str = "service/1";
pub const DEFAULT_PORT: u16 = 7462;
const MAX_HANDSHAKE: usize = 64 * 1024;
const MAX_REPLY: usize = 64 * 1024 * 1024;
const MAX_HTTP_HEADER: usize = 16 * 1024;
/// A request body: an MCP message or an access edit (a PFX file in base64 is the largest).
const MAX_HTTP_BODY: usize = 4 * 1024 * 1024;
/// The first byte of a TLS handshake record.
const TLS_HANDSHAKE: u8 = 0x16;
const REFRESH_INTERVAL: Duration = Duration::from_secs(5);
const QUERY_REFRESH_INTERVAL: Duration = Duration::from_secs(2);
const LIVE_REFRESH_INTERVAL: Duration = Duration::from_secs(2);
const MAINTENANCE_INTERVAL: Duration = Duration::from_secs(600);
const COMPACT_WHEN_SEGMENTS_ABOVE: usize = 8;
const CATALOG_IDLE_EXPIRY: Duration = Duration::from_secs(86_400);
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

// ------------------------------------------------------------------ files

/// Where the files of the service for a layout live.
pub struct Paths {
    pub log: PathBuf,
    pub endpoint: PathBuf,
    pub lock: PathBuf,
    pub legacy_endpoint: PathBuf,
    pub legacy_lock: PathBuf,
}

impl Paths {
    pub fn of(layout: &Layout) -> Self {
        let dir = layout.data.join("service");
        let rendezvous = layout.rendezvous();
        Self {
            log: dir.join("service.log"),
            endpoint: rendezvous.join("service.json"),
            lock: rendezvous.join("service.lock"),
            legacy_endpoint: dir.join("service.json"),
            legacy_lock: dir.join("service.lock"),
        }
    }
}

/// The endpoint file written by a running service (`latticelog.service.endpoint` v1).
#[derive(Clone, Debug)]
pub struct Endpoint {
    pub pid: u32,
    pub port: u16,
    pub token: String,
    pub version: String,
    pub started: String,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub exe: Option<PathBuf>,
}

impl Endpoint {
    fn document(&self) -> Value {
        json!({"format": "latticelog.service.endpoint", "version": 1, "pid": self.pid, "port": self.port,
            "token": self.token, "service_version": self.version, "started": self.started,
            "config_dir": self.config_dir, "data_dir": self.data_dir, "exe": self.exe})
    }

    pub fn load(file: &Path) -> Option<Self> {
        let value = catalog::read_json(file).ok()??;
        if value["format"] != "latticelog.service.endpoint" {
            return None;
        }
        Some(Self {
            pid: u32::try_from(value["pid"].as_u64()?).ok()?,
            port: u16::try_from(value["port"].as_u64()?).ok()?,
            token: value["token"].as_str()?.to_owned(),
            version: value["service_version"].as_str().unwrap_or("?").to_owned(),
            started: value["started"].as_str()?.to_owned(),
            config_dir: PathBuf::from(value["config_dir"].as_str()?),
            data_dir: PathBuf::from(value["data_dir"].as_str()?),
            exe: value["exe"].as_str().map(PathBuf::from),
        })
    }

    pub fn find(layout: &Layout) -> Option<Self> {
        let paths = Paths::of(layout);
        Self::load(&paths.endpoint).or_else(|| Self::load(&paths.legacy_endpoint))
    }

    pub fn console(&self) -> String {
        format!("http://127.0.0.1:{}/ui", self.port)
    }
}

/// UTC time as the managed endpoint writes it (round-trip format, seven fraction digits), which both readers parse.
fn endpoint_time(time: SystemTime) -> String {
    let elapsed = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = DateTime::from_timestamp(elapsed.as_secs() as i64, 0).expect("time in range");
    format!(
        "{}.{:07}Z",
        seconds.format("%Y-%m-%dT%H:%M:%S"),
        elapsed.subsec_nanos() / 100
    )
}

fn rfc3339(time: SystemTime) -> String {
    let nanos = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos() as i64);
    DateTime::from_timestamp_nanos(nanos).to_rfc3339_opts(SecondsFormat::Nanos, true)
}

fn new_token() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Constant-time comparison of a presented token with the service's.
pub(crate) fn token_equals(presented: Option<&str>, token: &str) -> bool {
    let Some(presented) = presented else {
        return false;
    };
    let (a, b) = (presented.as_bytes(), token.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Reads one `\n`-terminated line byte by byte, never past it (the MCP stream continues after a handshake).
fn read_line(stream: &mut impl Read, max: usize, first: Option<u8>) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::with_capacity(256);
    if let Some(first) = first {
        if first == b'\n' {
            return Ok(Some(line));
        }
        line.push(first);
    }
    let mut byte = [0u8; 1];
    loop {
        if stream.read(&mut byte)? == 0 {
            return Ok((!line.is_empty() || first.is_some()).then_some(line));
        }
        if byte[0] == b'\n' {
            break;
        }
        line.push(byte[0]);
        if line.len() > max {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "line too long"));
        }
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(Some(line))
}

fn write_line(stream: &mut impl Write, value: &Value) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(value)?;
    bytes.push(b'\n');
    stream.write_all(&bytes)?;
    stream.flush()
}

// ------------------------------------------------------------------ log

/// Append-only service log with one rotation (service.log → service.log.1 at 5 MiB). Never fails the service.
pub struct ServiceLog {
    pub path: PathBuf,
    echo: bool,
    gate: Mutex<()>,
}

impl ServiceLog {
    fn new(path: PathBuf, echo: bool) -> Self {
        Self {
            path,
            echo,
            gate: Mutex::new(()),
        }
    }

    pub fn write(&self, message: &str) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let stamp = DateTime::from_timestamp_millis(now.as_millis() as i64)
            .expect("time in range")
            .format("%Y-%m-%dT%H:%M:%S%.3fZ");
        let line = format!("{stamp} {message}\n");
        let _guard = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        if self.echo {
            eprint!("{line}");
        }
        let _ = (|| -> io::Result<()> {
            if let Some(dir) = self.path.parent() {
                fs::create_dir_all(dir)?;
            }
            if fs::metadata(&self.path).is_ok_and(|m| m.len() > MAX_LOG_BYTES) {
                let mut rotated = self.path.clone().into_os_string();
                rotated.push(".1");
                fs::rename(&self.path, rotated)?;
            }
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)?
                .write_all(line.as_bytes())
        })();
    }
}

// ------------------------------------------------------------------ host

pub struct Options {
    pub port: u16,
    pub version: String,
    pub echo: bool,
}

#[derive(Default, Clone)]
struct SourceStatus {
    last_indexed: Option<SystemTime>,
    last_new_records: Option<SystemTime>,
    records_indexed: u64,
    last_error: Option<(String, SystemTime)>,
}

struct Entry {
    catalog: Catalog,
    project: Option<PathBuf>,
    stamp: Vec<Option<SystemTime>>,
    last_used: SystemTime,
    refreshed: Option<Instant>,
}

pub struct Host {
    me: std::sync::Weak<Host>,
    layout: Layout,
    pub endpoint: Endpoint,
    pub log: ServiceLog,
    paths: Paths,
    access: Access,
    listening: Mutex<Listening>,
    /// Serializes rebinding (an allowlist edit switching between loopback and every interface).
    rebinding: Mutex<()>,
    strangers: Mutex<(usize, Option<Instant>)>,
    stopping: AtomicBool,
    gate: Mutex<()>,
    catalogs: Mutex<HashMap<String, Entry>>,
    status: Mutex<HashMap<PathBuf, SourceStatus>>,
    errors: Mutex<VecDeque<String>>,
    maintenance: Mutex<VecDeque<Value>>,
    last_maintenance: Mutex<Option<SystemTime>>,
    last_refresh: Mutex<Option<SystemTime>>,
    connections: Mutex<HashMap<u64, TcpStream>>,
    next_connection: AtomicU64,
    active: AtomicUsize,
    served: AtomicUsize,
    uptime: Instant,
    locks: Mutex<Vec<File>>,
    background: Mutex<Option<JoinHandle<()>>>,
    stopped: (Mutex<bool>, Condvar),
    refused: Mutex<(usize, Option<Instant>)>,
    watchers: AtomicUsize,
    change: Mutex<Change>,
    change_signal: Condvar,
    prints: Mutex<(HashMap<String, String>, String)>,
}

/// The sockets the service accepts on: loopback alone, or every interface while the allowlist has entries.
#[derive(Default)]
struct Listening {
    generation: u64,
    remote: bool,
    addresses: Vec<SocketAddr>,
    threads: Vec<JoinHandle<()>>,
    error: Option<String>,
}

/// A connection the HTTP side serves: plain TCP (this machine) or TLS over it.
trait Conn: Read + Write {
    fn tcp(&self) -> &TcpStream;
}

impl Conn for TcpStream {
    fn tcp(&self) -> &TcpStream {
        self
    }
}

impl Conn for rustls::StreamOwned<rustls::ServerConnection, TcpStream> {
    fn tcp(&self) -> &TcpStream {
        &self.sock
    }
}

// A port is ours only if loopback clients reach us there. macOS and Windows let two sockets of one user listen
// on the same port when one has the wildcard address (remote access) and the other 127.0.0.1, and loopback
// connections then go to the 127.0.0.1 one; Linux refuses the second bind. So a port that already answers on
// loopback is never taken, and after binding a loopback connection must arrive at our own listeners (two
// services starting at the same moment both pass the first check; the one loopback does not reach backs off).

/// How long a loopback connection may take to be accepted: the kernel completes it, so a listener answers at once.
/// A closed port is refused at once, except on Windows, which retries for about 2 s: that is the timeout's case.
const PROBE_CONNECT: Duration = Duration::from_millis(200);
/// How long our own accept of a probe connection may take.
const PROBE_ACCEPT: Duration = Duration::from_secs(2);

/// Whether something already listens on `127.0.0.1:port`, on that address or the wildcard one.
fn answers_on_loopback(port: u16) -> bool {
    port != 0
        && TcpStream::connect_timeout(
            &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            PROBE_CONNECT,
        )
        .is_ok()
}

fn taken(port: u16) -> io::Error {
    io::Error::new(
        io::ErrorKind::AddrInUse,
        format!("another program answers on 127.0.0.1:{port}"),
    )
}

/// Whether a connection to `127.0.0.1` on the listeners' port arrives at one of them. Connections from anyone
/// else accepted meanwhile are dropped: this runs before the listeners serve.
fn reaches_us(listeners: &[TcpListener]) -> io::Result<bool> {
    use socket2::{Domain, Socket, Type};
    let Some(port) = listeners
        .first()
        .map(TcpListener::local_addr)
        .transpose()?
        .map(|a| a.port())
    else {
        return Ok(false);
    };
    // The probe's own address is known before it connects, so its arrival cannot be missed.
    let probe = Socket::new(Domain::IPV4, Type::STREAM, None)?;
    probe.bind(&SocketAddr::from((Ipv4Addr::LOCALHOST, 0)).into())?;
    let from = probe
        .local_addr()?
        .as_socket()
        .ok_or_else(|| io::Error::other("probe address"))?;
    for listener in listeners {
        listener.set_nonblocking(true)?;
    }
    let found = (|| -> io::Result<bool> {
        if probe
            .connect_timeout(
                &SocketAddr::from((Ipv4Addr::LOCALHOST, port)).into(),
                PROBE_ACCEPT,
            )
            .is_err()
        {
            return Ok(false);
        }
        let deadline = Instant::now() + PROBE_ACCEPT;
        while Instant::now() < deadline {
            for listener in listeners {
                match listener.accept() {
                    Ok((_, peer)) if peer == from => return Ok(true),
                    Ok(_) => {}
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    Err(error) => return Err(error),
                }
            }
            thread::sleep(Duration::from_millis(2));
        }
        Ok(false)
    })();
    for listener in listeners {
        listener.set_nonblocking(false)?;
    }
    found
}

/// `127.0.0.1:port` exactly, when no one else answers there and our listener gets loopback connections.
fn bind_loopback_exactly(port: u16) -> io::Result<TcpListener> {
    if answers_on_loopback(port) {
        return Err(taken(port));
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    if port != 0 && !reaches_us(std::slice::from_ref(&listener))? {
        return Err(taken(port));
    }
    Ok(listener)
}

/// `127.0.0.1:port`, or a port the system picks when that one is taken.
fn bind_loopback(port: u16) -> io::Result<TcpListener> {
    bind_loopback_exactly(port).or_else(|error| {
        if port == 0 {
            Err(error)
        } else {
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        }
    })
}

/// Every interface: IPv4, and IPv6 on its own socket when the machine has it. Refused when another program
/// answers on the port's loopback address, or takes loopback connections from us.
fn bind_everywhere(port: u16) -> io::Result<Vec<TcpListener>> {
    if answers_on_loopback(port) {
        return Err(taken(port));
    }
    let listeners = bind_every_interface(port)?;
    if !reaches_us(&listeners)? {
        let port = listeners[0].local_addr()?.port();
        return Err(taken(port));
    }
    Ok(listeners)
}

fn bind_every_interface(port: u16) -> io::Result<Vec<TcpListener>> {
    let mut listeners = vec![TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))?];
    let v6 = (|| -> io::Result<TcpListener> {
        use socket2::{Domain, Socket, Type};
        let socket = Socket::new(Domain::IPV6, Type::STREAM, None)?;
        socket.set_only_v6(true)?;
        #[cfg(unix)]
        socket.set_reuse_address(true)?;
        socket.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)).into())?;
        socket.listen(128)?;
        Ok(socket.into())
    })();
    if let Ok(v6) = v6 {
        listeners.push(v6);
    }
    Ok(listeners)
}

/// Connects to a listening address to wake its accept loop.
fn wake(address: SocketAddr) {
    let target = match address.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => {
            SocketAddr::from((Ipv4Addr::LOCALHOST, address.port()))
        }
        IpAddr::V6(ip) if ip.is_unspecified() => {
            SocketAddr::from((Ipv6Addr::LOCALHOST, address.port()))
        }
        _ => address,
    };
    let _ = TcpStream::connect_timeout(&target, Duration::from_secs(1));
}

/// The newest change the console's live feed reports.
#[derive(Clone, Default)]
struct Change {
    version: u64,
    sources: Vec<String>,
    list_changed: bool,
}

/// Opens and locks a lock file; `None` when another process holds it.
fn take_lock(path: &Path) -> io::Result<Option<File>> {
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
    {
        Ok(file) => file,
        // The managed service opens its lock without sharing: a second open fails on Windows.
        Err(error) if cfg!(windows) && error.raw_os_error() == Some(32) => return Ok(None),
        Err(error) => return Err(error),
    };
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(error)) => Err(error),
    }
}

fn config_stamp(layout: &Layout, project: Option<&Path>) -> Vec<Option<SystemTime>> {
    let modified = |path: &Path| fs::metadata(path).and_then(|m| m.modified()).ok();
    vec![
        modified(&layout.config.join("config.json")),
        project.and_then(modified),
        // A source migrated a moment ago appears without waiting for the background pass.
        modified(&layout.data.join("migrated")),
    ]
}

impl Host {
    /// Takes the lock, listens and starts the background work. Fails when another service owns this data folder.
    pub fn start(layout: Layout, options: Options) -> Result<Arc<Self>, Error> {
        let paths = Paths::of(&layout);
        for file in [&paths.endpoint, &paths.legacy_endpoint] {
            if let Some(dir) = file.parent() {
                fs::create_dir_all(dir)?;
            }
        }
        let mut locks = Vec::new();
        let mut lock_files = vec![paths.lock.clone()];
        if !catalog::same_path(&paths.lock, &paths.legacy_lock) {
            lock_files.push(paths.legacy_lock.clone());
        }
        for file in lock_files {
            // A service that was just told to stop (`service restart`, a client restarting it) stops answering
            // before its process exits and drops the lock: wait for it while nothing answers, rather than refusing.
            let waited = Instant::now();
            let mut lock = take_lock(&file)?;
            while lock.is_none()
                && waited.elapsed() < Duration::from_secs(10)
                && running(&layout).is_none()
            {
                thread::sleep(Duration::from_millis(100));
                lock = take_lock(&file)?;
            }
            match lock {
                Some(lock) => locks.push(lock),
                None => {
                    let detail = Endpoint::find(&layout)
                        .map(|ep| format!(" (pid {}, port {})", ep.pid, ep.port))
                        .unwrap_or_default();
                    return Err(Error::already_running(format!(
                        "A LatticeLog service already runs for {}{detail}.",
                        layout.data.display()
                    )));
                }
            }
        }
        let rendezvous = paths
            .endpoint
            .parent()
            .map_or_else(|| layout.data.join("service"), Path::to_path_buf);
        let access = Access::load(&rendezvous)?;
        let mut listen_error = None;
        let listeners = if access.remote() {
            bind_everywhere(options.port).or_else(|error| {
                listen_error = Some(format!(
                    "remote access is off: cannot listen on port {} of every interface ({error})",
                    options.port
                ));
                bind_loopback(options.port).map(|listener| vec![listener])
            })?
        } else {
            vec![bind_loopback(options.port)?]
        };
        let address = listeners[0].local_addr()?;
        let started = SystemTime::now();
        let endpoint = Endpoint {
            pid: std::process::id(),
            port: address.port(),
            token: new_token()?,
            version: options.version,
            started: endpoint_time(started),
            config_dir: layout.config.clone(),
            data_dir: layout.data.clone(),
            exe: std::env::current_exe().ok(),
        };
        let host = Arc::new_cyclic(|me| Self {
            me: me.clone(),
            log: ServiceLog::new(paths.log.clone(), options.echo),
            layout,
            endpoint,
            paths,
            access,
            listening: Mutex::new(Listening::default()),
            rebinding: Mutex::new(()),
            strangers: Mutex::new((0, None)),
            stopping: AtomicBool::new(false),
            gate: Mutex::new(()),
            catalogs: Mutex::new(HashMap::new()),
            status: Mutex::new(HashMap::new()),
            errors: Mutex::new(VecDeque::new()),
            maintenance: Mutex::new(VecDeque::new()),
            last_maintenance: Mutex::new(None),
            last_refresh: Mutex::new(None),
            connections: Mutex::new(HashMap::new()),
            next_connection: AtomicU64::new(0),
            active: AtomicUsize::new(0),
            served: AtomicUsize::new(0),
            uptime: Instant::now(),
            locks: Mutex::new(locks),
            background: Mutex::new(None),
            stopped: (Mutex::new(false), Condvar::new()),
            refused: Mutex::new((0, None)),
            watchers: AtomicUsize::new(0),
            change: Mutex::new(Change::default()),
            change_signal: Condvar::new(),
            prints: Mutex::new((HashMap::new(), String::new())),
        });
        // Clients reach the port from here on but get no answer until the catalog below is open: this line and the
        // time it took say how long they waited.
        host.log.write(&format!(
            "starting: pid {}, port {}, opening the registered roots",
            host.endpoint.pid, host.endpoint.port
        ));
        let opening = Instant::now();
        // Before the catalog opens: roots a packaged client added while an earlier service ran inside its package.
        let package = crate::package::redirected_into(&host.layout.data);
        for line in crate::package::adopt_private_copies(&host.layout, package.is_some()) {
            host.log.write(&line);
        }
        // The per-user catalog: registered roots are indexed before any client connects.
        if let Err(error) = host.catalog_for(None) {
            host.error(&format!("per-user catalog: {error}"));
        }
        host.log.write(&format!(
            "registered roots opened in {:.1} s",
            opening.elapsed().as_secs_f64()
        ));
        local::atomic_json(&host.paths.endpoint, &host.endpoint.document(), true)?;
        if !catalog::same_path(&host.paths.endpoint, &host.paths.legacy_endpoint) {
            let _ = fs::remove_file(&host.paths.legacy_endpoint);
        }
        host.listen(listeners, listen_error)?;
        let background = Arc::clone(&host);
        *host.background.lock().unwrap() = Some(
            thread::Builder::new()
                .name("latticelog-service-background".into())
                .spawn(move || background.background_loop())?,
        );
        host.log.write(&format!(
            "started: pid {}, {}, config {}, data {}, version {} (native)",
            host.endpoint.pid,
            host.listen_text(),
            host.layout.config.display(),
            host.layout.data.display(),
            host.endpoint.version
        ));
        if let Some(error) = host.listening.lock().unwrap().error.clone() {
            host.error(&error);
        }
        if host.listening.lock().unwrap().remote {
            host.log_remote();
        }
        if let Some(package) = package {
            host.log.write(&format!(
                "warning: started from inside the app package {package}; Windows gives this process a private copy \n                 of what it creates under AppData (config.json changes made now reach only that app)"
            ));
        }
        Ok(host)
    }

    fn error(&self, message: &str) {
        self.log.write(&format!("error: {message}"));
        let mut errors = self.errors.lock().unwrap();
        errors.push_back(format!("{} {message}", rfc3339(SystemTime::now())));
        while errors.len() > 50 {
            errors.pop_front();
        }
    }

    // -------------------------------------------------------------- catalogs

    /// Key of the catalog for a client folder: its nearest latticelog.toml, else the per-user catalog ("").
    fn project_key(project_dir: Option<&str>) -> Result<(String, Option<PathBuf>), Error> {
        let Some(dir) = project_dir.filter(|d| !d.is_empty() && Path::new(d).is_dir()) else {
            return Ok((String::new(), None));
        };
        Ok(match catalog::find_project(Path::new(dir))? {
            Some(file) => (catalog::absolute(&file)?.display().to_string(), Some(file)),
            None => (String::new(), None),
        })
    }

    /// The catalog for a client folder, reopened when config.json or the project file changed, and indexed first
    /// when the last refresh is older than two seconds.
    fn catalog_for(&self, project_dir: Option<&str>) -> Result<Catalog, Error> {
        let (key, project) = Self::project_key(project_dir)?;
        let stale = {
            let mut catalogs = self.catalogs.lock().unwrap();
            let stamp = config_stamp(&self.layout, project.as_deref());
            match catalogs.get_mut(&key) {
                Some(entry) if entry.stamp == stamp => {
                    entry.last_used = SystemTime::now();
                    entry
                        .refreshed
                        .is_none_or(|time| time.elapsed() >= QUERY_REFRESH_INTERVAL)
                }
                existing => {
                    let catalog = Catalog::discover_file(&self.layout, project.as_deref())?;
                    if existing.is_some() {
                        self.log.write(&format!(
                            "reloaded catalog {}: configuration changed",
                            project
                                .as_ref()
                                .map_or("(per-user)".into(), |p| p.display().to_string())
                        ));
                    }
                    catalogs.insert(
                        key.clone(),
                        Entry {
                            catalog,
                            project: project.clone(),
                            stamp,
                            last_used: SystemTime::now(),
                            refreshed: None,
                        },
                    );
                    true
                }
            }
        };
        if stale {
            self.refresh_key(&key, Some(Duration::from_secs(30)));
        }
        Ok(self.catalogs.lock().unwrap()[&key].catalog.clone())
    }

    /// Indexes one catalog's SDK folders. `wait` bounds the wait for a refresh or maintenance already running
    /// (`None`: skip when busy).
    fn refresh_key(&self, key: &str, wait: Option<Duration>) {
        let Some(_gate) = self.gate_for(wait) else {
            return;
        };
        let sources: Vec<Source> = match self.catalogs.lock().unwrap().get(key) {
            Some(entry) => entry.catalog.sources.clone(),
            None => return,
        };
        for source in sources.iter().filter(|s| s.indexed()) {
            self.index(source);
        }
        let now = SystemTime::now();
        *self.last_refresh.lock().unwrap() = Some(now);
        if let Some(entry) = self.catalogs.lock().unwrap().get_mut(key) {
            entry.refreshed = Some(Instant::now());
        }
    }

    fn gate_for(&self, wait: Option<Duration>) -> Option<MutexGuard<'_, ()>> {
        let deadline = Instant::now() + wait.unwrap_or_default();
        loop {
            match self.gate.try_lock() {
                Ok(guard) => return Some(guard),
                Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                    return Some(poisoned.into_inner());
                }
                Err(std::sync::TryLockError::WouldBlock) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(20));
                }
                Err(std::sync::TryLockError::WouldBlock) => return None,
            }
        }
    }

    fn index(&self, source: &Source) {
        let outcome = if source.migration().is_some() {
            // A followed migration: new lines of its original files.
            crate::migration::Migrator::update(source)
        } else {
            let files = source.index_files();
            if files.is_empty() {
                return;
            }
            let checkpoint = source.store.parent().map_or_else(
                || source.store.join("checkpoint.json"),
                |dir| dir.join("checkpoint.json"),
            );
            local::index_sdk_files(&source.store, &checkpoint, &files)
        };
        let now = SystemTime::now();
        let mut status = self.status.lock().unwrap();
        let entry = status.entry(source.store.clone()).or_default();
        entry.last_indexed = Some(now);
        match outcome {
            Ok(count) => {
                if count > 0 {
                    entry.last_new_records = Some(now);
                    entry.records_indexed += count;
                    drop(status);
                    self.log
                        .write(&format!("indexed {count} new record(s) of {}", source.name));
                }
            }
            Err(error) => {
                entry.last_error = Some((error.to_string(), now));
                drop(status);
                self.error(&format!("{}: {error}", source.name));
            }
        }
    }

    /// Reloads changed catalogs, drops idle project catalogs and refreshes each one.
    fn refresh_all(&self, wait: Option<Duration>) {
        let keys: Vec<(String, Option<PathBuf>, SystemTime)> = self
            .catalogs
            .lock()
            .unwrap()
            .iter()
            .map(|(key, entry)| (key.clone(), entry.project.clone(), entry.last_used))
            .collect();
        for (key, project, last_used) in keys {
            if self.stopping.load(Ordering::Relaxed) {
                return;
            }
            if !key.is_empty()
                && last_used
                    .elapsed()
                    .is_ok_and(|idle| idle > CATALOG_IDLE_EXPIRY)
            {
                self.catalogs.lock().unwrap().remove(&key);
                continue;
            }
            let stamp = config_stamp(&self.layout, project.as_deref());
            let reload = self
                .catalogs
                .lock()
                .unwrap()
                .get(&key)
                .is_some_and(|entry| entry.stamp != stamp);
            if reload {
                let dir = project
                    .as_ref()
                    .and_then(|file| file.parent())
                    .map(|dir| dir.display().to_string());
                if let Err(error) = self.catalog_for(dir.as_deref()) {
                    self.error(&format!(
                        "refresh of {} failed: {error}",
                        project
                            .as_ref()
                            .map_or("(per-user catalog)".into(), |p| p.display().to_string())
                    ));
                }
                continue;
            }
            // Discovery: a service folder created a moment ago appears without a configuration change.
            self.rediscover(&key, project.as_deref());
            self.refresh_key(&key, wait);
        }
    }

    /// Every source of every open catalog, once per store (the per-user catalog's names first).
    fn all_sources(&self) -> Vec<Source> {
        let catalogs = self.catalogs.lock().unwrap();
        let mut keys: Vec<&String> = catalogs.keys().collect();
        keys.sort_by_key(|key| (!key.is_empty(), (*key).clone()));
        let mut stores = HashSet::new();
        let mut names = HashSet::new();
        let mut list = Vec::new();
        for key in keys {
            for source in &catalogs[key].catalog.sources {
                if stores.insert(source.store.display().to_string().to_lowercase())
                    && names.insert(source.name.to_lowercase())
                {
                    list.push(source.clone());
                }
            }
        }
        list
    }

    // -------------------------------------------------------------- maintenance

    /// Retention and compaction of the stores LatticeLog owns (SDK indexes, migrations). Originals and
    /// application stores are never touched.
    fn run_maintenance(&self) -> Value {
        let mut items = Vec::new();
        for source in self.all_sources() {
            if self.stopping.load(Ordering::Relaxed) {
                break;
            }
            if !source.owned() || !source.has_store() {
                continue;
            }
            let Some(_gate) = self.gate_for(Some(Duration::from_secs(60))) else {
                continue;
            };
            let mut item = json!({"source": source.name});
            let outcome = (|| -> Result<(), Error> {
                if let Some((age, mb)) = self.layout.retention_for(&source.name)? {
                    let result = local::retention(&source.store, age.as_deref(), mb, false)?;
                    if result["segments"].as_u64().unwrap_or_default() > 0 {
                        item["retention_deleted_segments"] = result["segments"].clone();
                        item["retention_deleted_records"] = result["records"].clone();
                        item["retention_deleted_bytes"] = result["bytes"].clone();
                        self.log.write(&format!(
                            "retention on {}: deleted {} segment(s), {} record(s), {} bytes",
                            source.name, result["segments"], result["records"], result["bytes"]
                        ));
                    }
                }
                let segments = LocalStore::open(&source.store)?.catalog()["segments"]
                    .as_array()
                    .map_or(0, Vec::len);
                if segments > COMPACT_WHEN_SEGMENTS_ABOVE {
                    let groups = local::compact(&source.store, "balanced", 256)?;
                    if !groups.is_empty() {
                        item["compacted_groups"] = json!(groups.len());
                        self.log.write(&format!(
                            "compacted {}: {} group(s) of {segments} segment(s)",
                            source.name,
                            groups.len()
                        ));
                    }
                }
                Ok(())
            })();
            if let Err(error) = outcome {
                item["error"] = json!(error.to_string());
                self.error(&format!("maintenance of {} failed: {error}", source.name));
            }
            if item.as_object().unwrap().len() > 1 {
                items.push(item);
            }
        }
        let now = SystemTime::now();
        let report = json!({"time": rfc3339(now), "sources": items});
        *self.last_maintenance.lock().unwrap() = Some(now);
        let mut history = self.maintenance.lock().unwrap();
        history.push_back(report.clone());
        while history.len() > 10 {
            history.pop_front();
        }
        report
    }

    fn background_loop(self: Arc<Self>) {
        while !self.stopping.load(Ordering::Relaxed) {
            self.refresh_all(None);
            let due = self
                .last_maintenance
                .lock()
                .unwrap()
                .is_none_or(|time| time.elapsed().is_ok_and(|e| e >= MAINTENANCE_INTERVAL));
            if due && !self.stopping.load(Ordering::Relaxed) {
                self.run_maintenance();
            }
            // A console listening for changes: compare and refresh more often (live updates).
            let live = self.watchers.load(Ordering::Relaxed) > 0;
            if live {
                self.detect_changes();
            }
            let wait = if live {
                LIVE_REFRESH_INTERVAL
            } else {
                REFRESH_INTERVAL
            };
            let (lock, signal) = &self.stopped;
            let guard = lock.lock().unwrap();
            drop(
                signal.wait_timeout_while(guard, wait, |_| !self.stopping.load(Ordering::Relaxed)),
            );
        }
    }

    // -------------------------------------------------------------- connections

    /// Starts one accept loop per listener, as the current generation.
    fn listen(&self, listeners: Vec<TcpListener>, error: Option<String>) -> io::Result<()> {
        let mut listening = self.listening.lock().unwrap();
        listening.remote = listeners
            .first()
            .and_then(|listener| listener.local_addr().ok())
            .is_some_and(|address| address.ip().is_unspecified());
        listening.addresses = listeners
            .iter()
            .filter_map(|listener| listener.local_addr().ok())
            .collect();
        listening.error = error;
        let generation = listening.generation;
        for listener in listeners {
            let host = self
                .self_arc()
                .ok_or_else(|| io::Error::other("the service is shutting down"))?;
            listening.threads.push(
                thread::Builder::new()
                    .name("latticelog-service-accept".into())
                    .spawn(move || host.accept_loop(listener, generation))?,
            );
        }
        Ok(())
    }

    fn listen_text(&self) -> String {
        let listening = self.listening.lock().unwrap();
        let addresses: Vec<String> = listening
            .addresses
            .iter()
            .map(ToString::to_string)
            .collect();
        addresses.join(", ")
    }

    fn log_remote(&self) {
        let allow = self.access.describe()["allow"].clone();
        self.log.write(&format!(
            "remote access on: listening on {}, allowlist {allow}",
            self.listen_text()
        ));
        if let Err(error) = self.access.tls() {
            self.error(&format!("remote access: {error}"));
        }
    }

    /// Listens on every interface while the allowlist has entries, on loopback alone otherwise. The port stays
    /// the same, so the endpoint file and local clients are unaffected.
    fn apply_access(&self) {
        let _rebinding = self.rebinding.lock().unwrap_or_else(|e| e.into_inner());
        let want = self.access.remote();
        let (addresses, threads) = {
            let mut listening = self.listening.lock().unwrap();
            if listening.remote == want && listening.error.is_none() {
                return;
            }
            listening.generation += 1;
            (
                std::mem::take(&mut listening.addresses),
                std::mem::take(&mut listening.threads),
            )
        };
        for address in addresses {
            wake(address);
        }
        for thread in threads {
            let _ = thread.join();
        }
        let port = self.endpoint.port;
        let mut error = None;
        let bound = if want {
            bind_everywhere(port).or_else(|cause| {
                error = Some(format!(
                    "remote access is off: cannot listen on port {port} of every interface ({cause})"
                ));
                bind_loopback_exactly(port).map(|listener| vec![listener])
            })
        } else {
            bind_loopback_exactly(port).map(|listener| vec![listener])
        };
        match bound {
            Ok(listeners) => {
                if let Some(error) = &error {
                    self.error(error);
                }
                if let Err(cause) = self.listen(listeners, error) {
                    self.error(&format!("cannot accept connections: {cause}"));
                }
                if want && self.listening.lock().unwrap().remote {
                    self.log_remote();
                } else if !want {
                    self.log.write(&format!(
                        "remote access off: listening on {} only",
                        self.listen_text()
                    ));
                }
            }
            Err(cause) => {
                // The port was taken between closing and reopening it: clients start a new service.
                self.error(&format!(
                    "cannot listen on port {port} again ({cause}); stopping"
                ));
                if let Some(host) = self.self_arc() {
                    thread::spawn(move || host.request_stop());
                }
            }
        }
    }

    fn accept_loop(self: Arc<Self>, listener: TcpListener, generation: u64) {
        for stream in listener.incoming() {
            if self.stopping.load(Ordering::Relaxed)
                || self.listening.lock().unwrap().generation != generation
            {
                break;
            }
            let Ok(stream) = stream else {
                continue;
            };
            let id = self.next_connection.fetch_add(1, Ordering::Relaxed);
            if let Ok(clone) = stream.try_clone() {
                self.connections.lock().unwrap().insert(id, clone);
            }
            let host = Arc::clone(&self);
            let spawned = thread::Builder::new()
                .name("latticelog-service-connection".into())
                .spawn(move || {
                    host.serve(stream);
                    host.connections.lock().unwrap().remove(&id);
                });
            if spawned.is_err() {
                self.connections.lock().unwrap().remove(&id);
            }
        }
    }

    fn serve(&self, mut stream: TcpStream) {
        let Ok(peer) = stream
            .peer_addr()
            .map(|address| address.ip().to_canonical())
        else {
            return;
        };
        let local = peer.is_loopback();
        if !local && !self.access.allows(peer) {
            self.log_stranger(peer);
            return;
        }
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
        let mut first = [0u8; 1];
        let outcome = match stream.peek(&mut first) {
            Ok(1) if first[0] == TLS_HANDSHAKE => self.serve_tls(&stream, peer),
            Ok(1) => match stream.read(&mut first) {
                Ok(1) if !local => respond(
                    &mut stream,
                    400,
                    &problem(
                        "tls_required",
                        "connect with https://: other machines must use TLS",
                    ),
                    false,
                ),
                Ok(1) if first[0] == b'{' => self.serve_line(&mut stream, first[0]),
                Ok(1) => self.serve_http(&mut stream, first[0], peer, false),
                _ => Ok(()),
            },
            _ => Ok(()),
        };
        if let Err(error) = outcome
            && !matches!(
                error.kind(),
                io::ErrorKind::BrokenPipe
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::ConnectionAborted
                    | io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::InvalidData
                    | io::ErrorKind::TimedOut
                    | io::ErrorKind::WouldBlock
            )
            && !self.stopping.load(Ordering::Relaxed)
        {
            self.error(&format!("connection failed: {error}"));
        }
        close_gracefully(&mut stream);
    }

    /// A TLS connection: the handshake with the access certificate, then HTTP.
    fn serve_tls(&self, stream: &TcpStream, peer: IpAddr) -> io::Result<()> {
        let tls = match self.access.tls() {
            Ok(tls) => tls,
            Err(error) => {
                self.error(&format!("remote access: {error}"));
                return Ok(());
            }
        };
        let connection =
            rustls::ServerConnection::new(Arc::clone(&tls.config)).map_err(io::Error::other)?;
        let mut tls = rustls::StreamOwned::new(connection, stream.try_clone()?);
        let mut first = [0u8; 1];
        if tls.read(&mut first)? != 1 {
            return Ok(());
        }
        let outcome = self.serve_http(&mut tls, first[0], peer, true);
        tls.conn.send_close_notify();
        let _ = tls.flush();
        outcome
    }

    /// Connections from addresses outside the allowlist are closed at once; logged at most once a minute.
    fn log_stranger(&self, peer: IpAddr) {
        let mut strangers = self.strangers.lock().unwrap();
        strangers.0 += 1;
        if strangers
            .1
            .is_some_and(|time| time.elapsed() < Duration::from_secs(60))
        {
            return;
        }
        self.log.write(&format!(
            "refused {} connection(s) from addresses outside the allowlist (latest {peer})",
            strangers.0
        ));
        *strangers = (0, Some(Instant::now()));
    }

    fn log_refusal(&self) {
        let mut refused = self.refused.lock().unwrap();
        refused.0 += 1;
        if refused
            .1
            .is_some_and(|time| time.elapsed() < Duration::from_secs(60))
        {
            return;
        }
        self.log.write(&if refused.0 == 1 {
            "refused a connection with a wrong token (a client read another service's endpoint file)".into()
        } else {
            format!(
                "refused {} connection(s) with a wrong token in the last minute (a client read another service's endpoint file)",
                refused.0
            )
        });
        *refused = (0, Some(Instant::now()));
    }

    fn config_mismatch(&self, hello: &Value) -> Option<Value> {
        let dir = hello["config_dir"].as_str().filter(|d| !d.is_empty())?;
        let same = catalog::absolute(Path::new(dir))
            .is_ok_and(|dir| catalog::same_path(&dir, &self.layout.config));
        (!same).then(|| {
            fail(
                "config_mismatch",
                &format!(
                    "this service uses the config folder {}, not {dir}",
                    self.layout.config.display()
                ),
            )
        })
    }

    fn serve_line(&self, stream: &mut TcpStream, first: u8) -> io::Result<()> {
        let line = read_line(stream, MAX_HANDSHAKE, Some(first))?.unwrap_or_default();
        let hello: Value = serde_json::from_slice(&line).unwrap_or(Value::Null);
        if hello["latticelog"] != PROTOCOL {
            return write_line(
                stream,
                &fail("protocol", &format!("expected a {PROTOCOL} handshake")),
            );
        }
        if !token_equals(hello["token"].as_str(), &self.endpoint.token) {
            self.log_refusal();
            return write_line(stream, &fail("unauthorized", "wrong or missing token"));
        }
        let op = hello["op"].as_str().unwrap_or_default();
        match op {
            "ping" => write_line(
                stream,
                &json!({"ok": true, "pid": self.endpoint.pid, "version": self.endpoint.version}),
            ),
            "status" => write_line(stream, &json!({"ok": true, "status": self.status()})),
            "refresh" => {
                self.refresh_all(Some(Duration::from_secs(60)));
                write_line(stream, &json!({"ok": true}))
            }
            "maintenance" => {
                let report = self.run_maintenance();
                write_line(stream, &json!({"ok": true, "report": report}))
            }
            "stop" => {
                self.log.write("stop requested by a client");
                write_line(stream, &json!({"ok": true}))?;
                let host = self.self_arc();
                thread::spawn(move || {
                    if let Some(host) = host {
                        host.request_stop();
                    }
                });
                Ok(())
            }
            "config" => {
                let reply = self.edit_config(&hello);
                write_line(stream, &reply)
            }
            "mcp" => self.serve_mcp(stream, &hello),
            "access" => {
                let reply = match self.access_edit(&hello["edit"]) {
                    Ok(mut reply) => {
                        reply["ok"] = json!(true);
                        reply
                    }
                    Err(error) => fail("bad_request", &error.to_string()),
                };
                write_line(stream, &reply)
            }
            _ => write_line(stream, &fail("unknown_op", &format!("unknown op '{op}'"))),
        }
    }

    fn self_arc(&self) -> Option<Arc<Self>> {
        self.me.upgrade()
    }

    fn edit_config(&self, hello: &Value) -> Value {
        if let Some(mismatch) = self.config_mismatch(hello) {
            return mismatch;
        }
        let edit = &hello["edit"];
        if !edit.is_object() {
            return fail("bad_request", "missing 'edit'");
        }
        let changed = match edit["kind"].as_str() {
            Some("get") => Ok(false),
            Some("folder") => {
                let list = edit["list"].as_str().unwrap_or_default();
                let action = edit["action"].as_str().unwrap_or_default();
                match edit["folder"]
                    .as_str()
                    .filter(|f| Path::new(f).is_absolute())
                {
                    Some(folder) => self.layout.edit_folders(list, action, Path::new(folder)),
                    None => Err(Error::usage("'folder' must be an absolute path")),
                }
            }
            Some("retention") => self.layout.edit_retention(
                edit["name"].as_str().unwrap_or_default(),
                edit["max_age"].as_str(),
                edit["max_mb"].as_u64(),
                edit["clear"] == true,
            ),
            other => Err(Error::usage(format!(
                "unknown config edit '{}'",
                other.unwrap_or("")
            ))),
        };
        match changed.and_then(|changed| Ok((changed, self.layout.config_snapshot()?))) {
            Ok((changed, config)) => {
                if changed {
                    self.log
                        .write(&format!("config changed by a client: {edit}"));
                }
                let snapshot = json!({"path": config["path"], "roots": config["roots"], "allow": config["allow"],
                    "retention": config["retention"].as_object().cloned().unwrap_or_default()});
                json!({"ok": true, "changed": changed, "config": snapshot})
            }
            Err(error) => fail("bad_request", &error.to_string()),
        }
    }

    fn serve_mcp(&self, stream: &mut TcpStream, hello: &Value) -> io::Result<()> {
        if let Some(mismatch) = self.config_mismatch(hello) {
            return write_line(stream, &mismatch);
        }
        let project_dir = hello["project_dir"].as_str().map(str::to_owned);
        let project_file = match Self::project_key(project_dir.as_deref())
            .and_then(|key| self.catalog_for(project_dir.as_deref()).map(|_| key.1))
        {
            Ok(file) => file,
            Err(error) => return write_line(stream, &fail("catalog", &error.to_string())),
        };
        write_line(
            stream,
            &json!({"ok": true, "pid": self.endpoint.pid, "version": self.endpoint.version, "project_file": project_file}),
        )?;
        stream.set_read_timeout(None)?;
        stream.set_write_timeout(None)?;
        self.active.fetch_add(1, Ordering::Relaxed);
        self.served.fetch_add(1, Ordering::Relaxed);
        let client = hello["client"].as_str().unwrap_or("mcp").to_owned();
        self.log.write(&format!(
            "mcp session opened ({client}, project {})",
            project_file
                .as_ref()
                .map_or("none".into(), |p| p.display().to_string())
        ));
        let input = BufReader::new(stream.try_clone()?);
        let outcome = mcp_stdio::run(
            || self.catalog_for(project_dir.as_deref()),
            "service",
            input,
            &mut *stream,
        );
        self.active.fetch_sub(1, Ordering::Relaxed);
        self.log.write(&format!("mcp session closed ({client})"));
        outcome.map_err(|error| io::Error::other(error.to_string()))
    }

    /// HTTP on a plain loopback connection or on TLS (`secure`, any allowed address).
    fn serve_http(
        &self,
        stream: &mut dyn Conn,
        first: u8,
        peer: IpAddr,
        secure: bool,
    ) -> io::Result<()> {
        let request = match read_request(stream, first) {
            Ok(Some(request)) => request,
            Ok(None) => return respond(stream, 400, &problem("bad_request", "bad request"), false),
            Err(error) if error.kind() == io::ErrorKind::FileTooLarge => {
                return respond(
                    stream,
                    413,
                    &problem("too_large", &error.to_string()),
                    false,
                );
            }
            Err(error) => return Err(error),
        };
        let head = request.method == "HEAD";
        let writes = request.path == "/mcp" || request.path.starts_with("/v1/access");
        let allowed = match request.method.as_str() {
            "GET" | "HEAD" => true,
            "POST" => writes,
            _ => false,
        };
        if !allowed {
            return respond(
                stream,
                405,
                &problem(
                    "method_not_allowed",
                    "only GET is served here (POST for /mcp and /v1/access)",
                ),
                false,
            );
        }
        // A web page that tricks a browser into resolving its own name to 127.0.0.1 (DNS rebinding) cannot reach
        // plain loopback HTTP. TLS connections carry this service's certificate, which such a page cannot present.
        let port = self.endpoint.port;
        let host_ok = secure
            || request.headers.get("host").is_some_and(|host| {
                [
                    format!("127.0.0.1:{port}"),
                    format!("localhost:{port}"),
                    format!("[::1]:{port}"),
                ]
                .iter()
                .any(|allowed| host == allowed)
            });
        if !host_ok {
            let body = problem(
                "misdirected_request",
                "the Host header must be 127.0.0.1, localhost or [::1] with this port",
            );
            return respond(stream, 421, &body, head);
        }
        let asset = match request.path.as_str() {
            "/" | "/ui" | "/ui/" => Some("index.html"),
            path => path.strip_prefix("/ui/"),
        };
        if let Some((content_type, body)) = asset.and_then(local::console_asset) {
            let extra = format!(
                "Content-Security-Policy: {}\r\nX-Frame-Options: DENY\r\n",
                local::CONSOLE_POLICY
            );
            return respond_bytes(stream, 200, content_type, body.as_bytes(), head, &extra);
        }
        if request.path == "/v1/health" {
            let body = json!({"status": "ok", "service": "latticelog", "version": self.endpoint.version, "implementation": "native"});
            return respond(stream, 200, &body, head);
        }
        if request.path != "/mcp" && !request.path.starts_with("/v1/") {
            return respond(stream, 404, &problem("not_found", "no such path"), head);
        }
        let bearer = request
            .headers
            .get("authorization")
            .and_then(|value| value.strip_prefix("Bearer "))
            .map(str::trim);
        // The endpoint token is only ever read from a file on this machine; other machines need an access key.
        let caller = if peer.is_loopback() && token_equals(bearer, &self.endpoint.token) {
            Some(Caller::Local)
        } else {
            self.access.verify(bearer, peer)
        };
        let Some(caller) = caller else {
            let body = problem(
                "unauthorized",
                "missing or wrong bearer token (an access key, or on this machine the service token)",
            );
            return respond(stream, 401, &body, head);
        };
        if request.path == "/mcp" {
            return self.serve_mcp_http(stream, &request, &caller, peer);
        }
        if request.path.starts_with("/v1/access") {
            return self.serve_access(stream, &request, &caller, peer, head);
        }
        if request.path == "/v1/changes" && !head {
            return self.changes(stream);
        }
        let outcome = self.api(&request).map(|mut body| {
            if request.path == "/v1/status" {
                body["access"] = json!({"caller": caller.label(), "remote": !peer.is_loopback(),
                    "manage": caller.manages() && peer.is_loopback()});
            }
            body
        });
        match outcome {
            Ok(body) => respond(stream, 200, &body, head),
            Err((status, body)) => respond(stream, status, &body, head),
        }
    }

    /// `POST /mcp`: one JSON-RPC message of MCP's Streamable HTTP transport, answered as JSON (no session, no
    /// server-initiated stream). Access keys get the read-only tool set, without migration.
    fn serve_mcp_http(
        &self,
        stream: &mut dyn Conn,
        request: &Request,
        caller: &Caller,
        peer: IpAddr,
    ) -> io::Result<()> {
        if let Some(origin) = request.headers.get("origin") {
            let host = request
                .headers
                .get("host")
                .map(String::as_str)
                .unwrap_or_default();
            if origin != &format!("https://{host}") && origin != &format!("http://{host}") {
                let body = problem("forbidden_origin", "cross-origin MCP requests are refused");
                return respond(stream, 403, &body, false);
            }
        }
        if request.method != "POST" {
            return respond_bytes(
                stream,
                405,
                "application/json",
                br#"{"error":"method_not_allowed","message":"this server only accepts POST on /mcp"}"#,
                false,
                "Allow: POST\r\n",
            );
        }
        let body = request.body.trim_ascii();
        if body.first() == Some(&b'[') {
            let reply = json!({"jsonrpc": "2.0", "id": null,
                "error": {"code": -32600, "message": "batches are not supported"}});
            return respond(stream, 400, &reply, false);
        }
        let message: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        if matches!(
            message["method"].as_str(),
            Some("initialize" | "server/discover")
        ) {
            self.log.write(&format!(
                "mcp over http from {peer} ({}, {})",
                caller.label(),
                message["params"]["clientInfo"]["name"]
                    .as_str()
                    .unwrap_or("unknown client")
            ));
        }
        self.served.fetch_add(1, Ordering::Relaxed);
        let read_only = !caller.manages();
        let mut input = Vec::with_capacity(body.len() + 1);
        input.extend_from_slice(body);
        input.push(b'\n');
        let mut output = Vec::new();
        let outcome = mcp_stdio::run(
            || {
                let mut catalog = self.catalog_for(None)?;
                // Bound: the tool set without migration, and the catalog without local folder paths.
                catalog.bound |= read_only;
                Ok(catalog)
            },
            "service",
            Cursor::new(input),
            &mut output,
        );
        if let Err(error) = outcome {
            return respond(
                stream,
                500,
                &problem("mcp_failed", &error.to_string()),
                false,
            );
        }
        while output.last() == Some(&b'\n') {
            output.pop();
        }
        if output.is_empty() {
            return respond_bytes(stream, 202, "application/json", b"", false, "");
        }
        respond_bytes(stream, 200, "application/json", &output, false, "")
    }

    /// `/v1/access`: the allowlist, the keys and the certificate. Reading the certificate is open to every key
    /// (clients that verify it need the file); anything else only to this machine's user.
    fn serve_access(
        &self,
        stream: &mut dyn Conn,
        request: &Request,
        caller: &Caller,
        peer: IpAddr,
        head: bool,
    ) -> io::Result<()> {
        if request.path == "/v1/access/certificate" && request.method != "POST" {
            return match self.access.tls() {
                Ok(tls) => respond_bytes(
                    stream,
                    200,
                    "application/x-pem-file",
                    tls.pem.as_bytes(),
                    head,
                    "Content-Disposition: attachment; filename=\"latticelog-service.pem\"\r\n",
                ),
                Err(error) => respond(
                    stream,
                    500,
                    &problem("certificate", &error.to_string()),
                    head,
                ),
            };
        }
        if request.path != "/v1/access" {
            return respond(stream, 404, &problem("not_found", "no such path"), head);
        }
        if !caller.manages() || !peer.is_loopback() {
            let body = problem(
                "forbidden",
                "remote access is managed only on the machine that runs the service",
            );
            return respond(stream, 403, &body, head);
        }
        let edit = if request.method == "POST" {
            match serde_json::from_slice::<Value>(&request.body) {
                Ok(edit) if edit.is_object() => edit,
                _ => {
                    let body = problem("invalid_request", "the body must be a JSON object");
                    return respond(stream, 400, &body, false);
                }
            }
        } else {
            json!({"kind": "get"})
        };
        match self.access_edit(&edit) {
            Ok(body) => respond(stream, 200, &body, head),
            Err(error) => {
                let (status, body) = api_error(error);
                respond(stream, status, &body, head)
            }
        }
    }

    /// Applies one access edit (`get`, `allow`, `create_key`, `revoke_key`, `renew_certificate`, `use_pfx`) and
    /// returns the access state; `create_key` also returns the new secret, once.
    fn access_edit(&self, edit: &Value) -> Result<Value, Error> {
        use base64::Engine;
        let text = |key: &str| edit[key].as_str().unwrap_or_default();
        let mut reply = json!({});
        match edit["kind"].as_str() {
            Some("get") => {}
            Some("allow") => {
                let changed = self.access.allow(text("action"), text("address"))?;
                if changed {
                    self.log.write(&format!(
                        "allowlist: {} {} (by a local client)",
                        text("action"),
                        text("address")
                    ));
                    self.apply_access();
                }
                reply["changed"] = json!(changed);
            }
            Some("create_key") => {
                let (key, secret) = self.access.create_key(text("name"))?;
                self.log
                    .write(&format!("access key '{}' created ({})", key.name, key.hint));
                reply["key"] = json!({"id": key.id, "name": key.name, "hint": key.hint});
                reply["secret"] = json!(secret);
            }
            Some("revoke_key") => {
                let key = self.access.revoke_key(text("id"))?;
                self.log
                    .write(&format!("access key '{}' revoked ({})", key.name, key.hint));
            }
            Some("renew_certificate") => {
                let tls = self.access.renew_self_signed()?;
                self.log.write(&format!(
                    "new self-signed certificate, SHA-256 {}",
                    tls.fingerprint
                ));
            }
            Some("use_pfx") => {
                let pfx = base64::engine::general_purpose::STANDARD
                    .decode(text("pfx").trim())
                    .map_err(|_| Error::usage("'pfx' must be the PFX file in base64"))?;
                let tls = self.access.use_pfx(&pfx, text("password"))?;
                self.log.write(&format!(
                    "certificate from a PFX file: {}, SHA-256 {}",
                    tls.subject, tls.fingerprint
                ));
            }
            other => {
                return Err(Error::usage(format!(
                    "unknown access edit '{}'",
                    other.unwrap_or("")
                )));
            }
        }
        reply["access"] = self.access_document();
        Ok(reply)
    }

    fn access_document(&self) -> Value {
        let tls = self.access.tls();
        let mut value = self.access.describe();
        if let Err(error) = tls {
            value["certificate"]["error"] = json!(error.to_string());
        }
        let port = self.endpoint.port;
        let listening = self.listening.lock().unwrap();
        value["listening"] = json!({"remote": listening.remote, "port": port, "error": listening.error,
            "addresses": listening.addresses.iter().map(ToString::to_string).collect::<Vec<_>>()});
        drop(listening);
        let hosts: Vec<String> = value["certificate"]["names"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|name| !matches!(*name, "localhost" | "127.0.0.1" | "::1"))
            .map(|name| {
                if name.contains(':') {
                    format!("[{name}]")
                } else {
                    name.to_owned()
                }
            })
            .collect();
        value["urls"] = json!(hosts
            .iter()
            .map(|host| json!({"console": format!("https://{host}:{port}/ui"), "mcp": format!("https://{host}:{port}/mcp")}))
            .collect::<Vec<_>>());
        value
    }

    /// The read routes of the console, with the shapes of the server's read API.
    fn api(&self, request: &Request) -> Result<Value, (u16, Value)> {
        let query = &request.query;
        let get = |key: &str| query.get(key).map(String::as_str).filter(|v| !v.is_empty());
        match request.path.as_str() {
            "/v1/status" => return Ok(self.status()),
            "/v1/sources" => {
                if matches!(get("refresh"), Some("1" | "true")) {
                    self.rediscover_all();
                }
                return Ok(self.sources());
            }
            "/v1/namespaces" => {
                let names: Vec<String> = self
                    .all_sources()
                    .into_iter()
                    .filter(Source::has_store)
                    .map(|s| s.name)
                    .collect();
                return Ok(json!({"namespaces": names}));
            }
            _ => {}
        }
        let ns = get("ns").unwrap_or_default();
        let Some(source) = self
            .all_sources()
            .into_iter()
            .find(|s| s.name.eq_ignore_ascii_case(ns) && s.has_store())
        else {
            return Err((
                404,
                problem(
                    "namespace_not_found",
                    &format!("no source '{ns}' with data"),
                ),
            ));
        };
        self.refresh_if_due(&source);
        let store = LocalStore::open(&source.store).map_err(api_error)?;
        let descending = match get("order") {
            None | Some("asc") => false,
            Some("desc") => true,
            Some(_) => {
                return Err((
                    400,
                    problem("invalid_request", "'order' must be asc or desc"),
                ));
            }
        };
        let selection = Selection {
            filter: get("where").unwrap_or_default().to_owned(),
            since: get("since").map(str::to_owned),
            until: get("until").map(str::to_owned),
            descending,
            show_secrets: get("redact") == Some("false"),
        };
        let number = |key: &str, default: usize, max: usize| -> Result<usize, (u16, Value)> {
            match get(key) {
                None => Ok(default),
                Some(text) => text.parse::<usize>().map(|n| n.clamp(1, max)).map_err(|_| {
                    (
                        400,
                        problem("invalid_request", &format!("'{key}' must be a number")),
                    )
                }),
            }
        };
        let mut body = match request.path.as_str() {
            "/v1/search" => store
                .query(
                    selection,
                    get("cursor"),
                    number("limit", 100, 1_000)?,
                    false,
                    true,
                )
                .map_err(api_error)?,
            "/v1/stats" => {
                let mut stats = store
                    .stats(
                        selection,
                        get("by"),
                        get("bucket"),
                        number("top", 50, 1_000)?,
                    )
                    .map_err(api_error)?;
                stats["format"] = json!("latticelog.stats.v1");
                stats
            }
            "/v1/catalog" => {
                let catalog = store.catalog();
                json!({"format": "latticelog.catalog.v1", "store_id": catalog["store_id"],
                    "segments": catalog["segments"]})
            }
            path if path.starts_with("/v1/traces/") => {
                let id = percent_decode(&path["/v1/traces/".len()..]).to_ascii_lowercase();
                if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err((
                        400,
                        problem("invalid_request", "trace_id must be 32 hex characters"),
                    ));
                }
                return store
                    .evidence(
                        local::Evidence::Trace(&id),
                        Selection::default(),
                        None,
                        None,
                        Some(64_000),
                    )
                    .map_err(api_error);
            }
            _ => return Err((404, problem("not_found", "no such path"))),
        };
        body["namespace"] = json!(source.name);
        Ok(body)
    }

    /// `/v1/changes`: Server-Sent Events for the console. `hello` carries the current version; each `change` names
    /// the sources whose events, size, newest event or status changed, and whether the list itself changed. A comment
    /// every 20 s keeps the connection open and notices a closed tab.
    fn changes(&self, stream: &mut dyn Conn) -> io::Result<()> {
        struct Watching<'a>(&'a AtomicUsize);
        impl Drop for Watching<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::Relaxed);
            }
        }
        self.watchers.fetch_add(1, Ordering::Relaxed);
        let _watching = Watching(&self.watchers);
        stream.tcp().set_read_timeout(None)?;
        stream.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\
              X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n\r\n",
        )?;
        let mut version = self.change.lock().unwrap().version;
        let mut send = |text: String| -> io::Result<()> {
            stream.write_all(text.as_bytes())?;
            stream.flush()
        };
        send(format!(
            "retry: 3000\nevent: hello\ndata: {}\n\n",
            json!({"version": version})
        ))?;
        while !self.stopping.load(Ordering::Relaxed) {
            match self.wait_for_change(version, Duration::from_secs(20)) {
                None => send(": ping\n\n".into())?,
                Some(change) => {
                    version = change.version;
                    let data = json!({"version": change.version, "sources": change.sources,
                        "list_changed": change.list_changed});
                    send(format!("event: change\ndata: {data}\n\n"))?;
                }
            }
        }
        Ok(())
    }

    fn wait_for_change(&self, after: u64, timeout: Duration) -> Option<Change> {
        let guard = self.change.lock().unwrap();
        let (guard, _) = self
            .change_signal
            .wait_timeout_while(guard, timeout, |change| {
                change.version <= after && !self.stopping.load(Ordering::Relaxed)
            })
            .unwrap();
        (guard.version > after && !self.stopping.load(Ordering::Relaxed)).then(|| guard.clone())
    }

    /// Compares what the console shows of each source with the previous pass and publishes a new version when
    /// anything differs. Background thread only.
    fn detect_changes(&self) {
        let sources = self.sources();
        let mut prints = HashMap::new();
        for source in sources["sources"].as_array().into_iter().flatten() {
            let Some(name) = source["name"].as_str() else {
                continue;
            };
            let print = [
                "records",
                "bytes",
                "last_time",
                "status",
                "last_error",
                "path",
            ]
            .map(|key| source[key].to_string())
            .join("|");
            prints.insert(name.to_lowercase(), (name.to_owned(), print));
        }
        let roots = sources["roots"].to_string();
        let mut previous = self.prints.lock().unwrap();
        let changed: Vec<String> = prints
            .iter()
            .filter(|(key, (_, print))| previous.0.get(*key).is_none_or(|old| old != print))
            .map(|(_, (name, _))| name.clone())
            .collect();
        let list_changed = roots != previous.1
            || prints.len() != previous.0.len()
            || prints.keys().any(|key| !previous.0.contains_key(key));
        previous.0 = prints
            .into_iter()
            .map(|(key, (_, print))| (key, print))
            .collect();
        previous.1 = roots;
        drop(previous);
        if changed.is_empty() && !list_changed {
            return;
        }
        let mut change = self.change.lock().unwrap();
        *change = Change {
            version: change.version + 1,
            sources: changed,
            list_changed,
        };
        self.change_signal.notify_all();
    }

    /// Indexes a source a console page reads, when its last pass is older than two seconds.
    fn refresh_if_due(&self, source: &Source) {
        if !source.indexed() {
            return;
        }
        let due = self
            .status
            .lock()
            .unwrap()
            .get(&source.store)
            .and_then(|status| status.last_indexed)
            .is_none_or(|time| time.elapsed().is_ok_and(|e| e >= QUERY_REFRESH_INTERVAL));
        if due && let Some(_gate) = self.gate_for(Some(Duration::from_secs(2))) {
            self.index(source);
        }
    }

    /// Rescans every open catalog's roots now, so a folder created a moment ago appears.
    fn rediscover_all(&self) {
        let keys: Vec<(String, Option<PathBuf>)> = self
            .catalogs
            .lock()
            .unwrap()
            .iter()
            .map(|(key, entry)| (key.clone(), entry.project.clone()))
            .collect();
        for (key, project) in keys {
            self.rediscover(&key, project.as_deref());
        }
    }

    fn rediscover(&self, key: &str, project: Option<&Path>) {
        if let Ok(catalog) = Catalog::discover_file(&self.layout, project)
            && let Some(entry) = self.catalogs.lock().unwrap().get_mut(key)
        {
            entry.catalog = catalog;
        }
    }

    // -------------------------------------------------------------- status

    fn describe(&self, source: &Source) -> Value {
        let mut value = source.describe();
        if let Some(status) = self.status.lock().unwrap().get(&source.store) {
            if let Some(time) = status.last_indexed {
                value["last_indexed"] = json!(rfc3339(time));
            }
            if let Some(time) = status.last_new_records {
                value["last_new_records"] = json!(rfc3339(time));
            }
            value["records_indexed_by_service"] = json!(status.records_indexed);
            if let Some((error, time)) = &status.last_error {
                value["last_error"] = json!(error);
                value["last_error_time"] = json!(rfc3339(*time));
            }
        } else if source.indexed() {
            value["last_indexed"] = Value::Null;
        }
        if source.owned()
            && let Ok(Some((age, mb))) = self.layout.retention_for(&source.name)
        {
            value["retention"] = json!(
                [
                    age.map(|a| format!("max age {a}")),
                    mb.map(|m| format!("max {m} MiB"))
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(", ")
            );
        }
        value
    }

    fn warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        for entry in self.catalogs.lock().unwrap().values() {
            for warning in &entry.catalog.warnings {
                if !warnings.contains(warning) {
                    warnings.push(warning.clone());
                }
            }
        }
        warnings
    }

    pub fn sources(&self) -> Value {
        let mut roots: Vec<String> = Vec::new();
        for entry in self.catalogs.lock().unwrap().values() {
            for root in &entry.catalog.roots {
                let root = root.display().to_string();
                if !roots.iter().any(|r| r.eq_ignore_ascii_case(&root)) {
                    roots.push(root);
                }
            }
        }
        roots.sort_by_key(|root| root.to_lowercase());
        json!({"format": "latticelog.sources.v1", "served_by": "service",
            "sources": self.all_sources().iter().map(|s| self.describe(s)).collect::<Vec<_>>(),
            "roots": roots, "data_folder": self.layout.data, "warnings": self.warnings()})
    }

    pub fn status(&self) -> Value {
        let (mut total, mut index, mut migrated) = (0u64, 0u64, 0u64);
        let mut queue = vec![self.layout.data.clone()];
        while let Some(dir) = queue.pop() {
            for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    queue.push(entry.path());
                } else if let Ok(meta) = entry.metadata() {
                    total += meta.len();
                    let relative = entry
                        .path()
                        .strip_prefix(&self.layout.data)
                        .map(Path::to_path_buf);
                    match relative
                        .ok()
                        .and_then(|r| r.components().next().map(|c| c.as_os_str().to_owned()))
                    {
                        Some(first) if first == "index" => index += meta.len(),
                        Some(first) if first == "migrated" => migrated += meta.len(),
                        _ => {}
                    }
                }
            }
        }
        let catalogs: Vec<Value> = self
            .catalogs
            .lock()
            .unwrap()
            .values()
            .map(|entry| {
                json!({"project_file": entry.project, "sources": entry.catalog.sources.len(),
                    "roots": entry.catalog.roots, "last_used": rfc3339(entry.last_used)})
            })
            .collect();
        json!({
            "format": "latticelog.service.status.v1",
            "running": true,
            "implementation": "native",
            "pid": self.endpoint.pid,
            "version": self.endpoint.version,
            "started": self.endpoint.started,
            "uptime_seconds": self.uptime.elapsed().as_secs(),
            "listen": self.listen_text(),
            "remote_access": {
                "on": self.listening.lock().unwrap().remote,
                "allow": self.access.describe()["allow"],
                "error": self.listening.lock().unwrap().error,
            },
            "console": self.endpoint.console(),
            "config_dir": self.layout.config,
            "data_dir": self.layout.data,
            "log_file": self.log.path,
            "sessions": {"active": self.active.load(Ordering::Relaxed), "served": self.served.load(Ordering::Relaxed)},
            "last_refresh": self.last_refresh.lock().unwrap().map(rfc3339),
            "refresh_interval_seconds": REFRESH_INTERVAL.as_secs(),
            "last_maintenance": self.last_maintenance.lock().unwrap().map(rfc3339),
            "disk": {"data_folder_bytes": total, "index_bytes": index, "migrated_bytes": migrated},
            "catalogs": catalogs,
            "sources": self.all_sources().iter().map(|s| self.describe(s)).collect::<Vec<_>>(),
            "warnings": self.warnings(),
            "errors": self.errors.lock().unwrap().iter().collect::<Vec<_>>(),
            "maintenance": self.maintenance.lock().unwrap().iter().collect::<Vec<_>>(),
        })
    }

    // -------------------------------------------------------------- stop

    /// Stops listening, closes every connection (shims reconnect or fall back), waits for background work and
    /// removes the endpoint file.
    pub fn request_stop(&self) {
        if self.stopping.swap(true, Ordering::SeqCst) {
            self.wait_stopped();
            return;
        }
        self.stopped.1.notify_all();
        self.change_signal.notify_all();
        // Wakes the accept loops, which then see the flag.
        let addresses = self.listening.lock().unwrap().addresses.clone();
        for address in addresses {
            wake(address);
        }
        for (_, connection) in self.connections.lock().unwrap().drain() {
            let _ = connection.shutdown(Shutdown::Both);
        }
        let background = self.background.lock().unwrap().take();
        if let Some(background) = background
            && background.thread().id() != thread::current().id()
        {
            let _ = background.join();
        }
        if Endpoint::load(&self.paths.endpoint)
            .is_some_and(|ep| ep.pid == self.endpoint.pid && ep.port == self.endpoint.port)
        {
            let _ = fs::remove_file(&self.paths.endpoint);
        }
        self.log.write("stopped");
        self.locks.lock().unwrap().clear();
        *self.stopped.0.lock().unwrap() = true;
        self.stopped.1.notify_all();
    }

    pub fn wait_stopped(&self) {
        let (lock, signal) = &self.stopped;
        let guard = lock.lock().unwrap();
        drop(signal.wait_while(guard, |stopped| !*stopped));
    }
}

/// Runs the service until a client or Ctrl+C stops it.
pub fn run(layout: Layout, options: Options) -> Result<(), Error> {
    let host = Host::start(layout, options)?;
    eprintln!(
        "LatticeLog service listening on {} (pid {}); log {}. Ctrl+C stops it.",
        host.listen_text(),
        host.endpoint.pid,
        host.log.path.display()
    );
    let signal = Arc::clone(&host);
    thread::Builder::new()
        .name("latticelog-service-signal".into())
        .spawn(move || {
            let interrupted = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map(|runtime| runtime.block_on(tokio::signal::ctrl_c()));
            if matches!(interrupted, Ok(Ok(()))) {
                signal.log.write("stop requested by Ctrl+C");
                signal.request_stop();
            }
        })?;
    host.wait_stopped();
    Ok(())
}

fn fail(error: &str, message: &str) -> Value {
    json!({"ok": false, "error": error, "message": message})
}

fn problem(error: &str, message: &str) -> Value {
    json!({"error": error, "message": message})
}

/// An HTTP status for a failed read: a bad request, a missing event or store, or a storage failure.
fn api_error(error: Error) -> (u16, Value) {
    match error.exit_code {
        1 => (400, problem("invalid_request", &error.to_string())),
        2 => (404, problem("not_found", &error.to_string())),
        4 => (503, problem("query_timeout", &error.to_string())),
        _ => (500, problem("storage_error", &error.to_string())),
    }
}

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

/// Reads the request head (up to 16 KiB) after its first byte, and a body of `Content-Length` bytes (up to
/// 4 MiB; chunked bodies are refused). `None` for a malformed request.
fn read_request(stream: &mut dyn Conn, first: u8) -> io::Result<Option<Request>> {
    let mut head = vec![first];
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > MAX_HTTP_HEADER || stream.read(&mut byte)? == 0 {
            return Ok(None);
        }
        head.push(byte[0]);
    }
    let text = String::from_utf8_lossy(&head);
    let mut lines = text.split("\r\n");
    let parts: Vec<&str> = lines.next().unwrap_or_default().split(' ').collect();
    if parts.len() != 3 || !parts[2].starts_with("HTTP/1.") {
        return Ok(None);
    }
    let mut headers = HashMap::new();
    for line in lines.filter(|line| !line.is_empty()) {
        let Some((key, value)) = line.split_once(':').filter(|(key, _)| !key.is_empty()) else {
            return Ok(None);
        };
        headers.insert(key.trim().to_ascii_lowercase(), value.trim().to_owned());
    }
    if headers.contains_key("transfer-encoding") {
        return Ok(None);
    }
    let length = match headers.get("content-length") {
        None => 0,
        Some(text) => match text.parse::<usize>() {
            Ok(length) if length <= MAX_HTTP_BODY => length,
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::FileTooLarge,
                    format!("the request body is larger than {MAX_HTTP_BODY} bytes"),
                ));
            }
            Err(_) => return Ok(None),
        },
    };
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body)?;
    let (path, query_text) = parts[1].split_once('?').unwrap_or((parts[1], ""));
    let query = query_text
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (
                percent_decode(&key.replace('+', " ")),
                percent_decode(&value.replace('+', " ")),
            )
        })
        .collect();
    Ok(Some(Request {
        method: parts[0].to_owned(),
        path: path.to_owned(),
        query,
        headers,
        body,
    }))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(value)) => {
                out.push(value);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn respond(stream: &mut dyn Conn, status: u16, body: &Value, head: bool) -> io::Result<()> {
    let body = serde_json::to_vec(body)?;
    respond_bytes(stream, status, "application/json", &body, head, "")
}

fn respond_bytes(
    stream: &mut dyn Conn,
    status: u16,
    content_type: &str,
    body: &[u8],
    head: bool,
    extra_headers: &str,
) -> io::Result<()> {
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Content Too Large",
        421 => "Misdirected Request",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let authenticate = if status == 401 {
        "WWW-Authenticate: Bearer\r\n"
    } else {
        ""
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n{authenticate}{extra_headers}\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    if !head {
        stream.write_all(body)?;
    }
    stream.flush()
}

/// Ends the response, then reads what the client may still send before closing: closing a socket with unread data
/// resets the connection, and the client would lose the response.
fn close_gracefully(stream: &mut TcpStream) {
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let mut buffer = [0u8; 8192];
    let mut total = 0;
    while total < 1 << 20 {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(n) => total += n,
        }
    }
}

// ------------------------------------------------------------------ client

#[derive(Debug)]
pub enum ClientError {
    /// The service answered and refused (`error`, `message`).
    Refused(String, String),
    /// Nothing usable listens there.
    Unreachable(io::Error),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(_, message) => f.write_str(message),
            Self::Unreachable(error) => write!(f, "{error}"),
        }
    }
}

impl From<io::Error> for ClientError {
    fn from(error: io::Error) -> Self {
        Self::Unreachable(error)
    }
}

/// Opens a connection and performs the handshake; returns the stream and the service's reply.
pub fn connect(
    endpoint: &Endpoint,
    op: &str,
    timeout: Duration,
    extra: Value,
) -> Result<(TcpStream, Value), ClientError> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, endpoint.port));
    let mut stream = TcpStream::connect_timeout(&address, timeout)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(timeout.max(Duration::from_secs(1))))?;
    let mut hello = json!({"latticelog": PROTOCOL, "token": endpoint.token, "op": op});
    if let Some(extra) = extra.as_object() {
        for (key, value) in extra {
            hello[key] = value.clone();
        }
    }
    write_line(&mut stream, &hello)?;
    let line = read_line(&mut stream, MAX_REPLY, None)?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the service closed the connection during the handshake",
        )
    })?;
    let reply: Value = serde_json::from_slice(&line)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid handshake reply"))?;
    if reply["ok"] != true {
        return Err(ClientError::Refused(
            reply["error"].as_str().unwrap_or("refused").into(),
            reply["message"]
                .as_str()
                .unwrap_or("the service refused the request")
                .into(),
        ));
    }
    stream.set_read_timeout(None)?;
    Ok((stream, reply))
}

/// One request/reply operation; `Ok(None)` when no service answers.
pub fn request(endpoint: &Endpoint, op: &str) -> Result<Option<Value>, ClientError> {
    let timeout = Duration::from_secs(if matches!(op, "status" | "refresh" | "maintenance") {
        60
    } else {
        3
    });
    match connect(endpoint, op, timeout, json!({})) {
        Ok((_, reply)) => Ok(Some(reply)),
        Err(ClientError::Unreachable(_)) => Ok(None),
        Err(refused) => Err(refused),
    }
}

pub enum Probe {
    None,
    Running(Endpoint),
    /// Something answers on that port but rejects the token: the endpoint file belongs to another service.
    Refused(Endpoint),
}

pub fn probe(layout: &Layout) -> Probe {
    let Some(endpoint) = Endpoint::find(layout) else {
        return Probe::None;
    };
    match request(&endpoint, "ping") {
        Ok(Some(_)) => Probe::Running(endpoint),
        Ok(None) => Probe::None,
        Err(_) => Probe::Refused(endpoint),
    }
}

pub fn running(layout: &Layout) -> Option<Endpoint> {
    match probe(layout) {
        Probe::Running(endpoint) => Some(endpoint),
        _ => None,
    }
}

pub fn wait_running(layout: &Layout, timeout: Duration) -> Option<Endpoint> {
    let start = Instant::now();
    loop {
        if let Some(endpoint) = running(layout) {
            return Some(endpoint);
        }
        if start.elapsed() > timeout {
            return None;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Asks the service to stop and waits until it no longer answers. False when none was running.
pub fn stop(layout: &Layout, timeout: Duration) -> bool {
    let Some(endpoint) = Endpoint::find(layout) else {
        return false;
    };
    if !matches!(request(&endpoint, "stop"), Ok(Some(_))) {
        return false;
    }
    let start = Instant::now();
    while start.elapsed() < timeout && running(layout).is_some() {
        thread::sleep(Duration::from_millis(100));
    }
    // It stops answering before it finishes shutting down; its last steps delete the endpoint file and release the
    // lock. Wait for that too (briefly: a service that crashed leaves its file behind), so a status or a new service
    // right after this sees it gone.
    let exiting = Instant::now();
    while exiting.elapsed() < Duration::from_secs(5)
        && Endpoint::find(layout)
            .is_some_and(|ep| ep.pid == endpoint.pid && ep.port == endpoint.port)
    {
        thread::sleep(Duration::from_millis(50));
    }
    true
}

/// Sends a config edit to the running service, which applies it to the config.json it reads. `Ok(None)` when no
/// service answers or it predates the `config` operation: the caller then writes the file itself.
pub fn edit_config(layout: &Layout, edit: Value) -> Result<Option<Value>, Error> {
    let Some(endpoint) = running(layout) else {
        return Ok(None);
    };
    let extra = json!({"edit": edit, "config_dir": layout.config});
    match connect(&endpoint, "config", Duration::from_secs(10), extra) {
        Ok((_, reply)) => Ok(Some(reply)),
        Err(ClientError::Refused(error, _)) if error == "unknown_op" => Ok(None),
        Err(ClientError::Refused(_, message)) => Err(Error::usage(message)),
        Err(ClientError::Unreachable(_)) => Ok(None),
    }
}

/// Returns a running service, starting a detached one when needed. `None` when it did not answer in time.
pub fn ensure_running(
    layout: &Layout,
    timeout: Duration,
    log: &mut dyn FnMut(&str),
) -> Option<Endpoint> {
    ensure_running_on(layout, None, timeout, log)
}

/// [`ensure_running`], with the port a service it starts listens on (`None`: the default port). A service that
/// already runs is returned on whatever port it has. A port also bypasses the service registered with the OS,
/// which listens where its registration says.
pub fn ensure_running_on(
    layout: &Layout,
    port: Option<u16>,
    timeout: Duration,
    log: &mut dyn FnMut(&str),
) -> Option<Endpoint> {
    match probe(layout) {
        Probe::Running(endpoint) => return Some(endpoint),
        Probe::Refused(endpoint) => {
            log(&format!(
                "a LatticeLog service answers on 127.0.0.1:{} but refuses the token of the endpoint file this process reads \
                 (it belongs to another service: one started inside an app package, or by an older version). \
                 Stop that service and run this again.",
                endpoint.port
            ));
            return None;
        }
        Probe::None => {}
    }
    log(&format!(
        "waiting up to {} s for the service to answer",
        timeout.as_secs()
    ));
    // Registered with the OS (Task Scheduler, systemd, launchd): start it there, outside this process tree. The
    // registered service uses the per-user default folders and port, so callers pointed elsewhere start their own.
    if !layout.explicit
        && port.is_none()
        && let Ok(registration) =
            crate::registration::Registration::for_this_user(None, layout.data.clone())
        && let Some(method) = registration.detect()
        && registration.start_registered(method)
    {
        log(&format!(
            "started the registered LatticeLog service ({method})"
        ));
        if let Some(endpoint) = wait_running(layout, timeout) {
            return Some(endpoint);
        }
    }
    if let Err(error) = spawn_detached(layout, port) {
        log(&format!("could not start the LatticeLog service ({error})"));
        return None;
    }
    wait_running(layout, timeout)
}

/// Starts `latticelog service run` outside the caller's standard streams: a shim's stdin and stdout belong to the
/// MCP client and must not be inherited by a process that outlives it. `port`: `--port` for it (`None`: the default).
pub fn spawn_detached(layout: &Layout, port: Option<u16>) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    // The windowless copy may be missing for a moment while another client refreshes it: fall back to this exe.
    match crate::registration::windowless_copy(&exe) {
        Some(copy) if copy != exe => {
            spawn_service(&copy, layout, port).or_else(|_| spawn_service(&exe, layout, port))
        }
        _ => spawn_service(&exe, layout, port),
    }
}

fn spawn_service(exe: &Path, layout: &Layout, port: Option<u16>) -> io::Result<()> {
    use std::process::{Command, Stdio};
    let mut command = Command::new(exe);
    command
        .args(["service", "run", "--config-dir"])
        .arg(&layout.config);
    if let Some(port) = port {
        command.arg("--port").arg(port.to_string());
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .current_dir(std::env::temp_dir());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        windows::stop_inheriting_standard_handles();
        command.creation_flags(
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB,
        );
        if command.spawn().is_ok() {
            return Ok(());
        }
        // A job that does not allow breakaway (some app sandboxes): start inside it.
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.spawn().map(drop)
}

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;

    unsafe extern "system" {
        fn GetStdHandle(handle: u32) -> *mut c_void;
        fn SetHandleInformation(handle: *mut c_void, mask: u32, flags: u32) -> i32;
    }

    /// Child processes inherit every inheritable handle; the standard handles a client gave this process are.
    pub fn stop_inheriting_standard_handles() {
        const HANDLE_FLAG_INHERIT: u32 = 1;
        for which in [-10i32, -11, -12] {
            // SAFETY: GetStdHandle and SetHandleInformation only read and change this process's handle table;
            // an invalid or null handle makes SetHandleInformation fail, which is ignored.
            unsafe {
                let handle = GetStdHandle(which as u32);
                if !handle.is_null() && handle as isize != -1 {
                    SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A port the system says is free right now.
    fn free_port() -> u16 {
        TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    /// macOS and Windows let a second socket of the same user listen on 127.0.0.1 next to another one's
    /// wildcard address (and the other way round), and loopback clients then reach whichever has 127.0.0.1.
    #[test]
    fn a_port_another_listener_holds_is_not_shared() {
        // Another service with remote access: the wildcard address.
        let port = free_port();
        let other = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).unwrap();
        let ours = bind_loopback(port).unwrap();
        assert_ne!(ours.local_addr().unwrap().port(), port);
        assert_eq!(
            bind_loopback_exactly(port).unwrap_err().kind(),
            io::ErrorKind::AddrInUse
        );
        assert_eq!(
            bind_everywhere(port).unwrap_err().kind(),
            io::ErrorKind::AddrInUse
        );
        drop(other);

        // Another service on loopback: remote access cannot take its port.
        let port = free_port();
        let other = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
        assert_eq!(
            bind_everywhere(port).unwrap_err().kind(),
            io::ErrorKind::AddrInUse
        );
        drop(other);

        // A free port is taken as asked, and loopback connections reach it.
        let port = free_port();
        let ours = bind_loopback_exactly(port).unwrap();
        assert_eq!(ours.local_addr().unwrap().port(), port);
        assert!(reaches_us(std::slice::from_ref(&ours)).unwrap());
        drop(ours);
        let everywhere = bind_everywhere(port).unwrap();
        assert!(everywhere[0].local_addr().unwrap().ip().is_unspecified());
        assert!(reaches_us(&everywhere).unwrap());
    }

    /// The listener left after the probe still blocks in accept, as the accept loop expects.
    #[test]
    fn a_checked_listener_accepts_normally() {
        let listener = bind_loopback_exactly(0).unwrap();
        assert!(reaches_us(std::slice::from_ref(&listener)).unwrap());
        let address = listener.local_addr().unwrap();
        let client = thread::spawn(move || TcpStream::connect(address).unwrap());
        let (_stream, _) = listener.accept().unwrap();
        client.join().unwrap();
    }

    #[test]
    fn endpoint_time_has_seven_fraction_digits() {
        let time = UNIX_EPOCH + Duration::new(1_704_110_400, 123_456_789);
        assert_eq!(endpoint_time(time), "2024-01-01T12:00:00.1234567Z");
    }

    #[test]
    fn tokens_compare_whole_values() {
        assert!(token_equals(Some("abc"), "abc"));
        assert!(!token_equals(Some("abd"), "abc"));
        assert!(!token_equals(Some("ab"), "abc"));
        assert!(!token_equals(None, "abc"));
    }

    #[test]
    fn handshake_lines_stop_at_the_newline() {
        let mut input: &[u8] = b"{\"a\":1}\r\nnext";
        assert_eq!(
            read_line(&mut input, 64, None).unwrap().unwrap(),
            b"{\"a\":1}"
        );
        assert_eq!(input, b"next");
    }
}
