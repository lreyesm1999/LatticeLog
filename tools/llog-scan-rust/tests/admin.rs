//! The administrative plane end to end, against a real server process over HTTP: namespaces and their lifecycle,
//! managed tokens and isolation between namespaces, quotas, legal hold, the operations engine (jobs, retries after a
//! restart), backups (incremental, verified, restored) and retention with archiving.
#![cfg(feature = "server-pilot")]

use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const ROOT: &str = "root-admin-secret";
const TEAM: &str = "team-admin-secret";
/// A `replicate` token of the tokens file: what a primary uses to reach its replica.
const REPLICATOR: &str = "replicator-secret";

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("latticelog-admin-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sha256(text: &str) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_latticelog-server"))
        .args(["hash-token", text])
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

struct Server {
    process: Child,
    stdin: Option<ChildStdin>,
    address: String,
    /// The server's standard error, printed when the test fails: the API hides storage errors behind a generic message.
    stderr: PathBuf,
}

/// A new file next to `root` for a server's standard error.
fn stderr_file(root: &Path) -> (PathBuf, Stdio) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = root.join(format!("server-{number}.stderr"));
    let file = fs::File::create(&path).unwrap();
    (path, Stdio::from(file))
}

impl Server {
    fn start(root: &Path) -> Self {
        Self::start_with(root, &[])
    }

    fn start_with(root: &Path, extra: &[&std::ffi::OsStr]) -> Self {
        Self::start_env(root, extra, &[])
    }

    fn start_env(root: &Path, extra: &[&std::ffi::OsStr], envs: &[(&str, String)]) -> Self {
        let tokens = root.join("tokens.json");
        if !tokens.exists() {
            let file = json!({"tokens": [
                {"id": "root", "sha256": sha256(ROOT), "scopes": ["read", "ingest", "admin"], "namespaces": ["*"]},
                {"id": "team", "sha256": sha256(TEAM), "scopes": ["read", "ingest", "admin"], "namespaces": ["acme/web/prod"]},
                {"id": "replicator", "sha256": sha256(REPLICATOR), "scopes": ["replicate"], "namespaces": ["*"]},
            ]});
            fs::write(&tokens, file.to_string()).unwrap();
        }
        let (stderr, stderr_to) = stderr_file(root);
        let mut process = Command::new(env!("CARGO_BIN_EXE_latticelog-server"))
            .arg("serve")
            .arg("--data")
            .arg(root.join("data"))
            .arg("--tokens")
            .arg(&tokens)
            .arg("--backup-dir")
            .arg(root.join("backups"))
            .arg("--archive-dir")
            .arg(root.join("archive"))
            .args(["--listen", "http://127.0.0.1:0", "--stdin-shutdown"])
            .args(extra)
            .envs(envs.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr_to)
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(process.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let address = line
            .trim()
            .strip_prefix("http://")
            .unwrap_or_else(|| panic!("the server did not start: {line:?}"))
            .trim_end_matches('/')
            .to_owned();
        let stdin = process.stdin.take();
        Self {
            process,
            stdin,
            address,
            stderr,
        }
    }

    /// A clean shutdown, which seals the active segments.
    fn stop(mut self) {
        drop(self.stdin.take());
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(30) {
            if self.process.try_wait().unwrap().is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("the server did not stop");
    }

    fn call(&self, method: &str, path: &str, token: &str, body: Option<Value>) -> (u16, Value) {
        let body = body.map(|b| b.to_string()).unwrap_or_default();
        let (status, text) = self.raw(method, path, token, "application/json", body.as_bytes());
        (
            status,
            serde_json::from_str(&text).unwrap_or_else(|_| json!({"raw": text})),
        )
    }

    fn raw(&self, method: &str, path: &str, token: &str, kind: &str, body: &[u8]) -> (u16, String) {
        self.request(method, path, token, kind, body, &[])
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        token: &str,
        kind: &str,
        body: &[u8],
        extra: &[(&str, &str)],
    ) -> (u16, String) {
        http(&self.address, method, path, token, kind, body, extra).expect("the server answers")
    }

    /// Stops the process at once, as a crash or a power cut would.
    fn kill(mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }

    fn ok(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (status, value) = self.call(method, path, ROOT, body);
        assert_eq!(status, 200, "{method} {path}: {value}");
        value
    }

    /// Sends `count` records from `producer` starting at `first`; returns the status and response text.
    fn ingest(&self, token: &str, ns: &str, producer: u8, first: u64, count: u64) -> (u16, String) {
        self.ingest_ack(token, ns, producer, first, count, "fsync")
    }

    fn ingest_ack(
        &self,
        token: &str,
        ns: &str,
        producer: u8,
        first: u64,
        count: u64,
        ack: &str,
    ) -> (u16, String) {
        send_batch(&self.address, token, ns, producer, first, count, ack)
            .expect("the server answers")
    }
}

/// One HTTP/1.1 request; `None` when the connection fails (a stopped server).
fn http(
    address: &str,
    method: &str,
    path: &str,
    token: &str,
    kind: &str,
    body: &[u8],
    extra: &[(&str, &str)],
) -> Option<(u16, String)> {
    let mut stream = TcpStream::connect(address).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\
         Content-Type: {kind}\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (name, value) in extra {
        head += &format!("{name}: {value}\r\n");
    }
    head += "\r\n";
    stream.write_all(head.as_bytes()).ok()?;
    // A server may answer and close before reading a body it refuses (403, 409). Some systems (macOS) then reset the
    // connection: the write can fail and the read can end in an error after the answer has arrived. Keep what came.
    let _ = stream.write_all(body);
    let mut reply = Vec::new();
    let mut buffer = [0; 8192];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => reply.extend_from_slice(&buffer[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) if !reply.is_empty() => break,
            Err(_) => return None,
        }
    }
    let reply = String::from_utf8_lossy(&reply).into_owned();
    let status = reply.split(' ').nth(1)?.parse().ok()?;
    let (_, text) = reply.split_once("\r\n\r\n")?;
    Some((status, text.to_owned()))
}

/// Sends `count` records from `producer` starting at `first` with the acknowledgement mode `ack`.
fn send_batch(
    address: &str,
    token: &str,
    ns: &str,
    producer: u8,
    first: u64,
    count: u64,
    ack: &str,
) -> Option<(u16, String)> {
    {
        let mut body =
            String::from("{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n");
        for seq in first..first + count {
            // Incompressible enough for a storage quota to fill up within the test.
            let noise: String = (0..8u64)
                .map(|i| {
                    format!(
                        "{:016x}",
                        (seq * 8 + i + u64::from(producer)).wrapping_mul(0x9e37_79b9_7f4a_7c15)
                    )
                })
                .collect();
            body += &format!(
                "{{\"type\":\"record\",\"seq\":\"{seq}\",\"time\":\"2026-01-01T00:00:00Z\",\"severity_number\":9,\
                 \"service\":\"checkout\",\"event\":\"order.placed\",\"body\":\"order {seq} {noise}\"}}\n"
            );
        }
        let mut out = b"LLIB\x01\x01\x00\x00".to_vec();
        out.extend([producer; 16]);
        out.extend(first.to_le_bytes());
        out.extend((first + count - 1).to_le_bytes());
        out.extend((count as u32).to_le_bytes());
        out.extend(crc32fast::hash(body.as_bytes()).to_le_bytes());
        out.extend(body.as_bytes());
        http(
            address,
            "POST",
            "/v1/ingest",
            token,
            "application/vnd.latticelog.batch",
            &out,
            &[("LatticeLog-Namespace", ns), ("LatticeLog-Ack", ack)],
        )
    }
}

impl Server {
    fn records(&self, ns: &str) -> u64 {
        self.ok("GET", &format!("/v1/admin/namespace?ns={ns}"), None)["usage"]["records"]
            .as_u64()
            .unwrap()
    }

