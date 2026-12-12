//! First-run setup: how a server with no administrator gets its first one without a default password.
//!
//! A server that starts with no usable admin token (none in the tokens file, none managed) is *unconfigured*. It
//! still serves `/v1/health`, the console and `/v1/setup`, but no token exists, so nothing can be read, written or
//! administered. It writes a one-time **setup code** to `setup-code` in its data folder (owner-only on Unix), valid
//! for one hour, and logs only where the code is, never the code. Whoever can read that file (the operator of the
//! machine or container) proves it by sending the code to `POST /v1/setup`, which creates the first admin token,
//! returns its secret once and deletes the code. Ten wrong codes delete it too, and failed attempts count towards
//! the per-address brake on failed authentications. `latticelog-server setup-code` prints the code, or a new one.
//!
//! `latticelog-server init` is the same without a browser: it creates the admin token directly, with the server
//! stopped (it holds the data folder's lock), and is safe to run again.
use super::{
    ApiError, ApiResult, Server,
    auth::{ADMIN, Auth, Token},
    config::{self, FileConfig, TlsConfig, TlsMode},
    control::{Control, ManagedToken},
    now_nanos, time_text, tls,
};
use axum::{Json, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
};

pub const CODE_FILE: &str = "setup-code";
const TTL_NANOS: i64 = 3_600_000_000_000;
const MAX_FAILURES: u32 = 10;
/// Unambiguous letters and digits (no 0/O, 1/I): 32 symbols, 5 bits each; 25 symbols are 125 bits.
const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

static SETUP: Mutex<()> = Mutex::new(());
static FAILURES: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Code {
    pub code: String,
    pub expires: i64,
}

/// True when some token that is not revoked or expired has the admin scope.
pub(super) fn admin_exists(auth: &Auth, control: &Control) -> bool {
    let now = now_nanos();
    auth.file_tokens()
        .iter()
        .any(|token| token.scopes & ADMIN != 0)
        || control.read().tokens.iter().any(|token| {
            token.revoked.is_none()
                && token.expires.is_none_or(|at| at > now)
                && token.scopes.iter().any(|scope| scope == "admin")
        })
}

fn new_code() -> io::Result<String> {
    let mut bytes = [0u8; 25];
    getrandom::fill(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
    let symbols: Vec<u8> = bytes
        .iter()
        .map(|byte| ALPHABET[(byte & 31) as usize])
        .collect();
    Ok(symbols
        .chunks(5)
        .map(|group| std::str::from_utf8(group).expect("ascii"))
        .collect::<Vec<_>>()
        .join("-"))
}

fn normalize(code: &str) -> String {
    code.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Compares digests, so the time taken does not depend on where the codes differ.
fn same(a: &str, b: &str) -> bool {
    let (x, y) = (Sha256::digest(normalize(a)), Sha256::digest(normalize(b)));
    x.iter()
        .zip(y.iter())
        .fold(0u8, |acc, (p, q)| acc | (p ^ q))
        == 0
}

/// The current code, if there is one and it has not expired.
pub fn current(data: &Path) -> Option<Code> {
    let code: Code = serde_json::from_slice(&fs::read(data.join(CODE_FILE)).ok()?).ok()?;
    (code.expires > now_nanos()).then_some(code)
}

/// Writes a new code, replacing any other.
pub fn issue(data: &Path) -> io::Result<Code> {
    let code = Code {
        code: new_code()?,
        expires: now_nanos() + TTL_NANOS,
    };
    let path = data.join(CODE_FILE);
    let staging = path.with_extension("tmp");
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&staging)?;
    file.write_all(&serde_json::to_vec(&code)?)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&staging, &path)?;
    FAILURES.store(0, Ordering::SeqCst);
    Ok(code)
}

pub fn clear(data: &Path) {
    let _ = fs::remove_file(data.join(CODE_FILE));
}

/// At start: keeps a valid code or writes a new one, and says on stderr where it is (never the code itself).
pub fn announce(data: &Path, url: &str) -> io::Result<()> {
    let url = url
        .replace("://0.0.0.0:", "://<this host>:")
        .replace("://[::]:", "://<this host>:");
    let code = match current(data) {
        Some(code) => code,
        None => issue(data)?,
    };
    eprintln!(
        "setup required: this server has no administrator yet. Open {url}ui and enter the one-time setup code from {} \
         (valid until {}; print it with `latticelog-server setup-code --data {}`), or stop the server and run \
         `latticelog-server init --data {}`.",
        data.join(CODE_FILE).display(),
        time_text(code.expires),
        data.display(),
        data.display()
    );
    Ok(())
}

