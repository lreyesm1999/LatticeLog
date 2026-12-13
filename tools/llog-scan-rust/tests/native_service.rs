#![cfg(feature = "server-pilot")]

use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

/// A config folder, a data folder and a root holding one store, with the service stopped on drop.
///
/// Tests run in parallel threads, so a test that starts the service gives it a port of its own
/// ([`Fixture::start`]): on the default port, one test's service listening on every interface (remote access)
/// and another's on loopback can both bind 7462 on macOS, whose SO_REUSEADDR lets a specific address share a
/// port with the wildcard; loopback clients then reach the other test's service and its token is refused.
struct Fixture {
    root: PathBuf,
    port: u16,
}

impl Fixture {
    fn new() -> Self {
        // The clock alone is not unique: macOS reports microseconds, and tests run in parallel threads.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let unique = format!(
            "{}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let root = std::env::temp_dir().join(format!(
            "latticelog-service-{}-{unique}",
            std::process::id()
        ));
        for dir in ["config", "data", "logs/orders/segments"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        let fixture = Self {
            root,
            port: free_port(),
        };
        let store = fixture.root.join("logs/orders");
        fs::remove_dir_all(&store).unwrap();
        assert!(
            fixture
                .run(&["init", store.to_str().unwrap()])
                .status
                .success()
        );
        let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/GoldenFiles/v0.3/contextual-deflate.llog");
        let bytes = fs::read(&golden).unwrap();
        let id = u64::from_le_bytes(bytes[20..28].try_into().unwrap());
        fs::write(
            store.join("segments").join(format!("seg-{id:010}.llog")),
            bytes,
        )
        .unwrap();
        fixture
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_latticelog"));
        command
            .env("LATTICELOG_CONFIG_DIR", self.root.join("config"))
            .env("LATTICELOG_DATA_DIR", self.root.join("data"))
            .env_remove("LATTICELOG_NO_SERVICE");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command().args(args).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "{args:?}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn endpoint(&self) -> PathBuf {
        self.root.join("data/service/service.json")
    }

    /// Starts the service on this fixture's own port, before any command would start it on the default one.
    fn start(&self) -> String {
        let started = self.ok(&["service", "start", "--port", &self.port.to_string()]);
        assert!(
            started.starts_with("LatticeLog service running"),
            "a service was already running: {started}"
        );
        started
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.run(&["service", "stop"]);
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct Session {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Session {
    fn start(fixture: &Fixture, args: &[&str]) -> Self {
        let mut child = fixture
            .command()
            .arg("mcp")
            .args(args)
            // A shim serving in process looks for the service again this often (default 20 s).
            .env("LATTICELOG_MCP_SERVICE_RETRY_MS", "200")
            .current_dir(&fixture.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut session = Self {
            child,
            input,
            output,
        };
        let init = session.call(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}}));
        assert_eq!(init["result"]["serverInfo"]["name"], "latticelog");
        session.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        session
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.input, "{message}").unwrap();
        self.input.flush().unwrap();
    }

    fn call(&mut self, message: Value) -> Value {
        self.send(&message);
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|_| panic!("not JSON: {line:?}"))
    }

    fn tool(&mut self, id: u64, name: &str, arguments: Value) -> Value {
        let reply = self.call(json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": arguments}}));
        assert_eq!(reply["id"], id, "{reply}");
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    fn finish(mut self) {
        drop(self.input);
        let _ = self.child.wait();
    }
}

#[test]
fn shim_starts_the_service_and_keeps_its_session_across_a_restart() {
    let fixture = Fixture::new();
    let logs = fixture.root.join("logs");
    let added = fixture.ok(&["roots", "add", logs.to_str().unwrap()]);
    assert!(added.contains("Sources found there: orders"), "{added}");

    let mut session = Session::start(&fixture, &[]);
    assert!(
        fixture.endpoint().is_file(),
        "the shim did not start the service"
    );
    let sources = session.tool(2, "list_sources", json!({}));
    assert_eq!(sources["served_by"], "service");
    assert_eq!(sources["sources"][0]["name"], "orders");

    let status: Value =
        serde_json::from_str(&fixture.ok(&["service", "status", "--format", "json"])).unwrap();
    assert_eq!(status["running"], true);
    assert_eq!(status["implementation"], "native");
    assert_eq!(status["sessions"]["active"], 1);
    let first_pid = status["pid"].clone();

    let restarted = fixture.ok(&["service", "restart"]);
    assert!(
        restarted.contains("LatticeLog service running"),
        "{restarted}"
    );
    let search = session.tool(3, "search_events", json!({"source": "orders", "limit": 2}));
    assert_eq!(search["events"].as_array().unwrap().len(), 2, "{search}");
    let status: Value =
        serde_json::from_str(&fixture.ok(&["service", "status", "--format", "json"])).unwrap();
    assert_ne!(status["pid"], first_pid);
    assert_eq!(
        status["sessions"]["served"], 1,
        "the shim reconnected to the new service"
    );
    session.finish();

    // A config edit goes to the running service, which writes the config.json it reads.
    let removed = fixture.ok(&["roots", "remove", logs.to_str().unwrap()]);
    assert!(removed.contains("Removed"), "{removed}");
    let missing = fixture.run(&["roots", "remove", logs.to_str().unwrap()]);
    assert_eq!(missing.status.code(), Some(2));
    let config: Value =
        serde_json::from_slice(&fs::read(fixture.root.join("config/config.json")).unwrap())
            .unwrap();
    assert_eq!(config["roots"], json!([]));

    assert_eq!(
        fixture.ok(&["service", "stop"]).trim(),
        "LatticeLog service stopped."
    );
    assert!(!fixture.endpoint().exists());
    // The second line says whether this machine registered a service with the OS.
    let status = fixture.ok(&["service", "status"]);
    assert!(
        status.starts_with("LatticeLog service: not running"),
        "{status}"
    );
    assert!(status.contains("\nRegistration:      "), "{status}");
}

#[test]
fn a_second_service_refuses_to_start_and_no_service_serves_in_process() {
    let fixture = Fixture::new();
    fixture.ok(&["roots", "add", fixture.root.join("logs").to_str().unwrap()]);
    assert!(fixture.start().contains("LatticeLog service running"));
    let second = fixture.run(&["service", "run", "--port", "0"]);
    assert_eq!(second.status.code(), Some(6));
    assert!(String::from_utf8_lossy(&second.stderr).contains("already runs"));

    let endpoint: Value = serde_json::from_slice(&fs::read(fixture.endpoint()).unwrap()).unwrap();
    assert_eq!(endpoint["format"], "latticelog.service.endpoint");
    let started = endpoint["started"].as_str().unwrap();
    assert_eq!(
        started.len(),
        "2024-01-01T12:00:00.1234567Z".len(),
        "{started}"
    );

    let mut session = Session::start(&fixture, &["--no-service"]);
    let sources = session.tool(2, "list_sources", json!({}));
    assert_eq!(sources["served_by"], "in-process");
    session.finish();
}

#[test]
fn a_session_served_in_process_moves_to_a_service_that_answers_later() {
    let fixture = Fixture::new();
    fixture.ok(&["roots", "add", fixture.root.join("logs").to_str().unwrap()]);
    // A file where the service keeps its lock and endpoint: the service the shim starts cannot run.
    let service_dir = fixture.root.join("data/service");
    let _ = fs::remove_dir_all(&service_dir);
    fs::write(&service_dir, b"").unwrap();
    let mut session = Session::start(&fixture, &[]);
    let sources = session.tool(2, "list_sources", json!({}));
    assert_eq!(sources["served_by"], "in-process");
    assert_eq!(sources["sources"][0]["name"], "orders");

    // The service comes up later, as at logon; the session moves to it between two calls.
    fs::remove_file(&service_dir).unwrap();
    fixture.start();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut id = 3;
    loop {
        let sources = session.tool(id, "list_sources", json!({}));
        if sources["served_by"] == "service" {
            assert_eq!(sources["sources"][0]["name"], "orders");
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "still in-process: {sources}"
        );
        id += 1;
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let search = session.tool(
        id + 1,
        "search_events",
        json!({"source": "orders", "limit": 2}),
    );
    assert_eq!(search["events"].as_array().unwrap().len(), 2, "{search}");
    let status: Value =
        serde_json::from_str(&fixture.ok(&["service", "status", "--format", "json"])).unwrap();
    assert_eq!(status["sessions"]["active"], 1);
    session.finish();
}

/// One HTTP/1.1 GET on loopback; returns the status, the head and the body (read until the connection closes or,
/// for an event stream, until `stop_after` bytes of body arrived).
fn get(
    port: u16,
    path: &str,
    token: Option<&str>,
    stop_after: Option<usize>,
) -> (u16, String, String) {
    use std::io::Read;
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    let auth = token.map_or(String::new(), |t| format!("Authorization: Bearer {t}\r\n"));
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth}Connection: close\r\n\r\n"
    )
    .unwrap();
    let mut data = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let n = stream.read(&mut buffer).unwrap_or(0);
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buffer[..n]);
        let text = String::from_utf8_lossy(&data);
        if let (Some(limit), Some(end)) = (stop_after, text.find("\r\n\r\n"))
            && text.len() - end - 4 >= limit
        {
            break;
        }
    }
    let text = String::from_utf8_lossy(&data).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, head.to_owned(), body.to_owned())
}

