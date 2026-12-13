//! `latticelog mcp` without a store: a thin stdio shim in front of the background service.
//!
//! MCP lines from the client go to the service and its lines come back unchanged. When no service answers, one is
//! started; when it cannot start, the shim serves in process. If the service goes away mid-session, the shim
//! reconnects (or falls back), replays `initialize` and sends the requests in flight once more, so the client keeps
//! its session. Same behaviour as `LatticeLog.Service.McpShim`.
//!
//! A service that did not answer in time is looked for again while the shim serves in process (at logon, an MCP
//! client often starts before the service has opened its stores): once it answers and no request is in flight, the
//! session moves to it.
use crate::{
    catalog::{Catalog, Layout},
    mcp_stdio, service,
};
use llog_scan::server::local::Error;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::{self, BufRead, BufReader, Write},
    net::{Shutdown, TcpStream},
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

const REPLAY_PREFIX: &str = "latticelog-shim-replay-";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const START_TIMEOUT: Duration = Duration::from_secs(15);
const DRAIN_TIMEOUT: Duration = Duration::from_secs(120);
/// How often a shim serving in process because the service did not answer looks for it again.
const SERVICE_RETRY: Duration = Duration::from_secs(20);

pub struct Options {
    pub layout: Layout,
    pub project: Option<PathBuf>,
    pub no_service: bool,
    /// Indexes SDK folders before an in-process call.
    pub refresh: fn(&Catalog) -> Result<(), Error>,
}

enum Sink {
    Socket(TcpStream),
    InProcess(io::PipeWriter),
    Closed,
}

struct Backend {
    id: u64,
    sink: Sink,
    closed: bool,
}

impl Backend {
    fn send(&mut self, line: &str) -> bool {
        if self.closed {
            return false;
        }
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        let sent = match &mut self.sink {
            Sink::Socket(stream) => stream.write_all(&bytes).and_then(|()| stream.flush()),
            Sink::InProcess(pipe) => pipe.write_all(&bytes).and_then(|()| pipe.flush()),
            Sink::Closed => Err(io::ErrorKind::NotConnected.into()),
        };
        self.closed = sent.is_err();
        sent.is_ok()
    }

    fn close(&mut self) {
        self.closed = true;
        if let Sink::Socket(stream) = &self.sink {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

struct Pending {
    line: String,
    to: Option<u64>,
    sends: u32,
}

#[derive(Default)]
struct State {
    backend: Option<Backend>,
    next_backend: u64,
    pending: HashMap<String, Pending>,
    replay_ids: HashSet<String>,
    replays: u64,
    initialize: Option<String>,
    initialized: Option<String>,
    service_failed: bool,
    /// A thread looks for the service while the session is served in process.
    watching: bool,
    closing: bool,
    mode: &'static str,
}

struct Shim {
    options: Options,
    state: Mutex<State>,
    changed: Condvar,
    output: Mutex<Box<dyn Write + Send>>,
}

/// Serves MCP on `input`/`output` through the service (or in process). Returns when the input ends and every
/// request already sent has its answer, or after two minutes.
pub fn run(
    options: Options,
    input: impl BufRead,
    output: Box<dyn Write + Send>,
) -> Result<(), Error> {
    let shim = Arc::new(Shim {
        options,
        state: Mutex::new(State::default()),
        changed: Condvar::new(),
        output: Mutex::new(output),
    });
    {
        let mut state = shim.lock();
        shim.ensure_backend(&mut state);
    }
    for line in input.split(b'\n') {
        let line = line?;
        let line = String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(&line)).into_owned();
        if line.trim().is_empty() {
            continue;
        }
        let message: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        let method = message["method"].as_str();
        let id = message
            .get("id")
            .filter(|id| !id.is_null())
            .map(Value::to_string);
        let mut state = shim.lock();
        match method {
            Some("initialize") => state.initialize = Some(line.clone()),
            Some("notifications/initialized") => state.initialized = Some(line.clone()),
            _ => {}
        }
        let request = id.filter(|_| method.is_some());
        if let Some(id) = &request {
            state.pending.insert(
                id.clone(),
                Pending {
                    line: line.clone(),
                    to: None,
                    sends: 0,
                },
            );
        }
        shim.dispatch(&mut state, request.as_deref(), &line);
    }
    // Input closed: answer what was already asked (a client may write its requests and close its end).
    let deadline = Instant::now() + DRAIN_TIMEOUT;
    let mut state = shim.lock();
    while !state.pending.is_empty() && Instant::now() < deadline {
        state = shim
            .changed
            .wait_timeout(state, Duration::from_millis(200))
            .unwrap()
            .0;
    }
    state.closing = true;
    if let Some(mut backend) = state.backend.take() {
        backend.close();
    }
    Ok(())
}

impl Shim {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn log(&self, message: &str) {
        eprintln!("[latticelog mcp] {message}");
    }

    fn write(&self, line: &str) {
        let mut output = self.output.lock().unwrap_or_else(|e| e.into_inner());
        let _ = writeln!(output, "{line}").and_then(|()| output.flush());
    }

    /// Sends a line to the current backend, reconnecting when it is gone.
    fn dispatch(self: &Arc<Self>, state: &mut State, id: Option<&str>, line: &str) {
        for _ in 0..3 {
            let backend = self.ensure_backend(state);
            if backend.send(line) {
                let to = backend.id;
                if let Some(pending) = id.and_then(|id| state.pending.get_mut(id)) {
                    pending.to = Some(to);
                    pending.sends += 1;
                }
                return;
            }
        }
        if let Some(id) = id {
            self.fail(
                state,
                id,
                "The LatticeLog service could not be reached; retry the call.",
            );
        }
    }

    fn fail(&self, state: &mut State, id: &str, message: &str) {
        self.write(
            &json!({"jsonrpc": "2.0", "id": serde_json::from_str::<Value>(id).unwrap_or(Value::Null),
                "error": {"code": -32603, "message": message}})
            .to_string(),
        );
        state.pending.remove(id);
        self.changed.notify_all();
    }

    fn ensure_backend<'s>(self: &Arc<Self>, state: &'s mut State) -> &'s mut Backend {
        if state.backend.as_ref().is_none_or(|b| b.closed) {
            if let Some(mut old) = state.backend.take() {
                old.close();
            }
            state.next_backend += 1;
            let id = state.next_backend;
            let backend = self.connect(state, id);
            state.backend = Some(backend);
            self.replay(state);
        }
        state.backend.as_mut().unwrap()
    }