/// The first admin token: every scope, every namespace. Returns its identifier and its secret (shown once).
pub(super) fn create_admin(
    control: &Control,
    description: &str,
    created_by: &str,
) -> io::Result<(String, String)> {
    create_token(
        control,
        &["admin", "ingest", "read"],
        &["*"],
        description,
        created_by,
    )
}

fn create_token(
    control: &Control,
    scopes: &[&str],
    namespaces: &[&str],
    description: &str,
    created_by: &str,
) -> io::Result<(String, String)> {
    let api = |error: ApiError| io::Error::other(error.message());
    let (secret, hash) = super::admin::new_secret().map_err(api)?;
    let id = super::admin::new_id("tok").map_err(api)?;
    let token = ManagedToken {
        id: id.clone(),
        sha256: hash,
        scopes: scopes.iter().map(|s| (*s).to_owned()).collect(),
        namespaces: namespaces.iter().map(|s| (*s).to_owned()).collect(),
        producers: vec!["*".into()],
        records_per_second: 0.0,
        created: now_nanos(),
        expires: None,
        revoked: None,
        description: description.into(),
        created_by: created_by.into(),
        rotated_from: None,
    };
    control.update(|state| {
        state.tokens.push(token);
        Ok::<_, io::Error>(())
    })?;
    Ok((id, secret))
}

#[derive(Deserialize)]
pub(super) struct SetupBody {
    code: String,
    #[serde(default)]
    description: Option<String>,
}

/// `GET /v1/setup`: whether the server still needs its first administrator. No token needed.
pub(super) async fn status(State(server): State<Arc<Server>>) -> Json<Value> {
    let required = !admin_exists(&server.auth, &server.control);
    let expires = required
        .then(|| current(&server.data))
        .flatten()
        .map(|code| time_text(code.expires));
    Json(json!({ "required": required, "code_expires": expires }))
}

/// `POST /v1/setup` `{"code": "…"}`: creates the first admin token and returns its secret once.
pub(super) async fn complete(
    State(server): State<Arc<Server>>,
    Json(body): Json<SetupBody>,
) -> ApiResult<Json<Value>> {
    let description = body
        .description
        .unwrap_or_else(|| "First administrator (setup)".into());
    if description.len() > 200 {
        return Err(ApiError::invalid(
            "description is limited to 200 characters",
        ));
    }
    let server2 = server.clone();
    let (id, secret) = tokio::task::spawn_blocking(move || -> ApiResult<(String, String)> {
        let _one_at_a_time = SETUP.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if admin_exists(&server2.auth, &server2.control) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "setup_complete",
                "this server already has an administrator; sign in with an admin token",
            ));
        }
        let Some(code) = current(&server2.data) else {
            return Err(ApiError::new(
                StatusCode::GONE,
                "setup_code_expired",
                "there is no valid setup code: run `latticelog-server setup-code --new` on the server",
            ));
        };
        if !same(&code.code, &body.code) {
            if FAILURES.fetch_add(1, Ordering::SeqCst) + 1 >= MAX_FAILURES {
                clear(&server2.data);
                eprintln!("setup: too many wrong setup codes; the code was deleted (run `latticelog-server setup-code --new`)");
            }
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "invalid_setup_code",
                "the setup code is not valid",
            ));
        }
        let created = create_admin(&server2.control, &description, "setup")?;
        server2.auth.set_managed(&server2.control.read().tokens);
        clear(&server2.data);
        FAILURES.store(0, Ordering::SeqCst);
        Ok(created)
    })
    .await
    .map_err(ApiError::storage)??;
    server.audit.action(
        &Token::system(),
        "setup.complete",
        &id,
        None,
        json!({"scopes": ["admin", "ingest", "read"]}),
    );
    eprintln!("setup: the first administrator token {id} was created");
    Ok(Json(json!({
        "id": id,
        "token": secret,
        "note": "store the token now: it is not shown again",
    })))
}

/// What `init` is asked to do.
#[derive(Debug, Default)]
pub struct InitOptions {
    pub data: PathBuf,
    pub listen: Option<String>,
    pub tls: Option<TlsMode>,
    pub names: Vec<String>,
    pub namespace: Option<String>,
    /// A new admin token even when one exists (the old ones stay valid until revoked).
    pub new_admin: bool,
    /// No admin token: the first administrator is created in the console's first-run setup, with the setup code
    /// the server writes when it starts. For installers, whose output nobody reads.
    pub no_admin: bool,
}