#[test]
fn the_service_serves_the_web_console_and_its_read_api() {
    let fixture = Fixture::new();
    fixture.ok(&["roots", "add", fixture.root.join("logs").to_str().unwrap()]);
    fixture.start();
    let link = fixture.ok(&["ui", "--no-open"]);
    let endpoint: Value = serde_json::from_slice(&fs::read(fixture.endpoint()).unwrap()).unwrap();
    let (port, token) = (
        endpoint["port"].as_u64().unwrap() as u16,
        endpoint["token"].as_str().unwrap().to_owned(),
    );
    assert_eq!(
        link.trim(),
        format!("http://127.0.0.1:{port}/ui#token={token}")
    );

    let (status, head, body) = get(port, "/ui", None, None);
    assert_eq!(status, 200);
    assert!(
        head.contains("Content-Security-Policy: default-src 'self'"),
        "{head}"
    );
    assert!(body.contains("app.js"));
    assert_eq!(get(port, "/ui/app.js", None, None).0, 200);
    assert_eq!(get(port, "/v1/namespaces", None, None).0, 401);
    assert_eq!(get(port, "/v1/namespaces", Some("wrong"), None).0, 401);

    let (status, _, body) = get(port, "/v1/namespaces", Some(&token), None);
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["namespaces"],
        json!(["orders"])
    );
    let (_, _, body) = get(
        port,
        "/v1/search?ns=orders&limit=2&order=desc",
        Some(&token),
        None,
    );
    let search: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(search["namespace"], "orders");
    assert_eq!(search["events"].as_array().unwrap().len(), 2);
    let (_, _, body) = get(port, "/v1/stats?ns=orders&by=level", Some(&token), None);
    let stats: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(stats["format"], "latticelog.stats.v1");
    assert!(stats["total"].as_u64().unwrap() > 0);
    let (_, _, body) = get(port, "/v1/catalog?ns=orders", Some(&token), None);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["format"],
        "latticelog.catalog.v1"
    );
    assert_eq!(
        get(port, "/v1/search?ns=missing", Some(&token), None).0,
        404
    );
    assert_eq!(
        get(
            port,
            "/v1/search?ns=orders&order=sideways",
            Some(&token),
            None
        )
        .0,
        400
    );

    let (status, head, body) = get(port, "/v1/changes", Some(&token), Some(40));
    assert_eq!(status, 200);
    assert!(head.contains("text/event-stream"));
    assert!(
        body.starts_with("retry: 3000\nevent: hello\ndata: {\"version\":"),
        "{body}"
    );
}

