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
            .stderr(Stdio::null())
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
    stream.write_all(body).ok()?;
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).ok()?;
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
    // server refuses epoch 1, and the old primary fences itself.
    let (status, text) = primary.ingest_ack(ROOT, "shop", 1, 51, 20, "replicated");
    assert_ne!(status, 200, "{text}");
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
        shop["not_replicated"], 20,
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
            } else if status != 503 {
                panic!("unexpected answer {status}: {text}");
            }
        }
        confirmed
    });
    thread::sleep(Duration::from_millis(1500));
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
