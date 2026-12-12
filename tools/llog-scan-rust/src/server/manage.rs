//! Operator commands of `latticelog-server` that do not serve: `init`, `setup-code`, `open-console`, `doctor`,
//! `status`, `healthcheck`, `config validate`, and `install`, `uninstall`, `start`, `stop`, `restart`, `logs`
//! (a systemd unit on Linux, a service on Windows). Each prints JSON with `--json` and text otherwise, and returns
//! the process exit code: 0 success, 1 failure (or a doctor error), 2 wrong usage, 3 nothing to do (setup already
//! complete).
use super::{
    config::{self, FileConfig, TlsMode},
    setup, tls,
};
use serde_json::{Value, json};
use std::{
    env, fs, io,
    net::{SocketAddr, TcpListener},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

pub const USAGE: &str = "operator commands (add --json for machine-readable output):
  latticelog-server init --data <dir> [--listen <url>] [--tls self-signed|off] [--tls-name <dns-or-ip>]...
                         [--namespace <ns>] [--new-admin-token | --no-admin]
      prepares a data folder (server.toml, certificate, first admin token; with --namespace an ingest token).
      Run it with the server stopped; running it again only finishes what is missing. Secrets are printed once.
      --no-admin leaves the first administrator to the console's first-run setup (what the Windows installer does).
  latticelog-server setup-code --data <dir> [--new]
      prints the one-time code that the console's first-run setup asks for (valid one hour).
  latticelog-server open-console --data <dir> [--wait <seconds>] [--no-open]
      opens the console of the local server in the browser; while it has no administrator, with the setup code.
  latticelog-server doctor --data <dir> [--config <file>]
      checks configuration, data folder, disk, certificate, port, tokens and the running server; exit 1 on errors.
  latticelog-server status --data <dir> [--url <url>]     the running server's health (exit 1 when not healthy)
  latticelog-server healthcheck [--data <dir>] [--url <url>]   quiet status for container health checks
  latticelog-server config validate --data <dir> [--config <file>]
  latticelog-server install --data <dir> [--user <name>] [--dry-run]
      Linux: systemd unit latticelog-server (as root). Windows: service LatticeLogServer as LocalService, from a
      terminal opened as administrator; also opens the firewall port when listen is not loopback.
  latticelog-server uninstall [--purge-data <dir> --confirm <dir>]      (keeps the data unless --purge-data)
  latticelog-server start | stop | restart
  latticelog-server logs [-f]                (Linux: the journal; Windows: --data <dir>, the file logs\\server.log)";

pub const UNIT: &str = "latticelog-server";

struct Args {
    items: Vec<String>,
    json: bool,
}

impl Args {
    fn new(items: Vec<String>) -> Self {
        let json = items.iter().any(|item| item == "--json");
        Self {
            items: items.into_iter().filter(|item| item != "--json").collect(),
            json,
        }
    }

    fn flag(&mut self, name: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|item| item != name);
        before != self.items.len()
    }

    fn value(&mut self, name: &str) -> Result<Option<String>, String> {
        let Some(at) = self.items.iter().position(|item| item == name) else {
            return Ok(None);
        };
        if at + 1 >= self.items.len() {
            return Err(format!("{name} needs a value"));
        }
        let value = self.items.remove(at + 1);
        self.items.remove(at);
        Ok(Some(value))
    }

    fn values(&mut self, name: &str) -> Result<Vec<String>, String> {
        let mut all = Vec::new();
        while let Some(value) = self.value(name)? {
            all.push(value);
        }
        Ok(all)
    }

    fn data(&mut self) -> Result<PathBuf, String> {
        self.value("--data")?
            .or_else(|| env::var("LATTICELOG_DATA").ok().filter(|v| !v.is_empty()))
            .map(PathBuf::from)
            .ok_or_else(|| "--data <dir> (or LATTICELOG_DATA) is required".into())
    }

    fn done(&self) -> Result<(), String> {
        match self.items.first() {
            Some(extra) => Err(format!("unexpected argument {extra}")),
            None => Ok(()),
        }
    }
}