/// A loopback port nothing listens on right now (the OS picks it; it is free again when this returns).
fn free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[test]
fn start_and_restart_listen_on_the_port_asked_for() {
    let fixture = Fixture::new();
    let listen = |fixture: &Fixture| {
        let endpoint: Value =
            serde_json::from_slice(&fs::read(fixture.endpoint()).unwrap()).unwrap();
        let status: Value =
            serde_json::from_str(&fixture.ok(&["service", "status", "--format", "json"])).unwrap();
        assert_eq!(
            status["listen"],
            format!("127.0.0.1:{}", endpoint["port"]),
            "{status}"
        );
        endpoint["port"].as_u64().unwrap() as u16
    };

    let port = free_port();
    let started = fixture.ok(&["service", "start", "--port", &port.to_string()]);
    assert!(started.contains(&format!("127.0.0.1:{port}")), "{started}");
    assert_eq!(listen(&fixture), port);
    let (status, _, _) = get(port, "/v1/health", None, None);
    assert_eq!(status, 200);

    // Already running elsewhere: start leaves it there and says how to move it.
    let other = free_port();
    let again = fixture.run(&["service", "start", "--port", &other.to_string()]);
    assert!(again.status.success());
    assert!(
        String::from_utf8_lossy(&again.stderr).contains(&format!("restart --port {other}")),
        "{}",
        String::from_utf8_lossy(&again.stderr)
    );
    assert_eq!(listen(&fixture), port);

    fixture.ok(&["service", "restart", "--port", &other.to_string()]);
    assert_eq!(listen(&fixture), other);

    let bad = fixture.run(&["service", "start", "--port", "70000"]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("--port needs a number"));
}

