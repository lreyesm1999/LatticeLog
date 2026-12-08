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
        let tokens = root.join("tokens.json");
        if !tokens.exists() {
            let file = json!({"tokens": [
                {"id": "root", "sha256": sha256(ROOT), "scopes": ["read", "ingest", "admin"], "namespaces": ["*"]},
                {"id": "team", "sha256": sha256(TEAM), "scopes": ["read", "ingest", "admin"], "namespaces": ["acme/web/prod"]},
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
        let mut stream = TcpStream::connect(&self.address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        let mut head = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\
             Content-Type: {kind}\r\nContent-Length: {}\r\n",
            self.address,
            body.len()
        );
        for (name, value) in extra {
            head += &format!("{name}: {value}\r\n");
        }
        head += "\r\n";
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body).unwrap();
        let mut reply = Vec::new();
        stream.read_to_end(&mut reply).unwrap();
        let reply = String::from_utf8_lossy(&reply).into_owned();
        let status = reply.split(' ').nth(1).unwrap().parse().unwrap();
        let (_, text) = reply.split_once("\r\n\r\n").unwrap();
        (status, text.to_owned())
    }

    fn ok(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (status, value) = self.call(method, path, ROOT, body);
        assert_eq!(status, 200, "{method} {path}: {value}");
        value
    }

    /// Sends `count` records from `producer` starting at `first`; returns the status and response text.
    fn ingest(&self, token: &str, ns: &str, producer: u8, first: u64, count: u64) -> (u16, String) {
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
        self.request(
            "POST",
            "/v1/ingest",
            token,
            "application/vnd.latticelog.batch",
            &out,
            &[("LatticeLog-Namespace", ns), ("LatticeLog-Ack", "fsync")],
        )
    }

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