/// `latticelog-server init`: prepares a data folder for `serve`, with the server stopped. Each step is skipped when
/// already done, so a run that was interrupted is finished by running it again. Secrets are in the returned value
/// (`admin_token`, `ingest_token`) and nowhere else.
pub fn init(options: &InitOptions) -> io::Result<Value> {
    let data = &options.data;
    fs::create_dir_all(data.join("ns"))?;
    let _lock = super::lock_data(data)?;
    let mut steps = Vec::new();
    let mut out = json!({ "data": data.display().to_string() });
    super::persistent_key(data)?;

    let config_path = data.join(config::FILE);
    let config = match config::load(&config_path)? {
        Some(existing) => {
            if options.listen.is_some() || options.tls.is_some() {
                steps.push(json!({"step": "config", "result": "kept", "detail": format!("{} exists; edit it to change listen or tls", config_path.display())}));
            } else {
                steps.push(json!({"step": "config", "result": "kept"}));
            }
            existing
        }
        None => {
            let listen = options
                .listen
                .clone()
                .unwrap_or_else(|| "https://0.0.0.0:7400".into());
            let mode = options.tls.unwrap_or(if listen.starts_with("https://") {
                TlsMode::SelfSigned
            } else {
                TlsMode::Off
            });
            if mode == TlsMode::Pem || mode == TlsMode::Pfx {
                return Err(crate::invalid(
                    "init writes self-signed or off; for pem or pfx, write [tls] in server.toml (docs/deploy/tls.md)",
                ));
            }
            let config = FileConfig {
                listen: Some(listen),
                tls: Some(TlsConfig {
                    mode,
                    names: options.names.clone(),
                    ..TlsConfig::default()
                }),
                ..FileConfig::default()
            };
            config.check()?;
            fs::write(&config_path, config.to_toml()?)?;
            steps.push(json!({"step": "config", "result": "created", "detail": config_path.display().to_string()}));
            config
        }
    };
    out["listen"] = json!(
        config
            .listen
            .clone()
            .unwrap_or_else(|| "http://127.0.0.1:7400".into())
    );

    if let Some(tls_config) = &config.tls
        && tls_config.mode == TlsMode::SelfSigned
    {
        let mut names = tls_config.names.clone();
        names.extend(options.names.iter().cloned());
        let (certificate, created) = tls::ensure_self_signed(data, &names)?;
        let (cert, _) = tls::self_signed_paths(data);
        out["certificate"] = json!({ "file": cert.display().to_string(), "detail": certificate });
        steps.push(
            json!({"step": "certificate", "result": if created { "created" } else { "kept" }}),
        );
    }

    let control = Control::open(data)?;
    let auth = match &config.tokens {
        Some(path) => Auth::from_file(&config::resolve(data, path), super::new_key()?)?,
        None => Auth::without_file(super::new_key()?),
    };
    if admin_exists(&auth, &control) && !options.new_admin {
        steps.push(json!({"step": "admin_token", "result": "kept", "detail": "an admin token exists; --new-admin-token makes another"}));
        clear(data);
    } else if options.no_admin {
        steps.push(json!({"step": "admin_token", "result": "skipped", "detail": "create the first administrator in the console (first-run setup)"}));
    } else {
        let (id, secret) = create_admin(&control, "First administrator (init)", "init")?;
        out["admin_token"] = json!({ "id": id, "token": secret });
        steps.push(json!({"step": "admin_token", "result": "created", "detail": id}));
        clear(data);
    }

    if let Some(ns) = &options.namespace {
        if !super::valid_namespace(ns) {
            return Err(crate::invalid("invalid namespace name"));
        }
        let description = format!("Ingest for {ns} (init)");
        let exists = control
            .read()
            .tokens
            .iter()
            .any(|token| token.revoked.is_none() && token.description == description);
        if exists {
            steps.push(json!({"step": "ingest_token", "result": "kept", "detail": "rotate it from the console or `admin tokens rotate` to see a new secret"}));
        } else {
            let (id, secret) = create_token(&control, &["ingest"], &[ns], &description, "init")?;
            out["ingest_token"] = json!({ "id": id, "token": secret, "namespace": ns });
            steps.push(json!({"step": "ingest_token", "result": "created", "detail": id}));
        }
    }
    out["steps"] = json!(steps);
    out["next"] = json!(format!("latticelog-server serve --data {}", data.display()));
    Ok(out)
}