/// This machine's address on its primary network, as another machine would reach it; `None` without a network.
fn primary_address() -> Option<std::net::IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}

static PINNED: std::sync::OnceLock<String> = std::sync::OnceLock::new();

#[derive(Debug)]
struct Pinned {
    fingerprint: String,
    algorithms: rustls::crypto::WebPkiSupportedAlgorithms,
}

impl rustls::client::danger::ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        use sha2::{Digest, Sha256};
        let presented = Sha256::digest(end_entity.as_ref())
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":");
        if presented == self.fingerprint {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(format!(
                "not the pinned certificate: {presented}"
            )))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// One HTTPS request to `ip`; returns the status, the body and the SHA-256 of the certificate presented.
#[allow(deprecated)] // ring, as the service: no post-quantum key exchange
fn https(
    ip: std::net::IpAddr,
    port: u16,
    method: &str,
    path: &str,
    key: Option<&str>,
    body: &str,
) -> (u16, String, String) {
    use std::io::Read;
    let mut tcp = std::net::TcpStream::connect((ip, port)).unwrap();
    tcp.set_read_timeout(Some(std::time::Duration::from_secs(20)))
        .unwrap();
    // Trusts exactly the certificate the console showed: the handshake fails on any other.
    let fingerprint = PINNED.get().expect("pin the certificate first").clone();
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(std::sync::Arc::new(Pinned {
            fingerprint: fingerprint.clone(),
            algorithms: provider.signature_verification_algorithms,
        }))
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::IpAddress(ip.into());
    let mut connection = rustls::ClientConnection::new(std::sync::Arc::new(config), name).unwrap();
    while connection.is_handshaking() {
        connection.complete_io(&mut tcp).unwrap();
    }
    let mut tls = rustls::StreamOwned::new(connection, tcp);
    let auth = key.map_or(String::new(), |k| format!("Authorization: Bearer {k}\r\n"));
    write!(
        tls,
        "{method} {path} HTTP/1.1\r\nHost: {ip}:{port}\r\n{auth}Content-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut data = Vec::new();
    let _ = tls.read_to_end(&mut data);
    let text = String::from_utf8_lossy(&data).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, body.to_owned(), fingerprint)
}