    /// Runs a job now and waits for the run to finish; returns its history entry.
    fn run_job(&self, id: &str) -> Value {
        let before = self.ok("GET", &format!("/v1/admin/runs?job={id}&limit=1000"), None)["runs"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|run| run["state"] != "started")
            .count();
        self.ok("POST", &format!("/v1/admin/jobs/{id}/run"), None);
        let started = Instant::now();
        loop {
            let runs = self.ok("GET", &format!("/v1/admin/runs?job={id}&limit=1000"), None);
            let finished: Vec<&Value> = runs["runs"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|run| run["state"] != "started")
                .collect();
            if finished.len() > before {
                return finished[0].clone();
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "job {id} did not finish: {runs}"
            );
            thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        if thread::panicking() {
            let text = fs::read_to_string(&self.stderr).unwrap_or_default();
            eprintln!("--- server {} stderr ---\n{text}--- end ---", self.address);
        }
    }
}

#[test]
fn tokens_are_scoped_hashed_and_cannot_escalate() {
    let dir = Dir::new("tokens");
    let server = Server::start(&dir.0);
    // A restricted administrator cannot create namespaces, tokens or jobs outside its namespaces.
    let (status, _) = server.call(
        "POST",
        "/v1/admin/namespaces",
        TEAM,
        Some(json!({"name": "other/app/prod"})),
    );
    assert_eq!(status, 403);
    let (status, created) = server.call(
        "POST",
        "/v1/admin/namespaces",
        TEAM,
        Some(json!({"name": "acme/web/prod", "description": "storefront"})),
    );
    assert_eq!(status, 200, "{created}");
    assert_eq!(created["organization"], "acme");
    assert_eq!(created["environment"], "prod");
    for (namespaces, scopes) in [
        (json!(["*"]), json!(["ingest"])),
        (json!(["other/app/prod"]), json!(["ingest"])),
    ] {
        let (status, body) = server.call(
            "POST",
            "/v1/admin/tokens",
            TEAM,
            Some(json!({"scopes": scopes, "namespaces": namespaces})),
        );
        assert_eq!(status, 403, "{body}");
    }
    let (status, _) = server.call(
        "POST",
        "/v1/admin/jobs",
        TEAM,
        Some(json!({"kind": "verify", "namespace": "other/app/prod"})),
    );
    assert_eq!(status, 403);
    let (status, _) = server.call(
        "PUT",
        "/v1/admin/settings",
        TEAM,
        Some(json!({"require_explicit_namespaces": true})),
    );
    assert_eq!(status, 403, "settings are server-wide");

    // An ingest-only token for one namespace and one producer.
    let (status, issued) = server.call(
        "POST",
        "/v1/admin/tokens",
        TEAM,
        Some(json!({"scopes": ["ingest"], "namespaces": ["acme/web/prod"], "description": "checkout pods"})),
    );
    assert_eq!(status, 200, "{issued}");
    let secret = issued["token"].as_str().unwrap().to_owned();
    assert!(secret.starts_with("llog_") && secret.len() > 40);
    let id = issued["id"].as_str().unwrap().to_owned();
    assert_eq!(server.ingest(&secret, "acme/web/prod", 1, 1, 5).0, 200);
    let (status, text) = server.ingest(&secret, "other/app/prod", 1, 1, 5);
    assert_eq!(status, 403, "{text}");
    let (status, _) = server.call("GET", "/v1/admin/tokens", &secret, None);
    assert_eq!(status, 403, "an ingest token is not an administrator");

    // The secret is shown once; listings, the control file and the audit log only know its hash or nothing.
    let (_, listing) = server.raw("GET", "/v1/admin/tokens", ROOT, "application/json", b"");
    assert!(
        !listing.contains(&secret) && !listing.contains("sha256"),
        "{listing}"
    );
    let control = fs::read_to_string(dir.0.join("data/control.json")).unwrap();
    assert!(!control.contains(&secret));
    assert!(control.contains(&sha256(&secret)));
    let team_view = server.call("GET", "/v1/admin/tokens", TEAM, None).1;
    assert!(
        team_view["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["source"] == "managed"),
        "file tokens are for global administrators: {team_view}"
    );

    // Rotation: the new secret works, the old one stops at once (no grace given).
    let (status, rotated) = server.call(
        "POST",
        &format!("/v1/admin/tokens/{id}/rotate"),
        TEAM,
        Some(json!({})),
    );
    assert_eq!(status, 200, "{rotated}");
    let renewed = rotated["token"].as_str().unwrap().to_owned();
    assert_eq!(server.ingest(&renewed, "acme/web/prod", 1, 6, 5).0, 200);
    assert_eq!(server.ingest(&secret, "acme/web/prod", 1, 11, 5).0, 401);
    // Revocation.
    let renewed_id = rotated["id"].as_str().unwrap();
    assert_eq!(
        server
            .call(
                "POST",
                &format!("/v1/admin/tokens/{renewed_id}/revoke"),
                TEAM,
                None
            )
            .0,
        200
    );
    assert_eq!(server.ingest(&renewed, "acme/web/prod", 1, 11, 5).0, 401);
    // File tokens are changed in their file, not through the API.
    assert_eq!(
        server
            .call("POST", "/v1/admin/tokens/team/revoke", ROOT, None)
            .0,
        409
    );

    // Expiration.
    let (_, short) = server.call(
        "POST",
        "/v1/admin/tokens",
        ROOT,
        Some(json!({"scopes": ["read"], "namespaces": ["acme/web/prod"], "expires_in": "1s"})),
    );
    let short = short["token"].as_str().unwrap().to_owned();
    assert_eq!(server.call("GET", "/v1/whoami", &short, None).0, 200);
    thread::sleep(Duration::from_millis(1300));
    assert_eq!(server.call("GET", "/v1/whoami", &short, None).0, 401);

    // Managed tokens survive a restart.
    server.stop();
    let server = Server::start(&dir.0);
    let (status, _) = server.call("GET", "/v1/whoami", &short, None);
    assert_eq!(status, 401);
    assert_eq!(server.ingest(&renewed, "acme/web/prod", 1, 11, 5).0, 401);

    // The audit log names each action and actor, never a secret.
    let (_, audit) = server.raw(
        "GET",
        "/v1/admin/audit?limit=500",
        ROOT,
        "application/json",
        b"",
    );
    for action in [
        "namespace.create",
        "token.create",
        "token.rotate",
        "token.revoke",
    ] {
        assert!(audit.contains(action), "{action} missing: {audit}");
    }
    assert!(!audit.contains(&secret) && !audit.contains(&renewed));
    // A restricted administrator sees only actions on its namespaces.
    let team_audit = server
        .call("GET", "/v1/admin/audit?limit=500", TEAM, None)
        .1;
    assert!(
        team_audit["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["namespace"] == "acme/web/prod"),
        "{team_audit}"
    );
}

#[test]
fn namespaces_can_be_disabled_deleted_recovered_and_purged() {
    let dir = Dir::new("lifecycle");
    let server = Server::start(&dir.0);
    assert_eq!(server.ingest(ROOT, "acme/api/dev", 1, 1, 10).0, 200);
    server.ok("POST", "/v1/admin/namespace/disable?ns=acme/api/dev", None);
    let (status, text) = server.ingest(ROOT, "acme/api/dev", 1, 11, 10);
    assert_eq!(status, 403, "{text}");
    assert!(text.contains("namespace_disabled"));
    assert_eq!(
        server.records("acme/api/dev"),
        10,
        "a disabled namespace stays readable"
    );
    server.ok("POST", "/v1/admin/namespace/enable?ns=acme/api/dev", None);
    assert_eq!(server.ingest(ROOT, "acme/api/dev", 1, 11, 10).0, 200);

    // Legal hold blocks deletion, retention and erasure.
    server.ok(
        "PATCH",
        "/v1/admin/namespace?ns=acme/api/dev",
        Some(json!({"legal_hold": true})),
    );
    assert_eq!(
        server
            .call(
                "POST",
                "/v1/admin/namespace/delete?ns=acme/api/dev&confirm=acme/api/dev",
                ROOT,
                None
            )
            .0,
        409
    );
    assert_eq!(
        server
            .call(
                "POST",
                "/v1/admin/retention?ns=acme/api/dev&max_age=1s",
                ROOT,
                None
            )
            .0,
        409
    );
    assert_eq!(
        server
            .call(
                "POST",
                "/v1/admin/erase?ns=acme/api/dev&where=event%20%3D%20%22order.placed%22",
                ROOT,
                None
            )
            .0,
        409
    );
    server.ok(
        "PATCH",
        "/v1/admin/namespace?ns=acme/api/dev",
        Some(json!({"legal_hold": false})),
    );

    // Deletion needs the name repeated, keeps a copy in the trash and refuses ingestion.
    assert_eq!(
        server
            .call(
                "POST",
                "/v1/admin/namespace/delete?ns=acme/api/dev",
                ROOT,
                None
            )
            .0,
        428
    );
    let deleted = server.ok(
        "POST",
        "/v1/admin/namespace/delete?ns=acme/api/dev&confirm=acme/api/dev",
        None,
    );
    assert_eq!(deleted["state"], "deleted");
    assert_eq!(server.ingest(ROOT, "acme/api/dev", 1, 21, 10).0, 410);
    let listed = server.ok("GET", "/v1/namespaces", None);
    assert!(!listed.to_string().contains("acme/api/dev"), "{listed}");
    server.ok("POST", "/v1/admin/namespace/recover?ns=acme/api/dev", None);
    assert_eq!(
        server.records("acme/api/dev"),
        20,
        "recovered with every record"
    );
    let (status, text) = server.ingest(ROOT, "acme/api/dev", 1, 21, 10);
    assert_eq!(status, 200, "{text}");
    assert_eq!(server.records("acme/api/dev"), 30);

    // Purge removes it for good.
    server.ok(
        "POST",
        "/v1/admin/namespace/delete?ns=acme/api/dev&confirm=acme/api/dev",
        None,
    );
    assert_eq!(
        server
            .call(
                "POST",
                "/v1/admin/namespace/purge?ns=acme/api/dev&confirm=wrong",
                ROOT,
                None
            )
            .0,
        428
    );
    server.ok(
        "POST",
        "/v1/admin/namespace/purge?ns=acme/api/dev&confirm=acme/api/dev",
        None,
    );
    assert_eq!(fs::read_dir(dir.0.join("data/trash")).unwrap().count(), 0);
    assert_eq!(
        server
            .call("GET", "/v1/admin/namespace?ns=acme/api/dev", ROOT, None)
            .0,
        404
    );

    // Explicit namespaces only, and quotas.
    let mut settings = server.ok("GET", "/v1/admin/settings", None);
    settings["require_explicit_namespaces"] = json!(true);
    server.ok("PUT", "/v1/admin/settings", Some(settings));
    assert_eq!(server.ingest(ROOT, "unplanned", 1, 1, 5).0, 404);
    server.ok(
        "POST",
        "/v1/admin/namespaces",
        Some(json!({"name": "limited", "quota": {"records_per_second": 5}})),
    );
    assert_eq!(
        server.ingest(ROOT, "limited", 1, 1, 10).0,
        200,
        "the burst is twice the rate"
    );
    assert_eq!(server.ingest(ROOT, "limited", 1, 11, 10).0, 429);
    server.ok(
        "PATCH",
        "/v1/admin/namespace?ns=limited",
        Some(json!({"quota": {"max_mb": 1}})),
    );
    let mut first = 11;
    let started = Instant::now();
    let refused = loop {
        let (status, text) = server.ingest(ROOT, "limited", 1, first, 400);
        if status == 507 {
            break text;
        }
        assert_eq!(status, 200, "{text}");
        first += 400;
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the storage quota never applied"
        );
        thread::sleep(Duration::from_millis(200));
    };
    assert!(refused.contains("quota_exceeded"));
    let overview = server.ok("GET", "/v1/admin/overview", None);
    assert!(
        overview["alerts"].to_string().contains("quota_exceeded"),
        "{overview}"
    );
}

#[test]
fn jobs_back_up_restore_and_survive_restarts() {
    let dir = Dir::new("jobs");
    let server = Server::start(&dir.0);
    assert_eq!(server.ingest(ROOT, "shop", 1, 1, 50).0, 200);
    // Invalid schedules are refused.
    let (status, _) = server.call(
        "POST",
        "/v1/admin/jobs",
        ROOT,
        Some(json!({"kind": "backup", "namespace": "shop", "cron": "61 * * * *"})),
    );
    assert_eq!(status, 400);
    let job = server.ok(
        "POST",
        "/v1/admin/jobs",
        Some(json!({"kind": "backup", "namespace": "shop", "options": {"keep": 2}})),
    );
    let job = job["id"].as_str().unwrap().to_owned();
    let first = server.run_job(&job);
    assert_eq!(first["state"], "succeeded", "{first}");
    // A clean restart seals the active segment; later backups reuse it instead of copying it again.
    server.stop();
    let server = Server::start(&dir.0);
    assert_eq!(server.ingest(ROOT, "shop", 1, 51, 50).0, 200);
    assert_eq!(server.run_job(&job)["state"], "succeeded");
    let third = server.run_job(&job);
    let result = &third["result"]["namespaces"][0];
    assert!(result["reused_bytes"].as_u64().unwrap() > 0, "{third}");
    assert!(result["written_bytes"].as_u64().unwrap() < result["bytes"].as_u64().unwrap());
    let listed = server.ok("GET", "/v1/admin/backups?ns=shop", None);
    let backups = listed["backups"].as_array().unwrap();
    assert_eq!(backups.len(), 2, "keep 2: {listed}");
    let newest = backups[0]["backup"].as_str().unwrap().to_owned();
    let older = backups[1]["backup"].as_str().unwrap().to_owned();
    assert_eq!(backups[0]["records"], 100);
    let checked = server.ok(
        "POST",
        &format!("/v1/admin/backups/verify?ns=shop&backup={newest}"),
        None,
    );
    assert_eq!(checked["ok"], true, "{checked}");

    // Removing the older backup does not affect the newer one, even with shared (hard-linked) segments.
    fs::remove_dir_all(dir.0.join("backups/shop").join(&older)).unwrap();
    assert_eq!(
        server.ok(
            "POST",
            &format!("/v1/admin/backups/verify?ns=shop&backup={newest}"),
            None
        )["ok"],
        true
    );

    // A restore drill and a restore under another name.
    let drill = server.ok(
        "POST",
        "/v1/admin/jobs",
        Some(json!({"kind": "restore_test", "namespace": "shop"})),
    );
    let drill = server.run_job(drill["id"].as_str().unwrap());
    assert_eq!(drill["state"], "succeeded", "{drill}");
    assert_eq!(drill["result"]["namespaces"][0]["records"], 100);
    assert!(
        drill["result"]["namespaces"][0]["restore_seconds"]
            .as_f64()
            .is_some()
    );
    assert_eq!(
        server
            .call(
                "POST",
                &format!("/v1/admin/namespace/restore?ns=shop&backup={newest}&confirm=shop"),
                ROOT,
                None
            )
            .0,
        409,
        "never over an existing namespace"
    );
    let restored = server.ok(
        "POST",
        &format!(
            "/v1/admin/namespace/restore?ns=shop-copy&from=shop&backup={newest}&confirm=shop-copy"
        ),
        None,
    );
    assert_eq!(restored["records"], 100);
    assert_eq!(server.records("shop-copy"), 100);

    // A damaged backup is reported. The newest backup's unsealed copy is its own file, not shared.
    let manifest: Value = serde_json::from_str(
        &fs::read_to_string(dir.0.join("backups/shop").join(&newest).join("BACKUP.json")).unwrap(),
    )
    .unwrap();
    let own = manifest["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["reused"] == false)
        .unwrap();
    let damaged = dir
        .0
        .join("backups/shop")
        .join(&newest)
        .join("segments")
        .join(own["file"].as_str().unwrap());
    let mut bytes = fs::read(&damaged).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xff;
    fs::write(&damaged, bytes).unwrap();
    let checked = server.ok(
        "POST",
        &format!("/v1/admin/backups/verify?ns=shop&backup={newest}"),
        None,
    );
    assert_eq!(checked["ok"], false, "{checked}");
    let verify = server.ok(
        "POST",
        "/v1/admin/jobs",
        Some(json!({"kind": "verify_backups", "namespace": "shop", "max_retries": 0})),
    );
    let verify = verify["id"].as_str().unwrap().to_owned();
    assert_eq!(server.run_job(&verify)["state"], "failed");
    let overview = server.ok("GET", "/v1/admin/overview", None);
    assert!(
        overview["alerts"].to_string().contains("job_failed"),
        "{overview}"
    );

    // A run cut short by a stop is recorded as interrupted and retried on the next start.
    server.stop();
    let path = dir.0.join("data/control.json");
    let mut control: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    control["jobs"][&job]["status"]["running"] = json!("crashed-run");
    fs::write(&path, control.to_string()).unwrap();
    let server = Server::start(&dir.0);
    let started = Instant::now();
    loop {
        let runs = server.ok("GET", &format!("/v1/admin/runs?job={job}&limit=20"), None);
        let runs = runs["runs"].as_array().unwrap();
        let interrupted = runs
            .iter()
            .position(|r| r["state"] == "interrupted" && r["run"] == "crashed-run");
        let retried = runs.iter().position(|r| r["state"] == "succeeded");
        if let (Some(interrupted), Some(retried)) = (interrupted, retried)
            && retried < interrupted
        {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "no retry after the interrupted run: {runs:?}"
        );
        thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn retention_policies_archive_before_deleting() {
    let dir = Dir::new("retention");
    let server = Server::start(&dir.0);
    assert_eq!(server.ingest(ROOT, "billing", 1, 1, 40).0, 200);
    server.stop();
    let server = Server::start(&dir.0);
    assert_eq!(server.ingest(ROOT, "billing", 1, 41, 10).0, 200);
    // Records are dated 2026-01-01: a 30-day policy covers the sealed segment; the active one is never removed.
    server.ok(
        "PATCH",
        "/v1/admin/namespace?ns=billing",
        Some(json!({"retention": {"max_age": "30d", "archive": true}})),
    );
    let preview = server.ok("POST", "/v1/admin/retention?ns=billing&dry_run=true", None);
    assert_eq!(preview["records"], 40, "{preview}");
    assert_eq!(server.records("billing"), 50, "a dry run deletes nothing");
    let job = server.ok(
        "POST",
        "/v1/admin/jobs",
        Some(json!({"kind": "retention", "namespace": "*", "every": "1d"})),
    );
    assert!(job["status"]["next_due"].is_string(), "{job}");
    let run = server.run_job(job["id"].as_str().unwrap());
    assert_eq!(run["state"], "succeeded", "{run}");
    let result = &run["result"]["namespaces"][0];
    assert_eq!(result["records"], 40, "{run}");
    assert_eq!(result["archived"], 1);
    assert_eq!(server.records("billing"), 10);
    let archive = dir.0.join("archive/billing");
    let log = fs::read_to_string(archive.join("ARCHIVE.jsonl")).unwrap();
    assert_eq!(log.lines().count(), 1);
    let file = archive.join("segments").join(
        serde_json::from_str::<Value>(log.lines().next().unwrap()).unwrap()["file"]
            .as_str()
            .unwrap(),
    );
    let verified = Command::new(env!("CARGO_BIN_EXE_latticelog"))
        .arg("verify")
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        verified.status.success(),
        "the archived segment reads back: {verified:?}"
    );

    // A legal hold makes the scheduled job skip the namespace instead of failing.
    server.ok(
        "PATCH",
        "/v1/admin/namespace?ns=billing",
        Some(json!({"legal_hold": true, "retention": {"max_age": "1s"}})),
    );
    let run = server.run_job(job["id"].as_str().unwrap());
    assert_eq!(run["state"], "succeeded", "{run}");
    assert!(
        run["result"]["namespaces"][0]["skipped"].is_string(),
        "{run}"
    );
    assert_eq!(server.records("billing"), 10);

    // The CLI reaches the same API with the token from the environment.
    let output = Command::new(env!("CARGO_BIN_EXE_latticelog-server"))
        .args(["admin", "namespaces", "show", "billing", "--server"])
        .arg(format!("http://{}", server.address))
        .env("LATTICELOG_ADMIN_TOKEN", ROOT)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let shown: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(shown["legal_hold"], true);
}

/// Runs `latticelog-server` with `args`; returns whether it succeeded, its standard output as JSON and its stderr.
#[cfg(feature = "encryption")]
fn server_command(args: &[&std::ffi::OsStr]) -> (bool, Value, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_latticelog-server"))
        .args(args)
        .env_remove("LATTICELOG_ENCRYPTION_KEY_FILE")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    (
        output.status.success(),
        serde_json::from_str(&text).unwrap_or(Value::Null),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[cfg(feature = "encryption")]
#[test]
fn backups_and_archives_are_encrypted_and_survive_key_rotation() {
    use std::ffi::OsStr;
    let dir = Dir::new("encrypted");
    let key = dir.0.join("backup.key");
    let (ok, created, _) = server_command(&[OsStr::new("keygen"), key.as_os_str()]);
    assert!(ok, "{created}");
    let first_key = created["key_id"].as_str().unwrap().to_owned();
    let with_key = [OsStr::new("--encryption-key-file"), key.as_os_str()];
    let server = Server::start_with(&dir.0, &with_key);
    assert_eq!(
        server.ok("GET", "/v1/admin/overview", None)["storage"]["encryption"]["key_id"],
        first_key.as_str()
    );
    assert_eq!(server.ingest(ROOT, "shop", 1, 1, 50).0, 200);
    let job = server.ok(
        "POST",
        "/v1/admin/jobs",
        Some(json!({"kind": "backup", "namespace": "shop"})),
    );
    let job = job["id"].as_str().unwrap().to_owned();
    assert_eq!(server.run_job(&job)["state"], "succeeded");
    server.stop();
    let server = Server::start_with(&dir.0, &with_key);
    assert_eq!(server.ingest(ROOT, "shop", 1, 51, 50).0, 200);
    assert_eq!(server.run_job(&job)["state"], "succeeded");
    let run = server.run_job(&job);
    let result = &run["result"]["namespaces"][0];
    assert_eq!(result["encrypted"], true, "{run}");
    assert_eq!(result["key_id"], first_key.as_str());
    assert!(
        result["reused_bytes"].as_u64().unwrap() > 0,
        "sealed segments are reused: {run}"
    );
    let newest = result["backup"].as_str().unwrap().to_owned();
    let backup = dir.0.join("backups/shop").join(&newest);

    // Nothing but the manifest is readable: every other file is an encrypted LatticeLog file.
    let mut files = vec![backup.join("STORE.json.enc")];
    for entry in fs::read_dir(backup.join("segments")).unwrap() {
        files.push(entry.unwrap().path());
    }
    assert!(!backup.join("STORE.json").exists());
    for file in &files {
        let name = file.file_name().unwrap().to_string_lossy();
        assert!(name.ends_with(".enc"), "{name}");
        assert_eq!(
            &fs::read(file).unwrap()[..8],
            b"LLENC\x00\x01\x00",
            "{name}"
        );
    }
    let manifest = fs::read_to_string(backup.join("BACKUP.json")).unwrap();
    assert!(
        !manifest.contains("order"),
        "the manifest holds no log data"
    );

    // Verified by decrypting it; offline without the key only the hashes can be checked.
    let checked = server.ok(
        "POST",
        &format!("/v1/admin/backups/verify?ns=shop&backup={newest}"),
        None,
    );
    assert_eq!(checked["ok"], true, "{checked}");
    assert_eq!(checked["contents_checked"], true);
    assert_eq!(checked["records"], 100);
    let (ok, offline, _) = server_command(&[OsStr::new("verify-backup"), backup.as_os_str()]);
    assert!(ok, "{offline}");
    assert_eq!(offline["contents_checked"], false);
    let (ok, offline, _) = server_command(&[
        OsStr::new("verify-backup"),
        backup.as_os_str(),
        OsStr::new("--key-file"),
        key.as_os_str(),
    ]);
    assert!(ok && offline["contents_checked"] == true, "{offline}");

    // Restores decrypt; without the key they are refused.
    let restored = server.ok(
        "POST",
        &format!(
            "/v1/admin/namespace/restore?ns=shop-copy&from=shop&backup={newest}&confirm=shop-copy"
        ),
        None,
    );
    assert_eq!(restored["records"], 100, "{restored}");
    assert_eq!(server.records("shop-copy"), 100);
    let offline_data = dir.0.join("offline");
    let ns = OsStr::new("shop");
    let restore = |key: Option<&Path>| {
        let mut args = vec![
            OsStr::new("restore"),
            OsStr::new("--backup"),
            backup.as_os_str(),
            OsStr::new("--data"),
            offline_data.as_os_str(),
            OsStr::new("--ns"),
            ns,
        ];
        if let Some(key) = key {
            args.extend([OsStr::new("--key-file"), key.as_os_str()]);
        }
        server_command(&args)
    };
    let (ok, _, error) = restore(None);
    assert!(!ok && error.contains("encryption_key_missing"), "{error}");
    let (ok, done, error) = restore(Some(&key));
    assert!(ok && done["records"] == 100, "{done} {error}");

    // Rotation: new backups use the new key and copy everything again; older ones stay readable.
    server.stop();
    let (ok, rotated, _) = server_command(&[
        OsStr::new("keygen"),
        key.as_os_str(),
        OsStr::new("--rotate"),
    ]);
    assert!(ok, "{rotated}");
    let second_key = rotated["key_id"].as_str().unwrap().to_owned();
    assert_ne!(second_key, first_key);
    let server = Server::start_with(&dir.0, &with_key);
    let run = server.run_job(&job);
    let result = &run["result"]["namespaces"][0];
    assert_eq!(result["key_id"], second_key.as_str(), "{run}");
    assert_eq!(
        result["reused_bytes"], 0,
        "segments under the old key are not reused"
    );
    let old = server.ok(
        "POST",
        &format!("/v1/admin/backups/verify?ns=shop&backup={newest}"),
        None,
    );
    assert!(
        old["ok"] == true && old["contents_checked"] == true,
        "{old}"
    );

    // Archives made by retention are encrypted too, and decrypt to a segment that reads back.
    server.ok(
        "PATCH",
        "/v1/admin/namespace?ns=shop",
        Some(json!({"retention": {"max_age": "30d", "archive": true}})),
    );
    let applied = server.ok("POST", "/v1/admin/retention?ns=shop", None);
    assert!(applied["records"].as_u64().unwrap() > 0, "{applied}");
    let archive = dir.0.join("archive/shop");
    assert!(archive.join("STORE.json.enc").exists() && !archive.join("STORE.json").exists());
    let log = fs::read_to_string(archive.join("ARCHIVE.jsonl")).unwrap();
    let line: Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
    assert_eq!(line["key_id"], second_key.as_str(), "{line}");
    let sealed = archive
        .join("segments")
        .join(line["file"].as_str().unwrap());
    let plain = dir.0.join("archived.llog");
    let (ok, digest, error) = server_command(&[
        OsStr::new("decrypt"),
        OsStr::new("--key-file"),
        key.as_os_str(),
        sealed.as_os_str(),
        plain.as_os_str(),
    ]);
    assert!(
        ok && digest["sha256"] == line["plain_sha256"],
        "{digest} {error}"
    );
    let verified = Command::new(env!("CARGO_BIN_EXE_latticelog"))
        .arg("verify")
        .arg(&plain)
        .output()
        .unwrap();
    assert!(verified.status.success(), "{verified:?}");

    // Tampering is detected even when the manifest is rewritten to match the damaged file.
    let manifest_path = backup.join("BACKUP.json");
    let mut manifest: Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    let entry = manifest["segments"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["reused"] == false)
        .unwrap();
    let damaged = backup
        .join("segments")
        .join(format!("{}.enc", entry["file"].as_str().unwrap()));
    let mut bytes = fs::read(&damaged).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x01;
    fs::write(&damaged, &bytes).unwrap();
    let hash = {
        use sha2::{Digest, Sha256};
        Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    entry["sha256"] = json!(hash);
    fs::write(&manifest_path, manifest.to_string()).unwrap();
    let checked = server.ok(
        "POST",
        &format!("/v1/admin/backups/verify?ns=shop&backup={newest}"),
        None,
    );
    assert_eq!(checked["ok"], false, "{checked}");
    assert!(
        checked["issues"]
            .to_string()
            .contains("authentication failed"),
        "{checked}"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Remote backups on S3-compatible storage. These run only with `LATTICELOG_TEST_S3` (the S3 endpoint),
// `LATTICELOG_TEST_S3_FILER` (a SeaweedFS filer on the same storage, used to damage objects behind the server's
// back), `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`; see `tests/s3/README.md`.

struct S3Lab {
    endpoint: String,
    filer: String,
    access_key: String,
    secret_key: String,
    bucket: &'static str,
    prefix: String,
}

impl S3Lab {
    fn from_env(name: &str) -> Option<Self> {
        let var = |key: &str| std::env::var(key).ok().filter(|value| !value.is_empty());
        let Some(endpoint) = var("LATTICELOG_TEST_S3") else {
            eprintln!("skipped: LATTICELOG_TEST_S3 is not set");
            return None;
        };
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        Some(Self {
            endpoint,
            filer: var("LATTICELOG_TEST_S3_FILER").expect("LATTICELOG_TEST_S3_FILER"),
            access_key: var("AWS_ACCESS_KEY_ID").expect("AWS_ACCESS_KEY_ID"),
            secret_key: var("AWS_SECRET_ACCESS_KEY").expect("AWS_SECRET_ACCESS_KEY"),
            bucket: "latticelog-tests",
            prefix: format!("{name}-{}-{nanos}", std::process::id()),
        })
    }

    fn target(&self) -> String {
        format!("s3://{}/{}", self.bucket, self.prefix)
    }

    /// The environment that points the server at the lab, with `secret` as the secret key.
    fn env(&self, secret: &str) -> Vec<(&'static str, String)> {
        vec![
            ("LATTICELOG_S3_ENDPOINT", self.endpoint.clone()),
            ("LATTICELOG_S3_REGION", "us-east-1".into()),
            ("AWS_ACCESS_KEY_ID", self.access_key.clone()),
            ("AWS_SECRET_ACCESS_KEY", secret.into()),
            ("LATTICELOG_S3_SWEEP_GRACE", "1s".into()),
        ]
    }

    /// Runs `latticelog-server` with the lab's environment.
    fn command(&self, args: &[&std::ffi::OsStr]) -> (bool, Value, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_latticelog-server"))
            .args(args)
            .envs(self.env(&self.secret_key))
            .env_remove("LATTICELOG_ENCRYPTION_KEY_FILE")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        (
            output.status.success(),
            serde_json::from_str(&text).unwrap_or(Value::Null),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    /// A request to the filer for `key` under the lab's prefix; returns the status and body.
    fn filer(&self, method: &str, key: &str, body: &[u8]) -> (u16, Vec<u8>) {
        let host = self
            .filer
            .trim_start_matches("http://")
            .trim_end_matches('/');
        let mut stream = TcpStream::connect(host).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let head = format!(
            "{method} /buckets/{}/{}/{key} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
            self.bucket,
            self.prefix,
            body.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body).unwrap();
        let mut reply = Vec::new();
        stream.read_to_end(&mut reply).unwrap();
        let split = reply
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .unwrap();
        let head = String::from_utf8_lossy(&reply[..split]).into_owned();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        let mut body = reply[split + 4..].to_vec();
        if head
            .to_ascii_lowercase()
            .contains("transfer-encoding: chunked")
        {
            body = unchunk(&body);
        }
        (status, body)
    }
}

fn unchunk(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let line = data.windows(2).position(|w| w == b"\r\n").unwrap();
        let size =
            usize::from_str_radix(std::str::from_utf8(&data[..line]).unwrap().trim(), 16).unwrap();
        if size == 0 {
            return out;
        }
        out.extend(&data[line + 2..line + 2 + size]);
        data = &data[line + 4 + size..];
    }
}

#[test]
fn backups_are_copied_to_s3_restored_from_it_and_repaired() {
    use std::ffi::OsStr;
    let Some(lab) = S3Lab::from_env("backups") else {
        return;
    };
    let target = lab.target();
    let (ok, checked, error) = lab.command(&[
        OsStr::new("remote"),
        OsStr::new("check"),
        OsStr::new("--create-bucket"),
        OsStr::new("--remote-backup"),
        OsStr::new(&target),
    ]);
    assert!(ok && checked["ok"] == true, "{checked} {error}");

    let dir = Dir::new("remote");
    let remote = [OsStr::new("--remote-backup"), OsStr::new(&target)];
    let good = lab.env(&lab.secret_key);
    let ns = "acme/shop";
    let stored = "acme~shop";
    let server = Server::start_env(&dir.0, &remote, &good);
    assert_eq!(
        server.ok("GET", "/v1/admin/overview", None)["storage"]["remote"]["target"],
        target.as_str()
    );
    assert_eq!(server.ingest(ROOT, ns, 1, 1, 50).0, 200);
    server.stop();
    let server = Server::start_env(&dir.0, &remote, &good);
    assert_eq!(server.ingest(ROOT, ns, 1, 51, 50).0, 200);
    let job = server.ok(
        "POST",
        "/v1/admin/jobs",
        Some(json!({"kind": "backup", "namespace": ns, "options": {"keep": 3}})),
    );
    let job = job["id"].as_str().unwrap().to_owned();

    // The first backup uploads everything; the second reuses the sealed segment already there.
    let run = server.run_job(&job);
    assert_eq!(run["state"], "succeeded", "{run}");
    let first = run["result"]["namespaces"][0].clone();
    let b1 = first["backup"].as_str().unwrap().to_owned();
    assert_eq!(first["remote"]["uploaded"], json!([b1]), "{run}");
    // The console sees the last upload and can check the target, without credentials anywhere.
    let last =
        server.ok("GET", "/v1/admin/overview", None)["storage"]["remote"]["last_upload"].clone();
    assert_eq!(last["ok"], true, "{last}");
    assert_eq!(last["backup"], b1.as_str());
    assert!(
        last["error"].is_null() && last["time"].is_string(),
        "{last}"
    );
    let checked = server.ok("POST", "/v1/admin/remote/check", None);
    assert_eq!(checked["ok"], true, "{checked}");
    assert_eq!(checked["target"], target.as_str());
    assert!(
        checked["location"].is_string()
            && checked["checked_at"].is_string()
            && checked["error"].is_null()
    );
    assert!(!checked.to_string().contains(&lab.secret_key));
    let (status, refused) = server.call("POST", "/v1/admin/remote/check", TEAM, None);
    assert_eq!(
        (status, refused["error"].as_str()),
        (403, Some("global_admin_required"))
    );
    assert!(first["remote"]["uploaded_bytes"].as_u64().unwrap() > 0);
    let run = server.run_job(&job);
    let second = run["result"]["namespaces"][0].clone();
    let b2 = second["backup"].as_str().unwrap().to_owned();
    assert_eq!(second["remote"]["uploaded"], json!([b2]), "{run}");
    assert!(
        second["remote"]["reused_bytes"].as_u64().unwrap() > 0,
        "the sealed segment is stored once: {run}"
    );
    let listed = server.ok("GET", &format!("/v1/admin/backups?ns={ns}"), None);
    let backups = listed["backups"].as_array().unwrap();
    assert_eq!(backups.len(), 2, "{listed}");
    assert!(
        backups
            .iter()
            .all(|b| b["local"] == true && b["remote"] == true),
        "{listed}"
    );
    let (ok, remote_list, error) = lab.command(&[
        OsStr::new("remote"),
        OsStr::new("list"),
        OsStr::new(ns),
        OsStr::new("--remote-backup"),
        OsStr::new(&target),
    ]);
    assert!(
        ok && remote_list["backups"] == json!([b1, b2]),
        "{remote_list} {error}"
    );

    // Verified remotely (sizes, then every SHA-256), restored from the remote through the API and offline, and
    // restore-tested from it.
    let verify = |server: &Server, name: &str, deep: bool| {
        server.ok(
            "POST",
            &format!("/v1/admin/backups/verify?ns={ns}&backup={name}&source=remote&deep={deep}"),
            None,
        )
    };
    let checked = verify(&server, &b2, true);
    assert!(
        checked["ok"] == true && checked["deep"] == true,
        "{checked}"
    );
    let output = Command::new(env!("CARGO_BIN_EXE_latticelog-server"))
        .args([
            "admin", "backups", "verify", ns, &b2, "--remote", "--deep", "--server",
        ])
        .arg(format!("http://{}", server.address))
        .env("LATTICELOG_ADMIN_TOKEN", ROOT)
        .output()
        .unwrap();
    let shown: Value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
    assert!(shown["ok"] == true && shown["deep"] == true, "{output:?}");
    let restored = server.ok(
        "POST",
        &format!(
            "/v1/admin/namespace/restore?ns=shop-copy&from={ns}&backup={b2}&confirm=shop-copy&source=remote"
        ),
        None,
    );
    assert_eq!(restored["records"], 100, "{restored}");
    assert_eq!(server.records("shop-copy"), 100);
    let offline = dir.0.join("offline");
    let (ok, done, error) = lab.command(&[
        OsStr::new("restore"),
        OsStr::new("--remote-backup"),
        OsStr::new(&target),
        OsStr::new("--backup"),
        OsStr::new(&b2),
        OsStr::new("--from"),
        OsStr::new(ns),
        OsStr::new("--data"),
        offline.as_os_str(),
        OsStr::new("--ns"),
        OsStr::new("recovered"),
    ]);
    assert!(ok && done["records"] == 100, "{done} {error}");
    let test_job = server.ok(
        "POST",
        "/v1/admin/jobs",
        Some(json!({"kind": "restore_test", "namespace": ns, "options": {"source": "remote"}})),
    );
    let run = server.run_job(test_job["id"].as_str().unwrap());
    assert_eq!(run["state"], "succeeded", "{run}");
    assert_eq!(run["result"]["namespaces"][0]["source"], "remote", "{run}");

    // Damage behind the server's back. An object overwritten with the same size passes the size check, fails the
    // deep one and is refused by a restore; a deleted one fails both.
    let (status, files) = lab.filer("GET", &format!("{stored}/backups/{b2}/FILES.json"), b"");
    assert_eq!(status, 200);
    let files: Value = serde_json::from_slice(&files).unwrap();
    let segment = files["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"].as_str().unwrap().starts_with("segments/"))
        .unwrap()
        .clone();
    let object = format!("{stored}/objects/{}", segment["sha256"].as_str().unwrap());
    let (status, mut bytes) = lab.filer("GET", &object, b"");
    assert_eq!(status, 200);
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x01;
    assert_eq!(lab.filer("PUT", &object, &bytes).0, 201);
    assert_eq!(
        verify(&server, &b2, false)["ok"],
        true,
        "a size check cannot see it"
    );
    let checked = verify(&server, &b2, true);
    assert_eq!(checked["ok"], false, "{checked}");
    assert!(
        checked["issues"].to_string().contains("SHA-256 differs"),
        "{checked}"
    );
    let (status, refused) = server.call(
        "POST",
        &format!("/v1/admin/namespace/restore?ns=shop-bad&from={ns}&backup={b2}&confirm=shop-bad&source=remote"),
        ROOT,
        None,
    );
    assert_eq!(status, 502, "{refused}");
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("does not match its SHA-256"),
        "{refused}"
    );
    let (status, _) = server.call("GET", "/v1/admin/namespace?ns=shop-bad", ROOT, None);
    assert_eq!(status, 404, "a refused restore leaves nothing behind");
    // A remote that sends more than the manifest declares is cut off, instead of filling the disk.
    let mut larger = bytes.clone();
    larger.extend(std::iter::repeat_n(0u8, 4 << 20));
    assert_eq!(lab.filer("PUT", &object, &larger).0, 201);
    let restore_bad = || {
        server.call(
            "POST",
            &format!("/v1/admin/namespace/restore?ns=shop-bad&from={ns}&backup={b2}&confirm=shop-bad&source=remote"),
            ROOT,
            None,
        )
    };
    let (status, refused) = restore_bad();
    assert_eq!(status, 502, "{refused}");
    assert!(
        refused["message"].as_str().unwrap().contains("larger than"),
        "{refused}"
    );
    // A manifest naming a path outside the restore directory (here a Windows drive prefix) is refused.
    let files_key = format!("{stored}/backups/{b2}/FILES.json");
    let (_, original_files) = lab.filer("GET", &files_key, b"");
    let mut hostile: Value = serde_json::from_slice(&original_files).unwrap();
    hostile["files"][0]["path"] = json!("C:evil.dll");
    assert_eq!(
        lab.filer("PUT", &files_key, hostile.to_string().as_bytes())
            .0,
        201
    );
    let (status, refused) = restore_bad();
    assert_ne!(status, 200, "{refused}");
    assert!(refused.to_string().contains("invalid entry"), "{refused}");
    assert_eq!(lab.filer("PUT", &files_key, &original_files).0, 201);
    let (status, _) = server.call("GET", "/v1/admin/namespace?ns=shop-bad", ROOT, None);
    assert_eq!(status, 404, "a refused restore leaves nothing behind");
    assert_eq!(lab.filer("DELETE", &object, b"").0, 204);
    let checked = verify(&server, &b2, false);
    assert!(
        checked["ok"] == false
            && checked["issues"]
                .to_string()
                .contains("missing on the remote"),
        "{checked}"
    );
    let verify_job = server.ok(
        "POST",
        "/v1/admin/jobs",
        Some(json!({"kind": "verify_backups", "namespace": ns})),
    );
    let run = server.run_job(verify_job["id"].as_str().unwrap());
    assert_eq!(
        run["state"], "failed",
        "the scheduled check reports it: {run}"
    );

    // The next backup uploads the missing object again (objects are shared), which repairs the older backup too.
    // A backup whose manifest was removed remotely is incomplete, is no longer listed, and is uploaded again.
    assert_eq!(server.ingest(ROOT, ns, 1, 101, 10).0, 200);
    let run = server.run_job(&job);
    let third = run["result"]["namespaces"][0].clone();
    let b3 = third["backup"].as_str().unwrap().to_owned();
    assert_eq!(third["remote"]["uploaded"], json!([b3]), "{run}");
    assert_eq!(verify(&server, &b2, false)["ok"], true);
    assert_eq!(
        lab.filer("DELETE", &format!("{stored}/backups/{b3}/BACKUP.json"), b"")
            .0,
        204
    );
    let listed = server.ok("GET", &format!("/v1/admin/backups?ns={ns}"), None);
    let entry = listed["backups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["backup"] == b3.as_str())
        .unwrap()
        .clone();
    assert_eq!(entry["remote"], false, "{listed}");

    // Wrong credentials: the local backup is complete, the job fails without showing a secret, and the next run
    // with the right ones uploads what was missed.
    server.stop();
    let wrong = "wrong-secret-for-the-test";
    let server = Server::start_env(&dir.0, &remote, &lab.env(wrong));
    let run = server.run_job(&job);
    assert_eq!(run["state"], "failed", "{run}");
    let failure = run["error"]["namespaces"][0]["error"].clone();
    assert_eq!(failure["error"], "remote_backup_failed", "{run}");
    let b4 = failure["local_backup"].as_str().unwrap().to_owned();
    assert!(
        dir.0
            .join("backups/acme~shop")
            .join(&b4)
            .join("BACKUP.json")
            .exists()
    );
    let text = run.to_string();
    assert!(
        !text.contains(wrong) && !text.contains(&lab.secret_key),
        "{text}"
    );
    let last =
        server.ok("GET", "/v1/admin/overview", None)["storage"]["remote"]["last_upload"].clone();
    assert_eq!(last["ok"], false, "{last}");
    assert_eq!(last["backup"], b4.as_str());
    assert!(
        last["error"].as_str().is_some_and(|e| !e.is_empty()),
        "{last}"
    );
    let checked = server.ok("POST", "/v1/admin/remote/check", None);
    assert_eq!(checked["ok"], false, "{checked}");
    assert!(
        checked["error"].as_str().is_some_and(|e| !e.is_empty()),
        "{checked}"
    );
    for text in [last.to_string(), checked.to_string()] {
        assert!(
            !text.contains(wrong) && !text.contains(&lab.secret_key),
            "{text}"
        );
    }
    server.stop();
    // Past the grace period (1 s here; S3 times have a resolution of one second), so the sweep can act.
    thread::sleep(Duration::from_millis(2500));
    let server = Server::start_env(&dir.0, &remote, &good);
    let run = server.run_job(&job);
    assert_eq!(run["state"], "succeeded", "{run}");
    let fifth = run["result"]["namespaces"][0].clone();
    let b5 = fifth["backup"].as_str().unwrap().to_owned();
    let uploaded = fifth["remote"]["uploaded"].as_array().unwrap();
    assert!(
        uploaded.contains(&json!(b3))
            && uploaded.contains(&json!(b4))
            && uploaded.contains(&json!(b5)),
        "the missed backups are caught up: {run}"
    );

    // keep 3 prunes the remote copy too, and objects only the pruned backups used are swept after the grace period.
    assert_eq!(fifth["remote"]["remote_backups"], 3, "{run}");
    let pruned = fifth["remote"]["pruned"].as_array().unwrap();
    assert!(
        pruned.contains(&json!(b1)) && pruned.contains(&json!(b2)),
        "{run}"
    );
    assert!(
        fifth["remote"]["swept_objects"].as_u64().unwrap() > 0,
        "{run}"
    );
    let (status, _) = lab.filer("GET", &format!("{stored}/backups/{b1}/FILES.json"), b"");
    assert_eq!(status, 404);
    for name in [&b3, &b4, &b5] {
        let checked = verify(&server, name, true);
        assert_eq!(checked["ok"], true, "{name}: {checked}");
    }

    // Retention archives are uploaded too.
    server.ok(
        "PATCH",
        &format!("/v1/admin/namespace?ns={ns}"),
        Some(json!({"retention": {"max_age": "30d", "archive": true}})),
    );
    let applied = server.ok("POST", &format!("/v1/admin/retention?ns={ns}"), None);
    assert!(applied["records"].as_u64().unwrap() > 0, "{applied}");
    let local_log = fs::read(dir.0.join("archive/acme~shop/ARCHIVE.jsonl")).unwrap();
    let (status, remote_log) = lab.filer("GET", &format!("{stored}/archive/ARCHIVE.jsonl"), b"");
    assert_eq!(status, 200);
    assert_eq!(remote_log, local_log);
    let line: Value =
        serde_json::from_slice(local_log.split(|b| *b == b'\n').next().unwrap()).unwrap();
    let (status, segment) = lab.filer(
        "GET",
        &format!(
            "{stored}/archive/segments/{}",
            line["file"].as_str().unwrap()
        ),
        b"",
    );
    assert_eq!(status, 200);
    assert!(!segment.is_empty());
}

#[cfg(feature = "encryption")]
#[test]
fn remote_copies_of_encrypted_backups_are_ciphertext() {
    use std::ffi::OsStr;
    let Some(lab) = S3Lab::from_env("encrypted") else {
        return;
    };
    let target = lab.target();
    let dir = Dir::new("remote-encrypted");
    let key = dir.0.join("backup.key");
    let (ok, created, error) = lab.command(&[OsStr::new("keygen"), key.as_os_str()]);
    assert!(ok, "{created} {error}");
    let args = [
        OsStr::new("--remote-backup"),
        OsStr::new(&target),
        OsStr::new("--encryption-key-file"),
        key.as_os_str(),
    ];
    let server = Server::start_env(&dir.0, &args, &lab.env(&lab.secret_key));
    assert_eq!(server.ingest(ROOT, "vault", 1, 1, 40).0, 200);
    let made = server.ok("POST", "/v1/admin/backup?ns=vault", None);
    let name = made["backup"].as_str().unwrap().to_owned();
    assert_eq!(made["remote"]["uploaded"], json!([name]), "{made}");
    let (status, files) = lab.filer("GET", &format!("vault/backups/{name}/FILES.json"), b"");
    assert_eq!(status, 200);
    let files: Value = serde_json::from_slice(&files).unwrap();
    for file in files["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        assert!(path.ends_with(".enc"), "{path}");
        let (status, bytes) = lab.filer(
            "GET",
            &format!("vault/objects/{}", file["sha256"].as_str().unwrap()),
            b"",
        );
        assert_eq!(status, 200);
        assert_eq!(&bytes[..8], b"LLENC\x00\x01\x00", "{path}");
        assert!(!String::from_utf8_lossy(&bytes).contains("order"), "{path}");
    }
    let restored = server.ok(
        "POST",
        &format!("/v1/admin/namespace/restore?ns=vault-copy&from=vault&backup={name}&confirm=vault-copy&source=remote"),
        None,
    );
    assert_eq!(restored["records"], 40, "{restored}");
    let checked = server.ok(
        "POST",
        &format!("/v1/admin/backups/verify?ns=vault&backup={name}&source=remote&deep=true"),
        None,
    );
    assert_eq!(checked["ok"], true, "{checked}");
}

// ---------------------------------------------------------------------------------------------------------------
// High availability: one primary, one replica, epochs and fencing (ADR-0017).

/// Polls `check` for up to 15 s; panics with `what` if it never holds.
fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(15) {
        if check() {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
    panic!("{what} did not happen within 15 s");
}

/// A replica, then a primary replicating to it; `ack_timeout` bounds `LatticeLog-Ack: replicated`.
fn start_pair(primary: &Path, replica: &Path, ack_timeout: &str) -> (Server, Server) {
    let replica = Server::start_with(replica, &[std::ffi::OsStr::new("--replica")]);
    let target = format!("http://{}", replica.address);
    let primary = start_primary(primary, &target, ack_timeout);
    (primary, replica)
}

fn start_primary(root: &Path, target: &str, ack_timeout: &str) -> Server {
    use std::ffi::OsStr;
    Server::start_env(
        root,
        &[
            OsStr::new("--replicate-to"),
            OsStr::new(target),
            OsStr::new("--replicated-ack-timeout"),
            OsStr::new(ack_timeout),
        ],
        &[("LATTICELOG_REPLICA_TOKEN", REPLICATOR.into())],
    )
}

fn role(server: &Server) -> Value {
    server.ok("GET", "/v1/admin/ha", None)
}

fn body(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| json!({"raw": text}))
}

#[test]
fn a_replica_follows_its_primary_and_promotion_fences_the_old_one() {
    let (p_dir, r_dir) = (Dir::new("ha-primary"), Dir::new("ha-replica"));
    let (primary, replica) = start_pair(&p_dir.0, &r_dir.0, "5s");
    assert_eq!(role(&primary)["role"], "primary");
    assert_eq!(role(&primary)["epoch"], 1);
    assert_eq!(role(&replica)["role"], "replica");

    // Producers write to the primary only.
    let (status, text) = replica.ingest(ROOT, "shop", 1, 1, 10);
    assert_eq!(
        (status, body(&text)["error"].clone()),
        (409, json!("not_primary")),
        "{text}"
    );
    let (status, text) = primary.ingest_ack(ROOT, "shop", 1, 1, 50, "replicated");
    assert_eq!(status, 200, "{text}");
    assert_eq!(body(&text)["ack"], "ReplicatedConfirmed", "{text}");
    assert_eq!(
        replica.records("shop"),
        50,
        "a replicated acknowledgement means the replica has the records"
    );
    // A token that may only ingest cannot pose as the primary, and the replicate token cannot write to a primary.
    let (status, _) = http(
        &replica.address,
        "POST",
        "/v1/ingest",
        ROOT,
        "application/vnd.latticelog.batch",
        b"",
        &[("LatticeLog-Namespace", "shop"), ("LatticeLog-Epoch", "1")],
    )
    .unwrap();
    assert_eq!(status, 403, "an ingest token lacks the replicate scope");
    let (status, _) = primary.ingest(REPLICATOR, "shop", 2, 1, 5);
    assert_eq!(status, 403, "replicate is not ingest");

    // The control plane follows: settings of a namespace, managed tokens, deletion to the trash.
    primary.ok(
        "PATCH",
        "/v1/admin/namespace?ns=shop",
        Some(json!({"description": "orders", "quota": {"max_mb": 512}, "legal_hold": true})),
    );
    let issued = primary.ok(
        "POST",
        "/v1/admin/tokens",
        Some(json!({"scopes": ["read"], "namespaces": ["shop"]})),
    );
    let reader = issued["token"].as_str().unwrap().to_owned();
    assert_eq!(primary.ingest(ROOT, "scratch", 3, 1, 5).0, 200);
    eventually("the scratch namespace reaches the replica", || {
        replica
            .call("GET", "/v1/admin/namespace?ns=scratch", ROOT, None)
            .0
            == 200
    });
    primary.ok(
        "POST",
        "/v1/admin/namespace/delete?ns=scratch&confirm=scratch",
        None,
    );
    eventually("the replica applies the control plane", || {
        let shop = replica
            .call("GET", "/v1/admin/namespace?ns=shop", ROOT, None)
            .1;
        let scratch = replica
            .call("GET", "/v1/admin/namespace?ns=scratch", ROOT, None)
            .1;
        shop["legal_hold"] == true
            && shop["description"] == "orders"
            && scratch["state"] == "deleted"
    });
    assert!(
        r_dir
            .0
            .join("data/trash")
            .read_dir()
            .unwrap()
            .next()
            .is_some(),
        "the replica moved its copy to its own trash"
    );
    let (status, _) = replica.call("GET", "/v1/namespaces", &reader, None);
    assert_eq!(
        status, 200,
        "a managed token issued on the primary works on the replica"
    );
    let (status, refused) = replica.call(
        "PATCH",
        "/v1/admin/namespace?ns=shop",
        ROOT,
        Some(json!({"description": "changed on the replica"})),
    );
    assert_eq!(
        (status, refused["error"].clone()),
        (409, json!("not_primary"))
    );

    // Promotion needs a confirmation, raises the epoch, and the replica takes producers.
    let (status, _) = replica.call("POST", "/v1/admin/ha/promote", ROOT, None);
    assert_eq!(status, 428);
    let promoted = replica.ok("POST", "/v1/admin/ha/promote?confirm=promote", None);
    assert_eq!(promoted["epoch"], 2, "{promoted}");
    assert_eq!(replica.ingest(ROOT, "shop", 1, 51, 10).0, 200);

    // The old primary is still running. A replicated acknowledgement can no longer succeed there: the promoted
    // server refuses epoch 1, and the old primary fences itself. Depending on whether it learned of the promotion
    // before this batch (its control-plane heartbeat may have reached the promoted server first), the batch is
    // stored and reported by `rejoin` below, or refused before anything was stored.
    let (status, text) = primary.ingest_ack(ROOT, "shop", 1, 51, 20, "replicated");
    assert_eq!(
        (status, body(&text)["error"].clone()),
        (409, json!("fenced")),
        "{text}"
    );
    let stored_after_promotion = if text.contains("stored here") { 20 } else { 0 };
    eventually("the old primary is fenced", || {
        role(&primary)["role"] == "fenced"
    });
    assert_eq!(role(&primary)["fenced_by_epoch"], 2);
    let (status, text) = primary.ingest(ROOT, "shop", 1, 71, 10);
    assert_eq!(
        (status, body(&text)["error"].clone()),
        (409, json!("fenced")),
        "{text}"
    );
    let (status, _) = primary.call(
        "PATCH",
        "/v1/admin/namespace?ns=shop",
        ROOT,
        Some(json!({"description": "x"})),
    );
    assert_eq!(
        status, 409,
        "a fenced server takes no administrative changes"
    );

    // It stays fenced across a restart, and rejoins as an empty replica of the new primary.
    primary.stop();
    let target = format!("http://{}", replica.address);
    let primary = start_primary(&p_dir.0, &target, "5s");
    assert_eq!(role(&primary)["role"], "fenced");
    primary.stop();
    let output = Command::new(env!("CARGO_BIN_EXE_latticelog-server"))
        .args(["ha", "rejoin", "--data"])
        .arg(p_dir.0.join("data"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let shop = report["namespaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|ns| ns["store"] == "shop")
        .unwrap()
        .clone();
    assert_eq!(
        shop["not_replicated"], stored_after_promotion,
        "the batch the old primary stored after the promotion is reported: {report}"
    );
    replica.stop();
    let old = Server::start_with(&p_dir.0, &[std::ffi::OsStr::new("--replica")]);
    let new = start_primary(&r_dir.0, &format!("http://{}", old.address), "5s");
    assert_eq!(role(&new)["role"], "primary");
    let (status, text) = new.ingest_ack(ROOT, "shop", 1, 61, 5, "replicated");
    assert_eq!(
        (status, body(&text)["ack"].clone()),
        (200, json!("ReplicatedConfirmed")),
        "{text}"
    );
    assert_eq!(old.records("shop"), new.records("shop"));
    assert_eq!(
        role(&old)["epoch"],
        2,
        "the rejoined server follows epoch 2"
    );
}

#[test]
fn replicated_acknowledgements_survive_the_primary_being_killed() {
    let (p_dir, r_dir) = (Dir::new("ha-kill-primary"), Dir::new("ha-kill-replica"));
    let (primary, replica) = start_pair(&p_dir.0, &r_dir.0, "5s");
    let address = primary.address.clone();
    // A producer sends batches of 20 with `replicated` until the primary disappears; it counts what was confirmed.
    let progress = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let seen = progress.clone();
    let producer = thread::spawn(move || {
        let mut confirmed = 0u64;
        let mut first = 1;
        while let Some((status, text)) =
            send_batch(&address, ROOT, "shop", 1, first, 20, "replicated")
        {
            if status == 200 {
                assert_eq!(body(&text)["ack"], "ReplicatedConfirmed", "{text}");
                confirmed = first + 19;
                first += 20;
                seen.store(confirmed, std::sync::atomic::Ordering::Release);
            } else if status != 503 {
                panic!("unexpected answer {status}: {text}");
            }
        }
        confirmed
    });
    // Killed mid-stream, once the producer is well under way (how long that takes depends on the machine's load).
    eventually("the producer confirms 100 records", || {
        progress.load(std::sync::atomic::Ordering::Acquire) >= 100
    });
    thread::sleep(Duration::from_millis(300));
    primary.kill();
    let confirmed = producer.join().unwrap();
    assert!(confirmed >= 100, "the producer got going: {confirmed}");
    assert!(
        replica.records("shop") >= confirmed,
        "every confirmed record is on the replica: {} < {confirmed}",
        replica.records("shop")
    );

    // With the replica down, `replicated` times out (the batch is durable on the primary) and `fsync` still works.
    let primary = start_primary(&p_dir.0, &format!("http://{}", replica.address), "1s");
    replica.stop();
    let (status, text) = primary.ingest_ack(ROOT, "other", 2, 1, 5, "replicated");
    assert_eq!(
        (status, body(&text)["error"].clone()),
        (503, json!("replication_timeout")),
        "{text}"
    );
    assert_eq!(primary.ingest(ROOT, "other", 2, 6, 5).0, 200);
    assert_eq!(primary.records("other"), 10);

    // A primary that was away while its replica was promoted starts fenced, before it accepts anything.
    primary.stop();
    let replica = Server::start_with(&r_dir.0, &[std::ffi::OsStr::new("--replica")]);
    replica.ok("POST", "/v1/admin/ha/promote?confirm=promote", None);
    let primary = start_primary(&p_dir.0, &format!("http://{}", replica.address), "1s");
    assert_eq!(role(&primary)["role"], "fenced");
    let (status, _) = primary.ingest(ROOT, "other", 2, 11, 5);
    assert_eq!(status, 409);
    let (status, _) = primary.ingest_ack(ROOT, "other", 2, 11, 5, "replicated");
    assert_eq!(status, 409);
    // What it took while the replica was down never reached the replica: `rejoin` reports exactly those 10.
    primary.stop();
    let output = Command::new(env!("CARGO_BIN_EXE_latticelog-server"))
        .args(["ha", "rejoin", "--data"])
        .arg(p_dir.0.join("data"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let other = report["namespaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|ns| ns["store"] == "other")
        .cloned()
        .unwrap_or_else(|| panic!("{report}"));
    assert_eq!(other["not_replicated"], 10, "{report}");
    assert!(p_dir.0.join("data").read_dir().unwrap().any(|entry| {
        let path = entry.unwrap().path();
        path.join("REJOIN.json").is_file() && path.join("ns/other").is_dir()
    }));

    // Without a replica, `replicated` is refused instead of waiting.
    let alone = Dir::new("ha-alone");
    let single = Server::start(&alone.0);
    let (status, text) = single.ingest_ack(ROOT, "shop", 1, 1, 5, "replicated");
    assert_eq!(
        (status, body(&text)["error"].clone()),
        (409, json!("replication_not_configured")),
        "{text}"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Upgrade from the previous release. Runs only with `LATTICELOG_OLD_SERVER`, the path of a `latticelog-server` built
// from the previous tag (CI builds v0.3.0-alpha.2); see `tests/upgrade/README.md`.

/// The previous release's server on `root`, with only the flags it knows.
fn start_old(binary: &Path, root: &Path, extra: &[&str], envs: &[(&str, &str)]) -> Server {
    let (stderr, stderr_to) = stderr_file(root);
    let mut process = Command::new(binary)
        .arg("serve")
        .arg("--data")
        .arg(root.join("data"))
        .arg("--tokens")
        .arg(root.join("tokens.json"))
        .arg("--backup-dir")
        .arg(root.join("backups"))
        .args(["--listen", "http://127.0.0.1:0", "--stdin-shutdown"])
        .args(extra)
        .envs(envs.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(stderr_to)
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(process.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let address = line
        .trim()
        .strip_prefix("http://")
        .unwrap_or_else(|| panic!("the previous server did not start: {line:?}"))
        .trim_end_matches('/')
        .to_owned();
    let stdin = process.stdin.take();
    Server {
        process,
        stdin,
        address,
        stderr,
    }
}

/// Records in `ns` as the read API counts them (an endpoint both releases have).
fn counted(server: &Server, token: &str, ns: &str) -> u64 {
    let (status, stats) = server.call("GET", &format!("/v1/stats?ns={ns}"), token, None);
    if status == 404 {
        return 0; // not created yet (a replica that has not caught up)
    }
    assert_eq!(status, 200, "{stats}");
    stats["total"].as_u64().unwrap_or_else(|| panic!("{stats}"))
}

#[test]
fn data_tokens_and_a_replica_of_the_previous_release_keep_working() {
    let Some(old) = std::env::var_os("LATTICELOG_OLD_SERVER").map(PathBuf::from) else {
        eprintln!("skipped: LATTICELOG_OLD_SERVER is not set");
        return;
    };
    let (p_dir, r_dir) = (Dir::new("upgrade-primary"), Dir::new("upgrade-replica"));
    // The tokens file of the previous release: no `replicate` scope, which it would refuse.
    let tokens = json!({"tokens": [
        {"id": "root", "sha256": sha256(ROOT), "scopes": ["read", "ingest", "admin"], "namespaces": ["*"]},
        {"id": "team", "sha256": sha256(TEAM), "scopes": ["read", "ingest", "admin"], "namespaces": ["acme/web/prod"]},
    ]})
    .to_string();
    for dir in [&p_dir, &r_dir] {
        fs::create_dir_all(&dir.0).unwrap();
        fs::write(dir.0.join("tokens.json"), &tokens).unwrap();
    }

    // The previous release: a primary replicating to a replica, data in two namespaces, a backup.
    let replica = start_old(&old, &r_dir.0, &[], &[]);
    let target = format!("http://{}", replica.address);
    let primary = start_old(
        &old,
        &p_dir.0,
        &["--replicate-to", &target],
        &[("LATTICELOG_REPLICA_TOKEN", ROOT)],
    );
    assert_eq!(primary.ingest(ROOT, "shop", 1, 1, 50).0, 200);
    assert_eq!(primary.ingest(TEAM, "acme/web/prod", 2, 1, 30).0, 200);
    let (status, backup) = primary.call("POST", "/v1/admin/backup?ns=shop", ROOT, None);
    assert_eq!(status, 200, "{backup}");
    eventually("the previous replica catches up", || {
        counted(&replica, ROOT, "shop") == 50 && counted(&replica, ROOT, "acme/web/prod") == 30
    });
    primary.stop();
    replica.stop();

    // This release on the same directories and the same tokens file. The replica is started as before (without
    // `--replica`), so it stays standalone and keeps accepting the primary's ingest token.
    let replica = Server::start(&r_dir.0);
    let primary = Server::start_env(
        &p_dir.0,
        &[
            std::ffi::OsStr::new("--replicate-to"),
            std::ffi::OsStr::new(&format!("http://{}", replica.address)),
        ],
        &[("LATTICELOG_REPLICA_TOKEN", ROOT.into())],
    );
    assert_eq!(role(&replica)["role"], "standalone");
    assert_eq!(role(&primary)["role"], "primary");
    assert_eq!(primary.records("shop"), 50);
    assert_eq!(counted(&primary, TEAM, "acme/web/prod"), 30);
    // Isolation of the old file token still holds.
    assert_eq!(primary.call("GET", "/v1/stats?ns=shop", TEAM, None).0, 403);
    // Producers resume: what was already stored is deduplicated, the rest is appended and replicated.
    assert_eq!(primary.ingest(ROOT, "shop", 1, 41, 20).0, 200);
    assert_eq!(primary.records("shop"), 60);
    eventually("the upgraded replica receives new records", || {
        counted(&replica, ROOT, "shop") == 60
    });
    // Namespaces created implicitly by the previous release are listed and administrable.
    let listed = primary.ok("GET", "/v1/admin/namespaces", None);
    let names: Vec<&str> = listed["namespaces"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|ns| ns["name"].as_str())
        .collect();
    assert!(
        names.contains(&"shop") && names.contains(&"acme/web/prod"),
        "{listed}"
    );
    primary.ok(
        "PATCH",
        "/v1/admin/namespace?ns=shop",
        Some(json!({"description": "upgraded"})),
    );
    // A backup of the previous release is listed without a manifest; a new one is complete and verifies.
    let backups = primary.ok("GET", "/v1/admin/backups?ns=shop", None);
    assert!(
        backups
            .to_string()
            .contains(backup["backup"].as_str().unwrap_or("-"))
            || backup["backup"].is_null(),
        "the previous backup is listed: {backups} / {backup}"
    );
    let fresh = primary.ok("POST", "/v1/admin/backup?ns=shop", None);
    let verified = primary.ok(
        "POST",
        &format!(
            "/v1/admin/backups/verify?ns=shop&backup={}",
            fresh["backup"].as_str().unwrap()
        ),
        None,
    );
    assert_eq!(verified["ok"], true, "{verified}");
    primary.stop();
    replica.stop();

    // Rollback: the previous release still opens what this one wrote and ignores its new files.
    let primary = start_old(&old, &p_dir.0, &[], &[]);
    assert_eq!(counted(&primary, ROOT, "shop"), 60);
    assert_eq!(counted(&primary, TEAM, "acme/web/prod"), 30);
    assert_eq!(primary.ingest(ROOT, "shop", 1, 61, 5).0, 200);
    assert_eq!(counted(&primary, ROOT, "shop"), 65);
    primary.stop();
    let replica = start_old(&old, &r_dir.0, &[], &[]);
    assert_eq!(counted(&replica, ROOT, "shop"), 60);
    replica.stop();
}

// ---------------------------------------------------------------------------------------------------------------
// Findings of the phase 5 security review (docs/enterprise/README.md §7), one test each.

#[test]
fn only_an_authenticated_primary_moves_a_replicas_epoch() {
    let dir = Dir::new("sec-epoch");
    let replica = Server::start_with(&dir.0, &[std::ffi::OsStr::new("--replica")]);
    let before = role(&replica)["epoch"].clone();
    let epoch = |value: &str, token: &str| {
        http(
            &replica.address,
            "POST",
            "/v1/ingest",
            token,
            "application/vnd.latticelog.batch",
            b"",
            &[
                ("LatticeLog-Namespace", "shop"),
                ("LatticeLog-Epoch", value),
            ],
        )
        .unwrap()
        .0
    };
    // No token, a wrong one, and a token without the replicate scope: refused, and nothing was written.
    assert_eq!(epoch("9007199254740992", "nope"), 401);
    assert_eq!(epoch("9007199254740992", ROOT), 403);
    assert_eq!(
        role(&replica)["epoch"],
        before,
        "an unauthenticated request moved the epoch"
    );
    // An epoch beyond 2^53 is not a number this server accepts.
    assert_eq!(epoch("9007199254740993", REPLICATOR), 400);
    assert_eq!(epoch("18446744073709551615", REPLICATOR), 400);
    // At the largest epoch, promotion is refused instead of wrapping to zero.
    assert_ne!(epoch("9007199254740992", REPLICATOR), 401);
    assert_eq!(role(&replica)["epoch"], 9007199254740992u64);
    let (status, refused) =
        replica.call("POST", "/v1/admin/ha/promote?confirm=promote", ROOT, None);
    assert_eq!(
        (status, refused["error"].clone()),
        (409, json!("not_replica")),
        "{refused}"
    );
    assert_eq!(role(&replica)["role"], "replica");
}

#[test]
fn a_malformed_duration_is_refused_without_harming_the_server() {
    let dir = Dir::new("sec-duration");
    let server = Server::start(&dir.0);
    assert_eq!(server.ingest(TEAM, "acme/web/prod", 1, 1, 5).0, 200);
    for body in [
        json!({"retention": {"max_age": "1é"}}),
        json!({"retention": {"max_age": "日"}}),
    ] {
        let (status, refused) = server.call(
            "PATCH",
            "/v1/admin/namespace?ns=acme/web/prod",
            TEAM,
            Some(body),
        );
        assert_eq!(status, 400, "{refused}");
    }
    let (status, refused) = server.call(
        "POST",
        "/v1/admin/tokens",
        TEAM,
        Some(json!({"scopes": ["read"], "namespaces": ["acme/web/prod"], "expires_in": "15000w"})),
    );
    assert_eq!(
        status, 400,
        "a lifetime that would overflow is refused: {refused}"
    );
    // The control state is still usable: the panic used to poison its lock.
    server.ok("GET", "/v1/admin/overview", None);
    assert_eq!(server.ingest(TEAM, "acme/web/prod", 1, 6, 5).0, 200);
    server.ok(
        "PATCH",
        "/v1/admin/namespace?ns=acme/web/prod",
        Some(json!({"description": "fine"})),
    );
}

#[test]
fn namespace_administrators_tighten_limits_but_never_lift_them() {
    let dir = Dir::new("sec-limits");
    let server = Server::start(&dir.0);
    assert_eq!(server.ingest(TEAM, "acme/web/prod", 1, 1, 5).0, 200);
    server.ok(
        "PATCH",
        "/v1/admin/namespace?ns=acme/web/prod",
        Some(json!({"quota": {"max_mb": 100, "records_per_second": 500.0}, "legal_hold": true})),
    );
    let team = |body: Value| {
        server
            .call(
                "PATCH",
                "/v1/admin/namespace?ns=acme/web/prod",
                TEAM,
                Some(body),
            )
            .0
    };
    assert_eq!(team(json!({"quota": {}})), 403, "removing the quota");
    assert_eq!(
        team(json!({"quota": {"max_mb": 200, "records_per_second": 500.0}})),
        403,
        "raising it"
    );
    assert_eq!(
        team(json!({"quota": {"max_mb": 100}})),
        403,
        "dropping the rate limit"
    );
    assert_eq!(team(json!({"legal_hold": false})), 403, "lifting the hold");
    assert_eq!(
        team(json!({"quota": {"max_mb": 50, "records_per_second": 100.0}})),
        200,
        "tightening"
    );
    assert_eq!(
        team(json!({"legal_hold": true, "description": "still held"})),
        200
    );
    let config = server.ok("GET", "/v1/admin/namespace?ns=acme/web/prod", None);
    assert_eq!(config["legal_hold"], true);
    assert_eq!(config["quota"]["max_mb"], 50);
    // The administrator of every namespace still can.
    server.ok(
        "PATCH",
        "/v1/admin/namespace?ns=acme/web/prod",
        Some(json!({"quota": {}, "legal_hold": false})),
    );
}

#[test]
fn jobs_stop_with_their_creator_and_their_runs_stay_private() {
    let dir = Dir::new("sec-jobs");
    let server = Server::start(&dir.0);
    assert_eq!(server.ingest(TEAM, "acme/web/prod", 1, 1, 5).0, 200);
    assert_eq!(server.ingest(ROOT, "other/app/prod", 1, 1, 5).0, 200);
    let issue = || {
        server.ok(
            "POST",
            "/v1/admin/tokens",
            Some(json!({"scopes": ["admin", "read"], "namespaces": ["acme/web/prod"]})),
        )
    };
    let job_by = |secret: &str| {
        let (status, job) = server.call(
            "POST",
            "/v1/admin/jobs",
            secret,
            Some(json!({"kind": "verify", "namespace": "acme/web/prod"})),
        );
        assert_eq!(status, 200, "{job}");
        job["id"].as_str().unwrap().to_owned()
    };
    // Revoked creator: the job stops.
    let revoked = issue();
    let job = job_by(revoked["token"].as_str().unwrap());
    assert_eq!(server.run_job(&job)["state"], "succeeded");
    server.ok(
        "POST",
        &format!(
            "/v1/admin/tokens/{}/revoke",
            revoked["id"].as_str().unwrap()
        ),
        None,
    );
    let run = server.run_job(&job);
    assert_eq!(run["state"], "failed", "{run}");
    assert_eq!(run["error"]["error"], "creator_revoked", "{run}");
    // Rotated creator: the job follows the new token.
    let rotated = issue();
    let job = job_by(rotated["token"].as_str().unwrap());
    server.ok(
        "POST",
        &format!(
            "/v1/admin/tokens/{}/rotate",
            rotated["id"].as_str().unwrap()
        ),
        Some(json!({})),
    );
    assert_eq!(
        server.run_job(&job)["state"],
        "succeeded",
        "a rotation keeps the job"
    );
    // Runs of a deleted job for every namespace are not shown to an administrator of one namespace.
    let everywhere = server.ok(
        "POST",
        "/v1/admin/jobs",
        Some(json!({"kind": "verify", "namespace": "*"})),
    );
    let everywhere = everywhere["id"].as_str().unwrap().to_owned();
    assert_eq!(server.run_job(&everywhere)["state"], "succeeded");
    server.ok("DELETE", &format!("/v1/admin/jobs/{everywhere}"), None);
    let (_, overview) = server.call("GET", "/v1/admin/overview", TEAM, None);
    assert!(
        !overview["operations"]["recent"]
            .to_string()
            .contains(&everywhere),
        "{overview}"
    );
    assert!(
        !overview.to_string().contains("other/app/prod"),
        "{overview}"
    );
}

#[test]
fn a_backup_under_legal_hold_is_never_pruned() {
    let dir = Dir::new("sec-hold-backups");
    let server = Server::start(&dir.0);
    assert_eq!(server.ingest(ROOT, "shop", 1, 1, 5).0, 200);
    server.ok(
        "PATCH",
        "/v1/admin/namespace?ns=shop",
        Some(json!({"legal_hold": true})),
    );
    let job = server.ok(
        "POST",
        "/v1/admin/jobs",
        Some(json!({"kind": "backup", "namespace": "shop", "options": {"keep": 1}})),
    );
    let job = job["id"].as_str().unwrap().to_owned();
    for _ in 0..3 {
        let run = server.run_job(&job);
        assert_eq!(run["state"], "succeeded", "{run}");
        assert_eq!(
            run["result"]["namespaces"][0]["pruning_skipped"], "legal_hold",
            "{run}"
        );
    }
    let listed = server.ok("GET", "/v1/admin/backups?ns=shop", None);
    assert_eq!(listed["backups"].as_array().unwrap().len(), 3, "{listed}");
    let (status, _) = server.call(
        "POST",
        "/v1/admin/namespace/restore?ns=x&backup=C:evil&confirm=x&from=shop",
        ROOT,
        None,
    );
    assert_eq!(status, 400, "a backup name with a drive prefix is refused");
}

#[test]
fn a_data_directory_serves_one_server_at_a_time() {
    let dir = Dir::new("sec-lock");
    let server = Server::start(&dir.0);
    let second = Command::new(env!("CARGO_BIN_EXE_latticelog-server"))
        .arg("serve")
        .arg("--data")
        .arg(dir.0.join("data"))
        .arg("--tokens")
        .arg(dir.0.join("tokens.json"))
        .args(["--listen", "http://127.0.0.1:0"])
        .output()
        .unwrap();
    assert!(!second.status.success());
    assert!(
        String::from_utf8_lossy(&second.stderr).contains("in use"),
        "{second:?}"
    );
    let rejoin = Command::new(env!("CARGO_BIN_EXE_latticelog-server"))
        .args(["ha", "rejoin", "--data"])
        .arg(dir.0.join("data"))
        .output()
        .unwrap();
    assert!(
        !rejoin.status.success(),
        "rejoin while the server runs: {rejoin:?}"
    );
    assert_eq!(server.ok("GET", "/v1/admin/ha", None)["role"], "standalone");
    server.stop();
}

#[test]
fn the_replica_control_plane_never_wedges() {
    let (p_dir, r_dir) = (Dir::new("sec-wedge-primary"), Dir::new("sec-wedge-replica"));
    let (primary, replica) = start_pair(&p_dir.0, &r_dir.0, "5s");
    // (a) A namespace deleted before the replica held any of it, then recovered on the primary.
    primary.ok(
        "POST",
        "/v1/admin/namespaces",
        Some(json!({"name": "ghost"})),
    );
    primary.ok(
        "POST",
        "/v1/admin/namespace/delete?ns=ghost&confirm=ghost",
        None,
    );
    eventually("the replica learns of the deletion", || {
        replica
            .call("GET", "/v1/admin/namespace?ns=ghost", ROOT, None)
            .1["state"]
            == "deleted"
    });
    primary.ok("POST", "/v1/admin/namespace/recover?ns=ghost", None);
    // (b) A legal hold lifted and the namespace deleted right away.
    assert_eq!(primary.ingest(ROOT, "held", 1, 1, 5).0, 200);
    primary.ok(
        "PATCH",
        "/v1/admin/namespace?ns=held",
        Some(json!({"legal_hold": true})),
    );
    eventually("the hold and the data reach the replica", || {
        // The hold can arrive before the data: read without asserting, so the wait goes on.
        let (_, held) = replica.call("GET", "/v1/admin/namespace?ns=held", ROOT, None);
        held["legal_hold"] == true && held["usage"]["records"] == 5
    });
    primary.ok(
        "PATCH",
        "/v1/admin/namespace?ns=held",
        Some(json!({"legal_hold": false})),
    );
    primary.ok(
        "POST",
        "/v1/admin/namespace/delete?ns=held&confirm=held",
        None,
    );
    // A token issued afterwards still reaches the replica: nothing above blocked the control plane.
    let issued = primary.ok(
        "POST",
        "/v1/admin/tokens",
        Some(json!({"scopes": ["read"], "namespaces": ["*"]})),
    );
    let reader = issued["token"].as_str().unwrap().to_owned();
    eventually("the replica applies everything", || {
        replica.call("GET", "/v1/namespaces", &reader, None).0 == 200
            && replica
                .call("GET", "/v1/admin/namespace?ns=held", ROOT, None)
                .1["state"]
                == "deleted"
            && replica
                .call("GET", "/v1/admin/namespace?ns=ghost", ROOT, None)
                .1["state"]
                == "active"
    });
    assert_eq!(
        primary.ok("GET", "/v1/admin/ha", None)["control"]["state"],
        "Running"
    );
}

#[test]
fn a_recreated_namespace_is_replicated_before_it_is_confirmed() {
    let (p_dir, r_dir) = (
        Dir::new("sec-recreate-primary"),
        Dir::new("sec-recreate-replica"),
    );
    let (primary, replica) = start_pair(&p_dir.0, &r_dir.0, "5s");
    let (status, text) = primary.ingest_ack(ROOT, "shop", 1, 1, 50, "replicated");
    assert_eq!(status, 200, "{text}");
    primary.ok(
        "POST",
        "/v1/admin/namespace/delete?ns=shop&confirm=shop",
        None,
    );
    // The primary purges only after the replica applied the deletion (409 replica_behind until then).
    eventually(
        "the primary purges once the replica has the deletion",
        || {
            let (status, text) = primary.call(
                "POST",
                "/v1/admin/namespace/purge?ns=shop&confirm=shop",
                ROOT,
                None,
            );
            assert!(
                status == 200 || text["error"] == "replica_behind",
                "{status} {text}"
            );
            status == 200
        },
    );
    let mut last = String::new();
    let purged = (0..150).any(|_| {
        let (status, text) = replica.call("GET", "/v1/admin/namespace?ns=shop", ROOT, None);
        last = format!("{status} {text}");
        status == 404 || {
            thread::sleep(Duration::from_millis(100));
            false
        }
    });
    if !purged {
        let ha = primary.call("GET", "/v1/admin/ha", ROOT, None);
        let replica_ha = replica.call("GET", "/v1/admin/ha", ROOT, None);
        panic!("the replica kept shop: {last}\nprimary: {ha:?}\nreplica: {replica_ha:?}");
    }
    // The new store starts at sequence 1: a confirmation must wait for it, not reuse the old store's position.
    let (status, text) = primary.ingest_ack(ROOT, "shop", 2, 1, 10, "replicated");
    assert_eq!(
        (status, body(&text)["ack"].clone()),
        (200, json!("ReplicatedConfirmed")),
        "{text}"
    );
    assert_eq!(
        replica.records("shop"),
        10,
        "confirmed records are on the replica"
    );

    // With the replica out of reach, a deletion is kept in the trash: purging it now would leave the replica's copy.
    replica.stop();
    assert_eq!(primary.ingest(ROOT, "gone", 3, 1, 5).0, 200);
    primary.ok(
        "POST",
        "/v1/admin/namespace/delete?ns=gone&confirm=gone",
        None,
    );
    let (status, text) = primary.call(
        "POST",
        "/v1/admin/namespace/purge?ns=gone&confirm=gone",
        ROOT,
        None,
    );
    assert_eq!(
        (status, text["error"].clone()),
        (409, json!("replica_behind")),
        "{text}"
    );
}

#[test]
fn waiting_for_the_replica_does_not_starve_other_producers() {
    let (p_dir, r_dir) = (Dir::new("sec-slots-primary"), Dir::new("sec-slots-replica"));
    let (primary, replica) = start_pair(&p_dir.0, &r_dir.0, "4s");
    replica.stop();
    let address = primary.address.clone();
    let waiting: Vec<_> = (0..40u8)
        .map(|producer| {
            let address = address.clone();
            thread::spawn(move || {
                send_batch(&address, ROOT, "slow", producer + 10, 1, 1, "replicated")
                    .map(|(s, _)| s)
            })
        })
        .collect();
    thread::sleep(Duration::from_millis(800));
    let started = Instant::now();
    let (status, text) = primary.ingest(ROOT, "fast", 1, 1, 5);
    assert_eq!(
        status, 200,
        "an fsync producer is served while 40 replicated requests wait: {text}"
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    for handle in waiting {
        assert_eq!(handle.join().unwrap(), Some(503));
    }
}

#[cfg(feature = "encryption")]
#[test]
fn an_encrypted_backup_cannot_be_changed_or_downgraded_without_the_key() {
    use std::ffi::OsStr;
    let dir = Dir::new("sec-manifest");
    let key = dir.0.join("backup.key");
    assert!(server_command(&[OsStr::new("keygen"), key.as_os_str()]).0);
    // A backup taken before encryption was turned on: plaintext.
    let server = Server::start(&dir.0);
    assert_eq!(server.ingest(ROOT, "shop", 1, 1, 30).0, 200);
    let plain = server.ok("POST", "/v1/admin/backup?ns=shop", None)["backup"]
        .as_str()
        .unwrap()
        .to_owned();
    server.stop();
    let server = Server::start_with(
        &dir.0,
        &[OsStr::new("--encryption-key-file"), key.as_os_str()],
    );
    let sealed = server.ok("POST", "/v1/admin/backup?ns=shop", None)["backup"]
        .as_str()
        .unwrap()
        .to_owned();
    let verify = |name: &str| {
        server.ok(
            "POST",
            &format!("/v1/admin/backups/verify?ns=shop&backup={name}"),
            None,
        )
    };
    let checked = verify(&sealed);
    assert_eq!(
        (
            checked["ok"].clone(),
            checked["manifest_authenticated"].clone()
        ),
        (json!(true), json!(true)),
        "{checked}"
    );

    // Someone with write access to the backups but no key edits the manifest: noticed.
    let backup = dir.0.join("backups/shop").join(&sealed);
    let original = fs::read(backup.join("BACKUP.json")).unwrap();
    let mut edited: Value = serde_json::from_slice(&original).unwrap();
    edited["records"] = json!(999);
    fs::write(
        backup.join("BACKUP.json"),
        serde_json::to_vec_pretty(&edited).unwrap(),
    )
    .unwrap();
    let checked = verify(&sealed);
    assert_eq!(checked["ok"], false, "{checked}");
    assert!(
        checked["issues"].to_string().contains("authenticated copy"),
        "{checked}"
    );
    // Removing the authenticated copy does not help either.
    fs::write(backup.join("BACKUP.json"), &original).unwrap();
    fs::remove_file(backup.join("BACKUP.json.enc")).unwrap();
    let checked = verify(&sealed);
    assert_eq!(checked["ok"], false, "{checked}");
    let (status, refused) = server.call(
        "POST",
        &format!("/v1/admin/namespace/restore?ns=copy&backup={sealed}&from=shop&confirm=copy"),
        ROOT,
        None,
    );
    assert_eq!(status, 409, "{refused}");

    // A backup that is not encrypted is restored on this server only when asked for.
    let (status, refused) = server.call(
        "POST",
        &format!("/v1/admin/namespace/restore?ns=old&backup={plain}&from=shop&confirm=old"),
        ROOT,
        None,
    );
    assert_eq!(
        (status, refused["error"].clone()),
        (409, json!("plaintext_backup")),
        "{refused}"
    );
    server.ok(
        "POST",
        &format!("/v1/admin/namespace/restore?ns=old&backup={plain}&from=shop&confirm=old&allow_plaintext=true"),
        None,
    );
    assert_eq!(server.records("old"), 30);
    // A backup of another namespace is not restored as if it were this one.
    let (status, refused) = server.call(
        "POST",
        &format!("/v1/admin/namespace/restore?ns=again&backup={plain}&from=old&confirm=again&allow_plaintext=true"),
        ROOT,
        None,
    );
    assert_ne!(status, 200, "{refused}");
}

// ---------------------------------------------------------------------------------------------------------------
// What the console reads about the server itself.

fn alert<'a>(overview: &'a Value, kind: &str) -> Option<&'a Value> {
    overview["alerts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|alert| alert["kind"] == kind)
}

#[test]
fn the_overview_counts_ingest_and_dates_its_alerts() {
    let dir = Dir::new("insight");
    let server = Server::start(&dir.0);
    let ns = "acme/web/prod";
    let overview = server.ok("GET", "/v1/admin/overview", None);
    let process = &overview["server"];
    assert!(process["started"].is_string(), "{overview}");
    assert!(process["uptime_seconds"].is_u64());
    assert_eq!(process["tls"], false);
    assert_eq!(process["insecure_http_allowed"], false);
    assert_eq!(process["scheduler"], "running");
    assert_eq!(overview["ingest"]["accepted_records"], 0);

    // Stored records are counted once; a resent batch is a duplicate.
    assert_eq!(server.ingest(ROOT, ns, 1, 1, 50).0, 200);
    assert_eq!(server.ingest(ROOT, ns, 1, 1, 50).0, 200);
    // One refusal of each kind.
    assert_eq!(server.ingest(TEAM, "other/app/prod", 2, 1, 5).0, 403);
    assert_eq!(server.ingest("not-a-token", ns, 2, 1, 5).0, 401);
    let (status, _) = server.raw("POST", "/v1/ingest", ROOT, "application/json", b"{}");
    assert_eq!(status, 415);
    server.ok(
        "PATCH",
        &format!("/v1/admin/namespace?ns={ns}"),
        Some(json!({"quota": {"records_per_second": 1}})),
    );
    assert_eq!(server.ingest(ROOT, ns, 3, 1, 50).0, 200, "the burst passes");
    assert_eq!(server.ingest(ROOT, ns, 3, 51, 50).0, 429);
    server.ok(
        "POST",
        &format!("/v1/admin/namespace/disable?ns={ns}"),
        None,
    );
    assert_eq!(server.ingest(ROOT, ns, 4, 1, 5).0, 403);
    server.ok("POST", &format!("/v1/admin/namespace/enable?ns={ns}"), None);

    let overview = server.ok("GET", "/v1/admin/overview", None);
    assert_eq!(overview["ingest"]["accepted_records"], 100, "{overview}");
    let rejected = &overview["ingest"]["rejected"];
    for (reason, count) in [
        ("forbidden", 1),
        ("unauthorized", 1),
        ("invalid", 1),
        ("rate_limited", 1),
        ("namespace_disabled", 1),
        ("quota_exceeded", 0),
        ("unavailable", 0),
    ] {
        assert_eq!(rejected[reason], count, "{reason}: {rejected}");
    }
    // Server-wide figures are for administrators of every namespace.
    let (_, restricted) = server.call("GET", "/v1/admin/overview", TEAM, None);
    assert!(
        restricted["ingest"]["accepted_records"].is_null(),
        "{restricted}"
    );
    assert!(restricted["ingest"]["rejected"].is_null());
    assert!(restricted["storage"]["dirs"].is_null());

    // Directory sizes come from a background walk made at start and every 5 minutes.
    eventually("the first directory measurement", || {
        server.ok("GET", "/v1/admin/overview", None)["storage"]["dirs"]["measured_at"].is_string()
    });
    let dirs = server.ok("GET", "/v1/admin/overview", None)["storage"]["dirs"].clone();
    for name in ["backups", "archive", "trash"] {
        assert!(
            dirs[name]["bytes"].is_u64() && dirs[name]["files"].is_u64(),
            "{name}: {dirs}"
        );
    }

    // The history samples every 10 s: the refusals and stored records above land in its points.
    let (status, refused) = server.call("GET", "/v1/admin/metrics/history?range=5m", TEAM, None);
    assert_eq!(
        (status, refused["error"].as_str()),
        (403, Some("global_admin_required"))
    );
    assert_eq!(
        server
            .call("GET", "/v1/admin/metrics/history?range=2h", ROOT, None)
            .0,
        400
    );
    let started = Instant::now();
    let history = loop {
        let history = server.ok("GET", "/v1/admin/metrics/history?range=5m", None);
        let points = history["points"].as_array().unwrap();
        let sum = |key: &str| points.iter().map(|p| p[key].as_u64().unwrap()).sum::<u64>();
        if sum("accepted") == 100 && sum("rejected") == 5 {
            break history;
        }
        assert!(started.elapsed() < Duration::from_secs(40), "{history}");
        thread::sleep(Duration::from_millis(500));
    };
    assert_eq!(history["step_seconds"], 10);
    assert!(history["collecting_since"].is_string());
    let point = &history["points"][0];
    for key in [
        "t",
        "records_per_second",
        "hot_bytes",
        "disk_free",
        "failed_namespaces",
    ] {
        assert!(!point[key].is_null(), "{key}: {point}");
    }
    let week = server.ok("GET", "/v1/admin/metrics/history?range=7d", None);
    assert_eq!(week["step_seconds"], 300);

    // A legal hold: who, when and why, and an alert dated from when it was first seen.
    let path = format!("/v1/admin/namespace?ns={ns}");
    let (status, _) = server.call(
        "PATCH",
        &path,
        ROOT,
        Some(json!({"legal_hold_reason": "x"})),
    );
    assert_eq!(status, 400, "a reason without the hold");
    let (status, _) = server.call(
        "PATCH",
        &path,
        ROOT,
        Some(json!({"legal_hold": true, "legal_hold_reason": "é".repeat(501)})),
    );
    assert_eq!(status, 400, "a reason over 500 characters");
    let held = server.ok(
        "PATCH",
        &path,
        Some(json!({"legal_hold": true, "legal_hold_reason": "case 42"})),
    );
    assert_eq!(held["legal_hold_by"], "root", "{held}");
    assert_eq!(held["legal_hold_reason"], "case 42");
    let since = held["legal_hold_since"].as_str().unwrap().to_owned();
    // Set again by another administrator: still the first one's hold, with its new reason.
    let again = server
        .call(
            "PATCH",
            &path,
            TEAM,
            Some(json!({"legal_hold": true, "legal_hold_reason": "case 43"})),
        )
        .1;
    assert_eq!(
        (
            again["legal_hold_by"].as_str(),
            again["legal_hold_since"].as_str()
        ),
        (Some("root"), Some(since.as_str()))
    );
    let control = fs::read_to_string(dir.0.join("data/control.json")).unwrap();
    assert!(
        control.contains("\"legal_hold_reason\": \"case 43\""),
        "{control}"
    );
    let overview = server.ok("GET", "/v1/admin/overview", None);
    let first = alert(&overview, "legal_hold").unwrap().clone();
    assert_eq!(first["id"], format!("legal_hold:{ns}"));
    assert_eq!(first["section"], "retention");
    thread::sleep(Duration::from_millis(20));
    let overview = server.ok("GET", "/v1/admin/overview", None);
    assert_eq!(
        alert(&overview, "legal_hold").unwrap()["since"],
        first["since"]
    );
    let (_, restricted) = server.call("GET", "/v1/admin/overview", TEAM, None);
    assert_eq!(
        alert(&restricted, "legal_hold").unwrap()["since"],
        first["since"]
    );
    for alert in overview["alerts"].as_array().unwrap() {
        assert!(
            alert["id"].is_string() && alert["since"].is_string() && alert["section"].is_string(),
            "{alert}"
        );
    }
    let lifted = server.ok("PATCH", &path, Some(json!({"legal_hold": false})));
    for field in ["legal_hold_since", "legal_hold_by", "legal_hold_reason"] {
        assert!(lifted[field].is_null(), "{field}: {lifted}");
    }
    let control = fs::read_to_string(dir.0.join("data/control.json")).unwrap();
    assert!(
        !control.contains("legal_hold_"),
        "nothing is left once lifted: {control}"
    );
    assert!(alert(&server.ok("GET", "/v1/admin/overview", None), "legal_hold").is_none());
    server.ok("PATCH", &path, Some(json!({"legal_hold": true})));
    let overview = server.ok("GET", "/v1/admin/overview", None);
    let renewed = alert(&overview, "legal_hold").unwrap();
    assert!(
        renewed["since"].as_str().unwrap() > first["since"].as_str().unwrap(),
        "{renewed} {first}"
    );
    server.ok("PATCH", &path, Some(json!({"legal_hold": false})));
    eventually("the reason in the audit log", || {
        server.ok("GET", "/v1/admin/audit?action=namespace.update", None)["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["detail"]["legal_hold_reason"] == "case 42")
    });
}

#[test]
fn tokens_show_their_last_use_and_schedules_their_next_runs() {
    let dir = Dir::new("lastuse");
    let server = Server::start(&dir.0);
    let created = server.ok(
        "POST",
        "/v1/admin/tokens",
        Some(json!({"scopes": ["read"], "namespaces": ["acme/web/prod"]})),
    );
    let (id, secret) = (
        created["id"].as_str().unwrap().to_owned(),
        created["token"].as_str().unwrap().to_owned(),
    );
    let used = |id: &str| -> Value {
        let list = server.ok("GET", "/v1/admin/tokens", None);
        assert!(list["last_used_since"].is_string(), "{list}");
        list["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .find(|token| token["id"] == id)
            .unwrap_or_else(|| panic!("{id} in {list}"))["last_used"]
            .clone()
    };
    assert!(used(&id).is_null(), "never used yet");
    assert!(used("root").is_string(), "the tokens file's tokens too");
    assert!(used("team").is_null());
    assert_eq!(server.call("GET", "/v1/whoami", &secret, None).0, 200);
    assert!(used(&id).is_string());

    // Schedule previews use the scheduler's own parsing and next-run code.
    let preview = server.ok(
        "GET",
        "/v1/admin/schedule/preview?cron=30%20%202%20*%20*%20*&from=2026-12-08T03:00:00Z&count=3",
        None,
    );
    assert_eq!(preview["valid"], true);
    assert_eq!(preview["timezone"], "UTC");
    assert_eq!(preview["normalized"], "30 2 * * *");
    assert_eq!(
        preview["next"],
        json!([
            "2026-12-09T02:30:00.000000000Z",
            "2026-12-10T02:30:00.000000000Z",
            "2026-12-11T02:30:00.000000000Z"
        ])
    );
    let (status, every) = server.call(
        "GET",
        "/v1/admin/schedule/preview?every=6h&from=2026-12-08T03:00:00Z",
        TEAM,
        None,
    );
    assert_eq!(status, 200, "any administrator: {every}");
    assert_eq!(every["next"].as_array().unwrap().len(), 5);
    assert_eq!(every["next"][0], "2026-12-08T09:00:00.000000000Z");
    for (query, code) in [
        ("cron=61%20*%20*%20*%20*", "invalid_schedule"),
        ("every=30s", "invalid_schedule"),
        ("every=1h&cron=*%20*%20*%20*%20*", "invalid_schedule"),
        ("", "invalid_schedule"),
        ("every=1h&count=21", "invalid_request"),
        ("every=1h&from=yesterday", "invalid_request"),
    ] {
        let (status, refused) = server.call(
            "GET",
            &format!("/v1/admin/schedule/preview?{query}"),
            ROOT,
            None,
        );
        assert_eq!(
            (status, refused["error"].as_str()),
            (400, Some(code)),
            "{query}: {refused}"
        );
    }

    // No remote target here.
    let (status, refused) = server.call("POST", "/v1/admin/remote/check", ROOT, None);
    assert_eq!(
        (status, refused["error"].as_str()),
        (409, Some("remote_not_configured"))
    );
    let (status, refused) = server.call("POST", "/v1/admin/remote/check", TEAM, None);
    assert_eq!(
        (status, refused["error"].as_str()),
        (403, Some("global_admin_required"))
    );
}

#[test]
fn the_audit_log_is_filtered_and_paged_on_the_server() {
    let dir = Dir::new("auditfilter");
    let server = Server::start(&dir.0);
    server.ok(
        "POST",
        "/v1/admin/namespaces",
        Some(json!({"name": "acme/web/prod"})),
    );
    server.ok(
        "POST",
        "/v1/admin/namespaces",
        Some(json!({"name": "other/app/prod"})),
    );
    let (status, _) = server.call(
        "POST",
        "/v1/admin/tokens",
        TEAM,
        Some(json!({"scopes": ["read"], "namespaces": ["acme/web/prod"]})),
    );
    assert_eq!(status, 200);
    server.ok(
        "POST",
        "/v1/admin/tokens",
        Some(json!({"scopes": ["read"], "namespaces": ["other/app/prod"]})),
    );
    let audit = |token: &str, query: &str| -> Value {
        let (status, value) = server.call("GET", &format!("/v1/admin/audit?{query}"), token, None);
        assert_eq!(status, 200, "{query}: {value}");
        value
    };
    let entries = |value: &Value| value["entries"].as_array().unwrap().clone();
    eventually("the audit entries", || {
        entries(&audit(ROOT, "kind=action&action=token.")).len() == 2
    });

    let tokens = entries(&audit(ROOT, "kind=action&action=token."));
    assert!(
        tokens.iter().all(|e| e["action"] == "token.create"),
        "{tokens:?}"
    );
    assert!(
        entries(&audit(ROOT, "action=token")).is_empty(),
        "no prefix without the dot"
    );
    let by_team = entries(&audit(ROOT, "actor=team"));
    assert!(
        !by_team.is_empty() && by_team.iter().all(|e| e["actor"] == "team"),
        "{by_team:?}"
    );
    let created = entries(&audit(ROOT, "kind=action&namespace=other/app/prod"));
    assert_eq!(created.len(), 1, "{created:?}");
    let requests = entries(&audit(ROOT, "kind=request&limit=5"));
    assert!(
        !requests.is_empty()
            && requests
                .iter()
                .all(|e| e["path"].is_string() && e.get("action").is_none()),
        "{requests:?}"
    );

    // Pages: each strictly older than the previous one's last entry, until the end.
    let all = entries(&audit(ROOT, "kind=action"));
    assert_eq!(all.len(), 4, "{all:?}");
    let mut seen = Vec::new();
    let mut query = "kind=action&limit=3".to_owned();
    loop {
        let page = audit(ROOT, &query);
        seen.extend(entries(&page));
        match page["next_before"].as_str() {
            Some(before) => query = format!("kind=action&limit=3&before={before}"),
            None => break,
        }
    }
    assert_eq!(seen, all);
    let newest = all[0]["time"].as_str().unwrap();
    let oldest = all[3]["time"].as_str().unwrap();
    assert_eq!(
        entries(&audit(ROOT, &format!("kind=action&since={newest}"))).len(),
        1
    );
    assert_eq!(
        entries(&audit(ROOT, &format!("kind=action&until={oldest}"))).len(),
        1
    );
    let future = audit(ROOT, "since=2200-01-01T00:00:00Z");
    assert!(entries(&future).is_empty() && future["next_before"].is_null());
    assert!(entries(&audit(ROOT, "until=2000-01-01T00:00:00Z")).is_empty());
    assert_eq!(
        server
            .call("GET", "/v1/admin/audit?kind=other", ROOT, None)
            .0,
        400
    );
    assert_eq!(
        server
            .call("GET", "/v1/admin/audit?since=today", ROOT, None)
            .0,
        400
    );

    // A namespace administrator keeps seeing only its own namespaces, whatever it asks for.
    let mine = entries(&audit(TEAM, "kind=action"));
    assert!(
        !mine.is_empty() && mine.iter().all(|e| e["namespace"] == "acme/web/prod"),
        "{mine:?}"
    );
    assert!(entries(&audit(TEAM, "namespace=other/app/prod")).is_empty());
    assert!(entries(&audit(TEAM, "kind=request")).is_empty());
}

#[test]
fn without_a_control_plane_the_history_says_the_scheduler_is_off() {
    let dir = Dir::new("pilotinsight");
    let token = "pilot-secret";
    let mut process = Command::new(env!("CARGO_BIN_EXE_latticelog-server"))
        .arg(dir.0.join("data"))
        .args(["pilot", "2"])
        .env("LATTICELOG_PILOT_TOKEN", token)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(process.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let address = line
        .trim()
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_owned();
    let get = |path: &str| {
        let (status, text) =
            http(&address, "GET", path, token, "application/json", b"", &[]).unwrap();
        (status, serde_json::from_str::<Value>(&text).unwrap())
    };
    let (status, history) = get("/v1/admin/metrics/history?range=1h");
    assert_eq!(status, 200, "{history}");
    assert_eq!(history["reason"], "scheduler_off");
    assert_eq!(history["points"], json!([]));
    assert!(history["collecting_since"].is_null());
    let (status, overview) = get("/v1/admin/overview");
    assert_eq!(status, 200, "{overview}");
    assert_eq!(overview["server"]["scheduler"], "off");
    let _ = process.kill();
    let _ = process.wait();
}

/// An unreachable remote copy must not hide the local backups: they are the ones to restore from while it is down.
#[test]
fn local_backups_stay_listed_when_the_remote_copy_is_unreachable() {
    use std::ffi::OsStr;
    let dir = Dir::new("remote-down");
    let secret = "not-a-real-secret-remote-down";
    let env = vec![
        ("LATTICELOG_S3_ENDPOINT", "http://127.0.0.1:1".to_owned()),
        ("LATTICELOG_S3_REGION", "us-east-1".to_owned()),
        ("AWS_ACCESS_KEY_ID", "remote-down-access".to_owned()),
        ("AWS_SECRET_ACCESS_KEY", secret.to_owned()),
    ];
    let server = Server::start_env(
        &dir.0,
        &[
            OsStr::new("--remote-backup"),
            OsStr::new("s3://nowhere/llog"),
        ],
        &env,
    );
    let ns = "acme/shop";
    assert_eq!(server.ingest(ROOT, ns, 1, 1, 20).0, 200);
    let (status, body) = server.call("POST", "/v1/admin/backup?ns=acme%2Fshop", ROOT, None);
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["error"], "remote_backup_failed", "{body}");
    let (status, listed) = server.call("GET", "/v1/admin/backups?ns=acme%2Fshop", ROOT, None);
    assert_eq!(status, 200, "{listed}");
    let backups = listed["backups"].as_array().unwrap();
    assert_eq!(backups.len(), 1, "{listed}");
    assert_eq!(backups[0]["local"], true);
    assert!(backups[0]["remote"].is_null(), "{listed}");
    assert!(
        listed["remote_error"]
            .as_str()
            .is_some_and(|e| !e.is_empty()),
        "{listed}"
    );
    assert!(!listed.to_string().contains(secret), "{listed}");
}

#[test]
fn jobs_can_become_manual_only_and_runs_are_paged() {
    let dir = Dir::new("manual-runs");
    let server = Server::start(&dir.0);
    assert_eq!(server.ingest(ROOT, "acme/shop", 1, 1, 10).0, 200);
    let job = server.ok(
        "POST",
        "/v1/admin/jobs",
        Some(json!({"kind": "verify", "namespace": "acme/shop", "every": "1h"})),
    );
    let id = job["id"].as_str().unwrap().to_owned();
    assert!(job["status"]["next_due"].is_string(), "{job}");
    let (status, body) = server.call(
        "PATCH",
        &format!("/v1/admin/jobs/{id}"),
        ROOT,
        Some(json!({"manual": true, "every": "2h"})),
    );
    assert_eq!(status, 400, "{body}");
    let manual = server.ok(
        "PATCH",
        &format!("/v1/admin/jobs/{id}"),
        Some(json!({"manual": true})),
    );
    assert!(
        manual["schedule"]["every"].is_null() && manual["schedule"]["cron"].is_null(),
        "{manual}"
    );
    assert!(manual["status"]["next_due"].is_null(), "{manual}");
    for _ in 0..3 {
        server.run_job(&id);
    }
    let all =
        server.ok("GET", &format!("/v1/admin/runs?job={id}&limit=1000"), None)["runs"].clone();
    let all = all.as_array().unwrap();
    assert_eq!(all.len(), 6, "a start and an end per run: {all:?}");
    let mut paged = Vec::new();
    let mut before: Option<String> = None;
    loop {
        let query = before
            .as_ref()
            .map_or(String::new(), |b| format!("&before={b}"));
        let page = server.ok(
            "GET",
            &format!("/v1/admin/runs?job={id}&limit=4{query}"),
            None,
        );
        paged.extend(page["runs"].as_array().unwrap().iter().cloned());
        match page["next_before"].as_str() {
            Some(next) => before = Some(next.to_owned()),
            None => break,
        }
    }
    assert_eq!(
        &paged, all,
        "the pages add up to the whole history, newest first"
    );
    // Still manual after its runs: nothing scheduled it again.
    let jobs = server.ok("GET", "/v1/admin/jobs", None);
    let shown = jobs["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|job| job["id"] == id.as_str())
        .unwrap();
    assert!(shown["status"]["next_due"].is_null(), "{shown}");
}

#[test]
fn a_namespace_lists_its_producers_compression_and_the_server_its_process() {
    let dir = Dir::new("producers");
    let server = Server::start(&dir.0);
    assert_eq!(server.ingest(ROOT, "acme/shop", 1, 1, 200).0, 200);
    assert_eq!(server.ingest(ROOT, "acme/shop", 2, 1, 50).0, 200);
    assert_eq!(server.ingest(ROOT, "acme/shop", 2, 51, 50).0, 200);
    let ns = server.ok("GET", "/v1/admin/namespace?ns=acme/shop", None);
    let producers = ns["producers"].as_array().unwrap();
    assert_eq!(producers.len(), 2, "{ns}");
    assert_eq!(
        producers[0]["through"], "100",
        "the most recently seen first: {producers:?}"
    );
    assert_eq!(producers[0]["batches"], 2);
    assert_eq!(producers[0]["records"], 100);
    assert!(producers[0]["last_seen"].is_string());
    assert_eq!(producers[1]["through"], "200");
    let compression = &ns["compression"];
    assert!(compression["blocks"].as_u64().unwrap() > 0, "{compression}");
    assert_eq!(
        compression["blocks"], compression["blocks_sampled"],
        "few blocks: all read"
    );
    let ratio = compression["ratio"].as_f64().unwrap();
    assert!(ratio > 1.0, "repetitive records compress: {compression}");
    assert!(
        compression["raw_bytes"].as_u64().unwrap() > compression["stored_bytes"].as_u64().unwrap()
    );
    // After a restart the cursors remain, what this process saw does not.
    server.stop();
    let server = Server::start(&dir.0);
    let ns = server.ok("GET", "/v1/admin/namespace?ns=acme/shop", None);
    let producers = ns["producers"].as_array().unwrap();
    assert_eq!(producers.len(), 2, "{ns}");
    assert!(
        producers
            .iter()
            .all(|p| p["last_seen"].is_null() && p["batches"].is_null()),
        "{producers:?}"
    );
    assert!(
        ns["compression"]["ratio"]
            .as_f64()
            .is_some_and(|r| (r - ratio).abs() < 1e-9),
        "{ns}"
    );
    let process = &server.ok("GET", "/v1/admin/overview", None)["server"]["process"];
    assert!(process["cores"].as_u64().unwrap() > 0, "{process}");
    if cfg!(any(target_os = "linux", windows)) {
        assert!(process["memory_bytes"].as_u64().unwrap() > 0, "{process}");
        assert!(process["cpu_seconds"].as_f64().is_some(), "{process}");
    }
    // A namespace administrator does not see the server's process.
    let (status, team) = server.call("GET", "/v1/admin/overview", TEAM, None);
    assert_eq!(status, 200);
    assert!(team["server"]["process"].is_null(), "{team}");
}

#[test]
fn alerts_are_acknowledged_silenced_and_kept_in_a_history() {
    let dir = Dir::new("alerting");
    let fast = [("LATTICELOG_ALERT_INTERVAL", "1".to_owned())];
    let server = Server::start_env(&dir.0, &[], &fast);
    let ns = "acme/web/prod";
    let id = format!("legal_hold:{ns}");
    assert_eq!(server.ingest(ROOT, ns, 1, 1, 10).0, 200);
    server.ok(
        "PATCH",
        &format!("/v1/admin/namespace?ns={ns}"),
        Some(json!({"legal_hold": true, "legal_hold_reason": "case 7"})),
    );
    let wait_for = |what: &str, check: &dyn Fn(&Value) -> bool| {
        let started = Instant::now();
        loop {
            let history = server.ok("GET", "/v1/admin/alerts/history", None);
            if check(&history) {
                return history;
            }
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "no {what}: {history}"
            );
            thread::sleep(Duration::from_millis(200));
        }
    };
    let has = |history: &Value, event: &str| {
        history["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["event"] == event && e["id"] == id.as_str())
    };
    wait_for("raised entry", &|h| has(h, "raised"));

    // Acknowledge: still listed, marked; an alert that is not raised cannot be acknowledged.
    let (status, _) = server.call(
        "POST",
        "/v1/admin/alerts/ack",
        ROOT,
        Some(json!({"id": "disk_low:"})),
    );
    assert_eq!(status, 404);
    server.ok(
        "POST",
        "/v1/admin/alerts/ack",
        Some(json!({"id": id, "note": "known, case 7"})),
    );
    let overview = server.ok("GET", "/v1/admin/overview", None);
    let alert = overview["alerts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == id.as_str())
        .unwrap()
        .clone();
    assert_eq!(alert["acknowledged"]["by"], "root", "{alert}");
    assert_eq!(alert["acknowledged"]["note"], "known, case 7");

    // Silence by kind needs a global administrator; by id, an administrator of that namespace.
    let silence = json!({"matcher": "legal_hold", "for": "1h", "reason": "audit week"});
    let (status, _) = server.call(
        "POST",
        "/v1/admin/alerts/silences",
        TEAM,
        Some(silence.clone()),
    );
    assert_eq!(status, 403);
    let (status, _) = server.call(
        "POST",
        "/v1/admin/alerts/silences",
        ROOT,
        Some(json!({"matcher": "legal_hold", "for": "31d", "reason": "x"})),
    );
    assert_eq!(status, 400, "longer than 30 days");
    let (status, _) = server.call(
        "POST",
        "/v1/admin/alerts/silences",
        ROOT,
        Some(json!({"matcher": "legal_hold", "for": "1h"})),
    );
    assert_eq!(status, 400, "a reason is required");
    let (status, mine) = server.call(
        "POST",
        "/v1/admin/alerts/silences",
        TEAM,
        Some(json!({"matcher": id, "for": "2h", "reason": "ours"})),
    );
    assert_eq!(status, 200, "{mine}");
    let made = server.ok("POST", "/v1/admin/alerts/silences", Some(silence));
    let overview = server.ok("GET", "/v1/admin/overview", None);
    assert_eq!(
        overview["silences"].as_array().unwrap().len(),
        2,
        "{overview}"
    );
    let alert = overview["alerts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == id.as_str())
        .unwrap()
        .clone();
    assert!(alert["silenced"]["id"].is_string(), "{alert}");
    let (_, team_view) = server.call("GET", "/v1/admin/overview", TEAM, None);
    assert_eq!(
        team_view["silences"].as_array().unwrap().len(),
        1,
        "the team sees its own silence only: {team_view}"
    );
    let (status, _) = server.call(
        "POST",
        &format!(
            "/v1/admin/alerts/silences/{}/remove",
            made["id"].as_str().unwrap()
        ),
        TEAM,
        None,
    );
    assert_eq!(status, 404, "the team cannot remove a server-wide silence");
    server.ok(
        "POST",
        &format!(
            "/v1/admin/alerts/silences/{}/remove",
            made["id"].as_str().unwrap()
        ),
        None,
    );
    server.ok(
        "POST",
        &format!(
            "/v1/admin/alerts/silences/{}/remove",
            mine["id"].as_str().unwrap()
        ),
        None,
    );

    // Lifting the hold clears the alert, which forgets its acknowledgement.
    server.ok(
        "PATCH",
        &format!("/v1/admin/namespace?ns={ns}"),
        Some(json!({"legal_hold": false})),
    );
    let history = wait_for("cleared entry", &|h| has(h, "cleared"));
    let events: Vec<&str> = history["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["id"] == id.as_str() || e["id"] == "legal_hold")
        .map(|e| e["event"].as_str().unwrap())
        .collect();
    assert_eq!(
        events,
        [
            "cleared",
            "unsilenced",
            "unsilenced",
            "silenced",
            "silenced",
            "acknowledged",
            "raised"
        ],
        "{history}"
    );
    // Raised again, it needs attention again: the acknowledgement went with the clearing.
    server.ok(
        "PATCH",
        &format!("/v1/admin/namespace?ns={ns}"),
        Some(json!({"legal_hold": true})),
    );
    let count = |h: &Value| {
        h["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["event"] == "raised" && e["id"] == id.as_str())
            .count()
    };
    let history = wait_for("second raised entry", &|h| count(h) == 2);
    let overview = server.ok("GET", "/v1/admin/overview", None);
    let alert = overview["alerts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == id.as_str())
        .unwrap()
        .clone();
    assert!(
        alert["acknowledged"].is_null() && alert["silenced"].is_null(),
        "{alert}"
    );
    let audit = server
        .ok("GET", "/v1/admin/audit?limit=50", None)
        .to_string();
    for action in ["alert.acknowledge", "alert.silence", "alert.unsilence"] {
        assert!(audit.contains(action), "{action} audited");
    }
    // The history survives a restart, and a restart raises nothing again.
    server.stop();
    let server = Server::start_env(&dir.0, &[], &fast);
    thread::sleep(Duration::from_millis(2500));
    let after = server.ok("GET", "/v1/admin/alerts/history", None);
    assert_eq!(
        after["entries"].as_array().unwrap().len(),
        history["entries"].as_array().unwrap().len(),
        "{after}"
    );
    // Paging: one at a time reaches every entry.
    let page = server.ok("GET", "/v1/admin/alerts/history?limit=1", None);
    assert_eq!(page["entries"].as_array().unwrap().len(), 1);
    assert!(page["next_before"].is_string());
}

/// `days` days before now, as RFC 3339 (UTC).
fn days_ago(days: u64) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - days * 86_400;
    let (day, rest) = ((secs / 86_400) as i64, secs % 86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

/// Sends records of the given (time, severity number, service) from `producer`, numbered from `first`.
fn send_records(
    server: &Server,
    token: &str,
    ns: &str,
    producer: u8,
    first: u64,
    records: &[(String, u8, &str)],
) -> (u16, String) {
    let mut body =
        String::from("{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n");
    for (i, (time, severity, service)) in records.iter().enumerate() {
        let seq = first + i as u64;
        body += &format!(
            "{{\"type\":\"record\",\"seq\":\"{seq}\",\"time\":\"{time}\",\"severity_number\":{severity},\
             \"service\":\"{service}\",\"event\":\"order.placed\",\"body\":\"order {seq} end\"}}\n"
        );
    }
    let count = records.len() as u64;
    let mut out = b"LLIB\x01\x01\x00\x00".to_vec();
    out.extend([producer; 16]);
    out.extend(first.to_le_bytes());
    out.extend((first + count - 1).to_le_bytes());
    out.extend((count as u32).to_le_bytes());
    out.extend(crc32fast::hash(body.as_bytes()).to_le_bytes());
    out.extend(body.as_bytes());
    server.request(
        "POST",
        "/v1/ingest",
        token,
        "application/vnd.latticelog.batch",
        &out,
        &[("LatticeLog-Namespace", ns), ("LatticeLog-Ack", "fsync")],
    )
}

impl Server {
    /// The producer sequence numbers (`order N end`) of the records a filter finds, ascending.
    fn orders(&self, ns: &str, filter: &str) -> Vec<u64> {
        let path = format!(
            "/v1/search?ns={ns}&limit=10000&where={}",
            filter
                .replace(' ', "%20")
                .replace('\'', "%27")
                .replace('=', "%3D")
                .replace('<', "%3C")
                .replace('>', "%3E")
        );
        let found = self.ok("GET", &path, None);
        let mut orders: Vec<u64> = found["events"]
            .as_array()
            .unwrap_or_else(|| panic!("{found}"))
            .iter()
            .map(|event| {
                event["body"]
                    .as_str()
                    .unwrap()
                    .split(' ')
                    .nth(1)
                    .unwrap()
                    .parse()
                    .unwrap()
            })
            .collect();
        orders.sort_unstable();
        orders
    }
}

#[test]
fn retention_by_record_class_rewrites_segments_and_respects_holds() {
    let dir = Dir::new("classes");
    let server = Server::start(&dir.0);
    let ns = "acme/web/prod";
    // Orders 1-10 debug (10 days old), 11-20 info (10 days), 21-30 warn (100 days), 31-40 error (100 days),
    // 41-50 fatal (400 days), 51-60 fatal (100 days).
    let mut records = Vec::new();
    for (severity, days) in [(5, 10), (9, 10), (13, 100), (17, 100), (21, 400), (21, 100)] {
        for _ in 0..10 {
            records.push((days_ago(days), severity, "checkout"));
        }
    }
    assert_eq!(send_records(&server, ROOT, ns, 1, 1, &records).0, 200);
    server.stop();
    let server = Server::start(&dir.0);
    let before: Vec<Value> = server.ok(
        "GET",
        &format!("/v1/search?ns={ns}&limit=100&where=body%20CONTAINS%20%27order%2015%20%27"),
        None,
    )["events"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(before.len(), 1);

    // A rule's filter must parse; keep and max_age exclude each other.
    let (status, error) = server.call(
        "PATCH",
        &format!("/v1/admin/namespace?ns={ns}"),
        ROOT,
        Some(json!({"retention": {"rules": [{"where": "level <=", "max_age": "7d"}]}})),
    );
    assert_eq!(status, 400, "{error}");
    let (status, _) = server.call(
        "PATCH",
        &format!("/v1/admin/namespace?ns={ns}"),
        ROOT,
        Some(json!({"retention": {"rules": [{"where": "level >= ERROR", "max_age": "7d", "keep": true}]}})),
    );
    assert_eq!(status, 400);

    // The example of the brief: debug 7 days, info 30, warning 90, error 180, critical 365.
    server.ok(
        "PATCH",
        &format!("/v1/admin/namespace?ns={ns}"),
        Some(json!({"retention": {"archive": true, "rules": [
            {"where": "level < INFO", "max_age": "7d", "name": "debug"},
            {"where": "level < WARN", "max_age": "30d", "name": "info"},
            {"where": "level < ERROR", "max_age": "90d", "name": "warning"},
            {"where": "level < FATAL", "max_age": "180d", "name": "error"},
            {"where": "TRUE", "max_age": "365d", "name": "critical"},
        ]}})),
    );
    // A namespace administrator may place a hold on records but not lift it.
    let held = server.call(
        "PATCH",
        &format!("/v1/admin/namespace?ns={ns}"),
        TEAM,
        Some(json!({"add_hold": {"where": "body STARTSWITH 'order 3 '", "reason": "case 42"}})),
    );
    assert_eq!(held.0, 200, "{}", held.1);
    let hold_id = held.1["holds"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(held.1["holds"][0]["by"], "team");
    let lifted = server.call(
        "PATCH",
        &format!("/v1/admin/namespace?ns={ns}"),
        TEAM,
        Some(json!({"remove_hold": hold_id})),
    );
    assert_eq!(lifted.0, 403, "{}", lifted.1);
    // Erasing a held record is refused; so is deleting the namespace.
    let (status, error) = server.call(
        "POST",
        &format!("/v1/admin/erase?ns={ns}&where=body%20STARTSWITH%20%27order%203%20%27"),
        ROOT,
        None,
    );
    assert_eq!(
        (status, error["error"].as_str()),
        (409, Some("records_held")),
        "{error}"
    );
    let (status, _) = server.call(
        "POST",
        &format!("/v1/admin/namespace/delete?ns={ns}&confirm={ns}"),
        ROOT,
        None,
    );
    assert_eq!(status, 409);
    // The active segment is never touched: order 61 is debug and 10 days old too. (The refused erasure above sealed
    // the segment that was active then.)
    assert_eq!(
        send_records(&server, ROOT, ns, 1, 61, &[(days_ago(10), 5, "checkout")]).0,
        200
    );

    let preview = server.ok(
        "POST",
        &format!("/v1/admin/retention?ns={ns}&dry_run=true"),
        None,
    );
    // Debug 1-10 except the held order 3 (9), warning 21-30 (10), critical 41-50 (10).
    assert_eq!(preview["records"], 29, "{preview}");
    assert_eq!(
        preview["by_rule"],
        json!({"debug": 9, "warning": 10, "critical": 10}),
        "{preview}"
    );
    assert_eq!(preview["protected_records"], 1, "{preview}");
    assert_eq!(
        server.orders(ns, "TRUE").len(),
        61,
        "a dry run removes nothing"
    );

    let job = server.ok(
        "POST",
        "/v1/admin/jobs",
        Some(json!({"kind": "retention", "namespace": ns, "every": "1d"})),
    );
    let run = server.run_job(job["id"].as_str().unwrap());
    assert_eq!(run["state"], "succeeded", "{run}");
    let result = &run["result"]["namespaces"][0];
    assert_eq!(result["records"], 29, "{run}");
    assert_eq!(result["rewritten"].as_array().unwrap().len(), 1, "{run}");
    let mut expected: Vec<u64> = vec![3];
    expected.extend(11..=20);
    expected.extend(31..=40);
    expected.extend(51..=61);
    assert_eq!(server.orders(ns, "TRUE"), expected);
    // Records kept by a rewrite keep their reference.
    let after = server.ok(
        "GET",
        &format!("/v1/search?ns={ns}&limit=100&where=body%20CONTAINS%20%27order%2015%20%27"),
        None,
    );
    assert_eq!(after["events"][0]["ref"], before[0]["ref"], "{after}");
    let reference = before[0]["ref"]
        .as_str()
        .unwrap()
        .replace('/', "%2F")
        .replace(':', "%3A");
    let (status, event) = server.call(
        "GET",
        &format!("/v1/events/{reference}?ns={ns}"),
        ROOT,
        None,
    );
    assert_eq!(status, 200, "{event}");
    // The original segment, with every record, was archived before the rewrite.
    let log = fs::read_to_string(
        dir.0
            .join("archive")
            .join(ns.replace('/', "~"))
            .join("ARCHIVE.jsonl"),
    )
    .unwrap();
    assert_eq!(log.lines().count(), 1, "{log}");

    // History of what was removed, and a second run that reads nothing again.
    let history = server.ok("GET", &format!("/v1/admin/retention/history?ns={ns}"), None);
    assert_eq!(
        history["entries"][0]["op"], "segment_rewritten",
        "{history}"
    );
    assert_eq!(history["entries"][0]["records_removed"], 29, "{history}");
    let again = server.ok("POST", &format!("/v1/admin/retention?ns={ns}"), None);
    assert_eq!(again["records"], 0, "{again}");
    assert_eq!(again["segments_evaluated"], 0, "{again}");
    assert_eq!(again["segments_skipped"], 1, "{again}");

    // Lifting the hold (any-namespace administrator) lets the next run remove order 3.
    server.ok(
        "PATCH",
        &format!("/v1/admin/namespace?ns={ns}"),
        Some(json!({"remove_hold": hold_id})),
    );
    let last = server.ok("POST", &format!("/v1/admin/retention?ns={ns}"), None);
    assert_eq!(last["records"], 1, "{last}");
    assert!(!server.orders(ns, "TRUE").contains(&3));
    let restarted = {
        server.stop();
        Server::start(&dir.0)
    };
    assert_eq!(
        restarted.orders(ns, "TRUE").len(),
        31,
        "the rewrite survives a restart"
    );
}

#[test]
fn a_size_cap_never_removes_records_a_rule_keeps() {
    let dir = Dir::new("classes-cap");
    let mut server = Server::start(&dir.0);
    // Four sealed segments of about 400 KiB each, with five errors each.
    for segment in 0..4u64 {
        let first = 1 + segment * 3995;
        let sent = server.ingest(ROOT, "capped", 1, first, 3995);
        assert_eq!(sent.0, 200, "{}", sent.1);
        let errors: Vec<(String, u8, &str)> =
            (0..5).map(|_| (days_ago(1), 17, "checkout")).collect();
        assert_eq!(
            send_records(&server, ROOT, "capped", 2, 1 + segment * 5, &errors).0,
            200
        );
        server.stop();
        server = Server::start(&dir.0);
    }
    let size = |server: &Server| {
        server.ok("GET", "/v1/admin/namespace?ns=capped", None)["usage"]["bytes"]
            .as_u64()
            .unwrap()
    };
    let before = size(&server);
    assert!(before > 1024 * 1024, "{before}");
    server.ok(
        "PATCH",
        "/v1/admin/namespace?ns=capped",
        Some(json!({"retention": {"max_mb": 1, "rules": [{"where": "level >= ERROR", "keep": true}]}})),
    );
    let result = server.ok("POST", "/v1/admin/retention?ns=capped", None);
    assert!(result["records"].as_u64().unwrap() > 0, "{result}");
    assert!(size(&server) <= 1024 * 1024 + 64 * 1024, "{result}");
    assert_eq!(
        server.orders("capped", "level >= ERROR").len(),
        20,
        "{result}"
    );
}

/// Every file under `dir` (recursively) that contains `needle`.
#[cfg(feature = "encryption")]
fn files_containing(dir: &Path, needle: &[u8]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_containing(&path, needle));
        } else if fs::read(&path)
            .is_ok_and(|data| data.windows(needle.len()).any(|window| window == needle))
        {
            found.push(path);
        }
    }
    found
}

#[cfg(feature = "encryption")]
fn security(server: &Server, ns: &str) -> Value {
    let status = server.ok("GET", "/v1/admin/security", None);
    status["namespaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["namespace"] == ns)
        .unwrap_or_else(|| panic!("{status}"))
        .clone()
}

#[cfg(feature = "encryption")]
#[test]
fn live_data_is_encrypted_rotated_migrated_and_restored() {
    use std::ffi::OsStr;
    let dir = Dir::new("live-encryption");
    let key = dir.0.join("kek.key");
    let (ok, created, _) = server_command(&[OsStr::new("keygen"), key.as_os_str()]);
    assert!(ok, "{created}");
    let with_key = [OsStr::new("--encryption-key-file"), key.as_os_str()];
    let encrypting = [with_key[0], with_key[1], OsStr::new("--encrypt-data")];
    let store = dir.0.join("data/ns/shop");
    let marker = b"order.placed";

    // Records written by a server that does not encrypt stay plaintext: the migration below has work to do.
    let server = Server::start_with(&dir.0, &with_key);
    assert_eq!(server.ingest(ROOT, "shop", 1, 1, 100).0, 200);
    server.stop();
    assert!(
        !files_containing(&store, marker).is_empty(),
        "plaintext segments to start from"
    );

    let server = Server::start_with(&dir.0, &encrypting);
    assert_eq!(server.ingest(ROOT, "shop", 1, 101, 100).0, 200);
    let status = security(&server, "shop");
    assert_eq!(status["encrypted"], true, "{status}");
    let first_key = status["data_keys"]["active"].as_str().unwrap().to_owned();
    assert_eq!(status["segments"]["plaintext"], 1, "{status}");
    assert!(
        !fs::read_to_string(store.join("KEYS.json"))
            .unwrap()
            .contains("\"key\"")
    );
    let reference = server.ok(
        "GET",
        "/v1/search?ns=shop&limit=1&where=body%20CONTAINS%20%27order%20150%20%27",
        None,
    )["events"][0]["ref"]
        .clone();

    // Migration rewrites the plaintext segment under the data key, keeping sequence numbers.
    let dry = server.ok("POST", "/v1/admin/keys/migrate?ns=shop&dry_run=true", None);
    assert_eq!(dry["segments_pending"], 1, "{dry}");
    let migrated = server.ok("POST", "/v1/admin/keys/migrate?ns=shop", None);
    assert_eq!(migrated["segments_rewritten"], 1, "{migrated}");
    server.stop();
    assert_eq!(
        files_containing(&store, marker),
        Vec::<PathBuf>::new(),
        "no record text is left in the clear"
    );

    // A restart reads everything back; the event reference still resolves.
    let server = Server::start_with(&dir.0, &encrypting);
    assert_eq!(server.orders("shop", "TRUE").len(), 200);
    let (status, event) = server.call(
        "GET",
        &format!(
            "/v1/events/{}?ns=shop",
            reference
                .as_str()
                .unwrap()
                .replace('/', "%2F")
                .replace(':', "%3A")
        ),
        ROOT,
        None,
    );
    assert_eq!(status, 200, "{event}");

    // Rotation: new segments use the new key, old ones keep opening; migration moves them over.
    let rotated = server.ok("POST", "/v1/admin/keys/rotate?ns=shop", None);
    let second_key = rotated["active"].as_str().unwrap().to_owned();
    assert_ne!(second_key, first_key);
    assert_eq!(server.ingest(ROOT, "shop", 1, 201, 50).0, 200);
    assert_eq!(server.orders("shop", "TRUE").len(), 250);
    let status = security(&server, "shop");
    assert!(
        status["segments"]["to_migrate"].as_u64().unwrap() > 0,
        "{status}"
    );
    server.ok("POST", "/v1/admin/keys/migrate?ns=shop", None);
    let status = security(&server, "shop");
    assert_eq!(status["segments"]["to_migrate"], 0, "{status}");
    assert_eq!(server.orders("shop", "TRUE").len(), 250);

    // Rewrapping under a rotated key-encryption key changes KEYS.json, not the records.
    let (ok, rotated_kek, _) = server_command(&[
        OsStr::new("keygen"),
        key.as_os_str(),
        OsStr::new("--rotate"),
    ]);
    assert!(ok, "{rotated_kek}");
    server.stop();
    let server = Server::start_with(&dir.0, &encrypting);
    let rewrapped = server.ok("POST", "/v1/admin/keys/rewrap", None);
    assert_eq!(rewrapped["rewrapped"]["shop"], 2, "{rewrapped}");
    assert_eq!(server.orders("shop", "TRUE").len(), 250);

    // Backups carry the wrapped data keys; restores read the encrypted segments.
    let job = server.ok(
        "POST",
        "/v1/admin/jobs",
        Some(json!({"kind": "backup", "namespace": "shop"})),
    );
    let run = server.run_job(job["id"].as_str().unwrap());
    assert_eq!(run["state"], "succeeded", "{run}");
    let name = run["result"]["namespaces"][0]["backup"]
        .as_str()
        .unwrap()
        .to_owned();
    let backup = dir.0.join("backups/shop").join(&name);
    assert!(backup.join("KEYS.json").is_file());
    let restored = server.ok(
        "POST",
        &format!(
            "/v1/admin/namespace/restore?ns=shop-copy&from=shop&backup={name}&confirm=shop-copy"
        ),
        None,
    );
    assert_eq!(restored["records"], 250, "{restored}");
    assert_eq!(server.orders("shop-copy", "TRUE").len(), 250);
    server.stop();
    let (ok, offline, _) = server_command(&[
        OsStr::new("verify-backup"),
        backup.as_os_str(),
        OsStr::new("--key-file"),
        key.as_os_str(),
    ]);
    assert!(ok && offline["records"] == 250, "{offline}");
    let (ok, offline, _) = server_command(&[OsStr::new("verify-backup"), backup.as_os_str()]);
    assert!(
        !ok,
        "without the key the segments cannot be read: {offline}"
    );

    // Without the key provider an encrypted namespace is unavailable, with a clear error, not empty.
    let server = Server::start(&dir.0);
    let (status, refused) = server.call("GET", "/v1/search?ns=shop&limit=1", ROOT, None);
    assert_eq!(status, 503, "{refused}");
    assert_eq!(refused["error"], "keys_unavailable", "{refused}");
    server.stop();
    // The same with a different key-encryption key.
    let other = dir.0.join("other.key");
    assert!(server_command(&[OsStr::new("keygen"), other.as_os_str()]).0);
    let server = Server::start_with(
        &dir.0,
        &[OsStr::new("--encryption-key-file"), other.as_os_str()],
    );
    let (status, refused) = server.call("GET", "/v1/search?ns=shop&limit=1", ROOT, None);
    assert_eq!(status, 503, "{refused}");
    server.stop();

    // A reader without data keys (the local CLI) reports the segments as encrypted instead of reading garbage.
    let output = Command::new(env!("CARGO_BIN_EXE_latticelog"))
        .args([OsStr::new("verify"), store.as_os_str()])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("encrypted"), "{text}");

    // Turning encryption off and migrating writes plaintext again.
    let server = Server::start_with(&dir.0, &with_key);
    let back = server.ok("POST", "/v1/admin/keys/migrate?ns=shop", None);
    assert_eq!(back["target"], "plaintext", "{back}");
    assert_eq!(security(&server, "shop")["segments"]["by_key"], json!({}));
    assert_eq!(server.orders("shop", "TRUE").len(), 250);
    server.stop();
}

/// The segment files (`.llog`) and stubs (`.remote`) of a namespace's store.
fn segment_files(store: &Path) -> (usize, usize) {
    let (mut local, mut stubs) = (0, 0);
    for entry in fs::read_dir(store.join("segments")).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        local += usize::from(name.ends_with(".llog"));
        stubs += usize::from(name.ends_with(".remote"));
    }
    (local, stubs)
}

#[test]
fn segments_move_to_object_storage_stay_queryable_and_survive_interruptions() {
    use std::ffi::OsStr;
    let Some(lab) = S3Lab::from_env("tiers") else {
        return;
    };
    let target = lab.target();
    let (ok, checked, error) = lab.command(&[
        OsStr::new("remote"),
        OsStr::new("check"),
        OsStr::new("--create-bucket"),
        OsStr::new("--remote-backup"),
        OsStr::new(&target),
    ]);
    assert!(ok && checked["ok"] == true, "{checked} {error}");
    let dir = Dir::new("tiers");
    let options = [OsStr::new("--tier-storage"), OsStr::new(&target)];
    let env = lab.env(&lab.secret_key);
    let start = |extra: &[(&str, String)]| {
        let mut all = env.clone();
        all.extend(extra.iter().cloned());
        Server::start_env(&dir.0, &options, &all)
    };
    let ns = "tiered";
    let store = dir.0.join("data/ns/tiered");
    // Three sealed segments of month-old records, and recent ones.
    let mut server = start(&[]);
    for batch in 0..3u64 {
        let records: Vec<_> = (0..10).map(|_| (days_ago(30), 9, "checkout")).collect();
        assert_eq!(
            send_records(&server, ROOT, ns, 1, 1 + batch * 10, &records).0,
            200
        );
        server.stop();
        server = start(&[]);
    }
    let recent: Vec<_> = (0..10).map(|_| (days_ago(1), 9, "checkout")).collect();
    assert_eq!(send_records(&server, ROOT, ns, 1, 31, &recent).0, 200);
    let all: Vec<u64> = (1..=40).collect();
    assert_eq!(server.orders(ns, "TRUE"), all);
    let reference = server.ok(
        "GET",
        &format!("/v1/search?ns={ns}&limit=1&where=body%20CONTAINS%20%27order%2015%20%27"),
        None,
    )["events"][0]["ref"]
        .as_str()
        .unwrap()
        .replace('/', "%2F")
        .replace(':', "%3A");

    // A policy is needed, and checked.
    let (status, refused) =
        server.call("POST", &format!("/v1/admin/tiers/run?ns={ns}"), ROOT, None);
    assert_eq!(
        (status, refused["error"].as_str()),
        (409, Some("no_tiering")),
        "{refused}"
    );
    let (status, _) = server.call(
        "PATCH",
        &format!("/v1/admin/namespace?ns={ns}"),
        ROOT,
        Some(json!({"tiering": {"warm_after": "7d", "cold_after": "1d"}})),
    );
    assert_eq!(status, 400, "cold before warm is refused");
    server.ok(
        "PATCH",
        &format!("/v1/admin/namespace?ns={ns}"),
        Some(json!({"tiering": {"warm_after": "7d"}})),
    );
    let dry = server.ok(
        "POST",
        &format!("/v1/admin/tiers/run?ns={ns}&dry_run=true"),
        None,
    );
    assert_eq!(dry["moved_to_warm"].as_array().unwrap().len(), 3, "{dry}");
    server.stop();

    // A crash after each step of the move leaves every segment local and readable; the next run completes.
    for phase in ["uploaded", "stubbed", "swapped"] {
        let server = start(&[("LATTICELOG_TIER_CRASH", phase.to_owned())]);
        let answer = http(
            &server.address,
            "POST",
            &format!("/v1/admin/tiers/run?ns={ns}"),
            ROOT,
            "application/json",
            b"",
            &[],
        );
        assert!(
            answer.is_none_or(|(status, _)| status != 200),
            "{phase}: the server should have stopped"
        );
        server.kill();
        let server = start(&[]);
        assert_eq!(server.orders(ns, "TRUE"), all, "after a crash at {phase}");
        let tiers = server.ok("GET", &format!("/v1/admin/tiers?ns={ns}"), None);
        assert_eq!(tiers["totals"]["hot"]["segments"], 4, "{phase}: {tiers}");
        assert_eq!(
            segment_files(&store).1,
            0,
            "{phase}: no stub is left behind"
        );
        server.stop();
    }

    // The move itself: segments leave local disk and stay queryable through ranged reads.
    let server = start(&[]);
    let moved = server.ok("POST", &format!("/v1/admin/tiers/run?ns={ns}"), None);
    assert_eq!(
        moved["moved_to_warm"].as_array().unwrap().len(),
        3,
        "{moved}"
    );
    assert_eq!(
        segment_files(&store),
        (1, 3),
        "one local segment, three stubs"
    );
    let found = server.ok("GET", &format!("/v1/search?ns={ns}&limit=100"), None);
    assert_eq!(found["events"].as_array().unwrap().len(), 40, "{found}");
    assert_eq!(
        found["stats"]["remote_segments_read"], 3,
        "{}",
        found["stats"]
    );
    assert!(found["stats"]["remote_bytes_read"].as_u64().unwrap() > 0);
    // Pruning still works from the local footer: a query on recent records reads nothing remote.
    let narrow = server.ok(
        "GET",
        &format!("/v1/search?ns={ns}&limit=100&since={}", days_ago(3)),
        None,
    );
    assert_eq!(
        narrow["stats"]["remote_segments_read"], 0,
        "{}",
        narrow["stats"]
    );
    // The second read of the same blocks comes from the cache.
    server.ok("GET", &format!("/v1/search?ns={ns}&limit=100"), None);
    let tiers = server.ok("GET", &format!("/v1/admin/tiers?ns={ns}"), None);
    assert!(tiers["cache"]["hits"].as_u64().unwrap() >= 3, "{tiers}");
    assert_eq!(tiers["totals"]["warm"]["segments"], 3, "{tiers}");
    assert_eq!(tiers["totals"]["warm"]["records"], 30, "{tiers}");
    let (status, event) = server.call(
        "GET",
        &format!("/v1/events/{reference}?ns={ns}"),
        ROOT,
        None,
    );
    assert_eq!(status, 200, "{event}");
    server.stop();

    // After a restart the remote segments open from their stubs.
    let server = start(&[]);
    assert_eq!(server.orders(ns, "TRUE"), all);
    // A rewrite (erasure) reads a remote segment by ranges and writes its output locally.
    let erased = server.ok(
        "POST",
        &format!("/v1/admin/erase?ns={ns}&where=body%20STARTSWITH%20%27order%205%20%27"),
        None,
    );
    assert_eq!(erased["records"], 1, "{erased}");
    let without_five: Vec<u64> = all.iter().copied().filter(|order| *order != 5).collect();
    assert_eq!(server.orders(ns, "TRUE"), without_five);
    // Backups copy remote segments in full; the restored copy is local and complete.
    let job = server.ok(
        "POST",
        "/v1/admin/jobs",
        Some(json!({"kind": "backup", "namespace": ns})),
    );
    let run = server.run_job(job["id"].as_str().unwrap());
    assert_eq!(run["state"], "succeeded", "{run}");
    let name = run["result"]["namespaces"][0]["backup"]
        .as_str()
        .unwrap()
        .to_owned();
    server.ok(
        "POST",
        &format!("/v1/admin/namespace/restore?ns=copy&from={ns}&backup={name}&confirm=copy"),
        None,
    );
    assert_eq!(server.orders("copy", "TRUE"), without_five);
    assert_eq!(segment_files(&dir.0.join("data/ns/copy")).1, 0);
    // Verification checks remote objects without downloading them.
    let verified = server.ok("POST", &format!("/v1/admin/verify?ns={ns}"), None);
    assert_eq!(verified["ok"], true, "{verified}");

    // Cold: an archival storage class; queries skip those segments and say so; a recall brings one back.
    server.ok("PATCH", &format!("/v1/admin/namespace?ns={ns}"),
        Some(json!({"tiering": {"warm_after": "7d", "cold_after": "20d", "cold_storage_class": "STANDARD_IA"}})));
    thread::sleep(Duration::from_millis(1500)); // past the sweep grace of the erased segment's object
    let cooled = server.ok("POST", &format!("/v1/admin/tiers/run?ns={ns}"), None);
    let cold = cooled["moved_to_cold"].as_array().unwrap();
    assert_eq!(
        cold.len(),
        2,
        "two remote segments are left after the erasure moved one back: {cooled}"
    );
    assert!(
        cooled["sweep"]["deleted"].as_u64().unwrap() >= 1,
        "the erased segment's object is swept: {cooled}"
    );
    let partial = server.ok("GET", &format!("/v1/search?ns={ns}&limit=100"), None);
    assert_eq!(
        partial["coverage"]["partial_results"], true,
        "{}",
        partial["coverage"]
    );
    assert_eq!(
        partial["stats"]["cold_segments_skipped"], 2,
        "{}",
        partial["stats"]
    );
    let segment = cold[0]["segment"].as_u64().unwrap();
    let recalled = server.ok(
        "POST",
        &format!("/v1/admin/tiers/recall?ns={ns}&segment={segment}"),
        None,
    );
    assert_eq!(recalled["tier"], "hot", "{recalled}");
    let after = server.ok("GET", &format!("/v1/search?ns={ns}&limit=100"), None);
    assert_eq!(
        after["stats"]["cold_segments_skipped"], 1,
        "{}",
        after["stats"]
    );
    server.stop();

    // A crash during a recall, after the download was renamed into place and before the catalog swap: at the
    // restart the local file wins, the stub goes, and nothing is lost or counted twice.
    let other = cold[1]["segment"].as_u64().unwrap();
    let server = start(&[("LATTICELOG_TIER_CRASH", "recalled".to_owned())]);
    let answer = http(
        &server.address,
        "POST",
        &format!("/v1/admin/tiers/recall?ns={ns}&segment={other}"),
        ROOT,
        "application/json",
        b"",
        &[],
    );
    assert!(
        answer.as_ref().is_none_or(|(status, _)| *status != 200),
        "recalled: the server should have stopped"
    );
    server.kill();
    let server = start(&[]);
    assert_eq!(
        server.orders(ns, "TRUE"),
        without_five,
        "after a crash during a recall"
    );
    let tiers = server.ok("GET", &format!("/v1/admin/tiers?ns={ns}"), None);
    assert_eq!(
        tiers["totals"]["cold"]["segments"].as_u64().unwrap_or(0),
        0,
        "{tiers}"
    );
    // The recalled segment is local and its stub is gone; the one warm segment (the erasure's output, moved by the
    // run above) keeps its stub.
    assert!(
        store
            .join(format!("segments/seg-{other:010}.llog"))
            .is_file()
    );
    assert!(
        !store
            .join(format!("segments/seg-{other:010}.remote"))
            .exists()
    );
    assert_eq!(segment_files(&store).1, 1, "{tiers}");
    let all_read = server.ok("GET", &format!("/v1/search?ns={ns}&limit=100"), None);
    assert_eq!(
        (
            all_read["stats"]["cold_segments_skipped"].as_u64(),
            all_read["events"].as_array().map(Vec::len)
        ),
        (Some(0), Some(39)),
        "{}",
        all_read["stats"]
    );
    server.stop();
}

// ---------------------------------------------------------------------------------------------------------------
// Automatic failover with a witness (ADR-0017, 2026-12-11).

/// A TCP proxy the test can cut (a network partition) and point at a new address (a restarted server).
struct Proxy {
    address: String,
    target: std::sync::Arc<std::sync::Mutex<String>>,
    open: std::sync::Arc<std::sync::atomic::AtomicBool>,
    streams: std::sync::Arc<std::sync::Mutex<Vec<TcpStream>>>,
}

impl Proxy {
    fn to(target: &str) -> Self {
        use std::sync::{Arc, Mutex, atomic::AtomicBool};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let target = Arc::new(Mutex::new(target.to_owned()));
        let open = Arc::new(AtomicBool::new(true));
        let streams: Arc<Mutex<Vec<TcpStream>>> = Arc::default();
        let (to, gate, all) = (target.clone(), open.clone(), streams.clone());
        thread::spawn(move || {
            for client in listener.incoming() {
                let Ok(client) = client else { continue };
                if !gate.load(std::sync::atomic::Ordering::Acquire) {
                    continue; // dropped: the connection is reset
                }
                let destination = to.lock().unwrap().clone();
                let Ok(server) = TcpStream::connect(&destination) else {
                    continue;
                };
                {
                    let mut all = all.lock().unwrap();
                    all.push(client.try_clone().unwrap());
                    all.push(server.try_clone().unwrap());
                }
                for (mut from, mut into) in [
                    (client.try_clone().unwrap(), server.try_clone().unwrap()),
                    (server, client),
                ] {
                    thread::spawn(move || {
                        let _ = std::io::copy(&mut from, &mut into);
                        let _ = into.shutdown(std::net::Shutdown::Both);
                    });
                }
            }
        });
        Self {
            address,
            target,
            open,
            streams,
        }
    }

    fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    /// Cuts every connection through the proxy and refuses new ones.
    fn cut(&self) {
        self.open.store(false, std::sync::atomic::Ordering::Release);
        for stream in self.streams.lock().unwrap().drain(..) {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }

    fn heal(&self, target: Option<&str>) {
        if let Some(target) = target {
            *self.target.lock().unwrap() = target.to_owned();
        }
        self.open.store(true, std::sync::atomic::Ordering::Release);
    }
}

const LEASE: &str = "1s";

fn start_witness(root: &Path) -> Server {
    Server::start_with(root, &[std::ffi::OsStr::new("--witness-server")])
}

fn start_auto_replica(root: &Path, witness: &str) -> Server {
    use std::ffi::OsStr;
    Server::start_env(
        root,
        &[
            OsStr::new("--replica"),
            OsStr::new("--auto-failover"),
            OsStr::new("--witness"),
            OsStr::new(witness),
            OsStr::new("--lease-ttl"),
            OsStr::new(LEASE),
        ],
        &[("LATTICELOG_WITNESS_TOKEN", REPLICATOR.into())],
    )
}

fn start_leased_primary(root: &Path, replica: &str, witness: &str) -> Server {
    use std::ffi::OsStr;
    Server::start_env(
        root,
        &[
            OsStr::new("--replicate-to"),
            OsStr::new(replica),
            OsStr::new("--replicated-ack-timeout"),
            OsStr::new("5s"),
            OsStr::new("--witness"),
            OsStr::new(witness),
            OsStr::new("--lease-ttl"),
            OsStr::new(LEASE),
        ],
        &[
            ("LATTICELOG_REPLICA_TOKEN", REPLICATOR.into()),
            ("LATTICELOG_WITNESS_TOKEN", REPLICATOR.into()),
        ],
    )
}

fn holds_lease(server: &Server) -> bool {
    role(server)["lease"]["held"] == true
}

#[test]
fn a_replica_takes_over_automatically_when_the_primary_dies_and_the_old_primary_is_fenced() {
    let (w_dir, p_dir, r_dir) = (
        Dir::new("fo-witness"),
        Dir::new("fo-primary"),
        Dir::new("fo-replica"),
    );
    let witness = start_witness(&w_dir.0);
    let w_url = format!("http://{}", witness.address);
    let replica = start_auto_replica(&r_dir.0, &w_url);
    let r_url = format!("http://{}", replica.address);
    let primary = start_leased_primary(&p_dir.0, &r_url, &w_url);
    eventually("the primary holds its lease", || holds_lease(&primary));
    let (status, text) = primary.ingest_ack(ROOT, "shop", 1, 1, 50, "replicated");
    assert_eq!(status, 200, "{text}");

    // While the primary renews, the replica stays a replica, and a manual promotion is refused too.
    thread::sleep(Duration::from_secs(3));
    assert_eq!(role(&replica)["role"], "replica");
    let (status, refused) =
        replica.call("POST", "/v1/admin/ha/promote?confirm=promote", ROOT, None);
    assert_eq!(
        (status, refused["error"].as_str()),
        (409, Some("lease_held")),
        "{refused}"
    );
    let state = witness.ok("GET", "/v1/admin/ha", None);
    assert_eq!(state["witness"]["epoch"], 1, "{state}");
    assert_eq!(
        state["witness"]["holder"],
        role(&primary)["node"],
        "{state}"
    );

    // The primary dies: once its lease ran out at the witness, the replica is promoted with the next epoch.
    let killed = Instant::now();
    primary.kill();
    eventually("the replica is promoted", || {
        role(&replica)["role"] == "primary"
    });
    let took = killed.elapsed();
    assert!(
        took >= Duration::from_millis(600),
        "not before the lease ran out: {took:?}"
    );
    let promoted = role(&replica);
    assert_eq!(
        (promoted["epoch"].as_u64(), promoted["promoted_by"].as_str()),
        (Some(2), Some("automatic")),
        "{promoted}"
    );
    eventually("the new primary holds its lease", || holds_lease(&replica));
    assert_eq!(
        replica.records("shop"),
        50,
        "replicated records survive the failover"
    );
    let (status, text) = replica.ingest(ROOT, "shop", 2, 1, 10);
    assert_eq!(status, 200, "the new primary accepts producers: {text}");
    let audit = replica.ok("GET", "/v1/admin/audit?action=ha.failover", None);
    assert!(audit.to_string().contains("ha.failover"), "{audit}");

    // The old primary comes back with the same command line: it is refused by the witness and fences itself.
    let old = start_leased_primary(&p_dir.0, &r_url, &w_url);
    eventually("the old primary is fenced", || {
        role(&old)["role"] == "fenced"
    });
    let (status, text) = old.ingest(ROOT, "shop", 3, 1, 5);
    assert_eq!(
        (status, body(&text)["error"].clone()),
        (409, json!("fenced")),
        "{text}"
    );
    old.stop();

    // The promoted server restarts with its replica flags and stays the primary (the witness still names it).
    replica.stop();
    let again = start_auto_replica(&r_dir.0, &w_url);
    assert_eq!(role(&again)["role"], "primary");
    eventually("the restarted primary renews its lease", || {
        holds_lease(&again)
    });
    let (status, text) = again.ingest(ROOT, "shop", 2, 11, 5);
    assert_eq!(status, 200, "{text}");
    again.stop();
    witness.stop();
}

#[test]
fn a_partitioned_primary_stops_writing_before_the_replica_takes_over() {
    let (w_dir, p_dir, r_dir) = (
        Dir::new("part-witness"),
        Dir::new("part-primary"),
        Dir::new("part-replica"),
    );
    let witness = start_witness(&w_dir.0);
    let w_url = format!("http://{}", witness.address);
    let replica = start_auto_replica(&r_dir.0, &w_url);
    let r_url = format!("http://{}", replica.address);
    // Only the primary's path to the witness goes through the proxy: an asymmetric partition.
    let to_witness = Proxy::to(&witness.address);
    let primary = start_leased_primary(&p_dir.0, &r_url, &to_witness.url());
    eventually("the primary holds its lease", || holds_lease(&primary));

    // Producers write to whichever server accepts, every 20 ms, before and after the cut.
    let (mut p_next, mut r_next) = (1u64, 1u64);
    let mut p_last_ok = None;
    let mut r_first_ok = None;
    let mut p_refusals = std::collections::BTreeSet::new();
    let started = Instant::now();
    let mut cut_at = None;
    while started.elapsed() < Duration::from_secs(12)
        && r_first_ok.is_none_or(|at: Instant| at.elapsed() < Duration::from_secs(1))
    {
        if cut_at.is_none() && started.elapsed() > Duration::from_millis(500) {
            to_witness.cut();
            cut_at = Some(Instant::now());
        }
        let (status, text) = primary.ingest(ROOT, "probe", 5, p_next, 1);
        if status == 200 {
            p_next += 1;
            p_last_ok = Some(Instant::now());
        } else if let Some(code) = body(&text)["error"].as_str() {
            p_refusals.insert(code.to_owned());
        }
        let (status, _) = replica.ingest(ROOT, "probe", 6, r_next, 1);
        if status == 200 {
            r_next += 1;
            r_first_ok.get_or_insert_with(Instant::now);
        }
        thread::sleep(Duration::from_millis(20));
    }
    let cut_at = cut_at.unwrap();
    let r_first_ok = r_first_ok.expect("the replica took over");
    let p_last_ok = p_last_ok.expect("the primary wrote before the cut");
    assert!(
        p_last_ok < r_first_ok,
        "never two writers: the primary's last write precedes the replica's first"
    );
    assert!(
        p_last_ok.duration_since(cut_at) < Duration::from_secs(1),
        "the primary stopped within its lease"
    );
    assert!(p_refusals.contains("lease_lost"), "{p_refusals:?}");
    // The old primary still reaches the replica: its next replication request is refused and fences it.
    eventually("the partitioned primary is fenced", || {
        role(&primary)["role"] == "fenced"
    });
    assert_eq!(role(&replica)["epoch"], 2);
    primary.stop();
    replica.stop();
    witness.stop();
}

#[test]
fn without_its_witness_a_primary_stops_writing_and_no_replica_is_promoted() {
    let (w_dir, p_dir, r_dir) = (
        Dir::new("wd-witness"),
        Dir::new("wd-primary"),
        Dir::new("wd-replica"),
    );
    let witness = start_witness(&w_dir.0);
    let proxy = Proxy::to(&witness.address);
    let replica = start_auto_replica(&r_dir.0, &proxy.url());
    let r_url = format!("http://{}", replica.address);
    let primary = start_leased_primary(&p_dir.0, &r_url, &proxy.url());
    eventually("the primary holds its lease", || holds_lease(&primary));
    assert_eq!(primary.ingest(ROOT, "shop", 1, 1, 10).0, 200);

    // The witness stops: the primary refuses writes once its lease ends, and the replica cannot be promoted.
    proxy.cut();
    witness.kill();
    eventually("the primary refuses writes", || {
        let (status, text) = primary.ingest(ROOT, "shop", 1, 11, 1);
        status == 503 && body(&text)["error"] == "lease_lost"
    });
    thread::sleep(Duration::from_secs(3));
    assert_eq!(
        role(&replica)["role"],
        "replica",
        "no promotion without the witness"
    );
    assert_eq!(role(&primary)["role"], "primary");
    let (status, refused) =
        replica.call("POST", "/v1/admin/ha/promote?confirm=promote", ROOT, None);
    assert_eq!(
        (status, refused["error"].as_str()),
        (503, Some("witness_unavailable")),
        "{refused}"
    );

    // The witness restarts from its file: it waits a lease time, then the same holder renews and writes resume.
    let witness = start_witness(&w_dir.0);
    proxy.heal(Some(&witness.address));
    eventually("the primary renews its lease", || holds_lease(&primary));
    let (status, text) = primary.ingest(ROOT, "shop", 1, 11, 5);
    assert_eq!(status, 200, "{text}");
    thread::sleep(Duration::from_secs(2));
    assert_eq!(
        role(&replica)["role"],
        "replica",
        "the restarted witness did not hand the lease to the replica"
    );
    assert_eq!(role(&primary)["epoch"], 1);
    primary.stop();
    replica.stop();
    witness.stop();
}

#[cfg(feature = "encryption")]
/// A request to the OpenBao (or Vault) lab with `token`; returns the status and the JSON answer.
fn bao(address: &str, token: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
    let body = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    let (status, text) = http(
        address,
        method,
        &format!("/v1/{path}"),
        token,
        "application/json",
        body.as_bytes(),
        &[],
    )
    .expect("OpenBao answers");
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

#[cfg(feature = "encryption")]
#[test]
fn data_keys_wrapped_by_openbao_transit_survive_restarts_rotation_and_revocation() {
    use std::ffi::OsStr;
    let var = |key: &str| std::env::var(key).ok().filter(|value| !value.is_empty());
    let (Some(url), Some(root)) = (
        var("LATTICELOG_TEST_VAULT"),
        var("LATTICELOG_TEST_VAULT_TOKEN"),
    ) else {
        eprintln!("skipped: LATTICELOG_TEST_VAULT and LATTICELOG_TEST_VAULT_TOKEN are not set");
        return;
    };
    let address = url
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_owned();
    // A transit mount of this test's own, a key, and a token that may only use that key.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mount = format!("transit-{}-{nanos}", std::process::id());
    let (status, answer) = bao(
        &address,
        &root,
        "POST",
        &format!("sys/mounts/{mount}"),
        json!({"type": "transit"}),
    );
    assert!(status == 204 || status == 200, "{status} {answer}");
    let (status, answer) = bao(
        &address,
        &root,
        "POST",
        &format!("{mount}/keys/latticelog"),
        Value::Null,
    );
    assert!(status == 204 || status == 200, "{status} {answer}");
    let policy = format!(
        "path \"{mount}/keys/latticelog\" {{ capabilities = [\"read\"] }}\n\
         path \"{mount}/encrypt/latticelog\" {{ capabilities = [\"update\"] }}\n\
         path \"{mount}/decrypt/latticelog\" {{ capabilities = [\"update\"] }}\n"
    );
    let (status, answer) = bao(
        &address,
        &root,
        "PUT",
        &format!("sys/policies/acl/{mount}"),
        json!({"policy": policy}),
    );
    assert!(status == 204 || status == 200, "{status} {answer}");
    let (status, answer) = bao(
        &address,
        &root,
        "POST",
        "auth/token/create",
        json!({"policies": [mount], "no_default_policy": true}),
    );
    assert_eq!(status, 200, "{answer}");
    let token = answer["auth"]["client_token"].as_str().unwrap().to_owned();

    let dir = Dir::new("openbao");
    let kms = format!("vault-transit://{mount}/latticelog");
    let options = [
        OsStr::new("--encrypt-data"),
        OsStr::new("--kms"),
        OsStr::new(&kms),
    ];
    let env = [("VAULT_ADDR", url.clone()), ("VAULT_TOKEN", token.clone())];
    let store = dir.0.join("data/ns/shop");
    let marker = b"order.placed";

    // Records are sealed under a data key that OpenBao wrapped; neither the data key nor the text is on disk.
    let server = Server::start_env(&dir.0, &options, &env);
    assert_eq!(server.ingest(ROOT, "shop", 1, 1, 100).0, 200);
    let status = server.ok("GET", "/v1/admin/security", None);
    assert_eq!(status["provider"]["kind"], "vault-transit", "{status}");
    assert_eq!(status["provider"]["mount"], mount, "{status}");
    assert!(
        !status.to_string().contains(&token),
        "the token is never shown"
    );
    server.stop();
    let keys = fs::read_to_string(store.join("KEYS.json")).unwrap();
    assert!(keys.contains("vault:v1:"), "{keys}");
    assert!(keys.contains("vault:latticelog:v1"), "{keys}");
    assert!(!keys.contains("\"key\""), "{keys}");
    assert_eq!(
        files_containing(&store, marker),
        Vec::<PathBuf>::new(),
        "no record text in the clear"
    );

    // A restart unwraps the data key through OpenBao and reads everything back.
    let server = Server::start_env(&dir.0, &options, &env);
    assert_eq!(server.orders("shop", "TRUE").len(), 100);

    // The key is rotated in OpenBao; a rewrap moves every data key to the new version.
    let (status, answer) = bao(
        &address,
        &root,
        "POST",
        &format!("{mount}/keys/latticelog/rotate"),
        Value::Null,
    );
    assert!(status == 204 || status == 200, "{status} {answer}");
    let rewrapped = server.ok("POST", "/v1/admin/keys/rewrap", None);
    assert_eq!(rewrapped["kek"], "vault:latticelog:v2", "{rewrapped}");
    assert_eq!(rewrapped["rewrapped"]["shop"], 1, "{rewrapped}");
    assert_eq!(server.ingest(ROOT, "shop", 1, 101, 50).0, 200);
    server.stop();
    let keys = fs::read_to_string(store.join("KEYS.json")).unwrap();
    assert!(
        keys.contains("vault:v2:") && !keys.contains("vault:v1:"),
        "{keys}"
    );
    let server = Server::start_env(&dir.0, &options, &env);
    assert_eq!(server.orders("shop", "TRUE").len(), 150);
    server.stop();

    // Revoking the token in OpenBao cuts the server off its data: the namespace cannot be opened, and nothing leaks.
    let (status, answer) = bao(
        &address,
        &root,
        "POST",
        "auth/token/revoke",
        json!({"token": token}),
    );
    assert!(status == 204 || status == 200, "{status} {answer}");
    let server = Server::start_env(&dir.0, &options, &env);
    let (status, refused) = server.call("GET", "/v1/search?ns=shop&limit=1", ROOT, None);
    assert_eq!(
        (status, refused["error"].as_str()),
        (503, Some("keys_unavailable")),
        "{refused}"
    );
    assert!(!refused.to_string().contains(&token), "{refused}");
    server.stop();

    let _ = bao(
        &address,
        &root,
        "DELETE",
        &format!("sys/mounts/{mount}"),
        Value::Null,
    );
    let _ = bao(
        &address,
        &root,
        "DELETE",
        &format!("sys/policies/acl/{mount}"),
        Value::Null,
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Benchmarks of the second round (reports/live-encryption-and-tiers.md). Ignored by default:
//   cargo test --release --features server-pilot,encryption --test admin bench_ -- --ignored --nocapture --test-threads 1

/// A batch of `count` records with varied text (users, amounts, paths, statuses), `days` old, spread over an hour.
#[cfg(feature = "encryption")]
fn bench_batch(server: &Server, ns: &str, first: u64, count: u64, days: u64) -> u16 {
    let time = days_ago(days);
    let mut body =
        String::from("{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n");
    for seq in first..first + count {
        let hash = seq.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let severity = [9, 9, 9, 13, 17][(hash % 5) as usize];
        let service = ["checkout", "search", "auth", "catalog"][(hash >> 8) as usize % 4];
        body += &format!(
            "{{\"type\":\"record\",\"seq\":\"{seq}\",\"time\":\"{time}\",\"severity_number\":{severity},\
             \"service\":\"{service}\",\"trace_id\":\"{hash:016x}{seq:016x}\",\"event\":\"http.request\",\"body\":\"order {seq} user u{:06x} amount {}.{:02} \
             path /api/v1/items/{} status {} took {}ms\"}}\n",
            hash & 0xFF_FFFF,
            (hash >> 24) % 1000,
            (hash >> 34) % 100,
            (hash >> 40) % 50_000,
            [200, 200, 200, 404, 500][(hash >> 50) as usize % 5],
            (hash >> 56) % 900,
        );
    }
    let mut out = b"LLIB\x01\x01\x00\x00".to_vec();
    out.extend([7u8; 16]);
    out.extend(first.to_le_bytes());
    out.extend((first + count - 1).to_le_bytes());
    out.extend((count as u32).to_le_bytes());
    out.extend(crc32fast::hash(body.as_bytes()).to_le_bytes());
    out.extend(body.as_bytes());
    server
        .request(
            "POST",
            "/v1/ingest",
            ROOT,
            "application/vnd.latticelog.batch",
            &out,
            &[("LatticeLog-Namespace", ns), ("LatticeLog-Ack", "fsync")],
        )
        .0
}

#[cfg(feature = "encryption")]
fn dir_bytes(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| {
            let meta = entry.metadata().unwrap();
            if meta.is_dir() {
                dir_bytes(&entry.path())
            } else {
                meta.len()
            }
        })
        .sum()
}

#[cfg(feature = "encryption")]
fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    values[values.len() / 2]
}

/// Server-side milliseconds and statistics of a query.
#[cfg(feature = "encryption")]
fn timed_query(server: &Server, ns: &str, filter: &str) -> (f64, Value) {
    let answer = server.ok(
        "GET",
        &format!("/v1/search?ns={ns}&limit=10&where={filter}"),
        None,
    );
    (
        answer["stats"]["elapsed_ms"].as_f64().unwrap(),
        answer["stats"].clone(),
    )
}

/// A filter no record matches and no summary can prune: every block is read and every record decoded.
#[cfg(feature = "encryption")]
const FULL_SCAN: &str = "body%20CONTAINS%20%27user%20uzzzzzz%27";
/// One record by its trace ID (record 123457): every other block is skipped by the block index.
#[cfg(feature = "encryption")]
const SELECTIVE: &str = "trace_id%20%3D%20%279f4529c38f890b55000000000001e241%27";

#[cfg(feature = "encryption")]
#[test]
#[ignore = "benchmark"]
fn bench_live_encryption_overhead() {
    use std::ffi::OsStr;
    const BATCHES: u64 = 400;
    const PER_BATCH: u64 = 500;
    const TRIALS: usize = 5;
    #[derive(Default)]
    struct Row {
        ingest: Vec<f64>,
        full: Vec<f64>,
        selective: Vec<f64>,
        read: Vec<f64>,
        bytes: u64,
    }
    let mut rows = [Row::default(), Row::default()];
    for trial in 0..TRIALS {
        for (index, encrypt) in [(0, false), (1, true)] {
            let dir = Dir::new(&format!("bench-enc-{trial}-{index}"));
            let key = dir.0.join("kek.key");
            assert!(server_command(&[OsStr::new("keygen"), key.as_os_str()]).0);
            let mut options = vec![OsStr::new("--encryption-key-file"), key.as_os_str()];
            if encrypt {
                options.push(OsStr::new("--encrypt-data"));
            }
            let server = Server::start_with(&dir.0, &options);
            let started = Instant::now();
            for batch in 0..BATCHES {
                assert_eq!(
                    bench_batch(&server, "bench", 1 + batch * PER_BATCH, PER_BATCH, 1),
                    200
                );
            }
            let ingest = started.elapsed().as_secs_f64();
            server.stop();
            let server = Server::start_with(&dir.0, &options);
            // One query to load what a first query loads, then the measured ones.
            timed_query(&server, "bench", FULL_SCAN);
            let full: Vec<f64> = (0..5)
                .map(|_| timed_query(&server, "bench", FULL_SCAN).0)
                .collect();
            let selective: Vec<f64> = (0..5)
                .map(|_| timed_query(&server, "bench", SELECTIVE).0)
                .collect();
            let (_, stats) = timed_query(&server, "bench", FULL_SCAN);
            let found = server.ok(
                "GET",
                &format!("/v1/search?ns=bench&limit=10&where={SELECTIVE}"),
                None,
            );
            assert_eq!(
                found["events"].as_array().map(Vec::len),
                Some(1),
                "{}",
                found["stats"]
            );
            assert_eq!(
                stats["records_decoded"].as_u64(),
                Some(BATCHES * PER_BATCH),
                "{stats}"
            );
            server.stop();
            let row = &mut rows[index];
            row.ingest.push(ingest);
            row.full.push(median(full));
            row.selective.push(median(selective));
            row.read
                .push(stats["bytes_read"].as_f64().unwrap_or_default());
            row.bytes = dir_bytes(&dir.0.join("data/ns/bench/segments"));
        }
    }
    let records = BATCHES * PER_BATCH;
    println!(
        "\n| live data | ingest s ({records} records, fsync, one producer) | full scan ms | selective ms | bytes read by a full scan | segments bytes | trials |"
    );
    println!("|---|---|---|---|---|---|---|");
    for (label, row) in ["plain", "encrypted"].into_iter().zip(rows) {
        println!(
            "| {label} | {:.2} | {:.1} | {:.2} | {:.0} | {} | {TRIALS} |",
            median(row.ingest),
            median(row.full),
            median(row.selective),
            median(row.read),
            row.bytes
        );
    }
}

#[cfg(feature = "encryption")]
#[test]
#[ignore = "benchmark"]
fn bench_remote_segment_reads() {
    use std::ffi::OsStr;
    let Some(lab) = S3Lab::from_env("bench-tiers") else {
        return;
    };
    let target = lab.target();
    let (ok, checked, error) = lab.command(&[
        OsStr::new("remote"),
        OsStr::new("check"),
        OsStr::new("--create-bucket"),
        OsStr::new("--remote-backup"),
        OsStr::new(&target),
    ]);
    assert!(ok && checked["ok"] == true, "{checked} {error}");
    const BATCHES: u64 = 400;
    const PER_BATCH: u64 = 500;
    let dir = Dir::new("bench-tiers");
    let options = [OsStr::new("--tier-storage"), OsStr::new(&target)];
    let env = lab.env(&lab.secret_key);
    // Four sealed segments: a restart seals the active one.
    for part in 0..4 {
        let server = Server::start_env(&dir.0, &options, &env);
        for batch in part * BATCHES / 4..(part + 1) * BATCHES / 4 {
            assert_eq!(
                bench_batch(&server, "bench", 1 + batch * PER_BATCH, PER_BATCH, 30),
                200
            );
        }
        server.stop();
    }
    let server = Server::start_env(&dir.0, &options, &env);
    timed_query(&server, "bench", FULL_SCAN);
    let local_full = median(
        (0..5)
            .map(|_| timed_query(&server, "bench", FULL_SCAN).0)
            .collect(),
    );
    let local_selective = median(
        (0..5)
            .map(|_| timed_query(&server, "bench", SELECTIVE).0)
            .collect(),
    );
    server.ok(
        "PATCH",
        "/v1/admin/namespace?ns=bench",
        Some(json!({"tiering": {"warm_after": "7d"}})),
    );
    let started = Instant::now();
    let moved = server.ok("POST", "/v1/admin/tiers/run?ns=bench", None);
    let move_seconds = started.elapsed().as_secs_f64();
    let moved_segments = moved["moved_to_warm"].as_array().unwrap().len();
    server.stop();

    // Each restart empties the block cache: a first query fetches every block it reads.
    let mut cold_full = Vec::new();
    let mut cold_selective = Vec::new();
    let mut requests = 0;
    let mut fetched = 0.0;
    for _ in 0..3 {
        let server = Server::start_env(&dir.0, &options, &env);
        let (ms, stats) = timed_query(&server, "bench", FULL_SCAN);
        cold_full.push(ms);
        fetched = stats["remote_bytes_read"].as_f64().unwrap_or_default();
        requests = server.ok("GET", "/v1/admin/tiers?ns=bench", None)["cache"]["misses"]
            .as_u64()
            .unwrap();
        server.stop();
        let server = Server::start_env(&dir.0, &options, &env);
        cold_selective.push(timed_query(&server, "bench", SELECTIVE).0);
        server.stop();
    }
    let server = Server::start_env(&dir.0, &options, &env);
    timed_query(&server, "bench", FULL_SCAN);
    let warm_full = median(
        (0..5)
            .map(|_| timed_query(&server, "bench", FULL_SCAN).0)
            .collect(),
    );
    let warm_selective = median(
        (0..5)
            .map(|_| timed_query(&server, "bench", SELECTIVE).0)
            .collect(),
    );
    server.stop();
    let records = BATCHES * PER_BATCH;
    println!("\nmoved {moved_segments} segments ({records} records) in {move_seconds:.2} s");
    println!(
        "full scan, first query after a restart: {requests} ranged GETs, {fetched:.0} bytes fetched"
    );
    println!("\n| segments | full scan ms | selective ms |");
    println!("|---|---|---|");
    println!("| local | {local_full:.1} | {local_selective:.2} |");
    println!(
        "| warm, cache empty (3 restarts) | {:.1} | {:.2} |",
        median(cold_full),
        median(cold_selective)
    );
    println!("| warm, blocks cached | {warm_full:.1} | {warm_selective:.2} |");
}