    fn connect(self: &Arc<Self>, state: &mut State, id: u64) -> Backend {
        let layout = &self.options.layout;
        if !self.options.no_service && !state.service_failed {
            let reason = match self.service_backend(id) {
                Ok(backend) => {
                    state.mode = "service";
                    return backend;
                }
                Err(reason) => reason,
            };
            let started = service::ensure_running(layout, START_TIMEOUT, &mut |m| self.log(m));
            let reason = match started.map(|_| self.service_backend(id)) {
                Some(Ok(backend)) => {
                    state.mode = "service";
                    return backend;
                }
                Some(Err(error)) => error,
                None if reason.is_empty() => "it did not start".to_owned(),
                None => format!("it did not start; before that: {reason}"),
            };
            // For this session: do not wait for a start again on every reconnect; look for it now and then.
            state.service_failed = true;
            self.log(&format!(
                "background service unavailable ({reason}); serving in-process until it answers"
            ));
            self.watch_for_service(state);
        }
        state.mode = "in-process";
        self.in_process_backend(id)
    }

    /// Starts the thread that moves the session to the service once it answers. It starts nothing itself: the
    /// service is the one registered with the OS, or one that another client started.
    fn watch_for_service(self: &Arc<Self>, state: &mut State) {
        if state.watching {
            return;
        }
        state.watching = true;
        let every = std::env::var("LATTICELOG_MCP_SERVICE_RETRY_MS")
            .ok()
            .and_then(|ms| ms.parse().ok())
            .map_or(SERVICE_RETRY, Duration::from_millis);
        let shim = Arc::clone(self);
        let spawned = thread::Builder::new()
            .name("latticelog-mcp-service-watch".into())
            .spawn(move || {
                let mut wait = every;
                loop {
                    thread::sleep(wait);
                    if shim.lock().closing {
                        return;
                    }
                    if service::running(&shim.options.layout).is_none() {
                        wait = every;
                        continue;
                    }
                    match shim.move_to_service() {
                        Some(true) => return,
                        // A request is in flight in process: try again shortly.
                        Some(false) => wait = Duration::from_millis(500),
                        None => wait = every,
                    }
                }
            });
        if spawned.is_err() {
            state.watching = false;
        }
    }

    /// Moves the session from the in-process backend to the service. `Some(false)` while a request is in flight,
    /// `None` when the service could not be reached after all.
    fn move_to_service(self: &Arc<Self>) -> Option<bool> {
        let mut state = self.lock();
        if state.closing || state.mode != "in-process" {
            return Some(true);
        }
        if !state.pending.is_empty() {
            return Some(false);
        }
        let id = state.next_backend + 1;
        let backend = self.service_backend(id).ok()?;
        state.next_backend = id;
        // Dropping the in-process backend closes its pipe, which ends its server thread.
        if let Some(mut old) = state.backend.replace(backend) {
            old.close();
        }
        state.mode = "service";
        state.service_failed = false;
        state.watching = false;
        self.replay(&mut state);
        drop(state);
        self.log("the background service answers now; the session moved to it");
        Some(true)
    }