/// Runs an operator command; `None` when `command` is not one of them.
pub fn run(command: &str, items: Vec<String>) -> Option<i32> {
    const COMMANDS: &[&str] = &[
        "init",
        "setup-code",
        "open-console",
        "doctor",
        "status",
        "healthcheck",
        "config",
        "install",
        "uninstall",
        "start",
        "stop",
        "restart",
        "logs",
    ];
    if !COMMANDS.contains(&command) {
        return None;
    }
    let mut args = Args::new(items);
    if args
        .items
        .iter()
        .any(|item| item == "-h" || item == "--help")
    {
        println!("{USAGE}");
        return Some(0);
    }
    let json = args.json;
    let result = match command {
        "init" => init(&mut args),
        "setup-code" => setup_code(&mut args),
        "open-console" => open_console(&mut args),
        "doctor" => doctor(&mut args),
        "status" => status(&mut args, false),
        "healthcheck" => status(&mut args, true),
        "config" => config_command(&mut args),
        "install" => install(&mut args),
        "uninstall" => uninstall(&mut args),
        "start" | "stop" | "restart" | "logs" => service_command(command, &mut args),
        _ => return None,
    };
    Some(match result {
        Ok(Outcome { code, value, text }) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&value).expect("json"));
            } else if !text.is_empty() {
                println!("{text}");
            }
            code
        }
        Err(Failure::Usage(message)) => {
            if json {
                println!("{}", json!({"error": "usage", "message": message}));
            } else {
                eprintln!("{message}\n\n{USAGE}");
            }
            2
        }
        Err(Failure::Io(error)) => {
            let code = if error.kind() == io::ErrorKind::AlreadyExists {
                3
            } else {
                1
            };
            if json {
                println!(
                    "{}",
                    json!({"error": format!("{:?}", error.kind()), "message": error.to_string()})
                );
            } else {
                eprintln!("error: {error}");
            }
            code
        }
    })
}

struct Outcome {
    code: i32,
    value: Value,
    text: String,
}

enum Failure {
    Usage(String),
    Io(io::Error),
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Failure::Usage(message)
    }
}

impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        Failure::Usage(message.to_owned())
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Failure::Io(error)
    }
}

type Res<T> = std::result::Result<T, Failure>;

fn ok(value: Value, text: String) -> Res<Outcome> {
    Ok(Outcome {
        code: 0,
        value,
        text,
    })
}

fn init(args: &mut Args) -> Res<Outcome> {
    let data = args.data()?;
    let listen = args.value("--listen")?;
    let tls = match args.value("--tls")? {
        Some(mode) => Some(TlsMode::parse(&mode).ok_or("--tls is self-signed or off")?),
        None => None,
    };
    let names = args.values("--tls-name")?;
    let namespace = args.value("--namespace")?;
    let new_admin = args.flag("--new-admin-token");
    let no_admin = args.flag("--no-admin");
    args.done()?;
    if new_admin && no_admin {
        return Err(Failure::Usage(
            "--new-admin-token and --no-admin contradict each other".into(),
        ));
    }
    let value = setup::init(&setup::InitOptions {
        data,
        listen,
        tls,
        names,
        namespace,
        new_admin,
        no_admin,
    })?;
    let mut text = String::new();
    for step in value["steps"].as_array().into_iter().flatten() {
        text.push_str(&format!(
            "{:<14} {}{}\n",
            step["step"].as_str().unwrap_or(""),
            step["result"].as_str().unwrap_or(""),
            step["detail"]
                .as_str()
                .map(|d| format!(" ({d})"))
                .unwrap_or_default()
        ));
    }
    if let Some(fingerprint) = value["certificate"]["detail"]["sha256_fingerprint"].as_str() {
        text.push_str(&format!(
            "\ncertificate    {}\n  SHA-256      {fingerprint}\n  clients trust this file (or this fingerprint) for the self-signed certificate\n",
            value["certificate"]["file"].as_str().unwrap_or("")
        ));
    }
    for (key, label) in [
        ("admin_token", "admin token"),
        ("ingest_token", "ingest token"),
    ] {
        if let Some(secret) = value[key]["token"].as_str() {
            text.push_str(&format!(
                "\n{label:<14} {secret}\n  store it now: it is not shown again\n"
            ));
        }
    }
    text.push_str(&format!("\nnext: {}", value["next"].as_str().unwrap_or("")));
    ok(value, text)
}

fn setup_code(args: &mut Args) -> Res<Outcome> {
    let data = args.data()?;
    let new = args.flag("--new");
    args.done()?;
    let value = setup::setup_code(&data, new)?;
    let text = format!(
        "{}\n(valid until {}; enter it in the console's first-run setup)",
        value["code"].as_str().unwrap_or(""),
        value["expires"].as_str().unwrap_or("")
    );
    ok(value, text)
}

