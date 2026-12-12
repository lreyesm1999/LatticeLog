//! The server's start-up configuration from the console: `GET/PUT /v1/admin/server-config` and
//! `POST /v1/admin/server-config/restart`, for administrators of every namespace only.
//!
//! The page manages the keys of `server.toml` an operator otherwise sets by hand: backup and archive folders, S3
//! remote copies and storage tiers (target, endpoint, region, addressing), and replication. A change is validated as
//! the next start would see it (folders writable, S3 targets well formed and with keys, a replica URL with its
//! token), then `server.toml` is replaced atomically, its previous version kept as `server.toml.previous`, and the
//! change audited (`server.config.update`, never a secret's value). Secrets go to the secret store (`secrets.rs`,
//! ADR-0018), never to the file. Everything here applies at the next start: the page says what is pending and offers
//! a restart where a service manager starts the server again (a Windows service, a systemd unit, or a container with
//! a restart policy that sets `LATTICELOG_SUPERVISED=1`).
use super::{
    ApiError, ApiResult, Server,
    auth::{ADMIN, Token},
    config::{self, FileConfig, S3Config},
    replica, s3, secrets, transport,
};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// Exit code of a server that stopped to be started again by its service manager.
pub const RESTART_EXIT_CODE: i32 = 75;

static RESTART: AtomicBool = AtomicBool::new(false);

/// True once an administrator asked for a restart: the process exits with `RESTART_EXIT_CODE` after it stops.
pub fn restart_requested() -> bool {
    RESTART.load(Ordering::SeqCst)
}

/// The keys the console manages, as the API and the page show them. Absent means "not set": the default applies.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Managed {
    #[serde(default)]
    pub backup_dir: Option<String>,
    #[serde(default)]
    pub archive_dir: Option<String>,
    #[serde(default)]
    pub remote_backup: Option<String>,
    #[serde(default)]
    pub tier_storage: Option<String>,
    #[serde(default)]
    pub tier_cache_mb: Option<u64>,
    #[serde(default)]
    pub s3_endpoint: Option<String>,
    #[serde(default)]
    pub s3_region: Option<String>,
    #[serde(default)]
    pub s3_path_style: Option<bool>,
    #[serde(default)]
    pub replicate_to: Option<String>,
    #[serde(default)]
    pub replica: Option<bool>,
    #[serde(default)]
    pub replicated_ack_timeout: Option<String>,
}

/// The names of the managed keys, in the order of `Managed`.
pub const KEYS: &[&str] = &[
    "backup_dir",
    "archive_dir",
    "remote_backup",
    "tier_storage",
    "tier_cache_mb",
    "s3_endpoint",
    "s3_region",
    "s3_path_style",
    "replicate_to",
    "replica",
    "replicated_ack_timeout",
];

fn text(path: &Option<PathBuf>) -> Option<String> {
    path.as_ref().map(|path| path.display().to_string())
}

impl Managed {
    pub fn from_file(file: &FileConfig) -> Self {
        let s3 = file.s3.clone().unwrap_or_default();
        Self {
            backup_dir: text(&file.backup_dir),
            archive_dir: text(&file.archive_dir),
            remote_backup: file.remote_backup.clone(),
            tier_storage: file.tier_storage.clone(),
            tier_cache_mb: file.tier_cache_mb,
            s3_endpoint: s3.endpoint,
            s3_region: s3.region,
            s3_path_style: s3.path_style,
            replicate_to: file.replicate_to.clone(),
            replica: file.replica,
            replicated_ack_timeout: file.replicated_ack_timeout.clone(),
        }
    }

    /// Writes these keys into `file`, keeping every other key.
    pub fn apply(&self, file: &mut FileConfig) {
        file.backup_dir = self.backup_dir.clone().map(PathBuf::from);
        file.archive_dir = self.archive_dir.clone().map(PathBuf::from);
        file.remote_backup = self.remote_backup.clone();
        file.tier_storage = self.tier_storage.clone();
        file.tier_cache_mb = self.tier_cache_mb;
        let s3 = S3Config {
            endpoint: self.s3_endpoint.clone(),
            region: self.s3_region.clone(),
            path_style: self.s3_path_style,
        };
        file.s3 = (s3 != S3Config::default()).then_some(s3);
        file.replicate_to = self.replicate_to.clone();
        file.replica = self.replica.filter(|replica| *replica);
        file.replicated_ack_timeout = self.replicated_ack_timeout.clone();
    }