    fn service_backend(self: &Arc<Self>, id: u64) -> Result<Backend, String> {
        let Some(endpoint) = service::Endpoint::find(&self.options.layout) else {
            return Err(String::new());
        };
        let project = match &self.options.project {
            Some(project) => crate::catalog::absolute(project),
            None => std::env::current_dir(),
        }
        .map_err(|e| e.to_string())?;
        let extra = json!({"project_dir": project, "config_dir": self.options.layout.config, "client": "latticelog mcp"});
        let (stream, _) = service::connect(&endpoint, "mcp", CONNECT_TIMEOUT, extra)
            .map_err(|e| e.to_string())?;
        let reader = stream.try_clone().map_err(|e| e.to_string())?;
        let shim = Arc::clone(self);
        thread::spawn(move || {
            for line in BufReader::new(reader).split(b'\n') {
                let Ok(line) = line else { break };
                shim.forward(&String::from_utf8_lossy(&line));
            }
            shim.lost(id);
        });
        Ok(Backend {
            id,
            sink: Sink::Socket(stream),
            closed: false,
        })
    }

    fn in_process_backend(self: &Arc<Self>, id: u64) -> Backend {
        let pipes = io::pipe().and_then(|to_server| Ok((to_server, io::pipe()?)));
        let Ok(((server_in, to_server), (from_server, server_out))) = pipes else {
            self.log("could not create the in-process pipes");
            return Backend {
                id,
                sink: Sink::Closed,
                closed: true,
            };
        };
        let layout = self.options.layout.clone();
        let project = self.options.project.clone();
        let refresh = self.options.refresh;
        thread::spawn(move || {
            let _ = mcp_stdio::run(
                || {
                    let catalog = Catalog::discover(&layout, project.as_deref())?;
                    refresh(&catalog)?;
                    Ok(catalog)
                },
                "in-process",
                BufReader::new(server_in),
                server_out,
            );
        });
        let shim = Arc::clone(self);
        thread::spawn(move || {
            for line in BufReader::new(from_server).split(b'\n') {
                let Ok(line) = line else { break };
                shim.forward(&String::from_utf8_lossy(&line));
            }
            if let Some(backend) = shim.lock().backend.as_mut().filter(|b| b.id == id) {
                backend.closed = true;
            }
        });
        Backend {
            id,
            sink: Sink::InProcess(to_server),
            closed: false,
        }
    }

    /// A new backend gets the client's initialize again (its answer is swallowed) and the initialized notification.
    fn replay(&self, state: &mut State) {
        let Some(initialize) = &state.initialize else {
            return;
        };
        let mut message: Value = serde_json::from_str(initialize).unwrap_or(Value::Null);
        state.replays += 1;
        let id = format!("{REPLAY_PREFIX}{}", state.replays);
        message["id"] = json!(id);
        state.replay_ids.insert(json!(id).to_string());
        let initialized = state.initialized.clone();
        let backend = state.backend.as_mut().unwrap();
        backend.send(&message.to_string());
        if let Some(initialized) = initialized {
            backend.send(&initialized);
        }
    }

    /// A line from the backend: forwarded unless it answers a replayed initialize.
    fn forward(&self, line: &str) {
        let message: Value = serde_json::from_str(line).unwrap_or(Value::Null);
        let id = message
            .get("id")
            .filter(|_| message.get("method").is_none())
            .map(Value::to_string);
        if let Some(id) = &id
            && self.lock().replay_ids.remove(id)
        {
            return;
        }
        self.write(line);
        if let Some(id) = id {
            let mut state = self.lock();
            if state.pending.remove(&id).is_some() {
                self.changed.notify_all();
            }
        }
    }

    /// The backend closed. Requests it had not answered go to a new backend once; a second loss answers them
    /// with an error. Every tool is safe to repeat.
    fn lost(self: &Arc<Self>, id: u64) {
        let mut state = self.lock();
        if let Some(backend) = state.backend.as_mut().filter(|b| b.id == id) {
            backend.close();
        }
        if state.closing {
            return;
        }
        let orphans: Vec<(String, String, u32)> = state
            .pending
            .iter()
            .filter(|(_, p)| p.to == Some(id))
            .map(|(id, p)| (id.clone(), p.line.clone(), p.sends))
            .collect();
        if orphans.is_empty() {
            return;
        }
        self.log(&format!(
            "connection to the {} backend lost with {} request(s) in flight; resending them",
            state.mode,
            orphans.len()
        ));
        for (request, line, sends) in orphans {
            if sends >= 2 {
                self.fail(
                    &mut state,
                    &request,
                    "The LatticeLog service connection was lost twice while this request ran; retry the call.",
                );
            } else {
                self.dispatch(&mut state, Some(&request), &line);
            }
        }
    }
}