/// `latticelog-server open-console`: waits for the local server to answer, then opens its console in the browser.
/// While the server has no administrator, the link carries the one-time setup code in its #fragment (never sent over
/// the network; the page fills the setup form with it and removes it from the address bar). The code is read from
/// the data folder, so this works only for someone who may read it. Nothing secret is printed.
fn open_console(args: &mut Args) -> Res<Outcome> {
    let wait = match args.value("--wait")? {
        Some(text) => text
            .parse::<u64>()
            .map_err(|_| Failure::Usage("--wait is a number of seconds".into()))?,
        None => 30,
    };
    let no_open = args.flag("--no-open");
    let data = args.data()?;
    args.items.push("--data".into());
    args.items.push(data.display().to_string());
    let (url, ca) = target(args)?;
    args.done()?;
    let base = url.trim_end_matches('/').to_owned();
    let client = agent(ca.as_deref())?;
    let deadline = Instant::now() + Duration::from_secs(wait);
    let required = loop {
        match client.get(&format!("{base}/v1/setup")).call() {
            Ok(mut response) => {
                let body: Value = response
                    .body_mut()
                    .read_to_string()
                    .ok()
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .unwrap_or(Value::Null);
                break response.status().as_u16() == 200 && body["required"] == json!(true);
            }
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(500)),
            Err(error) => {
                return Err(Failure::Io(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("{base} did not answer within {wait} s ({error})"),
                )));
            }
        }
    };
    let console = format!("{base}/ui");
    let code = required.then(|| setup::current(&data)).flatten();
    let link = match &code {
        Some(code) => format!("{console}#setup={}", code.code),
        None => console.clone(),
    };
    let opened = !no_open && open_browser(&link);
    let text = match (required, code.is_some(), opened) {
        (true, true, true) => {
            format!("opened {console} with the setup code: create the first administrator there")
        }
        (true, true, false) => format!(
            "open {console} and enter the setup code (latticelog-server setup-code --data {})",
            data.display()
        ),
        (true, false, _) => format!(
            "{console} needs its first administrator, but the setup code could not be read here: run `latticelog-server setup-code --data {}` as administrator",
            data.display()
        ),
        (false, _, true) => format!("opened {console}"),
        (false, _, false) => format!("console: {console}"),
    };
    ok(
        json!({"console": console, "setup_required": required, "setup_code_included": code.is_some(), "opened": opened}),
        text,
    )
}

/// Opens a link in the default browser; false when that could not be started.
fn open_browser(url: &str) -> bool {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("cmd");
        command.args(["/C", "start", "", url]);
        command
    } else if cfg!(target_os = "macos") {
        let mut command = Command::new("open");
        command.arg(url);
        command
    } else {
        let mut command = Command::new("xdg-open");
        command.arg(url);
        command
    };
    command.status().is_ok_and(|status| status.success())
}

/// The configuration a command reads: `--config`, `LATTICELOG_CONFIG` or `server.toml` in the data folder.
fn file_config(args: &mut Args, data: &Path) -> Res<(PathBuf, io::Result<Option<FileConfig>>)> {
    let path = args
        .value("--config")?
        .or_else(|| env::var("LATTICELOG_CONFIG").ok().filter(|v| !v.is_empty()))
        .map(PathBuf::from)
        .unwrap_or_else(|| data.join(config::FILE));
    let loaded = config::load(&path);
    Ok((path, loaded))
}

fn config_command(args: &mut Args) -> Res<Outcome> {
    if args.items.first().map(String::as_str) != Some("validate") {
        return Err(Failure::Usage(
            "config validate --data <dir> [--config <file>]".into(),
        ));
    }
    args.items.remove(0);
    let data = args.data()?;
    let (path, loaded) = file_config(args, &data)?;
    args.done()?;
    match loaded? {
        Some(config) => ok(
            json!({"file": path.display().to_string(), "valid": true, "config": config}),
            format!("{}: valid", path.display()),
        ),
        None => ok(
            json!({"file": path.display().to_string(), "valid": true, "exists": false}),
            format!(
                "{}: not present (command-line options and environment only)",
                path.display()
            ),
        ),
    }
}

/// The URL a local client uses for a listen address: a wildcard address becomes loopback.
fn local_url(listen: &str) -> String {
    let (scheme, rest) = listen.split_once("://").unwrap_or(("http", listen));
    let rest = rest.trim_end_matches('/');
    let rest = if let Some(port) = rest.strip_prefix("0.0.0.0:") {
        format!("127.0.0.1:{port}")
    } else if let Some(port) = rest.strip_prefix("[::]:") {
        format!("[::1]:{port}")
    } else {
        rest.to_owned()
    };
    format!("{scheme}://{rest}")
}

/// The platform's roots, or only `ca` when given (a self-signed certificate). TLS validation is never turned off.
pub(super) fn roots(ca: Option<&Path>) -> io::Result<ureq::tls::RootCerts> {
    Ok(match ca {
        Some(path) => {
            let pem = fs::read(path)?;
            let certificate = ureq::tls::Certificate::from_pem(&pem)
                .map_err(|error| io::Error::other(format!("{}: {error}", path.display())))?
                .to_owned();
            ureq::tls::RootCerts::new_with_certs(&[certificate])
        }
        None => ureq::tls::RootCerts::PlatformVerifier,
    })
}

/// An HTTP client for the local server.
fn agent(ca: Option<&Path>) -> io::Result<ureq::Agent> {
    let roots = roots(ca)?;
    Ok(ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(roots)
                .build(),
        )
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .into())
}