    /// Empty texts become "not set", and surrounding spaces go.
    fn tidy(mut self) -> Self {
        for value in [
            &mut self.backup_dir,
            &mut self.archive_dir,
            &mut self.remote_backup,
            &mut self.tier_storage,
            &mut self.s3_endpoint,
            &mut self.s3_region,
            &mut self.replicate_to,
            &mut self.replicated_ack_timeout,
        ] {
            *value = value
                .take()
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty());
        }
        self.replica = self.replica.filter(|replica| *replica);
        self
    }

    /// The values as the server runs with them: folders resolved against the data folder, defaults filled in,
    /// durations in milliseconds. Two configurations with the same effect compare equal.
    pub fn effect(&self, data: &Path) -> Self {
        let at = |path: &Option<String>| {
            path.as_ref()
                .map(|path| config::resolve(data, Path::new(path)).display().to_string())
        };
        Self {
            backup_dir: at(&self.backup_dir),
            archive_dir: at(&self.archive_dir),
            remote_backup: self.remote_backup.clone(),
            tier_storage: self.tier_storage.clone(),
            tier_cache_mb: Some(self.tier_cache_mb.unwrap_or(1024)),
            s3_endpoint: self.s3_endpoint.clone(),
            s3_region: Some(
                self.s3_region
                    .clone()
                    .unwrap_or_else(|| "us-east-1".to_owned()),
            ),
            s3_path_style: self.s3_path_style,
            replicate_to: self.replicate_to.clone(),
            replica: Some(self.replica.unwrap_or(false)),
            replicated_ack_timeout: Some(format!(
                "{}ms",
                self.replicated_ack_timeout
                    .as_deref()
                    .and_then(config::duration)
                    .unwrap_or(Duration::from_secs(10))
                    .as_millis()
            )),
        }
    }

    fn get(&self, key: &str) -> Value {
        json!(self)[key].clone()
    }
}

/// What the running server knows about its own configuration (`RunOptions::config`).
#[derive(Clone, Debug, Default)]
pub struct Context {
    /// The file to edit: `--config`, `LATTICELOG_CONFIG`, or `server.toml` in the data folder.
    pub path: PathBuf,
    /// The managed values this process runs with (`Managed::effect`).
    pub running: Managed,
    /// Keys the command line or the environment set: the file's value does not apply while they do.
    pub overridden: BTreeSet<String>,
    /// What starts the server again when it exits for a restart: `windows-service`, `systemd`, `declared`
    /// (`LATTICELOG_SUPERVISED=1`), or none.
    pub supervisor: Option<&'static str>,
}

/// The configuration page's state in a running server.
pub struct ServerConfig {
    context: Context,
    /// One change at a time.
    lock: Mutex<()>,
    /// Secrets changed since start (they apply at the next start).
    changed_secrets: Mutex<BTreeSet<&'static str>>,
}

impl ServerConfig {
    pub fn new(context: Context) -> Self {
        Self {
            context,
            lock: Mutex::new(()),
            changed_secrets: Mutex::default(),
        }
    }
}

type Shared = State<Arc<Server>>;

fn require_global(server: &Server, headers: &HeaderMap) -> ApiResult<Arc<Token>> {
    let token = server.auth.require(headers, ADMIN)?;
    if !token.global() {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "the server configuration needs an administrator token for every namespace (\"*\")",
        ));
    }
    Ok(token)
}

fn state(server: &Server) -> ApiResult<&ServerConfig> {
    server.server_config.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            "not_available",
            "this server was not started from a configuration file",
        )
    })
}

fn invalid(field: &str, message: impl ToString) -> ApiError {
    let mut error = ApiError::invalid(message);
    error.1["field"] = json!(field);
    error
}

fn store_name() -> &'static str {
    if cfg!(windows) {
        "dpapi-machine"
    } else {
        "owner-only-files"
    }
}

fn restart_hint(supervisor: Option<&str>) -> &'static str {
    match supervisor {
        Some("windows-service") => "the LatticeLogServer service is started again by Windows",
        Some("systemd") => "the systemd unit starts the server again",
        Some(_) => "the service manager starts the server again (LATTICELOG_SUPERVISED=1)",
        None => {
            "nothing would start this server again: restart it the way it was started (latticelog-server restart, docker compose restart, or stop and start it)"
        }
    }
}

