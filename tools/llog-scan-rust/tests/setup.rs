//! First-run setup and the operator commands, against real server processes: an empty data folder starts
//! unconfigured and cannot be taken over without the one-time code; `init` prepares a folder headless; the
//! self-signed certificate is trusted only when the client is given it.
#![cfg(feature = "server-pilot")]

use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

const EXE: &str = env!("CARGO_BIN_EXE_latticelog-server");

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("latticelog-setup-{name}-{}", std::process::id()));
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

struct Server {
    process: Child,
    stdin: Option<ChildStdin>,
    url: String,
    stderr: PathBuf,
}

impl Server {
    /// `serve --data <data>` with only what `extra` adds; the URL is the first line on stdout.
    fn start(data: &Path, extra: &[&str]) -> Self {
        let stderr = data.with_extension(format!("{}.stderr", Instant::now().elapsed().as_nanos()));
        let stderr = PathBuf::from(format!("{}-{}", stderr.display(), rand_suffix()));
        let mut process = Command::new(EXE)
            .arg("serve")
            .arg("--data")
            .arg(data)
            .args(["--stdin-shutdown"])
            .args(extra)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(fs::File::create(&stderr).unwrap()))
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(process.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert!(
            line.starts_with("http"),
            "the server did not start: {line:?} {}",
            fs::read_to_string(&stderr).unwrap_or_default()
        );
        let stdin = process.stdin.take();
        Self {
            process,
            stdin,
            url: line.trim().trim_end_matches('/').to_owned(),
            stderr,
        }
    }

    fn address(&self) -> &str {
        self.url.split_once("://").unwrap().1
    }