/// Where the local server answers and which certificate to trust: `--url`/`LATTICELOG_HEALTH_URL`, otherwise the
/// configured `listen`, trusting the self-signed certificate when that is the configured mode.
fn target(args: &mut Args) -> Res<(String, Option<PathBuf>)> {
    let url = args.value("--url")?.or_else(|| {
        env::var("LATTICELOG_HEALTH_URL")
            .ok()
            .filter(|v| !v.is_empty())
    });
    let data = args
        .value("--data")?
        .or_else(|| env::var("LATTICELOG_DATA").ok().filter(|v| !v.is_empty()))
        .map(PathBuf::from);
    let ca = env::var_os("LATTICELOG_CA_FILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let Some(data) = data else {
        return Ok((url.unwrap_or_else(|| "http://127.0.0.1:7400".into()), ca));
    };
    let (_, loaded) = file_config(args, &data)?;
    let config = loaded?.unwrap_or_default();
    let listen = env::var("LATTICELOG_LISTEN")
        .ok()
        .filter(|v| !v.is_empty())
        .or(config.listen.clone())
        .unwrap_or_else(|| "http://127.0.0.1:7400".into());
    let own_certificate = ["LATTICELOG_TLS_CERT", "LATTICELOG_CERT"]
        .iter()
        .any(|name| env::var_os(name).is_some_and(|value| !value.is_empty()));
    let self_signed = !own_certificate
        && (env::var("LATTICELOG_TLS").ok().as_deref() == Some("self-signed")
            || config
                .tls
                .as_ref()
                .is_some_and(|tls| tls.mode == TlsMode::SelfSigned));
    let ca = ca.or_else(|| {
        let (cert, _) = tls::self_signed_paths(&data);
        (self_signed && url.is_none() && cert.exists()).then_some(cert)
    });
    Ok((url.unwrap_or_else(|| local_url(&listen)), ca))
}

fn status(args: &mut Args, quiet: bool) -> Res<Outcome> {
    let (url, ca) = target(args)?;
    args.done()?;
    let health = format!("{}/v1/health", url.trim_end_matches('/'));
    let result = agent(ca.as_deref())?.get(&health).call();
    let (code, value) = match result {
        Ok(mut response) => {
            let status = response.status().as_u16();
            let body: Value = response
                .body_mut()
                .read_to_string()
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or(Value::Null);
            let healthy = status == 200;
            (
                if healthy { 0 } else { 1 },
                json!({"url": url, "http_status": status, "healthy": healthy, "health": body}),
            )
        }
        Err(error) => (
            1,
            json!({"url": url, "healthy": false, "error": error.to_string()}),
        ),
    };
    let text = if quiet {
        String::new()
    } else if code == 0 {
        format!("{url}: healthy")
    } else {
        format!(
            "{url}: not healthy ({})",
            value["error"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("HTTP {}", value["http_status"]))
        )
    };
    Ok(Outcome { code, value, text })
}

#[derive(Default)]
struct Report {
    checks: Vec<Value>,
}

impl Report {
    fn add(&mut self, id: &str, status: &str, message: impl Into<String>, fix: Option<&str>) {
        let mut check = json!({"id": id, "status": status, "message": message.into()});
        if let Some(fix) = fix {
            check["fix"] = json!(fix);
        }
        self.checks.push(check);
    }

    fn count(&self, status: &str) -> usize {
        self.checks
            .iter()
            .filter(|check| check["status"] == status)
            .count()
    }
}