/// The page's view: the file's values, what runs, what waits for a restart, and the secrets (never their values).
fn view(server: &Server, state: &ServerConfig) -> Value {
    let context = &state.context;
    let (file, file_error) = match config::load(&context.path) {
        Ok(file) => (file.unwrap_or_default(), None),
        Err(error) => (FileConfig::default(), Some(error.to_string())),
    };
    let values = Managed::from_file(&file);
    let effect = values.effect(&server.data);
    let mut pending: Vec<String> = KEYS
        .iter()
        .filter(|key| !context.overridden.contains(**key))
        .filter(|key| effect.get(key) != context.running.get(key))
        .map(|key| (*key).to_owned())
        .collect();
    let changed = state
        .changed_secrets
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let mut secrets_view = serde_json::Map::new();
    for (name, variable) in secrets::SECRETS {
        let origin = secrets::origin(variable);
        let stored = secrets::stored(&server.data, variable);
        let source = if origin == secrets::Origin::Environment {
            "environment"
        } else if stored {
            "store"
        } else {
            "none"
        };
        if changed.contains(variable) && origin != secrets::Origin::Environment {
            pending.push(format!("secret:{name}"));
        }
        secrets_view.insert(
            (*name).to_owned(),
            json!({"set": source != "none", "source": source, "started_with": origin.as_str()}),
        );
    }
    json!({
        "file": context.path.display().to_string(),
        "file_error": file_error,
        "data": server.data.display().to_string(),
        "values": values,
        "running": context.running,
        "overridden": context.overridden,
        "pending": pending,
        "restart_required": !pending.is_empty(),
        "secrets": secrets_view,
        "secret_store": store_name(),
        "restart": {
            "supported": context.supervisor.is_some(),
            "supervisor": context.supervisor,
            "hint": restart_hint(context.supervisor),
        },
    })
}

pub(super) async fn get(State(server): Shared, headers: HeaderMap) -> ApiResult<Json<Value>> {
    require_global(&server, &headers)?;
    let server2 = server.clone();
    tokio::task::spawn_blocking(move || {
        let state = state(&server2)?;
        Ok(Json(view(&server2, state)))
    })
    .await
    .map_err(ApiError::storage)?
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Update {
    values: Managed,
    /// A secret's new value, or `null` to remove it; absent secrets stay as they are.
    #[serde(default)]
    secrets: BTreeMap<String, Option<String>>,
}

pub(super) async fn put(
    State(server): Shared,
    headers: HeaderMap,
    Json(update): Json<Update>,
) -> ApiResult<Json<Value>> {
    let token = require_global(&server, &headers)?;
    let server2 = server.clone();
    let (out, audit) = tokio::task::spawn_blocking(move || apply(&server2, update))
        .await
        .map_err(ApiError::storage)??;
    server
        .audit
        .action(&token, "server.config.update", "server.toml", None, audit);
    Ok(Json(out))
}

/// True when a folder setting points somewhere the server may not keep it.
fn reserved(data: &Path, dir: &Path) -> bool {
    dir == data || dir.starts_with(data.join("ns")) || dir.starts_with(data.join(secrets::DIR))
}

/// Creates the folder if needed and proves the server can write in it.
fn writable(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let probe = dir.join(format!(".latticelog-probe-{}", std::process::id()));
    fs::write(&probe, b"probe")?;
    fs::remove_file(&probe)
}

fn check_endpoint(endpoint: &str) -> Result<(), &'static str> {
    endpoint
        .trim_end_matches('/')
        .split_once("://")
        .filter(|(scheme, host)| {
            matches!(*scheme, "http" | "https")
                && !host.is_empty()
                && !host.contains(['/', '@', ' '])
        })
        .map(|_| ())
        .ok_or("the S3 endpoint must look like https://host[:port]")
}

