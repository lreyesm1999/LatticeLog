//! The console's Configuration page end to end, against a real server process: `GET/PUT /v1/admin/server-config`
//! validates the next start's settings, rewrites `server.toml` atomically without secrets, keeps the secrets in the
//! store, audits every change, and `POST /v1/admin/server-config/restart` stops the server for its service manager,
//! which starts it again with the new configuration.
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
const ACCESS_KEY: &str = "AKIA-ACCESS-KEY-7f3c";
const SECRET_KEY: &str = "secret-key-value-91b2e";
const REPLICA_TOKEN: &str = "replica-token-value-55d0";

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("latticelog-srvconf-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("data")).unwrap();
        Self(path)
    }

    fn data(&self) -> PathBuf {
        self.0.join("data")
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
    stderr: PathBuf,
}

const SECRET_VARIABLES: &[&str] = &[
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "LATTICELOG_REPLICA_TOKEN",
    "LATTICELOG_S3_ENDPOINT",
    "LATTICELOG_S3_REGION",
    "AWS_REGION",
    "LATTICELOG_S3_PATH_STYLE",
    "LATTICELOG_SUPERVISED",
    "INVOCATION_ID",
];

impl Server {
    /// A server on `dir` started only from its data folder (and a tokens file), as a service would be.
    fn start(dir: &Dir, envs: &[(&str, &str)]) -> Self {
        let tokens = dir.0.join("tokens.json");
        if !tokens.exists() {
            let file = json!({"tokens": [
                {"id": "root", "sha256": sha256(ROOT), "scopes": ["read", "ingest", "admin"], "namespaces": ["*"]},
                {"id": "team", "sha256": sha256(TEAM), "scopes": ["read", "ingest", "admin"], "namespaces": ["acme/web/prod"]},
            ]});
            fs::write(&tokens, file.to_string()).unwrap();
        }
        let stderr = dir.0.join(format!(
            "server-{}.stderr",
            Instant::now().elapsed().as_nanos()
                ^ u128::from(std::process::id())
                ^ fs::read_dir(&dir.0).unwrap().count() as u128
        ));
        let mut command = Command::new(env!("CARGO_BIN_EXE_latticelog-server"));
        command
            .arg("serve")
            .arg("--data")
            .arg(dir.data())
            .arg("--tokens")
            .arg(&tokens)
            .args(["--listen", "http://127.0.0.1:0", "--stdin-shutdown"]);
        for name in SECRET_VARIABLES {
            command.env_remove(name);
            command.env_remove(format!("{name}_FILE"));
        }
        let mut process = command
            .envs(envs.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(fs::File::create(&stderr).unwrap()))
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(process.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let address = line
            .trim()
            .strip_prefix("http://")
            .unwrap_or_else(|| {
                panic!(
                    "the server did not start: {line:?}\n{}",
                    fs::read_to_string(&stderr).unwrap_or_default()
                )
            })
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

    fn stop(mut self) {
        drop(self.stdin.take());
        assert!(self.exit_code().is_some(), "the server did not stop");
    }

    /// Waits up to 30 s for the process to end; its exit code.
    fn exit_code(&mut self) -> Option<i32> {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(30) {
            if let Some(status) = self.process.try_wait().unwrap() {
                return Some(status.code().unwrap_or(-1));
            }
            thread::sleep(Duration::from_millis(50));
        }
        None
    }

    fn call(&self, method: &str, path: &str, token: &str, body: Option<Value>) -> (u16, Value) {
        let body = body.map(|b| b.to_string()).unwrap_or_default();
        let (status, text) =
            http(&self.address, method, path, token, body.as_bytes()).expect("the server answers");
        (
            status,
            serde_json::from_str(&text).unwrap_or_else(|_| json!({"raw": text})),
        )
    }

    fn ok(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (status, value) = self.call(method, path, ROOT, body);
        assert_eq!(status, 200, "{method} {path}: {value}");
        value
    }

    fn put(&self, values: Value, secrets: Value) -> (u16, Value) {
        self.call(
            "PUT",
            "/v1/admin/server-config",
            ROOT,
            Some(json!({"values": values, "secrets": secrets})),
        )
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

fn http(
    address: &str,
    method: &str,
    path: &str,
    token: &str,
    body: &[u8],
) -> Option<(u16, String)> {
    let mut stream = TcpStream::connect(address).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).ok()?;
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

/// Every file under `dir` (but `skip`) whose bytes contain `needle`.
fn files_containing(dir: &Path, skip: &Path, needle: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == skip {
            continue;
        }
        if path.is_dir() {
            found.extend(files_containing(&path, skip, needle));
        } else if fs::read(&path)
            .unwrap_or_default()
            .windows(needle.len())
            .any(|window| window == needle.as_bytes())
        {
            found.push(path);
        }
    }
    found
}

const ORIGINAL: &str = "# written by hand\nlisten = \"http://127.0.0.1:7400\"\nmax_readers = 4\n";

#[test]
fn the_console_validates_writes_atomically_audits_and_keeps_secrets_out_of_the_file() {
    let dir = Dir::new("write");
    let data = dir.data();
    let file = data.join("server.toml");
    fs::write(&file, ORIGINAL).unwrap();
    let server = Server::start(&dir, &[]);

    // Administrators of some namespaces only, and other tokens, are refused.
    let (status, _) = server.call("GET", "/v1/admin/server-config", TEAM, None);
    assert_eq!(status, 403);
    let (status, _) = server.call(
        "PUT",
        "/v1/admin/server-config",
        TEAM,
        Some(json!({"values": {"backup_dir": "b"}})),
    );
    assert_eq!(status, 403);

    let view = server.ok("GET", "/v1/admin/server-config", None);
    assert_eq!(view["values"]["backup_dir"], Value::Null);
    assert_eq!(view["restart_required"], false);
    assert_eq!(view["restart"]["supported"], false);
    assert_eq!(view["secrets"]["s3_access_key"]["set"], false);
    assert_eq!(
        Path::new(view["file"].as_str().unwrap()),
        file.as_path(),
        "{view}"
    );

    // What the next start would refuse is refused now, field by field, and the file is not touched.
    let outside = dir.0.join("archive").display().to_string();
    let refusals = [
        (json!({"backup_dir": "ns"}), json!({}), "backup_dir"),
        (json!({"backup_dir": "."}), json!({}), "backup_dir"),
        (
            json!({"remote_backup": "s3://logs/backups"}),
            json!({}),
            "remote_backup",
        ),
        (
            json!({"backup_dir": "backups", "remote_backup": "s3://logs/backups"}),
            json!({}),
            "remote_backup",
        ),
        (
            json!({"backup_dir": "backups", "remote_backup": "s3://Bad_Bucket/x"}),
            json!({"s3_access_key": ACCESS_KEY, "s3_secret_key": SECRET_KEY}),
            "remote_backup",
        ),
        (
            json!({"s3_endpoint": "ftp://minio:9000"}),
            json!({}),
            "s3_endpoint",
        ),
        (json!({"s3_region": "EU WEST"}), json!({}), "s3_region"),
        (json!({"tier_cache_mb": 1}), json!({}), "tier_cache_mb"),
        (
            json!({"replicate_to": "https://replica.example:7400"}),
            json!({}),
            "replicate_to",
        ),
        (
            json!({"replicate_to": "https://replica.example:7400", "replica": true}),
            json!({"replica_token": REPLICA_TOKEN}),
            "replica",
        ),
        (
            json!({"replicated_ack_timeout": "soon"}),
            json!({}),
            "replicated_ack_timeout",
        ),
        (
            json!({"archive_dir": outside}),
            json!({"s3_access_key": "two\nlines"}),
            "s3_access_key",
        ),
    ];
    for (values, secrets, field) in refusals {
        let (status, body) = server.put(values.clone(), secrets);
        assert_eq!(status, 400, "{values}: {body}");
        assert_eq!(body["field"], field, "{values}: {body}");
    }
    let (status, body) = server.put(json!({"listen": "http://0.0.0.0:1"}), json!({}));
    assert!(status == 400 || status == 422, "{status} {body}");
    let (status, body) = server.put(json!({}), json!({"vault_token": "x"}));
    assert_eq!(status, 400, "{body}");
    assert_eq!(fs::read_to_string(&file).unwrap(), ORIGINAL);
    assert!(
        !data.join("secrets").exists(),
        "a refused change stores no secret"
    );

    // A valid change: the file keeps its other keys, gains the managed ones, and holds no secret.
    let view = {
        let (status, view) = server.put(
            json!({
                "backup_dir": "backups",
                "archive_dir": outside,
                "remote_backup": "s3://logs/backups",
                "s3_endpoint": "http://127.0.0.1:9",
                "s3_region": "eu-west-1",
                "s3_path_style": true,
                "replicate_to": "https://replica.example:7400",
                "replicated_ack_timeout": "5s",
            }),
            json!({"s3_access_key": ACCESS_KEY, "s3_secret_key": SECRET_KEY, "replica_token": REPLICA_TOKEN}),
        );
        assert_eq!(status, 200, "{view}");
        view
    };
    assert_eq!(view["restart_required"], true);
    let pending: Vec<&str> = view["pending"]
        .as_array()
        .unwrap()
        .iter()
        .map(|key| key.as_str().unwrap())
        .collect();
    for key in [
        "backup_dir",
        "remote_backup",
        "replicate_to",
        "secret:s3_access_key",
        "secret:replica_token",
    ] {
        assert!(pending.contains(&key), "{key} pending: {pending:?}");
    }
    assert_eq!(view["secrets"]["s3_access_key"]["set"], true);
    assert_eq!(view["secrets"]["s3_access_key"]["source"], "store");
    assert_eq!(view["secrets"]["s3_session_token"]["set"], false);
    let text = fs::read_to_string(&file).unwrap();
    let parsed: toml::Table = toml::from_str(&text).unwrap();
    assert_eq!(parsed["listen"].as_str(), Some("http://127.0.0.1:7400"));
    assert_eq!(parsed["max_readers"].as_integer(), Some(4));
    assert_eq!(parsed["backup_dir"].as_str(), Some("backups"));
    assert_eq!(
        parsed["s3"]["endpoint"].as_str(),
        Some("http://127.0.0.1:9")
    );
    assert_eq!(parsed["s3"]["path_style"].as_bool(), Some(true));
    assert_eq!(
        parsed["replicate_to"].as_str(),
        Some("https://replica.example:7400")
    );
    assert_eq!(
        fs::read_to_string(data.join("server.toml.previous")).unwrap(),
        ORIGINAL
    );
    assert!(
        data.join("backups").is_dir(),
        "the backup folder was created"
    );
    let leftovers: Vec<_> = fs::read_dir(&data)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "no temporary file is left");

    // The secrets are in the store only: nowhere else in the data folder (configuration, audit, logs).
    let store = data.join("secrets");
    for (name, secret) in [
        ("access key", ACCESS_KEY),
        ("secret key", SECRET_KEY),
        ("replica token", REPLICA_TOKEN),
    ] {
        assert_eq!(
            files_containing(&dir.0, &store, secret),
            Vec::<PathBuf>::new(),
            "the {name} is outside the store"
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&store), 0o700);
        assert_eq!(mode(&store.join("aws_access_key_id")), 0o600);
        assert_eq!(
            fs::read_to_string(store.join("aws_access_key_id")).unwrap(),
            ACCESS_KEY
        );
    }

    // Audited: what changed, and which secrets were set, never their values.
    let audit = server.ok("GET", "/v1/admin/audit?action=server.config.update", None);
    let entries = audit["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "only the accepted change: {audit}");
    let detail = &entries[0]["detail"];
    assert_eq!(detail["changed"]["backup_dir"]["to"], "backups");
    assert_eq!(detail["changed"]["backup_dir"]["from"], Value::Null);
    assert_eq!(detail["secrets"]["s3_access_key"], "set");
    assert_eq!(entries[0]["actor"], "root");
    let audit_text = audit.to_string();
    for secret in [ACCESS_KEY, SECRET_KEY, REPLICA_TOKEN] {
        assert!(!audit_text.contains(secret));
    }

    // Removing what needs the keys, then the keys, restores a file without them; secrets go from the store.
    let (status, view) = server.put(
        json!({"backup_dir": "backups"}),
        json!({"s3_access_key": null, "s3_secret_key": null, "replica_token": null}),
    );
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["secrets"]["s3_access_key"]["set"], false);
    assert!(
        !store
            .join(if cfg!(windows) {
                "aws_access_key_id.dpapi"
            } else {
                "aws_access_key_id"
            })
            .exists()
    );
    let parsed: toml::Table = toml::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert!(parsed.get("s3").is_none() && parsed.get("replicate_to").is_none());
    assert_eq!(parsed["max_readers"].as_integer(), Some(4));

    // Nothing starts this server again: the console says how instead of stopping it.
    let (status, body) = server.call("POST", "/v1/admin/server-config/restart", ROOT, None);
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"], "restart_unsupported");
    let (status, _) = server.call("POST", "/v1/admin/server-config/restart", TEAM, None);
    assert_eq!(status, 403);
    server.stop();
}

#[test]
fn a_restart_applies_the_configuration_and_the_environment_wins_over_the_store() {
    let dir = Dir::new("restart");
    let data = dir.data();
    let supervised = [("LATTICELOG_SUPERVISED", "1")];
    let mut server = Server::start(&dir, &supervised);
    let view = server.ok("GET", "/v1/admin/server-config", None);
    assert_eq!(view["restart"]["supported"], true);
    assert_eq!(view["restart"]["supervisor"], "declared");
    let (status, view) = server.put(
        json!({"backup_dir": "backups", "remote_backup": "s3://logs/backups", "s3_endpoint": "http://127.0.0.1:9"}),
        json!({"s3_access_key": ACCESS_KEY, "s3_secret_key": SECRET_KEY}),
    );
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["restart_required"], true);