/// `doctor`: read-only checks. The report names files and settings, never their secret contents, so it can be
/// attached to an issue.
fn doctor(args: &mut Args) -> Res<Outcome> {
    let data = args.data()?;
    let (config_path, loaded) = file_config(args, &data)?;
    let url_override = args.value("--url")?;
    args.done()?;
    let mut report = Report::default();
    let config = match loaded {
        Ok(Some(config)) => {
            report.add(
                "config",
                "ok",
                format!("{} is valid", config_path.display()),
                None,
            );
            config
        }
        Ok(None) if env::var_os("LATTICELOG_LISTEN").is_some_and(|v| !v.is_empty()) => {
            report.add(
                "config",
                "ok",
                format!(
                    "{} does not exist; configured by the environment",
                    config_path.display()
                ),
                None,
            );
            FileConfig::default()
        }
        Ok(None) => {
            report.add(
                "config",
                "warn",
                format!(
                    "{} does not exist; only options and environment apply",
                    config_path.display()
                ),
                Some("latticelog-server init --data <dir> writes one"),
            );
            FileConfig::default()
        }
        Err(error) => {
            report.add(
                "config",
                "error",
                error.to_string(),
                Some("fix the file, then: latticelog-server config validate"),
            );
            FileConfig::default()
        }
    };

    // Data folder.
    let running = if !data.is_dir() {
        report.add(
            "data",
            "error",
            format!("{} does not exist", data.display()),
            Some("latticelog-server init --data <dir>"),
        );
        false
    } else {
        let probe = data.join(".doctor-write-test");
        match fs::write(&probe, b"x") {
            Ok(()) => {
                let _ = fs::remove_file(&probe);
                report.add(
                    "data",
                    "ok",
                    format!("{} is writable", data.display()),
                    None,
                );
            }
            Err(error) => report.add(
                "data",
                "error",
                format!("{} is not writable: {error}", data.display()),
                Some("give the server's user ownership of the folder (containers: UID 1654)"),
            ),
        }
        match super::lock_data(&data) {
            Ok(_lock) => {
                report.add(
                    "server",
                    "ok",
                    "no server is running on this data folder",
                    None,
                );
                false
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                report.add(
                    "server",
                    "ok",
                    "a server is running on this data folder",
                    None,
                );
                true
            }
            Err(error) => {
                report.add(
                    "server",
                    "warn",
                    format!("cannot check the lock: {error}"),
                    None,
                );
                false
            }
        }
    };

    // Disk space.
    if data.is_dir() {
        match fs2::available_space(&data) {
            Ok(free) => {
                let mb = free / 1_048_576;
                if mb < 100 {
                    report.add("disk", "error", format!("{mb} MB free"), Some("free space or move the data folder: the server refuses writes when the disk is nearly full"));
                } else if mb < 1024 {
                    report.add(
                        "disk",
                        "warn",
                        format!("{mb} MB free"),
                        Some("plan more space, or set retention per namespace"),
                    );
                } else {
                    report.add("disk", "ok", format!("{mb} MB free"), None);
                }
            }
            Err(error) => report.add("disk", "warn", format!("free space unknown: {error}"), None),
        }
    }

    // Control plane, administrator and setup.
    let control = super::control::Control::open(&data);
    let auth = match &config.tokens {
        Some(path) => {
            let path = config::resolve(&data, path);
            match super::auth::Auth::from_file(&path, super::new_key()?) {
                Ok(auth) => {
                    report.add(
                        "tokens_file",
                        "ok",
                        format!("{} is valid", path.display()),
                        None,
                    );
                    Some(auth)
                }
                Err(error) => {
                    report.add(
                        "tokens_file",
                        "error",
                        format!("{}: {error}", path.display()),
                        Some("see specs/server-api.md §2 for the format"),
                    );
                    None
                }
            }
        }
        None => Some(super::auth::Auth::without_file(super::new_key()?)),
    };
    match (&control, &auth) {
        (Ok(control), Some(auth)) => {
            let managed = control
                .read()
                .tokens
                .iter()
                .filter(|t| t.revoked.is_none())
                .count();
            if setup::admin_exists(auth, control) {
                report.add(
                    "admin",
                    "ok",
                    format!("an admin token exists ({managed} managed tokens active)"),
                    None,
                );
            } else {
                report.add("admin", "warn", "setup is not complete: no admin token", Some("open the console and enter `latticelog-server setup-code`, or stop the server and run `latticelog-server init`"));
            }
        }
        (Err(error), _) => report.add(
            "control",
            "error",
            format!("control.json: {error}"),
            Some("restore control.json from a backup"),
        ),
        _ => {}
    }

    // Listener and TLS.
    let listen = env::var("LATTICELOG_LISTEN")
        .ok()
        .filter(|v| !v.is_empty())
        .or(config.listen.clone())
        .unwrap_or_else(|| "http://127.0.0.1:7400".into());
    let https = listen.starts_with("https://");
    let host = listen
        .split_once("://")
        .map_or(listen.as_str(), |(_, rest)| rest)
        .trim_end_matches('/');
    let address: Option<SocketAddr> = host.parse().ok().or_else(|| {
        host.strip_prefix("localhost:")
            .and_then(|port| format!("127.0.0.1:{port}").parse().ok())
    });
    match address {
        None => report.add(
            "listen",
            "error",
            format!("{listen} is not an IP address and port"),
            Some("for example https://0.0.0.0:7400"),
        ),
        Some(address) => {
            let insecure = config.allow_insecure_http.unwrap_or(false)
                || env::var("LATTICELOG_ALLOW_INSECURE_HTTP").as_deref() == Ok("1");
            if !https && !address.ip().is_loopback() {
                if insecure {
                    report.add(
                        "listen",
                        "warn",
                        format!("{listen} is plain HTTP on a network interface"),
                        Some(
                            "only behind a TLS reverse proxy on the same host or a private network",
                        ),
                    );
                } else {
                    report.add("listen", "error", format!("{listen} is plain HTTP on a network interface; the server refuses it"), Some("use https:// with [tls], or put the server on 127.0.0.1 behind a reverse proxy"));
                }
            } else {
                report.add("listen", "ok", listen.clone(), None);
            }
            if !running {
                match TcpListener::bind(address) {
                    Ok(_) => report.add("port", "ok", format!("{address} is free"), None),
                    Err(error) => report.add(
                        "port",
                        "error",
                        format!("{address} cannot be used: {error}"),
                        Some("stop what uses the port, or change listen"),
                    ),
                }
            }
        }
    }
    let mode = config.tls.as_ref().map(|tls| tls.mode);
    if https {
        let tls_config = config.tls.clone().unwrap_or_default();
        let source = match mode.unwrap_or(TlsMode::SelfSigned) {
            TlsMode::SelfSigned => {
                let (cert, key) = tls::self_signed_paths(&data);
                if cert.exists() {
                    if let Ok(meta) = fs::metadata(&cert)
                        && let Ok(modified) = meta.modified()
                        && let Ok(age) = modified.elapsed()
                    {
                        let left = tls::SELF_SIGNED_DAYS - (age.as_secs() / 86_400) as i64;
                        if left < 30 {
                            report.add("certificate_expiry", "warn", format!("the self-signed certificate expires in about {left} days"), Some("delete tls/cert.pem and tls/key.pem with the server stopped; the next start makes new ones (clients must trust the new file)"));
                        }
                    }
                    Some(tls::Source::Pem { cert, key })
                } else {
                    report.add(
                        "certificate",
                        "ok",
                        "self-signed: made at the first start",
                        None,
                    );
                    None
                }
            }
            TlsMode::Pem => match (&tls_config.cert, &tls_config.key) {
                (Some(cert), Some(key)) => Some(tls::Source::Pem {
                    cert: config::resolve(&data, cert),
                    key: config::resolve(&data, key),
                }),
                _ => None,
            },
            TlsMode::Pfx => tls_config.pfx.as_ref().map(|pfx| tls::Source::Pfx {
                path: config::resolve(&data, pfx),
                password: tls_config
                    .password_file
                    .as_ref()
                    .and_then(|file| fs::read_to_string(config::resolve(&data, file)).ok())
                    .map(|p| p.trim_end().to_owned())
                    .or_else(|| env::var("LATTICELOG_CERT_PASSWORD").ok())
                    .unwrap_or_default(),
            }),
            TlsMode::Off => {
                report.add(
                    "certificate",
                    "error",
                    "listen is https:// but tls mode is off",
                    Some("set [tls] mode"),
                );
                None
            }
        };
        if let Some(source) = source {
            match source.identity() {
                Ok(_) => report.add(
                    "certificate",
                    "ok",
                    format!("{:?} loads", mode.unwrap_or(TlsMode::SelfSigned)).to_lowercase(),
                    None,
                ),
                Err(error) => report.add(
                    "certificate",
                    "error",
                    error.to_string(),
                    Some("docs/deploy/tls.md"),
                ),
            }
        }
    }

    // Encryption key file.
    let key_file = env::var_os("LATTICELOG_ENCRYPTION_KEY_FILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or(config
            .encryption_key_file
            .as_ref()
            .map(|p| config::resolve(&data, p)));
    if let Some(path) = key_file {
        match super::crypt::Keyring::load(&path) {
            Ok(_) => report.add(
                "encryption_key",
                "ok",
                format!("{} loads", path.display()),
                None,
            ),
            Err(error) => report.add(
                "encryption_key",
                "error",
                format!("{}: {error}", path.display()),
                Some("latticelog-server keygen <file>"),
            ),
        }
    }

    // Private files readable by others (Unix).
    #[cfg(unix)]
    for file in [
        data.join("server.key"),
        tls::self_signed_paths(&data).1,
        data.join(setup::CODE_FILE),
        data.join("control.json"),
    ] {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::metadata(&file)
            && meta.permissions().mode() & 0o077 != 0
        {
            report.add(
                "permissions",
                "warn",
                format!("{} is readable by other users", file.display()),
                Some("chmod 600 <file>"),
            );
        }
    }

    // The running server.
    if running || url_override.is_some() {
        let url = url_override.clone().unwrap_or_else(|| local_url(&listen));
        let ca = (url_override.is_none()
            && https
            && mode.unwrap_or(TlsMode::SelfSigned) == TlsMode::SelfSigned)
            .then(|| tls::self_signed_paths(&data).0);
        match agent(ca.as_deref()).and_then(|agent| {
            agent
                .get(&format!("{url}/v1/health"))
                .call()
                .map_err(io::Error::other)
        }) {
            Ok(response) if response.status().as_u16() == 200 => {
                report.add("health", "ok", format!("{url}/v1/health answers 200"), None)
            }
            Ok(response) => report.add(
                "health",
                "error",
                format!("{url}/v1/health answers {}", response.status()),
                Some("latticelog-server status --json shows the failing namespace stores"),
            ),
            Err(error) => report.add(
                "health",
                "error",
                format!("{url}: {error}"),
                Some("check that the server is listening there and its certificate is trusted"),
            ),
        }
    }

    let (errors, warnings) = (report.count("error"), report.count("warn"));
    let mut text = String::new();
    for check in &report.checks {
        text.push_str(&format!(
            "{:<5} {:<18} {}\n",
            check["status"].as_str().unwrap_or(""),
            check["id"].as_str().unwrap_or(""),
            check["message"].as_str().unwrap_or("")
        ));
        if let Some(fix) = check["fix"].as_str() {
            text.push_str(&format!("      {:<18} fix: {fix}\n", ""));
        }
    }
    text.push_str(&format!("{errors} errors, {warnings} warnings"));
    Ok(Outcome {
        code: if errors > 0 { 1 } else { 0 },
        value: json!({"data": data.display().to_string(), "version": env!("CARGO_PKG_VERSION"), "errors": errors, "warnings": warnings, "checks": report.checks}),
        text,
    })
}