/// Checks the next start's configuration: what the server would refuse at start is refused here.
fn validate(data: &Path, next: &Managed, will_have: &dyn Fn(&str) -> bool) -> ApiResult<()> {
    for (field, value) in [
        ("backup_dir", &next.backup_dir),
        ("archive_dir", &next.archive_dir),
    ] {
        let Some(text) = value else { continue };
        if text.contains('\0') {
            return Err(invalid(field, "the folder contains a NUL character"));
        }
        let dir = config::resolve(data, Path::new(text));
        if reserved(data, &dir) {
            return Err(invalid(
                field,
                "choose a folder outside the data folder's namespaces and secrets (and not the data folder itself)",
            ));
        }
        writable(&dir).map_err(|error| {
            invalid(
                field,
                format!("the server cannot write in {}: {error}", dir.display()),
            )
        })?;
    }
    if next.remote_backup.is_some() && next.backup_dir.is_none() {
        return Err(invalid(
            "remote_backup",
            "remote copies need a backup folder: backups are made locally first",
        ));
    }
    if let Some(endpoint) = &next.s3_endpoint {
        check_endpoint(endpoint).map_err(|message| invalid("s3_endpoint", message))?;
    }
    if let Some(region) = &next.s3_region
        && (region.len() > 64
            || !region
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
    {
        return Err(invalid(
            "s3_region",
            "the region is lowercase letters, digits and dashes, such as eu-west-1",
        ));
    }
    if let Some(mb) = next.tier_cache_mb
        && !(16..=1_048_576).contains(&mb)
    {
        return Err(invalid(
            "tier_cache_mb",
            "the tier cache is between 16 MB and 1 TB (1048576 MB)",
        ));
    }
    for field in ["remote_backup", "tier_storage"] {
        let target = if field == "remote_backup" {
            &next.remote_backup
        } else {
            &next.tier_storage
        };
        let Some(target) = target else { continue };
        let keys = will_have("AWS_ACCESS_KEY_ID") && will_have("AWS_SECRET_ACCESS_KEY");
        if !keys {
            return Err(invalid(
                field,
                "S3 needs an access key and a secret key: enter them under S3 keys",
            ));
        }
        // The same checks as at start, with stand-in keys: nothing is sent.
        s3::Remote::new(
            target,
            next.s3_endpoint.as_deref(),
            next.s3_region.as_deref().unwrap_or("us-east-1"),
            next.s3_path_style,
            s3::Credentials {
                access_key: "set".into(),
                secret_key: "set".into(),
                session_token: None,
            },
        )
        .map_err(|error| invalid(field, error))?;
    }
    if next.remote_backup.is_some()
        && next.tier_storage.is_some()
        && next.remote_backup == next.tier_storage
    {
        return Err(invalid(
            "tier_storage",
            "storage tiers and remote copies need different S3 locations",
        ));
    }
    if let Some(target) = &next.replicate_to {
        if next.replica == Some(true) {
            return Err(invalid(
                "replica",
                "a server is a primary that replicates, or a replica, not both",
            ));
        }
        if !will_have("LATTICELOG_REPLICA_TOKEN") {
            return Err(invalid(
                "replicate_to",
                "replication needs the replica's replicate token: enter it under Replica token",
            ));
        }
        replica::Config::parse(target, "set".into())
            .map_err(|error| invalid("replicate_to", error))?;
    }
    if let Some(timeout) = &next.replicated_ack_timeout
        && config::duration(timeout).is_none_or(|timeout| timeout > Duration::from_secs(600))
    {
        return Err(invalid(
            "replicated_ack_timeout",
            "the wait is a duration such as 10s, 500ms or 2m, at most 10m",
        ));
    }
    Ok(())
}

/// Validates and writes a change; returns the new view and the audit detail.
fn apply(server: &Server, update: Update) -> ApiResult<(Value, Value)> {
    let state = state(server)?;
    let _one = state
        .lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let data = &server.data;
    let path = &state.context.path;
    let current = config::load(path)
        .map_err(|error| {
            ApiError::new(
                StatusCode::CONFLICT,
                "config_unreadable",
                format!("{error}: fix the file by hand first; the console does not overwrite it"),
            )
        })?
        .unwrap_or_default();
    let next_values = update.values.tidy();
    let before = Managed::from_file(&current);

    // Secrets: known names, settable here, well formed.
    let mut secret_changes: Vec<(&'static str, &'static str, Option<String>)> = Vec::new();
    for (name, value) in update.secrets {
        let variable = secrets::variable(&name)
            .ok_or_else(|| invalid("secrets", format!("unknown secret {name}")))?;
        if secrets::origin(variable) == secrets::Origin::Environment {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "secret_from_environment",
                format!(
                    "{name} comes from the server's environment ({variable} or {variable}_FILE), which wins over the console: change it there"
                ),
            ));
        }
        let api = secrets::SECRETS
            .iter()
            .find(|(api, _)| *api == name)
            .map(|(api, _)| *api)
            .unwrap_or_default();
        let value = value.map(|value| value.trim().to_owned());
        if let Some(value) = &value {
            secrets::check(value).map_err(|why| invalid(api, format!("the value {why}")))?;
        }
        secret_changes.push((api, variable, value));
    }
    let will_have = |variable: &str| -> bool {
        if let Some((_, _, value)) = secret_changes.iter().find(|(_, v, _)| *v == variable) {
            return value.is_some();
        }
        secrets::origin(variable) == secrets::Origin::Environment || secrets::stored(data, variable)
    };
    validate(data, &next_values, &will_have)?;
    let mut next = current.clone();
    next_values.apply(&mut next);
    next.check().map_err(|error| invalid("values", error))?;

    let storage = |what: &str, error: io::Error| {
        ApiError::new(
            StatusCode::CONFLICT,
            "config_not_written",
            format!("{what}: {error}"),
        )
    };
    let mut secret_audit = serde_json::Map::new();
    for (api, variable, value) in &secret_changes {
        match value {
            Some(value) => {
                secrets::write(data, variable, value)
                    .map_err(|error| storage("the secret store", error))?;
                secret_audit.insert((*api).to_owned(), json!("set"));
            }
            None => {
                if secrets::remove(data, variable)
                    .map_err(|error| storage("the secret store", error))?
                {
                    secret_audit.insert((*api).to_owned(), json!("removed"));
                }
            }
        }
        state
            .changed_secrets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(variable);
    }
    let mut changed = serde_json::Map::new();
    for key in KEYS {
        let (old, new) = (before.get(key), next_values.get(key));
        if old != new {
            changed.insert((*key).to_owned(), json!({"from": old, "to": new}));
        }
    }
    if next != current {
        if path.is_file() {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| config::FILE.to_owned());
            fs::copy(path, path.with_file_name(format!("{name}.previous")))
                .map_err(|error| storage("the previous version of the file", error))?;
        }
        if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            fs::create_dir_all(dir).map_err(|error| storage(&dir.display().to_string(), error))?;
        }
        let text = next
            .to_toml()
            .map_err(|error| storage("the configuration", error))?;
        config::write_atomic(path, text.as_bytes(), false)
            .map_err(|error| storage(&path.display().to_string(), error))?;
    }
    let audit = json!({
        "file": path.display().to_string(),
        "changed": changed,
        "secrets": secret_audit,
    });
    Ok((view(server, state), audit))
}