    fn call(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (u16, Value) {
        let body = body.map(|b| b.to_string()).unwrap_or_default();
        let mut stream = TcpStream::connect(self.address()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let auth = token
            .map(|t| format!("Authorization: Bearer {t}\r\n"))
            .unwrap_or_default();
        // One write: `write!` sends each piece on its own, and a server that answers (401) once it has the headers
        // closes with the body's late bytes unread, which resets the connection before the answer is read.
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let status: u16 = response.split(' ').nth(1).unwrap().parse().unwrap();
        let text = response
            .split_once("\r\n\r\n")
            .map(|(_, b)| b)
            .unwrap_or("");
        // Chunked bodies: the JSON is the line that parses.
        let value = serde_json::from_str(text)
            .ok()
            .or_else(|| {
                text.lines()
                    .find_map(|line| serde_json::from_str(line).ok())
            })
            .unwrap_or(json!({"raw": text}));
        (status, value)
    }

    fn stderr(&self) -> String {
        fs::read_to_string(&self.stderr).unwrap_or_default()
    }

    fn stop(mut self) -> String {
        drop(self.stdin.take());
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(30) {
            if self.process.try_wait().unwrap().is_some() {
                let text = self.stderr();
                let _ = fs::remove_file(&self.stderr);
                return text;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("the server did not stop");
    }
}

fn rand_suffix() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn run(args: &[&str], envs: &[(&str, &str)]) -> Output {
    Command::new(EXE)
        .args(args)
        .envs(envs.iter().copied())
        .output()
        .unwrap()
}

fn json_of(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| {
        panic!(
            "not JSON: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

fn code_of(data: &Path) -> String {
    let file: Value = serde_json::from_slice(&fs::read(data.join("setup-code")).unwrap()).unwrap();
    file["code"].as_str().unwrap().to_owned()
}

#[test]
fn an_empty_folder_starts_unconfigured_and_only_the_code_completes_setup() {
    let dir = Dir::new("web");
    let data = dir.0.join("data");
    let server = Server::start(&data, &["--listen", "http://127.0.0.1:0"]);

    // Unconfigured: health answers, nothing else is reachable, and the log does not contain the code.
    assert_eq!(server.call("GET", "/v1/health", None, None).0, 200);
    let (status, setup) = server.call("GET", "/v1/setup", None, None);
    assert_eq!(
        (status, setup["required"].clone()),
        (200, json!(true)),
        "{setup}"
    );
    let code = code_of(&data);
    let log = server.stderr();
    assert!(log.contains("setup required"), "{log}");
    assert!(!log.contains(&code), "the setup code reached the log");
    for (method, path) in [
        ("GET", "/v1/admin/overview"),
        ("GET", "/v1/namespaces"),
        ("POST", "/v1/admin/tokens"),
    ] {
        let body = json!({"scopes": ["admin"], "namespaces": ["*"]});
        let (status, _) = server.call(method, path, Some("llog_guess"), Some(body));
        assert_eq!(status, 401, "{method} {path} without a valid token");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(data.join("setup-code"))
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
    }

    // A wrong code is refused; the right one, even typed loosely, creates the admin token once.
    let (status, refused) = server.call(
        "POST",
        "/v1/setup",
        None,
        Some(json!({"code": "AAAAA-BBBBB-CCCCC-DDDDD-EEEEE"})),
    );
    assert_eq!(status, 401, "{refused}");
    let loose = code.to_lowercase().replace('-', " ");
    let (status, created) = server.call("POST", "/v1/setup", None, Some(json!({"code": loose})));
    assert_eq!(status, 200, "{created}");
    let admin = created["token"].as_str().unwrap().to_owned();
    assert!(
        !data.join("setup-code").exists(),
        "the code outlived the setup"
    );
    let (status, again) = server.call("POST", "/v1/setup", None, Some(json!({"code": code})));
    assert_eq!(status, 409, "{again}");
    assert_eq!(
        server.call("GET", "/v1/setup", None, None).1["required"],
        json!(false)
    );
    let (status, whoami) = server.call("GET", "/v1/whoami", Some(&admin), None);
    assert_eq!(status, 200, "{whoami}");
    let log = server.stop();
    assert!(!log.contains(&admin), "the admin token reached the log");

    // After a restart the server is configured: no new code, the token still works, setup-code has nothing to do.
    let server = Server::start(&data, &["--listen", "http://127.0.0.1:0"]);
    assert!(!data.join("setup-code").exists());
    assert_eq!(server.call("GET", "/v1/whoami", Some(&admin), None).0, 200);
    let output = run(&["setup-code", "--data", data.to_str().unwrap()], &[]);
    assert_eq!(
        output.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let audit = server
        .call("GET", "/v1/admin/audit?limit=20", Some(&admin), None)
        .1;
    assert!(audit.to_string().contains("setup.complete"), "{audit}");
    assert!(!audit.to_string().contains(&admin));
    server.stop();
}

#[test]
fn guessing_deletes_the_code_and_a_new_one_works() {
    let dir = Dir::new("guess");
    let data = dir.0.join("data");
    let server = Server::start(&data, &["--listen", "http://127.0.0.1:0"]);
    let code = code_of(&data);
    for _ in 0..10 {
        let (status, _) = server.call("POST", "/v1/setup", None, Some(json!({"code": "WRONG"})));
        assert_eq!(status, 401);
    }
    let (status, gone) = server.call("POST", "/v1/setup", None, Some(json!({"code": code})));
    assert_eq!(
        status, 410,
        "the right code still worked after ten wrong ones: {gone}"
    );

    // The operator of the machine issues a new code while the server runs.
    let output = run(
        &["setup-code", "--data", data.to_str().unwrap(), "--json"],
        &[],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let fresh = json_of(&output)["code"].as_str().unwrap().to_owned();
    assert_ne!(fresh, code);
    let (status, created) = server.call("POST", "/v1/setup", None, Some(json!({"code": fresh})));
    assert_eq!(status, 200, "{created}");
    server.stop();
}

#[test]
fn init_prepares_a_tls_server_whose_certificate_clients_must_be_given() {
    let dir = Dir::new("init");
    let data = dir.0.join("data");
    let d = data.to_str().unwrap();
    let output = run(
        &[
            "init",
            "--data",
            d,
            "--listen",
            "https://127.0.0.1:0",
            "--namespace",
            "shop/web",
            "--json",
        ],
        &[],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let first = json_of(&output);
    let admin = first["admin_token"]["token"].as_str().unwrap().to_owned();
    assert!(
        first["ingest_token"]["token"]
            .as_str()
            .unwrap()
            .starts_with("llog_")
    );
    assert!(
        first["certificate"]["detail"]["sha256_fingerprint"]
            .as_str()
            .unwrap()
            .len()
            == 95
    );

    // Again: nothing new, no secret printed.
    let again = json_of(&run(&["init", "--data", d, "--json"], &[]));
    assert!(
        again.get("admin_token").is_none() && again.get("ingest_token").is_none(),
        "{again}"
    );

    let output = run(&["config", "validate", "--data", d, "--json"], &[]);
    assert!(output.status.success());
    let doctor = run(&["doctor", "--data", d, "--json"], &[]);
    let report = json_of(&doctor);
    assert_eq!(doctor.status.code(), Some(0), "{report}");
    assert!(
        !report.to_string().contains(&admin),
        "a secret reached the doctor report"
    );

    let server = Server::start(&data, &[]);
    assert!(
        server.url.starts_with("https://127.0.0.1:"),
        "{}",
        server.url
    );
    assert!(
        !data.join("setup-code").exists(),
        "init completed the setup"
    );
    let cert = data.join("tls").join("cert.pem");
    // Trusted only with the certificate: TLS validation is never turned off.
    let trusted = run(
        &["status", "--url", &server.url, "--json"],
        &[("LATTICELOG_CA_FILE", cert.to_str().unwrap())],
    );
    assert_eq!(
        trusted.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&trusted.stdout)
    );
    let untrusted = run(
        &["status", "--url", &server.url, "--json"],
        &[("LATTICELOG_CA_FILE", "")],
    );
    assert_eq!(
        untrusted.status.code(),
        Some(1),
        "an untrusted self-signed certificate was accepted"
    );
    let port = server.url.rsplit(':').next().unwrap().to_owned();
    let healthy = run(
        &["healthcheck", "--url", &format!("https://localhost:{port}")],
        &[("LATTICELOG_CA_FILE", cert.to_str().unwrap())],
    );
    assert_eq!(healthy.status.code(), Some(0));
    let running = json_of(&run(
        &["doctor", "--data", d, "--url", &server.url, "--json"],
        &[("LATTICELOG_CA_FILE", "")],
    ));
    assert!(
        running.to_string().contains("a server is running"),
        "{running}"
    );
    // init refuses while the server holds the folder.
    let busy = run(&["init", "--data", d], &[]);
    assert_eq!(busy.status.code(), Some(1));
    server.stop();
}

#[test]
fn doctor_reports_a_busy_port_and_a_bad_certificate() {
    let dir = Dir::new("doctor");
    let data = dir.0.join("data");
    let d = data.to_str().unwrap();
    let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = busy.local_addr().unwrap().port();
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("server.toml"), format!("listen = \"https://127.0.0.1:{port}\"\n[tls]\nmode = \"pem\"\ncert = \"c.pem\"\nkey = \"k.pem\"\n")).unwrap();
    fs::write(
        data.join("c.pem"),
        "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n",
    )
    .unwrap();
    fs::write(data.join("k.pem"), "nope").unwrap();
    let output = run(&["doctor", "--data", d, "--json"], &[]);
    let report = json_of(&output);
    assert_eq!(output.status.code(), Some(1), "{report}");
    let failed: Vec<&str> = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["status"] == "error")
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert!(
        failed.contains(&"port") && failed.contains(&"certificate"),
        "{report}"
    );
    // The server refuses the same configuration at start, naming the file.
    let started = run(&["serve", "--data", d], &[]);
    assert!(!started.status.success());
    assert!(
        String::from_utf8_lossy(&started.stderr).contains("c.pem"),
        "{}",
        String::from_utf8_lossy(&started.stderr)
    );
    // A plain-HTTP listener on a network interface is refused unless explicitly allowed.
    fs::write(data.join("server.toml"), "listen = \"http://0.0.0.0:0\"\n").unwrap();
    let refused = run(&["serve", "--data", d], &[]);
    assert!(!refused.status.success());
    drop(busy);
}