/// The systemd unit for a central server (not the per-user service of `latticelog setup`).
pub fn unit_file(executable: &Path, data: &Path, user: &str) -> String {
    format!(
        "# Written by `latticelog-server install`. Remove with `latticelog-server uninstall` (the data stays).
[Unit]
Description=LatticeLog server
Documentation=https://github.com/lreyesm1999/LatticeLog/blob/main/docs/deploy/single-node.md
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User={user}
Group={user}
ExecStart={exe} serve --data {data}
Restart=on-failure
RestartSec=5s
TimeoutStopSec=60s
LimitNOFILE=65536
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=true
PrivateTmp=true
PrivateDevices=true
ProtectKernelTunables=true
ProtectControlGroups=true
RestrictSUIDSGID=true
ReadWritePaths={data}

[Install]
WantedBy=multi-user.target
",
        user = user,
        exe = executable.display(),
        data = data.display()
    )
}

fn unit_path() -> PathBuf {
    PathBuf::from(format!("/etc/systemd/system/{UNIT}.service"))
}

fn run_command(program: &str, args: &[&str]) -> io::Result<()> {
    let status = Command::new(program).args(args).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{program} {} failed ({status})",
            args.join(" ")
        )))
    }
}

fn install(args: &mut Args) -> Res<Outcome> {
    let data = args.data()?;
    let user = args.value("--user")?.unwrap_or_else(|| "latticelog".into());
    let dry_run = args.flag("--dry-run");
    args.done()?;
    if !data.is_absolute() {
        return Err(Failure::Usage(
            "--data must be an absolute path for a service".into(),
        ));
    }
    #[cfg(windows)]
    {
        let _ = user;
        let listen = match config::load(&data.join(config::FILE))? {
            Some(config) => config
                .listen
                .unwrap_or_else(|| "http://127.0.0.1:7400".into()),
            None if dry_run => "http://127.0.0.1:7400".into(),
            None => {
                return Err(Failure::Io(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!(
                        "{} has no server.toml: run `latticelog-server init --data {}` first",
                        data.display(),
                        data.display()
                    ),
                )));
            }
        };
        let (value, text) = super::winsvc::install(&data, &listen, dry_run)?;
        return ok(value, text);
    }
    #[allow(unreachable_code)]
    let executable = env::current_exe()?;
    let unit = unit_file(&executable, &data, &user);
    if dry_run {
        return ok(
            json!({"unit_file": unit_path().display().to_string(), "unit": unit, "dry_run": true}),
            unit,
        );
    }
    if !cfg!(target_os = "linux") {
        return Err(Failure::Io(io::Error::new(
            io::ErrorKind::Unsupported,
            "install manages a systemd unit (Linux) or a Windows service; on macOS see docs/deploy/services.md",
        )));
    }
    if Command::new("systemctl").arg("--version").output().is_err() {
        return Err(Failure::Io(io::Error::new(
            io::ErrorKind::Unsupported,
            "systemctl not found: this system does not use systemd",
        )));
    }
    if Command::new("id")
        .arg("-u")
        .arg(&user)
        .output()
        .map(|out| !out.status.success())
        .unwrap_or(true)
    {
        run_command(
            "useradd",
            &[
                "--system",
                "--no-create-home",
                "--shell",
                "/usr/sbin/nologin",
                &user,
            ],
        )?;
    }
    fs::create_dir_all(&data)?;
    run_command(
        "chown",
        &["-R", &format!("{user}:{user}"), &data.display().to_string()],
    )?;
    run_command("chmod", &["700", &data.display().to_string()])?;
    if !data.join(config::FILE).exists() {
        return Err(Failure::Io(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "{} has no server.toml: run `latticelog-server init --data {}` first (as the service user: sudo -u {user} ...)",
                data.display(),
                data.display()
            ),
        )));
    }
    fs::write(unit_path(), &unit)?;
    run_command("systemctl", &["daemon-reload"])?;
    run_command("systemctl", &["enable", "--now", UNIT])?;
    ok(
        json!({"unit_file": unit_path().display().to_string(), "user": user, "data": data.display().to_string(), "started": true}),
        format!("installed and started {UNIT} (systemctl status {UNIT})"),
    )
}