pub(super) async fn restart(
    State(server): Shared,
    headers: HeaderMap,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let token = require_global(&server, &headers)?;
    let state = state(&server)?;
    let Some(supervisor) = state.context.supervisor else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "restart_unsupported",
            restart_hint(None),
        ));
    };
    server.audit.action(
        &token,
        "server.restart",
        "server",
        None,
        json!({"supervisor": supervisor}),
    );
    RESTART.store(true, Ordering::SeqCst);
    // The answer leaves before the server stops listening.
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        transport::request_stop();
    });
    Ok((
        StatusCode::ACCEPTED,
        Json(
            json!({"restarting": true, "supervisor": supervisor, "hint": restart_hint(Some(supervisor))}),
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_keys_round_trip_through_the_file_and_keep_the_others() {
        let mut file: FileConfig = toml::from_str(
            "listen = \"https://0.0.0.0:7400\"\nmax_readers = 4\n[tls]\nmode = \"self-signed\"\n",
        )
        .unwrap();
        let values = Managed {
            backup_dir: Some("backups".into()),
            remote_backup: Some("s3://logs/backups".into()),
            s3_endpoint: Some("https://minio:9000".into()),
            s3_path_style: Some(true),
            replicate_to: Some("https://replica:7400".into()),
            replicated_ack_timeout: Some("5s".into()),
            ..Managed::default()
        };
        values.apply(&mut file);
        let text = file.to_toml().unwrap();
        let back: FileConfig = toml::from_str(&text).unwrap();
        assert_eq!(Managed::from_file(&back), values);
        assert_eq!(back.max_readers, Some(4));
        assert!(text.contains("[s3]") && text.contains("listen"));
        assert_eq!(KEYS.len(), json!(values).as_object().unwrap().len());
        // Same effect, different spelling.
        let data = Path::new("/data");
        let a = Managed {
            backup_dir: Some("b".into()),
            replicated_ack_timeout: Some("10s".into()),
            ..Managed::default()
        };
        let b = Managed {
            backup_dir: Some(config::resolve(data, Path::new("b")).display().to_string()),
            tier_cache_mb: Some(1024),
            ..Managed::default()
        };
        assert_eq!(a.effect(data), b.effect(data));
    }

    #[test]
    fn endpoints_are_checked() {
        assert!(check_endpoint("https://s3.example.com").is_ok());
        assert!(check_endpoint("http://10.0.0.5:9000/").is_ok());
        assert!(check_endpoint("ftp://x").is_err());
        assert!(check_endpoint("https://host/path").is_err());
        assert!(check_endpoint("https://user@host").is_err());
    }
}