#[test]
fn other_machines_need_the_allowlist_tls_and_a_key() {
    let Some(ip) = primary_address() else {
        eprintln!("skipped: this machine has no network address");
        return;
    };
    let fixture = Fixture::new();
    fixture.ok(&["roots", "add", fixture.root.join("logs").to_str().unwrap()]);
    // Remote access listens on every interface of the service's port: a port no other test uses.
    fixture.start();
    let access: Value = serde_json::from_str(&fixture.ok(&["access", "--format", "json"])).unwrap();
    assert_eq!(access["access"]["listening"]["remote"], false, "{access}");
    let endpoint: Value = serde_json::from_slice(&fs::read(fixture.endpoint()).unwrap()).unwrap();
    let (port, token) = (
        endpoint["port"].as_u64().unwrap() as u16,
        endpoint["token"].as_str().unwrap().to_owned(),
    );
    // Loopback only: nothing listens on the network address.
    assert!(std::net::TcpStream::connect((ip, port)).is_err());

    let address = ip.to_string();
    fixture.ok(&["access", "allow", "add", &address]);
    let created: Value = serde_json::from_str(&fixture.ok(&[
        "access",
        "keys",
        "create",
        "test-client",
        "--format",
        "json",
    ]))
    .unwrap();
    let secret = created["secret"].as_str().unwrap().to_owned();
    let access = &created["access"];
    assert_eq!(access["listening"]["remote"], true, "{access}");
    assert_eq!(access["allow"], json!([address]));
    let fingerprint = access["certificate"]["fingerprint"]
        .as_str()
        .unwrap()
        .to_owned();
    PINNED.set(fingerprint.clone()).unwrap();

    // Plain HTTP from the network is turned away.
    {
        use std::io::Read;
        let mut plain = std::net::TcpStream::connect((ip, port)).unwrap();
        write!(plain, "GET /v1/health HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut reply = String::new();
        let _ = plain.read_to_string(&mut reply);
        assert!(
            reply.contains("tls_required"),
            "plain HTTP was not refused with tls_required"
        );
    }
    // TLS with the key: the read API, with the certificate the console shows.
    let (status, body, presented) = https(ip, port, "GET", "/v1/namespaces", Some(&secret), "");
    assert_eq!(status, 200, "{body}");
    assert_eq!(presented, fingerprint);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["namespaces"],
        json!(["orders"])
    );
    // The service token is for this machine only, and access is managed only here.
    assert_eq!(
        https(ip, port, "GET", "/v1/namespaces", Some(&token), "").0,
        401
    );
    assert_eq!(https(ip, port, "GET", "/v1/namespaces", None, "").0, 401);
    assert_eq!(
        https(ip, port, "GET", "/v1/access", Some(&secret), "").0,
        403
    );
    let (status, body, _) = https(ip, port, "GET", "/v1/status", Some(&secret), "");
    assert_eq!(status, 200);
    let status_body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(status_body["access"]["manage"], false);
    assert_eq!(status_body["access"]["caller"], "key 'test-client'");
    let (status, body, _) = https(ip, port, "GET", "/v1/access/certificate", Some(&secret), "");
    assert_eq!(status, 200);
    assert!(body.starts_with("-----BEGIN CERTIFICATE-----"));

    // MCP over HTTP: read-only tools, no migration.
    let list = json!({"jsonrpc": "2.0", "id": 7, "method": "tools/list"}).to_string();
    let (status, body, _) = https(ip, port, "POST", "/mcp", Some(&secret), &list);
    assert_eq!(status, 200, "{body}");
    let tools: Vec<String> = serde_json::from_str::<Value>(&body).unwrap()["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect();
    assert!(tools.contains(&"search_events".to_owned()));
    assert!(!tools.contains(&"migrate_logs".to_owned()), "{tools:?}");
    let notification = json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string();
    assert_eq!(
        https(ip, port, "POST", "/mcp", Some(&secret), &notification).0,
        202
    );

    // The stdio bridge of another machine, pinned to the certificate.
    let url = format!(
        "https://{}:{port}",
        if ip.is_ipv6() {
            format!("[{ip}]")
        } else {
            address.clone()
        }
    );
    let bridge = |pin: &str| {
        let mut child = fixture
            .command()
            .args(["mcp", "--url", &url, "--fingerprint", pin])
            .env("LATTICELOG_KEY", &secret)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        writeln!(input, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "bridge-test", "version": "1"}}})).unwrap();
        writeln!(
            input,
            "{}",
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
        )
        .unwrap();
        writeln!(
            input,
            "{}",
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "list_sources", "arguments": {}}})
        )
        .unwrap();
        drop(input);
        let output = child.wait_with_output().unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    let lines = bridge(&fingerprint);
    let replies: Vec<Value> = lines
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(replies.len(), 2, "{lines}");
    assert_eq!(replies[0]["result"]["serverInfo"]["name"], "latticelog");
    assert!(
        replies[1]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("orders")
    );
    let wrong = bridge(&"00".repeat(32));
    assert!(wrong.contains("not the pinned one"), "{wrong}");

    // A revoked key stops working at once; an empty allowlist closes the network again.
    fixture.ok(&["access", "keys", "revoke", "test-client"]);
    assert_eq!(
        https(ip, port, "GET", "/v1/namespaces", Some(&secret), "").0,
        401
    );
    fixture.ok(&["access", "allow", "remove", &address]);
    assert!(std::net::TcpStream::connect((ip, port)).is_err());
    assert_eq!(get(port, "/v1/namespaces", Some(&token), None).0, 200);
}