fn uninstall(args: &mut Args) -> Res<Outcome> {
    let purge = args.value("--purge-data")?;
    let confirm = args.value("--confirm")?;
    let dry_run = args.flag("--dry-run");
    args.done()?;
    if let Some(dir) = &purge
        && confirm.as_deref() != Some(dir.as_str())
    {
        return Err(Failure::Usage(format!(
            "deleting the data needs --confirm {dir} (it cannot be undone)"
        )));
    }
    #[cfg(windows)]
    {
        if dry_run {
            return ok(
                json!({"service": super::winsvc::NAME, "purge_data": purge, "dry_run": true}),
                "nothing changed (dry run)".into(),
            );
        }
        let removed = super::winsvc::uninstall(false)?;
        if let Some(dir) = &purge {
            fs::remove_dir_all(dir)?;
        }
        return ok(
            json!({"service": super::winsvc::NAME, "service_removed": removed, "data_deleted": purge}),
            match (removed, purge.is_some()) {
                (_, true) => "service removed and data deleted".into(),
                (true, false) => "service removed; the data folder was kept".into(),
                (false, false) => "the service was not installed; nothing changed".into(),
            },
        );
    }
    #[allow(unreachable_code)]
    if dry_run {
        return ok(
            json!({"unit_file": unit_path().display().to_string(), "purge_data": purge, "dry_run": true}),
            "nothing changed (dry run)".into(),
        );
    }
    if !cfg!(target_os = "linux") {
        return Err(Failure::Io(io::Error::new(
            io::ErrorKind::Unsupported,
            "uninstall manages a systemd unit (Linux) or a Windows service; on macOS see docs/deploy/services.md",
        )));
    }
    let _ = run_command("systemctl", &["disable", "--now", UNIT]);
    let removed = fs::remove_file(unit_path()).is_ok();
    let _ = run_command("systemctl", &["daemon-reload"]);
    if let Some(dir) = &purge {
        fs::remove_dir_all(dir)?;
    }
    ok(
        json!({"unit_removed": removed, "data_deleted": purge}),
        if purge.is_some() {
            "service removed and data deleted".into()
        } else {
            "service removed; the data folder was kept".into()
        },
    )
}