/// `latticelog-server setup-code`: the current code, or a new one with `new` (or when there is none).
pub fn setup_code(data: &Path, new: bool) -> io::Result<Value> {
    let config = config::load(&data.join(config::FILE))?.unwrap_or_default();
    let control = Control::open(data)?;
    let auth = match &config.tokens {
        Some(path) => Auth::from_file(&config::resolve(data, path), super::new_key()?)?,
        None => Auth::without_file(super::new_key()?),
    };
    if admin_exists(&auth, &control) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "this server already has an administrator: setup is complete",
        ));
    }
    let code = match (new, current(data)) {
        (false, Some(code)) => code,
        _ => issue(data)?,
    };
    Ok(json!({ "code": code.code, "expires": time_text(code.expires) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("llog-setup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn codes_are_long_unambiguous_and_compared_loosely() {
        let code = new_code().unwrap();
        assert_eq!(code.len(), 29);
        assert!(normalize(&code).bytes().all(|b| ALPHABET.contains(&b)));
        assert!(same(&code, &code.to_lowercase().replace('-', " ")));
        assert!(!same(&code, &new_code().unwrap()));
    }

    #[test]
    fn a_code_expires_and_can_be_replaced() {
        let data = folder("code");
        assert!(current(&data).is_none());
        let first = issue(&data).unwrap();
        assert_eq!(current(&data).unwrap().code, first.code);
        let second = issue(&data).unwrap();
        assert_ne!(first.code, second.code);
        fs::write(
            data.join(CODE_FILE),
            serde_json::to_vec(&Code {
                code: "X".into(),
                expires: 1,
            })
            .unwrap(),
        )
        .unwrap();
        assert!(current(&data).is_none(), "an expired code is not current");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            issue(&data).unwrap();
            let mode = fs::metadata(data.join(CODE_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0);
        }
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn init_is_idempotent_and_shows_each_secret_once() {
        let data = folder("init");
        let options = InitOptions {
            data: data.clone(),
            namespace: Some("shop/web".into()),
            ..InitOptions::default()
        };
        let first = init(&options).unwrap();
        assert!(
            first["admin_token"]["token"]
                .as_str()
                .unwrap()
                .starts_with("llog_")
        );
        assert!(first["ingest_token"]["token"].is_string());
        let second = init(&options).unwrap();
        assert!(second.get("admin_token").is_none(), "{second}");
        assert!(second.get("ingest_token").is_none());
        let control = Control::open(&data).unwrap();
        assert_eq!(control.read().tokens.len(), 2);
        let text = fs::read_to_string(data.join("control.json")).unwrap();
        assert!(
            !text.contains(first["admin_token"]["token"].as_str().unwrap()),
            "a secret was stored"
        );
        assert!(
            setup_code(&data, false).is_err(),
            "setup is complete after init"
        );
        let again = init(&InitOptions {
            new_admin: true,
            ..options
        })
        .unwrap();
        assert!(again["admin_token"]["token"].is_string());
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn init_without_admin_leaves_setup_to_the_console() {
        let data = folder("no-admin");
        let options = InitOptions {
            data: data.clone(),
            listen: Some("http://127.0.0.1:7400".into()),
            no_admin: true,
            ..InitOptions::default()
        };
        let first = init(&options).unwrap();
        assert!(first.get("admin_token").is_none(), "{first}");
        assert!(data.join(config::FILE).exists());
        assert!(Control::open(&data).unwrap().read().tokens.is_empty());
        let code = setup_code(&data, false).expect("setup is still required");
        // Running it again (an installer repairing or upgrading) keeps the pending code.
        init(&options).unwrap();
        assert_eq!(current(&data).unwrap().code, code["code"].as_str().unwrap());
        // Once an administrator exists, the code is cleared.
        init(&InitOptions {
            no_admin: false,
            ..options
        })
        .unwrap();
        assert!(current(&data).is_none());
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn init_refuses_while_a_server_holds_the_folder() {
        let data = folder("locked");
        let _held = super::super::lock_data(&data).unwrap();
        let error = init(&InitOptions {
            data: data.clone(),
            ..InitOptions::default()
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        drop(_held);
        let _ = fs::remove_dir_all(&data);
    }
}