    let (status, body) = server.call("POST", "/v1/admin/server-config/restart", ROOT, None);
    assert_eq!(status, 202, "{body}");
    assert_eq!(
        server.exit_code(),
        Some(75),
        "the server exits for its service manager"
    );
    let audit = fs::read_dir(data.join("audit"))
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("audit"))
        .map(|entry| fs::read_to_string(entry.path()).unwrap_or_default())
        .collect::<String>();
    assert!(audit.contains("server.restart"), "the restart is audited");

    // Started again (as the service manager would): the file and the store apply.
    let server = Server::start(&dir, &supervised);
    let view = server.ok("GET", "/v1/admin/server-config", None);
    assert_eq!(view["restart_required"], false, "{view}");
    assert_eq!(
        Path::new(view["running"]["backup_dir"].as_str().unwrap()),
        data.join("backups")
    );
    assert_eq!(view["running"]["remote_backup"], "s3://logs/backups");
    assert_eq!(view["running"]["s3_endpoint"], "http://127.0.0.1:9");
    assert_eq!(view["secrets"]["s3_access_key"]["started_with"], "store");
    server.stop();

    // A secret the environment gives wins, and the console refuses to change it.
    let server = Server::start(
        &dir,
        &[("AWS_ACCESS_KEY_ID", "from-the-environment"), supervised[0]],
    );
    let view = server.ok("GET", "/v1/admin/server-config", None);
    assert_eq!(view["secrets"]["s3_access_key"]["source"], "environment");
    let (status, body) = server.put(
        json!({"backup_dir": "backups", "remote_backup": "s3://logs/backups", "s3_endpoint": "http://127.0.0.1:9"}),
        json!({"s3_access_key": "another"}),
    );
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"], "secret_from_environment");
    server.stop();
}