fn service_command(command: &str, args: &mut Args) -> Res<Outcome> {
    let follow = args.flag("-f") || args.flag("--follow");
    #[cfg(windows)]
    {
        if command == "logs" {
            let data = args.data()?;
            args.done()?;
            super::winsvc::logs(&data, follow)?;
            return ok(
                json!({"service": super::winsvc::NAME, "command": command}),
                String::new(),
            );
        }
        args.done()?;
        let text = super::winsvc::control(command)?;
        return ok(
            json!({"service": super::winsvc::NAME, "command": command}),
            text,
        );
    }
    #[allow(unreachable_code)]
    args.done()?;
    if !cfg!(target_os = "linux") {
        return Err(Failure::Io(io::Error::new(
            io::ErrorKind::Unsupported,
            format!(
                "{command} drives the systemd unit (Linux) or the Windows service; containers: docker compose {command}"
            ),
        )));
    }
    if command == "logs" {
        let mut journal = vec!["-u", UNIT, "--no-pager", "-n", "200"];
        if follow {
            journal.push("-f");
        }
        run_command("journalctl", &journal)?;
    } else {
        run_command("systemctl", &[command, UNIT])?;
    }
    ok(json!({"unit": UNIT, "command": command}), String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_urls_reach_wildcard_listeners_on_loopback() {
        assert_eq!(local_url("https://0.0.0.0:7400"), "https://127.0.0.1:7400");
        assert_eq!(local_url("http://[::]:7400/"), "http://[::1]:7400");
        assert_eq!(local_url("https://10.0.0.5:7400"), "https://10.0.0.5:7400");
    }

    #[test]
    fn the_unit_is_hardened_and_keeps_data_writable() {
        let unit = unit_file(
            Path::new("/usr/local/bin/latticelog-server"),
            Path::new("/var/lib/latticelog"),
            "latticelog",
        );
        assert!(unit.contains(
            "ExecStart=/usr/local/bin/latticelog-server serve --data /var/lib/latticelog"
        ));
        assert!(unit.contains("ReadWritePaths=/var/lib/latticelog"));
        assert!(unit.contains("NoNewPrivileges=true"));
    }

    #[test]
    fn purging_data_needs_the_path_repeated() {
        let mut args = Args::new(vec![
            "--purge-data".into(),
            "/srv/x".into(),
            "--dry-run".into(),
        ]);
        assert!(matches!(uninstall(&mut args), Err(Failure::Usage(_))));
    }
}
